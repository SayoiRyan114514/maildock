use std::sync::atomic::Ordering;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tracing::{info, warn};

use crate::state::AppState;
use crate::window;

pub const TRAY_ID: &str = "maildock-tray";

const MENU_OPEN: &str = "tray_open";
const MENU_SYNC: &str = "tray_sync";
const MENU_QUIT: &str = "tray_quit";

/// Initializes the Windows system tray icon and Chinese context menu (§6.4).
pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, MENU_OPEN, "打开 MailDock", true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, MENU_SYNC, "立即同步所有邮箱", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "退出", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&open_item, &sync_item, &sep, &quit_item])?;

    let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("MailDock")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_OPEN => {
                if let Err(err) = window::create_or_focus_main_window(app) {
                    warn!(error = %err, "通过托盘菜单打开主窗口失败");
                }
            }
            MENU_SYNC => {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = app_handle.state::<AppState>();
                    state.sync_engine.trigger_sync(None).await;
                });
            }
            MENU_QUIT => {
                perform_graceful_quit(app.clone());
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Err(err) = window::create_or_focus_main_window(app) {
                    warn!(error = %err, "点击托盘图标打开主窗口失败");
                }
            }
        })
        .build(app)?;

    Ok(())
}

/// Updates the tray hover tooltip with the live total unread count (§6.4).
pub fn update_tray_tooltip(app: &AppHandle, total_unread: u32) {
    let tooltip = if total_unread > 0 {
        format!("MailDock — {total_unread} 封未读")
    } else {
        "MailDock".to_string()
    };

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Err(err) = tray.set_tooltip(Some(tooltip)) {
            warn!(error = %err, "更新托盘提示文本失败");
        }
    }
}

/// Queries SQLite for total unread inbox messages and refreshes the tray tooltip.
pub fn refresh_tray_tooltip_from_db(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(summary) = state.db.get_unread_summary() {
        update_tray_tooltip(app, summary.total_unread);
    }
}

/// Marks `exit_requested = true`, cleanly shuts down `SyncEngine` and `TransportRouter`
/// (closing SSH tunnels and background IMAP IDLE tasks), and exits the Tauri event loop.
pub fn perform_graceful_quit(app: AppHandle) {
    let state = app.state::<AppState>();
    if state.exit_requested.swap(true, Ordering::SeqCst) {
        return;
    }

    info!("收到退出请求，正在优雅关闭后台同步与 SSH 隧道...");
    crate::toast_popup::dismiss_toast_window(&app);
    tauri::async_runtime::spawn(async move {
        {
            let st = app.state::<AppState>();
            st.sync_engine.shutdown().await;
            st.router.shutdown().await;
        }
        app.exit(0);
    });
}
