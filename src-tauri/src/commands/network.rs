use std::time::Duration;

use maildock_core::models::{
    ActiveRouteInfo, NetworkProfileDto, RouteMode, SshHostKeyPromptPayload,
};
use maildock_core::net::probe::test_network_profile as core_test_network_profile;
use maildock_core::secret::{
    net_profile_secret_key, net_profile_ssh_passphrase_key, SecretString,
};
use maildock_core::CoreError;
use tauri::{AppHandle, State};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::commands::{emit_ssh_prompt_if_needed, map_core_err};
use crate::events_bridge::{emit_to_main_if_alive, EVENT_SSH_HOST_KEY_PROMPT};
use crate::ipc::{IpcConnectionTestResult, IpcNetworkProfileInput};
use crate::state::AppState;

/// Default overseas IMAP endpoint used when testing proxy / VPS SSH profiles.
const DEFAULT_PROFILE_TEST_HOST: &str = "imap.gmail.com";
const DEFAULT_PROFILE_TEST_PORT: u16 = 993;

#[tauri::command]
pub async fn list_network_profiles(
    state: State<'_, AppState>,
) -> Result<Vec<NetworkProfileDto>, String> {
    let records = state.db.list_network_profiles().map_err(map_core_err)?;
    Ok(records.into_iter().map(|r| r.to_dto()).collect())
}

#[tauri::command]
pub async fn upsert_network_profile(
    state: State<'_, AppState>,
    input: IpcNetworkProfileInput,
) -> Result<NetworkProfileDto, String> {
    let resolved_id = input
        .id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let (core_input, plain_secret, plain_passphrase) = input.into_core(resolved_id.clone());

    let secret_ref = if let Some(secret_val) = plain_secret {
        let key = net_profile_secret_key(&resolved_id);
        state
            .keyring
            .set_secret(&key, &SecretString::new(secret_val))
            .map_err(map_core_err)?;
        Some(key)
    } else {
        None
    };

    let passphrase_ref = if let Some(pass_val) = plain_passphrase {
        let key = net_profile_ssh_passphrase_key(&resolved_id);
        state
            .keyring
            .set_secret(&key, &SecretString::new(pass_val))
            .map_err(map_core_err)?;
        Some(key)
    } else {
        None
    };

    let saved = state
        .db
        .upsert_network_profile(&core_input, secret_ref, passphrase_ref)
        .map_err(map_core_err)?;

    // Invalidate any cached SSH tunnel & failover route caches so updated settings take effect immediately
    state.router.invalidate_ssh_profile(&saved.id).await;
    state.router.reset_route_cache(None).await;

    Ok(saved.to_dto())
}

#[tauri::command]
pub async fn delete_network_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<(), String> {
    state.router.invalidate_ssh_profile(&profile_id).await;
    state.router.reset_route_cache(None).await;

    state
        .db
        .delete_network_profile(&profile_id)
        .map_err(map_core_err)?;

    let secret_key = net_profile_secret_key(&profile_id);
    if let Err(err) = state.keyring.delete_secret(&secret_key) {
        warn!(key = %secret_key, error = %err, "删除网络配置密码凭证失败");
    }
    let pass_key = net_profile_ssh_passphrase_key(&profile_id);
    if let Err(err) = state.keyring.delete_secret(&pass_key) {
        warn!(key = %pass_key, error = %err, "删除 SSH 私钥口令凭证失败");
    }

    Ok(())
}

#[tauri::command]
pub async fn test_network_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<IpcConnectionTestResult, String> {
    let profile = state
        .db
        .get_network_profile(&profile_id)
        .map_err(map_core_err)?
        .ok_or_else(|| format!("未找到网络配置: {profile_id}"))?;

    let core_result = core_test_network_profile(
        &state.router,
        &profile,
        DEFAULT_PROFILE_TEST_HOST,
        DEFAULT_PROFILE_TEST_PORT,
    )
    .await;

    let ipc_result = IpcConnectionTestResult::from(core_result);
    emit_ssh_prompt_if_needed(&app, &ipc_result);
    Ok(ipc_result)
}

#[tauri::command]
pub async fn accept_ssh_host_key(
    state: State<'_, AppState>,
    profile_id: String,
    fingerprint: String,
) -> Result<(), String> {
    state
        .db
        .set_ssh_host_key_fingerprint(&profile_id, &fingerprint)
        .map_err(map_core_err)?;
    state.router.invalidate_ssh_profile(&profile_id).await;
    state.router.reset_route_cache(None).await;
    Ok(())
}

#[tauri::command]
pub async fn get_route_statuses(
    state: State<'_, AppState>,
) -> Result<Vec<ActiveRouteInfo>, String> {
    Ok(state.router.get_route_statuses())
}

#[tauri::command]
pub async fn reprobe_routes(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<ActiveRouteInfo>, String> {
    state
        .router
        .reset_route_cache(account_id.as_deref())
        .await;

    let targets = match account_id.as_deref() {
        Some(id) => state
            .db
            .get_account(id)
            .map_err(map_core_err)?
            .into_iter()
            .collect::<Vec<_>>(),
        None => state
            .db
            .list_enabled_accounts()
            .map_err(map_core_err)?,
    };

    for acc in targets {
        if acc.route_mode == RouteMode::Direct && account_id.is_none() {
            continue;
        }
        if let Ok(spec) = state.db.resolve_account_route_spec(&acc) {
            let probe = tokio::time::timeout(
                Duration::from_secs(6),
                state
                    .router
                    .connect_stream(&spec, &acc.imap_host, acc.imap_port),
            )
            .await;
            match probe {
                Ok(Ok((_stream, _route))) => {
                    debug!(account_id = %acc.id, "路由重新探测成功");
                }
                Ok(Err(CoreError::SshHostKeyUntrusted {
                    profile_id,
                    host,
                    port,
                    fingerprint,
                })) => {
                    emit_to_main_if_alive(
                        &app,
                        EVENT_SSH_HOST_KEY_PROMPT,
                        SshHostKeyPromptPayload {
                            profile_id,
                            host,
                            port,
                            fingerprint,
                            expected_fingerprint: None,
                        },
                    );
                }
                Ok(Err(CoreError::SshHostKeyMismatch {
                    profile_id,
                    host,
                    port,
                    expected,
                    actual,
                })) => {
                    emit_to_main_if_alive(
                        &app,
                        EVENT_SSH_HOST_KEY_PROMPT,
                        SshHostKeyPromptPayload {
                            profile_id,
                            host,
                            port,
                            fingerprint: actual,
                            expected_fingerprint: Some(expected),
                        },
                    );
                }
                Ok(Err(err)) => {
                    debug!(account_id = %acc.id, error = %err, "路由重新探测未通过");
                }
                Err(_) => {
                    debug!(account_id = %acc.id, "路由重新探测超时");
                }
            }
        }
    }

    Ok(state.router.get_route_statuses())
}
