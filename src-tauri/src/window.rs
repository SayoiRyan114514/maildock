use std::sync::atomic::Ordering;

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;
use tracing::{debug, info, warn};

use crate::state::AppState;

/// Main window label configured in `tauri.conf.json`.
pub const MAIN_WINDOW_LABEL: &str = "main";

/// Strict external link scheme allowlist for email `<a target="_blank">` clicks.
///
/// Explicitly rejects `javascript:`, `file:`, `data:`, `blob:`, `vbscript:`, etc.
pub(crate) fn is_allowed_external_scheme(scheme: &str) -> bool {
    matches!(scheme, "http" | "https" | "mailto")
}

/// Attaches the Destroy-WebView-on-Close handler (§6.4) to the main window.
///
/// When `close_to_tray` is enabled and `exit_requested` is false, closing the window
/// calls `api.prevent_close()` and defers `window.destroy()` out of the synchronous
/// Win32 `WM_CLOSE` handler to avoid WebView2 re-entrancy deadlocks on Windows.
pub fn attach_close_handler(window: &WebviewWindow) {
    let win_clone = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            let state = win_clone.app_handle().state::<AppState>();
            if state.exit_requested.load(Ordering::SeqCst) {
                return;
            }

            let close_to_tray = state
                .db
                .get_app_settings()
                .map(|s| s.close_to_tray)
                .unwrap_or(true);

            if close_to_tray {
                api.prevent_close();
                info!("关闭主窗口并释放 WebView2，MailDock 继续在系统托盘后台运行");
                let app = win_clone.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let st = app.state::<AppState>();
                    if st.exit_requested.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(w) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                        if let Err(err) = w.destroy() {
                            warn!(error = %err, "销毁主窗口 WebView2 失败");
                        }
                    }
                });
            }
        }
    });
}

/// Focuses the existing `"main"` window if alive, or cleanly creates/recreates it from
/// `tauri.conf.json` (`app.config().app.windows[0]`) with both `.on_new_window(...)`
/// (system-browser link interception) and the deferred close-to-tray handler attached.
pub fn create_or_focus_main_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(existing) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        debug!("复用已存在的 MailDock 主窗口");
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(existing);
    }

    info!("从配置创建 MailDock 主窗口");
    let main_cfg = app
        .config()
        .app
        .windows
        .first()
        .cloned()
        .ok_or_else(|| {
            tauri::Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "tauri.conf.json 中缺少主窗口配置",
            ))
        })?;

    let app_for_new_win = app.clone();
    let window = WebviewWindowBuilder::from_config(app, &main_cfg)?
        .on_new_window(move |url, _features| {
            let scheme = url.scheme().to_ascii_lowercase();
            if is_allowed_external_scheme(&scheme) {
                let url_str = url.to_string();
                let app_handle = app_for_new_win.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = app_handle.opener().open_url(&url_str, None::<&str>) {
                        warn!(error = %err, url = %url_str, "使用系统浏览器打开外部链接失败");
                    }
                });
            } else {
                warn!(scheme = %scheme, "已拦截非白名单协议的新窗口请求");
            }
            NewWindowResponse::Deny
        })
        .build()?;
    attach_close_handler(&window);
    let _ = window.show();
    let _ = window.set_focus();
    Ok(window)
}

/// Destroys the `"main"` window if it currently exists.
#[allow(dead_code)]
pub fn destroy_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_link_scheme_allowlist_is_strict() {
        assert!(is_allowed_external_scheme("http"));
        assert!(is_allowed_external_scheme("https"));
        assert!(is_allowed_external_scheme("mailto"));

        assert!(!is_allowed_external_scheme("javascript"));
        assert!(!is_allowed_external_scheme("file"));
        assert!(!is_allowed_external_scheme("data"));
        assert!(!is_allowed_external_scheme("blob"));
        assert!(!is_allowed_external_scheme("about"));
        assert!(!is_allowed_external_scheme("vbscript"));
        assert!(!is_allowed_external_scheme(""));
    }
}
