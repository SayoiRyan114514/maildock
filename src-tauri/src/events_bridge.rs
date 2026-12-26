use maildock_core::CoreEvent;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast::error::RecvError;
use tracing::{debug, warn};

use crate::state::AppState;
use crate::toast_popup;
use crate::tray;
use crate::window::MAIN_WINDOW_LABEL;

/// Event names matching `docs/ARCHITECTURE.md` §6.3 and `src/types/ipc.ts` verbatim.
pub const EVENT_MAIL_NEW: &str = "mail:new";
pub const EVENT_MAIL_UPDATED: &str = "mail:updated";
pub const EVENT_SYNC_STATUS: &str = "sync:status";
pub const EVENT_ROUTE_CHANGED: &str = "route:changed";
pub const EVENT_AUTH_EXPIRED: &str = "auth:expired";
pub const EVENT_SSH_HOST_KEY_PROMPT: &str = "ssh:host_key_prompt";

/// Emits an event strictly to the `"main"` window ONLY if it is currently alive.
pub fn emit_to_main_if_alive<S: serde::Serialize + Clone>(
    app: &AppHandle,
    event: &str,
    payload: S,
) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if let Err(err) = window.emit(event, payload) {
            debug!(event, error = %err, "向主窗口推送事件失败");
        }
    }
}

/// Immediately shows a test bottom-right MailDock popup card (independent from OS notifications).
pub fn send_test_notification(app: &AppHandle) -> Result<(), String> {
    toast_popup::show_toast_popup(
        app,
        "MailDock 新邮件提醒测试".to_string(),
        "MailDock 通知中心".to_string(),
        "独立右下角悬浮弹窗已就绪！即使关闭主窗口到托盘或开启系统勿扰模式也会准时弹出。".to_string(),
        1,
    )
}

/// Spawns the long-lived background bridge from `SyncEngine::subscribe()` to Tauri events,
/// live tray tooltip updates, and custom bottom-right popup notifications.
pub fn spawn_events_bridge(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut rx = {
            let state = app.state::<AppState>();
            state.sync_engine.subscribe()
        };

        loop {
            match rx.recv().await {
                Ok(event) => handle_core_event(&app, event),
                Err(RecvError::Lagged(skipped)) => {
                    warn!(skipped, "核心事件通道出现积压，已跳过部分旧事件");
                    tray::refresh_tray_tooltip_from_db(&app);
                }
                Err(RecvError::Closed) => {
                    debug!("SyncEngine 事件通道已关闭，退出事件桥接循环");
                    break;
                }
            }
        }
    });
}

fn handle_core_event(app: &AppHandle, event: CoreEvent) {
    match event {
        CoreEvent::NewMail(payload) => {
            emit_to_main_if_alive(app, EVENT_MAIL_NEW, payload.clone());
            tray::refresh_tray_tooltip_from_db(app);
            maybe_show_new_mail_notification(app, &payload);
        }
        CoreEvent::MailUpdated(payload) => {
            emit_to_main_if_alive(app, EVENT_MAIL_UPDATED, payload);
            tray::refresh_tray_tooltip_from_db(app);
        }
        CoreEvent::SyncStatus(payload) => {
            emit_to_main_if_alive(app, EVENT_SYNC_STATUS, payload);
        }
        CoreEvent::RouteChanged(payload) => {
            emit_to_main_if_alive(app, EVENT_ROUTE_CHANGED, payload);
        }
        CoreEvent::AuthExpired(payload) => {
            emit_to_main_if_alive(app, EVENT_AUTH_EXPIRED, payload);
        }
        CoreEvent::SshHostKeyPrompt(payload) => {
            emit_to_main_if_alive(app, EVENT_SSH_HOST_KEY_PROMPT, payload);
        }
    }
}

/// Shows MailDock's own custom bottom-right popup card when new mail arrives while the main
/// window is destroyed (closed to tray), minimized, or unfocused.
fn maybe_show_new_mail_notification(
    app: &AppHandle,
    payload: &maildock_core::models::MailNewEventPayload,
) {
    let state = app.state::<AppState>();
    let notifications_enabled = state
        .db
        .get_app_settings()
        .map(|s| s.desktop_notifications)
        .unwrap_or(true);
    if !notifications_enabled {
        return;
    }

    let should_notify = match app.get_webview_window(MAIN_WINDOW_LABEL) {
        None => true, // WebView2 destroyed to tray -> definitely notify!
        Some(win) => {
            let focused = win.is_focused().unwrap_or(false);
            let minimized = win.is_minimized().unwrap_or(false);
            !focused || minimized
        }
    };

    if !should_notify {
        return;
    }

    let title = if payload.count > 1 {
        format!("收到 {} 封新邮件", payload.count)
    } else {
        "收到新邮件".to_string()
    };

    let sender = if !payload.latest_from.trim().is_empty() {
        payload.latest_from.trim().to_string()
    } else {
        "新来信".to_string()
    };

    let body = if payload.latest_subject.trim().is_empty() {
        "（无主题）".to_string()
    } else {
        payload.latest_subject.clone()
    };

    if let Err(err) = toast_popup::show_toast_popup(app, title, sender, body, payload.count) {
        warn!(error = %err, "显示 MailDock 右下角新邮件弹窗失败");
    }
}
