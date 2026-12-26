use std::str::FromStr;

use chrono::Utc;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

use crate::db::DbHandle;
use crate::error::{CoreError, CoreResult};
use crate::models::{
    AccountRecord, AccountRouteSpec, NetworkProfileInput, NetworkProfileKind, NetworkProfileRecord,
    RouteMode, SshAuthKind,
};

fn row_to_network_profile(row: &Row<'_>) -> rusqlite::Result<NetworkProfileRecord> {
    let kind_str: String = row.get("kind")?;
    let kind = NetworkProfileKind::from_str(&kind_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;

    let ssh_auth_str: Option<String> = row.get("ssh_auth_kind")?;
    let ssh_auth_kind = match ssh_auth_str {
        Some(s) => Some(SshAuthKind::from_str(&s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })?),
        None => None,
    };

    let port_i64: i64 = row.get("port")?;
    let timeout_i64: i64 = row.get("connect_timeout_ms")?;

    Ok(NetworkProfileRecord {
        id: row.get("id")?,
        name: row.get("name")?,
        kind,
        host: row.get("host")?,
        port: u16::try_from(port_i64).unwrap_or(0),
        username: row.get("username")?,
        secret_ref: row.get("secret_ref")?,
        ssh_auth_kind,
        ssh_private_key_path: row.get("ssh_private_key_path")?,
        ssh_key_passphrase_ref: row.get("ssh_key_passphrase_ref")?,
        ssh_host_key_fingerprint: row.get("ssh_host_key_fingerprint")?,
        connect_timeout_ms: u32::try_from(timeout_i64).unwrap_or(3000),
        is_default_primary: row.get::<_, i64>("is_default_primary")? != 0,
        is_default_fallback: row.get::<_, i64>("is_default_fallback")? != 0,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const SELECT_PROFILE_COLS: &str = r#"
SELECT id, name, kind, host, port, username, secret_ref,
       ssh_auth_kind, ssh_private_key_path, ssh_key_passphrase_ref,
       ssh_host_key_fingerprint, connect_timeout_ms,
       is_default_primary, is_default_fallback, created_at, updated_at
FROM network_profiles
"#;

impl DbHandle {
    pub fn list_network_profiles(&self) -> CoreResult<Vec<NetworkProfileRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_PROFILE_COLS} ORDER BY is_default_primary DESC, is_default_fallback DESC, created_at ASC"
            ))?;
            let rows = stmt.query_map([], row_to_network_profile)?;
            let mut profiles = Vec::new();
            for item in rows {
                profiles.push(item?);
            }
            Ok(profiles)
        })
    }

    pub fn get_network_profile(&self, profile_id: &str) -> CoreResult<Option<NetworkProfileRecord>> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare(&format!("{SELECT_PROFILE_COLS} WHERE id = ?1"))?;
            let item = stmt
                .query_row(params![profile_id], row_to_network_profile)
                .optional()?;
            Ok(item)
        })
    }

    pub fn get_default_primary_profile(&self) -> CoreResult<Option<NetworkProfileRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_PROFILE_COLS} WHERE is_default_primary = 1 LIMIT 1"
            ))?;
            let item = stmt.query_row([], row_to_network_profile).optional()?;
            Ok(item)
        })
    }

    pub fn get_default_fallback_profile(&self) -> CoreResult<Option<NetworkProfileRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_PROFILE_COLS} WHERE is_default_fallback = 1 LIMIT 1"
            ))?;
            let item = stmt.query_row([], row_to_network_profile).optional()?;
            Ok(item)
        })
    }

    /// Inserts or updates a network profile.
    ///
    /// Note: `secret_ref` and `ssh_key_passphrase_ref` are keyring key names (never plaintext secrets).
    /// Callers should write secrets into `KeyringStore` before/alongside calling this method.
    pub fn upsert_network_profile(
        &self,
        input: &NetworkProfileInput,
        secret_ref: Option<String>,
        ssh_key_passphrase_ref: Option<String>,
    ) -> CoreResult<NetworkProfileRecord> {
        if input.name.trim().is_empty() {
            return Err(CoreError::InvalidInput("网络配置名称不能为空".into()));
        }
        if input.host.trim().is_empty() {
            return Err(CoreError::InvalidInput("主机地址不能为空".into()));
        }
        if input.port == 0 {
            return Err(CoreError::InvalidInput("端口号不能为 0".into()));
        }

        let now = Utc::now().timestamp();
        let id = input
            .id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let is_default_primary = input.is_default_primary.unwrap_or(false);
        let is_default_fallback = input.is_default_fallback.unwrap_or(false);
        let connect_timeout_ms = input.connect_timeout_ms.unwrap_or(3000).clamp(500, 60_000);

        self.with_tx(|tx| {
            let existing: Option<NetworkProfileRecord> = {
                let mut stmt = tx.prepare(&format!("{SELECT_PROFILE_COLS} WHERE id = ?1"))?;
                stmt.query_row(params![&id], row_to_network_profile)
                    .optional()?
            };

            if is_default_primary {
                tx.execute(
                    "UPDATE network_profiles SET is_default_primary = 0 WHERE id != ?1",
                    params![&id],
                )?;
            }
            if is_default_fallback {
                tx.execute(
                    "UPDATE network_profiles SET is_default_fallback = 0 WHERE id != ?1",
                    params![&id],
                )?;
            }

            let created_at = existing.as_ref().map(|p| p.created_at).unwrap_or(now);
            let effective_secret_ref = secret_ref
                .or_else(|| existing.as_ref().and_then(|p| p.secret_ref.clone()));
            let effective_passphrase_ref = ssh_key_passphrase_ref
                .or_else(|| existing.as_ref().and_then(|p| p.ssh_key_passphrase_ref.clone()));

            // If SSH host or port changed and caller didn't explicitly supply a fingerprint,
            // invalidate the old TOFU fingerprint so the new host must be verified.
            let effective_fingerprint = match (&input.ssh_host_key_fingerprint, &existing) {
                (Some(fp), _) if !fp.trim().is_empty() => Some(fp.trim().to_string()),
                (_, Some(prev))
                    if prev.host == input.host.trim() && prev.port == input.port =>
                {
                    prev.ssh_host_key_fingerprint.clone()
                }
                _ => None,
            };

            tx.execute(
                r#"
                INSERT INTO network_profiles (
                    id, name, kind, host, port, username, secret_ref,
                    ssh_auth_kind, ssh_private_key_path, ssh_key_passphrase_ref,
                    ssh_host_key_fingerprint, connect_timeout_ms,
                    is_default_primary, is_default_fallback, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    kind = excluded.kind,
                    host = excluded.host,
                    port = excluded.port,
                    username = excluded.username,
                    secret_ref = excluded.secret_ref,
                    ssh_auth_kind = excluded.ssh_auth_kind,
                    ssh_private_key_path = excluded.ssh_private_key_path,
                    ssh_key_passphrase_ref = excluded.ssh_key_passphrase_ref,
                    ssh_host_key_fingerprint = excluded.ssh_host_key_fingerprint,
                    connect_timeout_ms = excluded.connect_timeout_ms,
                    is_default_primary = excluded.is_default_primary,
                    is_default_fallback = excluded.is_default_fallback,
                    updated_at = excluded.updated_at
                "#,
                params![
                    &id,
                    input.name.trim(),
                    input.kind.as_str(),
                    input.host.trim(),
                    i64::from(input.port),
                    input.username.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    effective_secret_ref.as_deref(),
                    input.ssh_auth_kind.map(|k| k.as_str()),
                    input
                        .ssh_private_key_path
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    effective_passphrase_ref.as_deref(),
                    effective_fingerprint.as_deref(),
                    i64::from(connect_timeout_ms),
                    if is_default_primary { 1_i64 } else { 0_i64 },
                    if is_default_fallback { 1_i64 } else { 0_i64 },
                    created_at,
                    now,
                ],
            )?;

            let mut stmt = tx.prepare(&format!("{SELECT_PROFILE_COLS} WHERE id = ?1"))?;
            let saved = stmt.query_row(params![&id], row_to_network_profile)?;
            Ok(saved)
        })
    }

    pub fn delete_network_profile(&self, profile_id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let affected = conn.execute(
                "DELETE FROM network_profiles WHERE id = ?1",
                params![profile_id],
            )?;
            Ok(affected > 0)
        })
    }

    /// Saves a user-verified TOFU SSH host-key SHA-256 fingerprint for a network profile.
    pub fn set_ssh_host_key_fingerprint(
        &self,
        profile_id: &str,
        fingerprint: &str,
    ) -> CoreResult<()> {
        let trimmed = fingerprint.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("SSH 主机密钥指纹不能为空".into()));
        }
        let now = Utc::now().timestamp();
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE network_profiles SET ssh_host_key_fingerprint = ?1, updated_at = ?2 WHERE id = ?3",
                params![trimmed, now, profile_id],
            )?;
            if affected == 0 {
                return Err(CoreError::NotFound(format!("网络配置不存在: {profile_id}")));
            }
            Ok(())
        })
    }

    /// Resolves an account's `AccountRouteSpec`, falling back to global default primary/fallback
    /// network profiles when the account does not specify explicit overrides.
    pub fn resolve_account_route_spec(
        &self,
        account: &AccountRecord,
    ) -> CoreResult<AccountRouteSpec> {
        let primary_profile = match (&account.route_mode, &account.primary_profile_id) {
            (RouteMode::Direct, _) => None,
            (_, Some(pid)) => self.get_network_profile(pid)?,
            (RouteMode::Proxy | RouteMode::AutoOverseas, None) => {
                self.get_default_primary_profile()?
            }
            (RouteMode::VpsSshTunnel, None) => self.get_default_fallback_profile()?,
        };

        let fallback_profile = match (&account.route_mode, &account.fallback_profile_id) {
            (RouteMode::AutoOverseas, Some(fid)) => self.get_network_profile(fid)?,
            (RouteMode::AutoOverseas, None) => self.get_default_fallback_profile()?,
            (RouteMode::VpsSshTunnel, Some(fid)) => self.get_network_profile(fid)?,
            _ => None,
        };

        Ok(AccountRouteSpec {
            account_id: Some(account.id.clone()),
            route_mode: account.route_mode,
            primary_profile,
            fallback_profile,
        })
    }
}
