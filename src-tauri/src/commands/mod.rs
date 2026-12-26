pub mod accounts;
pub mod compose;
pub mod mail;
pub mod network;
pub mod settings;
pub mod sync;

use maildock_core::CoreError;
use tauri::AppHandle;

use crate::events_bridge::{emit_to_main_if_alive, EVENT_SSH_HOST_KEY_PROMPT};
use crate::ipc::IpcConnectionTestResult;

/// Converts `CoreError` into a sanitized user-facing string for Tauri IPC responses.
pub fn map_core_err(err: CoreError) -> String {
    err.to_user_message()
}

/// If a connection test returned an untrusted or mismatched SSH host key, also emit
/// the `ssh:host_key_prompt` event so the frontend's TOFU modal triggers immediately.
pub fn emit_ssh_prompt_if_needed(app: &AppHandle, result: &IpcConnectionTestResult) {
    if let Some(ref prompt) = result.ssh_host_key_untrusted {
        emit_to_main_if_alive(app, EVENT_SSH_HOST_KEY_PROMPT, prompt.clone());
    }
}
