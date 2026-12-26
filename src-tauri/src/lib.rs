mod commands;
mod events_bridge;
mod ipc;
mod state;
mod toast_popup;
mod tray;
mod window;

use std::sync::atomic::Ordering;

use tauri::{Manager, RunEvent};
use tauri_plugin_autostart::MacosLauncher;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::state::AppState;

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,maildock_core=info,maildock=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    let app = tauri::Builder::default()
        // Single-instance MUST be registered first so secondary launches focus/recreate main window
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            info!("检测到重复启动，聚焦或重建 MailDock 主窗口");
            if let Err(err) = window::create_or_focus_main_window(app) {
                warn!(error = %err, "单实例唤起主窗口失败");
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![]),
        ))
        .setup(|app| {
            let state = AppState::initialize(app.handle())
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            let engine_to_start = state.sync_engine.clone();
            app.manage(state);

            // Create initial "main" window programmatically (tauri.conf.json sets create: false)
            // so both initial launch and tray recreation attach on_new_window + close-to-tray hooks.
            window::create_or_focus_main_window(app.handle())?;

            tray::setup_tray(app.handle())?;
            tray::refresh_tray_tooltip_from_db(app.handle());
            events_bridge::spawn_events_bridge(app.handle().clone());

            tauri::async_runtime::spawn(async move {
                if let Err(err) = engine_to_start.start().await {
                    warn!(error = %err, "启动后台邮件同步引擎失败");
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Accounts & Auth
            commands::accounts::list_provider_presets,
            commands::accounts::list_accounts,
            commands::accounts::upsert_account,
            commands::accounts::delete_account,
            commands::accounts::start_oauth_login,
            commands::accounts::test_account_connection,
            // Network Profiles & VPS Failover
            commands::network::list_network_profiles,
            commands::network::upsert_network_profile,
            commands::network::delete_network_profile,
            commands::network::test_network_profile,
            commands::network::accept_ssh_host_key,
            commands::network::get_route_statuses,
            commands::network::reprobe_routes,
            // Folders & Messages
            commands::mail::list_folders,
            commands::mail::list_messages,
            commands::mail::get_message_detail,
            commands::mail::translate_message,
            commands::mail::load_older_messages,
            commands::mail::set_message_flags,
            commands::mail::mark_all_read,
            commands::mail::move_messages,
            commands::mail::delete_messages,
            commands::mail::download_attachment,
            commands::mail::get_unread_summary,
            // Compose & Drafts
            commands::compose::send_mail,
            commands::compose::list_drafts,
            commands::compose::save_draft,
            commands::compose::delete_draft,
            // Sync & Settings
            commands::sync::trigger_sync,
            commands::settings::get_settings,
            commands::settings::update_settings,
            commands::settings::send_test_notification,
            commands::settings::get_pending_toast,
            commands::settings::dismiss_toast,
            commands::settings::open_main_from_toast,
            commands::settings::quit_app,
        ])
        .build(tauri::generate_context!())
        .expect("构建 MailDock Tauri 应用失败");

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            let state = app_handle.state::<AppState>();
            if !state.exit_requested.load(Ordering::SeqCst) {
                // Keep Tokio runtime, SyncEngine, SQLite, and system tray alive after WebView2 is destroyed
                api.prevent_exit();
            }
        }
    });
}
