use maildock_core::mime::sanitize_filename;
use maildock_core::models::AuthKind;
use maildock_core::secret::{
    account_imap_secret_key, account_oauth_token_key, SecretString,
};
use maildock_core::{list_provider_presets as core_list_provider_presets, CoreError};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use tracing::warn;
use uuid::Uuid;

use crate::commands::{emit_ssh_prompt_if_needed, map_core_err};
use crate::ipc::{
    IpcAccountDto, IpcAccountInput, IpcConnectionTestResult, IpcProviderPresetDto,
};
use crate::state::AppState;
use crate::tray;

#[tauri::command]
pub fn list_provider_presets() -> Vec<IpcProviderPresetDto> {
    core_list_provider_presets()
        .into_iter()
        .map(IpcProviderPresetDto::from)
        .collect()
}

#[tauri::command]
pub async fn list_accounts(state: State<'_, AppState>) -> Result<Vec<IpcAccountDto>, String> {
    let records = state.db.list_accounts().map_err(map_core_err)?;
    Ok(records
        .into_iter()
        .map(|r| IpcAccountDto::from(r.to_dto()))
        .collect())
}

#[tauri::command]
pub async fn upsert_account(
    state: State<'_, AppState>,
    input: IpcAccountInput,
) -> Result<IpcAccountDto, String> {
    let is_new = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none();
    if is_new {
        if let Some(_dup) = state
            .db
            .get_account_by_email(&input.email)
            .map_err(map_core_err)?
        {
            return Err(format!(
                "邮箱 {} 已存在，请在账号列表中点击右侧「编辑」按钮修改",
                input.email.trim()
            ));
        }
    }

    let resolved_id = input
        .id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let existing = state.db.get_account(&resolved_id).map_err(map_core_err)?;
    let (core_input, plain_secret) = input.into_core(resolved_id.clone());

    let secret_ref = if core_input.auth_kind == AuthKind::Password {
        if let Some(secret_val) = plain_secret {
            let key = account_imap_secret_key(&resolved_id);
            state
                .keyring
                .set_secret(&key, &SecretString::new(secret_val))
                .map_err(map_core_err)?;
            Some(key)
        } else {
            None
        }
    } else {
        None
    };

    // If auth_kind changed (Password <-> OAuth2), delete obsolete credential(s) from KeyringStore
    // so OAuthManager never reads a stale plaintext password as JSON (or vice versa).
    if let Some(ref prev) = existing {
        if prev.auth_kind != core_input.auth_kind {
            if let Some(ref old_ref) = prev.secret_ref {
                if secret_ref.as_deref() != Some(old_ref.as_str()) {
                    if let Err(err) = state.keyring.delete_secret(old_ref) {
                        warn!(key = %old_ref, error = %err, "切换认证方式时清理旧凭证失败");
                    }
                }
            }
            let obsolete_default_key = match prev.auth_kind {
                AuthKind::Password => account_imap_secret_key(&resolved_id),
                AuthKind::OAuth2 => account_oauth_token_key(&resolved_id),
            };
            if prev.secret_ref.as_deref() != Some(obsolete_default_key.as_str())
                && secret_ref.as_deref() != Some(obsolete_default_key.as_str())
            {
                if let Err(err) = state.keyring.delete_secret(&obsolete_default_key) {
                    warn!(key = %obsolete_default_key, error = %err, "切换认证方式时清理旧默认凭证失败");
                }
            }
        }
    }

    let saved = state
        .db
        .upsert_account(&core_input, secret_ref)
        .map_err(map_core_err)?;

    state.router.reset_route_cache(Some(&saved.id)).await;
    state.sync_engine.reload_account(&saved.id).await;

    Ok(IpcAccountDto::from(saved.to_dto()))
}

#[tauri::command]
pub async fn delete_account(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<(), String> {
    state.db.delete_account(&account_id).map_err(map_core_err)?;

    // Stops any running background worker (account no longer exists in DB)
    state.sync_engine.reload_account(&account_id).await;
    state.router.reset_route_cache(Some(&account_id)).await;

    // Clean up any associated secrets in Windows Credential Manager
    let imap_key = account_imap_secret_key(&account_id);
    if let Err(err) = state.keyring.delete_secret(&imap_key) {
        warn!(key = %imap_key, error = %err, "删除账号密码凭证失败");
    }
    let oauth_key = account_oauth_token_key(&account_id);
    if let Err(err) = state.keyring.delete_secret(&oauth_key) {
        warn!(key = %oauth_key, error = %err, "删除账号 OAuth 凭证失败");
    }

    // Best-effort cleanup of cached attachments & inline images on disk
    let safe_acc_id = sanitize_filename(&account_id);
    for subdir in ["att", "inline"] {
        let dir = state.cache_dir.join(subdir).join(&safe_acc_id);
        if dir.exists() {
            if let Err(err) = std::fs::remove_dir_all(&dir) {
                warn!(path = %dir.display(), error = %err, "清理账号本地缓存目录失败");
            }
        }
    }

    tray::refresh_tray_tooltip_from_db(&app);
    Ok(())
}

#[tauri::command]
pub async fn start_oauth_login(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<IpcAccountDto, String> {
    let app_for_browser = app.clone();
    let updated = state
        .sync_engine
        .start_oauth_login(&account_id, move |url| {
            app_for_browser
                .opener()
                .open_url(url, None::<&str>)
                .map_err(|e| CoreError::OAuth(format!("无法打开系统浏览器进行 OAuth2 授权: {e}")))
        })
        .await
        .map_err(map_core_err)?;

    Ok(IpcAccountDto::from(updated))
}

#[tauri::command]
pub async fn test_account_connection(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<IpcConnectionTestResult, String> {
    let core_result = state
        .sync_engine
        .test_account_connection(&account_id)
        .await
        .map_err(map_core_err)?;
    let ipc_result = IpcConnectionTestResult::from(core_result);
    emit_ssh_prompt_if_needed(&app, &ipc_result);
    Ok(ipc_result)
}
