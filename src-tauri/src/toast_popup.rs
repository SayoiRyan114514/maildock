use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tracing::warn;

use crate::state::AppState;
use crate::window;

pub const TOAST_WINDOW_LABEL: &str = "toast";
pub const EVENT_TOAST_UPDATE: &str = "toast:update";

const TOAST_WIDTH: f64 = 376.0;
const TOAST_HEIGHT: f64 = 136.0;
const SCREEN_MARGIN: f64 = 16.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastPopupPayload {
    pub id: u64,
    pub title: String,
    pub sender: String,
    pub body: String,
    pub count: u32,
    pub theme: String,
    pub timestamp: i64,
}

/// Computes the logical bottom-right `(x, y)` coordinates above the Windows taskbar
/// on the primary monitor (DPI-aware via `work_area` + `scale_factor`).
fn compute_bottom_right_position(app: &AppHandle) -> (f64, f64) {
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let scale = monitor.scale_factor().max(0.5);
        let work = monitor.work_area();
        let right = (f64::from(work.position.x) + f64::from(work.size.width)) / scale;
        let bottom = (f64::from(work.position.y) + f64::from(work.size.height)) / scale;
        let x = (right - TOAST_WIDTH - SCREEN_MARGIN).max(8.0);
        let y = (bottom - TOAST_HEIGHT - SCREEN_MARGIN).max(8.0);
        return (x, y);
    }
    (1200.0, 680.0)
}

/// Shows MailDock's own custom frameless bottom-right popup card (never uses Windows OS Toast).
///
/// - If a popup is already visible, updates its content smoothly in place (resetting its timer).
/// - Otherwise spawns an on-demand transparent, always-on-top, non-focus-stealing window,
///   which is completely destroyed on dismiss so idle background memory remains minimal.
pub fn show_toast_popup(
    app: &AppHandle,
    title: String,
    sender: String,
    body: String,
    count: u32,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let theme = state
        .db
        .get_app_settings()
        .map(|s| match s.theme {
            maildock_core::models::ThemeMode::Light => "light",
            maildock_core::models::ThemeMode::Dark => "dark",
            maildock_core::models::ThemeMode::System => "system",
        })
        .unwrap_or("system")
        .to_string();

    let id = state
        .toast_seq
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1;

    let payload = ToastPopupPayload {
        id,
        title,
        sender,
        body,
        count,
        theme,
        timestamp: chrono::Utc::now().timestamp(),
    };

    if let Ok(mut guard) = state.pending_toast.lock() {
        *guard = Some(payload.clone());
    }

    if let Some(existing) = app.get_webview_window(TOAST_WINDOW_LABEL) {
        let _ = existing.show();
        if let Err(err) = existing.emit(EVENT_TOAST_UPDATE, payload) {
            warn!(error = %err, "更新已有右下角通知弹窗失败");
        }
        return Ok(());
    }

    let (x, y) = compute_bottom_right_position(app);
    WebviewWindowBuilder::new(
        app,
        TOAST_WINDOW_LABEL,
        WebviewUrl::App("index.html#toast".into()),
    )
    .title("MailDock 提醒")
    .inner_size(TOAST_WIDTH, TOAST_HEIGHT)
    .position(x, y)
    .resizable(false)
    .decorations(false)
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .visible(true)
    .build()
    .map_err(|e| format!("创建右下角通知弹窗失败: {e}"))?;

    Ok(())
}

/// Destroys the custom toast popup window asynchronously (releasing WebView2 RAM immediately).
pub fn dismiss_toast_window(app: &AppHandle) {
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(win) = app_handle.get_webview_window(TOAST_WINDOW_LABEL) {
            let _ = win.destroy();
        }
    });
}

/// Opens/focuses MailDock's main window when the user clicks the bottom-right popup card,
/// then destroys the popup window.
pub fn open_main_from_toast(app: &AppHandle) -> Result<(), String> {
    window::create_or_focus_main_window(app).map_err(|e| format!("打开 MailDock 主窗口失败: {e}"))?;
    dismiss_toast_window(app);
    Ok(())
}
