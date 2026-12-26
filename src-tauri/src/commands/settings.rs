use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt as AutostartManagerExt;
use tracing::warn;

use crate::commands::map_core_err;
use crate::ipc::IpcAppSettings;
use crate::state::AppState;
use crate::toast_popup::{self, ToastPopupPayload};
use crate::tray;

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<IpcAppSettings, String> {
    let current = state.db.get_app_settings().map_err(map_core_err)?;
    Ok(IpcAppSettings::from(current))
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: IpcAppSettings,
) -> Result<IpcAppSettings, String> {
    let existing = state.db.get_app_settings().ok();
    let core_settings = settings.into_core(existing.as_ref());
    let prev_poll = existing.as_ref().map(|e| e.default_poll_interval_secs);
    let saved = state
        .db
        .save_app_settings(&core_settings)
        .map_err(map_core_err)?;

    if prev_poll != Some(saved.default_poll_interval_secs) {
        if let Err(err) = state
            .db
            .update_all_accounts_poll_interval(saved.default_poll_interval_secs)
        {
            warn!(error = %err, "同步更新已有账号轮询间隔失败");
        } else {
            state.sync_engine.trigger_sync(None).await;
        }
    }

    // Sync Windows autostart registry entry (best-effort if policy-restricted)
    let autolaunch = app.autolaunch();
    let sync_result = if saved.autostart {
        autolaunch.enable()
    } else {
        autolaunch.disable()
    };
    if let Err(err) = sync_result {
        warn!(
            autostart = saved.autostart,
            error = %err,
            "同步 Windows 开机自启动设置失败（可能受系统策略限制）"
        );
    }

    Ok(IpcAppSettings::from(saved))
}

#[tauri::command]
pub async fn send_test_notification(app: AppHandle) -> Result<(), String> {
    crate::events_bridge::send_test_notification(&app)
}

#[tauri::command]
pub fn get_pending_toast(state: State<'_, AppState>) -> Option<ToastPopupPayload> {
    state.pending_toast.lock().ok().and_then(|g| g.clone())
}

#[tauri::command]
pub fn dismiss_toast(app: AppHandle) {
    toast_popup::dismiss_toast_window(&app);
}

#[tauri::command]
pub fn open_main_from_toast(app: AppHandle) -> Result<(), String> {
    toast_popup::open_main_from_toast(&app)
}

#[tauri::command]
pub async fn quit_app(app: AppHandle) -> Result<(), String> {
    tray::perform_graceful_quit(app);
    Ok(())
}
