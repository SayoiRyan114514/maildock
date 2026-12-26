use std::collections::HashMap;
use std::str::FromStr;

use chrono::Utc;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

use crate::db::DbHandle;
use crate::error::{CoreError, CoreResult};
use crate::models::{
    AccountInput, AccountRecord, AuthKind, FolderDto, FolderRole, ProviderKind, RouteMode,
    SyncStateRecord, TlsMode, UnreadSummaryDto,
};

fn parse_enum<T>(val: String, col_idx: usize) -> rusqlite::Result<T>
where
    T: FromStr<Err = CoreError>,
{
    T::from_str(&val).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            col_idx,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })
}

fn row_to_account(row: &Row<'_>) -> rusqlite::Result<AccountRecord> {
    let provider = parse_enum::<ProviderKind>(row.get("provider")?, 1)?;
    let imap_tls = parse_enum::<TlsMode>(row.get("imap_tls")?, 6)?;
    let smtp_tls = parse_enum::<TlsMode>(row.get("smtp_tls")?, 9)?;
    let auth_kind = parse_enum::<AuthKind>(row.get("auth_kind")?, 10)?;
    let route_mode = parse_enum::<RouteMode>(row.get("route_mode")?, 15)?;

    Ok(AccountRecord {
        id: row.get("id")?,
        provider,
        display_name: row.get("display_name")?,
        email: row.get("email")?,
        imap_host: row.get("imap_host")?,
        imap_port: u16::try_from(row.get::<_, i64>("imap_port")?).unwrap_or(993),
        imap_tls,
        smtp_host: row.get("smtp_host")?,
        smtp_port: u16::try_from(row.get::<_, i64>("smtp_port")?).unwrap_or(465),
        smtp_tls,
        auth_kind,
        requires_imap_id: row.get::<_, i64>("requires_imap_id")? != 0,
        oauth_client_id: row.get("oauth_client_id")?,
        oauth_tenant: row.get("oauth_tenant")?,
        secret_ref: row.get("secret_ref")?,
        route_mode,
        primary_profile_id: row.get("primary_profile_id")?,
        fallback_profile_id: row.get("fallback_profile_id")?,
        sync_window_count: u32::try_from(row.get::<_, i64>("sync_window_count")?).unwrap_or(200),
        sync_window_days: u32::try_from(row.get::<_, i64>("sync_window_days")?).unwrap_or(90),
        poll_interval_secs: u32::try_from(row.get::<_, i64>("poll_interval_secs")?).unwrap_or(180),
        enabled: row.get::<_, i64>("enabled")? != 0,
        sort_order: i32::try_from(row.get::<_, i64>("sort_order")?).unwrap_or(0),
        last_sync_at: row.get("last_sync_at")?,
        last_error: row.get("last_error")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn row_to_folder(row: &Row<'_>) -> rusqlite::Result<FolderDto> {
    let role = parse_enum::<FolderRole>(row.get("role")?, 4)?;
    Ok(FolderDto {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        remote_name: row.get("remote_name")?,
        display_name: row.get("display_name")?,
        role,
        delimiter: row.get("delimiter")?,
        selectable: row.get::<_, i64>("selectable")? != 0,
        unread_count: u32::try_from(row.get::<_, i64>("unread_count")?).unwrap_or(0),
        total_count: u32::try_from(row.get::<_, i64>("total_count")?).unwrap_or(0),
        sort_order: i32::try_from(row.get::<_, i64>("sort_order")?).unwrap_or(100),
    })
}

fn row_to_sync_state(row: &Row<'_>) -> rusqlite::Result<SyncStateRecord> {
    Ok(SyncStateRecord {
        folder_id: row.get("folder_id")?,
        uid_validity: row
            .get::<_, Option<i64>>("uid_validity")?
            .and_then(|v| u32::try_from(v).ok()),
        highest_uid: u32::try_from(row.get::<_, i64>("highest_uid")?).unwrap_or(0),
        lowest_uid: row
            .get::<_, Option<i64>>("lowest_uid")?
            .and_then(|v| u32::try_from(v).ok()),
        highest_modseq: row
            .get::<_, Option<i64>>("highest_modseq")?
            .and_then(|v| u64::try_from(v).ok()),
        server_exists: u32::try_from(row.get::<_, i64>("server_exists")?).unwrap_or(0),
        has_more_older: row.get::<_, i64>("has_more_older")? != 0,
        last_full_sync_at: row.get("last_full_sync_at")?,
        last_idle_at: row.get("last_idle_at")?,
        last_error: row.get("last_error")?,
    })
}

const SELECT_ACCOUNT_COLS: &str = r#"
SELECT id, provider, display_name, email,
       imap_host, imap_port, imap_tls,
       smtp_host, smtp_port, smtp_tls,
       auth_kind, requires_imap_id, oauth_client_id, oauth_tenant, secret_ref,
       route_mode, primary_profile_id, fallback_profile_id,
       sync_window_count, sync_window_days, poll_interval_secs,
       enabled, sort_order, last_sync_at, last_error, created_at, updated_at
FROM accounts
"#;

const SELECT_FOLDER_COLS: &str = r#"
SELECT id, account_id, remote_name, display_name, role, delimiter,
       selectable, unread_count, total_count, sort_order
FROM folders
"#;

impl DbHandle {
    // ========================================================================
    // Accounts CRUD
    // ========================================================================

    pub fn list_accounts(&self) -> CoreResult<Vec<AccountRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_ACCOUNT_COLS} ORDER BY sort_order ASC, created_at ASC"
            ))?;
            let rows = stmt.query_map([], row_to_account)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn list_enabled_accounts(&self) -> CoreResult<Vec<AccountRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_ACCOUNT_COLS} WHERE enabled = 1 ORDER BY sort_order ASC, created_at ASC"
            ))?;
            let rows = stmt.query_map([], row_to_account)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn get_account(&self, account_id: &str) -> CoreResult<Option<AccountRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!("{SELECT_ACCOUNT_COLS} WHERE id = ?1"))?;
            Ok(stmt.query_row(params![account_id], row_to_account).optional()?)
        })
    }

    pub fn get_account_by_email(&self, email: &str) -> CoreResult<Option<AccountRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_ACCOUNT_COLS} WHERE LOWER(email) = LOWER(?1)"
            ))?;
            Ok(stmt.query_row(params![email.trim()], row_to_account).optional()?)
        })
    }

    /// Inserts or updates an account record.
    ///
    /// Note: `secret_ref` is the keyring key identifier (never a plaintext secret).
    pub fn upsert_account(
        &self,
        input: &AccountInput,
        secret_ref: Option<String>,
    ) -> CoreResult<AccountRecord> {
        let email = input.email.trim();
        if email.is_empty() || !email.contains('@') {
            return Err(CoreError::InvalidInput("请输入有效的邮箱地址".into()));
        }
        if input.imap_host.trim().is_empty() || input.smtp_host.trim().is_empty() {
            return Err(CoreError::InvalidInput("IMAP 和 SMTP 服务器地址不能为空".into()));
        }
        if input.imap_port == 0 || input.smtp_port == 0 {
            return Err(CoreError::InvalidInput("服务器端口号不能为 0".into()));
        }

        let now = Utc::now().timestamp();
        let id = input
            .id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let default_requires_id = matches!(
            input.provider,
            ProviderKind::Netease163 | ProviderKind::Netease126 | ProviderKind::Yeah
        );

        self.with_tx(|tx| {
            let existing: Option<AccountRecord> = {
                let mut stmt = tx.prepare(&format!("{SELECT_ACCOUNT_COLS} WHERE id = ?1"))?;
                stmt.query_row(params![&id], row_to_account).optional()?
            };

            let created_at = existing.as_ref().map(|a| a.created_at).unwrap_or(now);
            let auth_kind_changed = existing
                .as_ref()
                .is_some_and(|a| a.auth_kind != input.auth_kind);
            let effective_secret_ref = match secret_ref {
                Some(new_ref) => Some(new_ref),
                // Never carry a stale password secret_ref into OAuth2 (or vice versa)
                None if auth_kind_changed => None,
                None => existing.as_ref().and_then(|a| a.secret_ref.clone()),
            };
            let requires_imap_id = input.requires_imap_id.unwrap_or(default_requires_id);
            let sync_window_count = input.sync_window_count.unwrap_or(200).clamp(20, 5000);
            let sync_window_days = match input.sync_window_days.unwrap_or(90) {
                0 => 0,
                days => days.clamp(7, 3650),
            };
            let poll_interval_secs = input
                .poll_interval_secs
                .or_else(|| existing.as_ref().map(|a| a.poll_interval_secs))
                .unwrap_or(20)
                .clamp(10, 3600);
            let enabled = input.enabled.unwrap_or(true);
            let sort_order = input.sort_order.unwrap_or(0);
            let display_name = if input.display_name.trim().is_empty() {
                email
            } else {
                input.display_name.trim()
            };

            tx.execute(
                r#"
                INSERT INTO accounts (
                    id, provider, display_name, email,
                    imap_host, imap_port, imap_tls,
                    smtp_host, smtp_port, smtp_tls,
                    auth_kind, requires_imap_id, oauth_client_id, oauth_tenant, secret_ref,
                    route_mode, primary_profile_id, fallback_profile_id,
                    sync_window_count, sync_window_days, poll_interval_secs,
                    enabled, sort_order, created_at, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4,
                    ?5, ?6, ?7,
                    ?8, ?9, ?10,
                    ?11, ?12, ?13, ?14, ?15,
                    ?16, ?17, ?18,
                    ?19, ?20, ?21,
                    ?22, ?23, ?24, ?25
                )
                ON CONFLICT(id) DO UPDATE SET
                    provider = excluded.provider,
                    display_name = excluded.display_name,
                    email = excluded.email,
                    imap_host = excluded.imap_host,
                    imap_port = excluded.imap_port,
                    imap_tls = excluded.imap_tls,
                    smtp_host = excluded.smtp_host,
                    smtp_port = excluded.smtp_port,
                    smtp_tls = excluded.smtp_tls,
                    auth_kind = excluded.auth_kind,
                    requires_imap_id = excluded.requires_imap_id,
                    oauth_client_id = excluded.oauth_client_id,
                    oauth_tenant = excluded.oauth_tenant,
                    secret_ref = excluded.secret_ref,
                    route_mode = excluded.route_mode,
                    primary_profile_id = excluded.primary_profile_id,
                    fallback_profile_id = excluded.fallback_profile_id,
                    sync_window_count = excluded.sync_window_count,
                    sync_window_days = excluded.sync_window_days,
                    poll_interval_secs = excluded.poll_interval_secs,
                    enabled = excluded.enabled,
                    sort_order = excluded.sort_order,
                    last_error = NULL,
                    updated_at = excluded.updated_at
                "#,
                params![
                    &id,
                    input.provider.as_str(),
                    display_name,
                    email,
                    input.imap_host.trim(),
                    i64::from(input.imap_port),
                    input.imap_tls.as_str(),
                    input.smtp_host.trim(),
                    i64::from(input.smtp_port),
                    input.smtp_tls.as_str(),
                    input.auth_kind.as_str(),
                    if requires_imap_id { 1_i64 } else { 0_i64 },
                    input
                        .oauth_client_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    input
                        .oauth_tenant
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or(Some("common")),
                    effective_secret_ref.as_deref(),
                    input.route_mode.as_str(),
                    input
                        .primary_profile_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty()),
                    input
                        .fallback_profile_id
                        .as_deref()
                        .filter(|s| !s.trim().is_empty()),
                    i64::from(sync_window_count),
                    i64::from(sync_window_days),
                    i64::from(poll_interval_secs),
                    if enabled { 1_i64 } else { 0_i64 },
                    i64::from(sort_order),
                    created_at,
                    now,
                ],
            )?;

            let mut stmt = tx.prepare(&format!("{SELECT_ACCOUNT_COLS} WHERE id = ?1"))?;
            Ok(stmt.query_row(params![&id], row_to_account)?)
        })
    }

    pub fn update_account_secret_ref(
        &self,
        account_id: &str,
        secret_ref: Option<&str>,
    ) -> CoreResult<()> {
        let now = Utc::now().timestamp();
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE accounts SET secret_ref = ?1, updated_at = ?2 WHERE id = ?3",
                params![secret_ref, now, account_id],
            )?;
            if affected == 0 {
                return Err(CoreError::NotFound(format!("账号不存在: {account_id}")));
            }
            Ok(())
        })
    }

    pub fn update_account_sync_status(
        &self,
        account_id: &str,
        last_sync_at: Option<i64>,
        last_error: Option<&str>,
    ) -> CoreResult<()> {
        let now = Utc::now().timestamp();
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE accounts SET
                    last_sync_at = COALESCE(?1, last_sync_at),
                    last_error = ?2,
                    updated_at = ?3
                 WHERE id = ?4",
                params![last_sync_at, last_error, now, account_id],
            )?;
            Ok(())
        })
    }

    /// Updates `poll_interval_secs` across all accounts when the user changes global poll settings.
    pub fn update_all_accounts_poll_interval(&self, poll_interval_secs: u32) -> CoreResult<usize> {
        let clamped = poll_interval_secs.clamp(10, 3600);
        let now = Utc::now().timestamp();
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE accounts SET poll_interval_secs = ?1, updated_at = ?2",
                params![i64::from(clamped), now],
            )?;
            Ok(affected)
        })
    }

    pub fn delete_account(&self, account_id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let affected = conn.execute("DELETE FROM accounts WHERE id = ?1", params![account_id])?;
            Ok(affected > 0)
        })
    }

    // ========================================================================
    // Folders CRUD
    // ========================================================================

    pub fn list_folders(&self, account_id: &str) -> CoreResult<Vec<FolderDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_FOLDER_COLS} WHERE account_id = ?1 ORDER BY sort_order ASC, display_name ASC"
            ))?;
            let rows = stmt.query_map(params![account_id], row_to_folder)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn get_folder(&self, folder_id: &str) -> CoreResult<Option<FolderDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!("{SELECT_FOLDER_COLS} WHERE id = ?1"))?;
            Ok(stmt.query_row(params![folder_id], row_to_folder).optional()?)
        })
    }

    pub fn get_folder_by_remote_name(
        &self,
        account_id: &str,
        remote_name: &str,
    ) -> CoreResult<Option<FolderDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_FOLDER_COLS} WHERE account_id = ?1 AND remote_name = ?2"
            ))?;
            Ok(stmt
                .query_row(params![account_id, remote_name], row_to_folder)
                .optional()?)
        })
    }

    pub fn get_folder_by_role(
        &self,
        account_id: &str,
        role: FolderRole,
    ) -> CoreResult<Option<FolderDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "{SELECT_FOLDER_COLS} WHERE account_id = ?1 AND role = ?2 ORDER BY sort_order ASC LIMIT 1"
            ))?;
            Ok(stmt
                .query_row(params![account_id, role.as_str()], row_to_folder)
                .optional()?)
        })
    }

    pub fn upsert_folder(&self, folder: &FolderDto) -> CoreResult<FolderDto> {
        let id = if folder.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            folder.id.clone()
        };

        self.with_tx(|tx| {
            tx.execute(
                r#"
                INSERT INTO folders (
                    id, account_id, remote_name, display_name, role, delimiter,
                    selectable, unread_count, total_count, sort_order
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(account_id, remote_name) DO UPDATE SET
                    display_name = excluded.display_name,
                    role = excluded.role,
                    delimiter = excluded.delimiter,
                    selectable = excluded.selectable,
                    sort_order = excluded.sort_order
                "#,
                params![
                    &id,
                    &folder.account_id,
                    &folder.remote_name,
                    &folder.display_name,
                    folder.role.as_str(),
                    &folder.delimiter,
                    if folder.selectable { 1_i64 } else { 0_i64 },
                    i64::from(folder.unread_count),
                    i64::from(folder.total_count),
                    i64::from(folder.sort_order),
                ],
            )?;

            let mut stmt = tx.prepare(&format!(
                "{SELECT_FOLDER_COLS} WHERE account_id = ?1 AND remote_name = ?2"
            ))?;
            Ok(stmt.query_row(
                params![&folder.account_id, &folder.remote_name],
                row_to_folder,
            )?)
        })
    }

    pub fn delete_folder(&self, folder_id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let affected = conn.execute("DELETE FROM folders WHERE id = ?1", params![folder_id])?;
            Ok(affected > 0)
        })
    }

    pub fn update_folder_counts(
        &self,
        folder_id: &str,
        unread_count: u32,
        total_count: u32,
    ) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE folders SET unread_count = ?1, total_count = ?2 WHERE id = ?3",
                params![i64::from(unread_count), i64::from(total_count), folder_id],
            )?;
            Ok(())
        })
    }

    /// Recomputes `unread_count` and `total_count` for a folder from cached non-deleted messages.
    pub fn recompute_folder_counts(&self, folder_id: &str) -> CoreResult<(u32, u32)> {
        self.with_tx(|tx| {
            let (unread, total): (i64, i64) = tx.query_row(
                "SELECT
                    COALESCE(SUM(CASE WHEN is_seen = 0 THEN 1 ELSE 0 END), 0),
                    COUNT(*)
                 FROM messages
                 WHERE folder_id = ?1 AND is_deleted_local = 0",
                params![folder_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            tx.execute(
                "UPDATE folders SET unread_count = ?1, total_count = ?2 WHERE id = ?3",
                params![unread, total, folder_id],
            )?;
            Ok((
                u32::try_from(unread).unwrap_or(0),
                u32::try_from(total).unwrap_or(0),
            ))
        })
    }

    /// Computes live unread counts across all enabled accounts (for sidebar badges & tray tooltip).
    pub fn get_unread_summary(&self) -> CoreResult<UnreadSummaryDto> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT f.id, f.account_id, f.role, f.unread_count
                 FROM folders f
                 INNER JOIN accounts a ON a.id = f.account_id
                 WHERE a.enabled = 1",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                ))
            })?;

            let mut total_unread: u32 = 0;
            let mut per_account: HashMap<String, u32> = HashMap::new();
            let mut per_folder: HashMap<String, u32> = HashMap::new();

            for item in rows {
                let (folder_id, account_id, role, unread) = item?;
                per_folder.insert(folder_id, unread);
                if role == FolderRole::Inbox.as_str() {
                    total_unread = total_unread.saturating_add(unread);
                    let entry = per_account.entry(account_id).or_insert(0);
                    *entry = entry.saturating_add(unread);
                }
            }

            Ok(UnreadSummaryDto {
                total_unread,
                per_account,
                per_folder,
            })
        })
    }

    // ========================================================================
    // Sync state CRUD
    // ========================================================================

    pub fn get_sync_state(&self, folder_id: &str) -> CoreResult<Option<SyncStateRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT folder_id, uid_validity, highest_uid, lowest_uid, highest_modseq,
                        server_exists, has_more_older, last_full_sync_at, last_idle_at, last_error
                 FROM sync_state WHERE folder_id = ?1",
            )?;
            Ok(stmt
                .query_row(params![folder_id], row_to_sync_state)
                .optional()?)
        })
    }

    pub fn upsert_sync_state(&self, state: &SyncStateRecord) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                r#"
                INSERT INTO sync_state (
                    folder_id, uid_validity, highest_uid, lowest_uid, highest_modseq,
                    server_exists, has_more_older, last_full_sync_at, last_idle_at, last_error
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(folder_id) DO UPDATE SET
                    uid_validity = excluded.uid_validity,
                    highest_uid = excluded.highest_uid,
                    lowest_uid = excluded.lowest_uid,
                    highest_modseq = excluded.highest_modseq,
                    server_exists = excluded.server_exists,
                    has_more_older = excluded.has_more_older,
                    last_full_sync_at = excluded.last_full_sync_at,
                    last_idle_at = excluded.last_idle_at,
                    last_error = excluded.last_error
                "#,
                params![
                    &state.folder_id,
                    state.uid_validity.map(i64::from),
                    i64::from(state.highest_uid),
                    state.lowest_uid.map(i64::from),
                    state.highest_modseq.and_then(|v| i64::try_from(v).ok()),
                    i64::from(state.server_exists),
                    if state.has_more_older { 1_i64 } else { 0_i64 },
                    state.last_full_sync_at,
                    state.last_idle_at,
                    state.last_error.as_deref(),
                ],
            )?;
            Ok(())
        })
    }

    /// Atomically clears cached messages and resets `sync_state` for a folder when `UIDVALIDITY` changes.
    pub fn reset_folder_sync_cache(
        &self,
        folder_id: &str,
        new_uid_validity: Option<u32>,
    ) -> CoreResult<()> {
        self.with_tx(|tx| {
            tx.execute("DELETE FROM messages WHERE folder_id = ?1", params![folder_id])?;
            tx.execute(
                "UPDATE folders SET unread_count = 0, total_count = 0 WHERE id = ?1",
                params![folder_id],
            )?;
            tx.execute(
                r#"
                INSERT INTO sync_state (
                    folder_id, uid_validity, highest_uid, lowest_uid, highest_modseq,
                    server_exists, has_more_older, last_full_sync_at, last_idle_at, last_error
                ) VALUES (?1, ?2, 0, NULL, NULL, 0, 1, NULL, NULL, NULL)
                ON CONFLICT(folder_id) DO UPDATE SET
                    uid_validity = excluded.uid_validity,
                    highest_uid = 0,
                    lowest_uid = NULL,
                    highest_modseq = NULL,
                    server_exists = 0,
                    has_more_older = 1,
                    last_full_sync_at = NULL,
                    last_error = NULL
                "#,
                params![folder_id, new_uid_validity.map(i64::from)],
            )?;
            Ok(())
        })
    }
}
