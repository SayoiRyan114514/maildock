use std::collections::HashSet;
use std::str::FromStr;

use chrono::Utc;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

use crate::db::DbHandle;
use crate::error::{CoreError, CoreResult};
use crate::models::{
    AttachmentDisposition, AttachmentDto, DraftAttachmentDto, DraftDto, DraftMode, EmailAddress,
    MessageDetailDto, MessageSummaryDto, NewAttachmentRecord, NewMessageRecord,
};

fn parse_addresses(json_str: &str) -> Vec<EmailAddress> {
    serde_json::from_str(json_str).unwrap_or_default()
}

pub(crate) fn row_to_message_summary(row: &Row<'_>) -> rusqlite::Result<MessageSummaryDto> {
    let to_json: String = row.get("to_json")?;
    Ok(MessageSummaryDto {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        folder_id: row.get("folder_id")?,
        uid: u32::try_from(row.get::<_, i64>("uid")?).unwrap_or(0),
        message_id_header: row.get("message_id_header")?,
        thread_key: row.get("thread_key")?,
        subject: row.get("subject")?,
        from_name: row.get("from_name")?,
        from_addr: row.get("from_addr")?,
        to: parse_addresses(&to_json),
        date_ts: row.get("date_ts")?,
        snippet: row.get("snippet")?,
        body_fetched: row.get::<_, i64>("body_fetched")? != 0,
        has_attachments: row.get::<_, i64>("has_attachments")? != 0,
        has_inline_images: row.get::<_, i64>("has_inline_images")? != 0,
        has_remote_images: row.get::<_, i64>("has_remote_images")? != 0,
        is_seen: row.get::<_, i64>("is_seen")? != 0,
        is_flagged: row.get::<_, i64>("is_flagged")? != 0,
        is_answered: row.get::<_, i64>("is_answered")? != 0,
        is_draft: row.get::<_, i64>("is_draft")? != 0,
        size_bytes: u64::try_from(row.get::<_, i64>("size_bytes")?).unwrap_or(0),
    })
}

fn row_to_attachment(row: &Row<'_>) -> rusqlite::Result<AttachmentDto> {
    let disp_str: String = row.get("disposition")?;
    let disposition = AttachmentDisposition::from_str(&disp_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;
    Ok(AttachmentDto {
        id: row.get("id")?,
        message_id: row.get("message_id")?,
        part_id: row.get("part_id")?,
        filename: row.get("filename")?,
        content_type: row.get("content_type")?,
        content_id: row.get("content_id")?,
        disposition,
        size_bytes: u64::try_from(row.get::<_, i64>("size_bytes")?).unwrap_or(0),
        local_path: row.get("local_path")?,
        downloaded_at: row.get("downloaded_at")?,
    })
}

fn row_to_draft(row: &Row<'_>) -> rusqlite::Result<DraftDto> {
    let mode_str: String = row.get("mode")?;
    let mode = DraftMode::from_str(&mode_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;
    let to_json: String = row.get("to_json")?;
    let cc_json: String = row.get("cc_json")?;
    let bcc_json: String = row.get("bcc_json")?;
    let att_json: String = row.get("attachments_json")?;
    let attachments: Vec<DraftAttachmentDto> = serde_json::from_str(&att_json).unwrap_or_default();

    Ok(DraftDto {
        id: row.get("id")?,
        account_id: row.get("account_id")?,
        mode,
        reply_to_message_id: row.get("reply_to_message_id")?,
        to: parse_addresses(&to_json),
        cc: parse_addresses(&cc_json),
        bcc: parse_addresses(&bcc_json),
        subject: row.get("subject")?,
        body_html: row.get("body_html")?,
        body_text: row.get("body_text")?,
        attachments,
        updated_at: row.get("updated_at")?,
    })
}

pub(crate) const SUMMARY_COLUMNS: &str = r#"
m.id, m.account_id, m.folder_id, m.uid, m.message_id_header, m.thread_key,
m.subject, m.from_name, m.from_addr, m.to_json, m.date_ts, m.snippet,
m.body_fetched, m.has_attachments, m.has_inline_images, m.has_remote_images,
m.is_seen, m.is_flagged, m.is_answered, m.is_draft, m.size_bytes
"#;

impl DbHandle {
    // ========================================================================
    // Messages CRUD
    // ========================================================================

    /// Inserts or updates a message keyed by `(folder_id, uid)`.
    /// Returns the persisted message UUID.
    pub fn upsert_message(&self, msg: &NewMessageRecord) -> CoreResult<String> {
        let now = Utc::now().timestamp();
        let new_id = msg
            .id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let to_json = serde_json::to_string(&msg.to)?;
        let cc_json = serde_json::to_string(&msg.cc)?;
        let bcc_json = serde_json::to_string(&msg.bcc)?;
        let reply_to_json = serde_json::to_string(&msg.reply_to)?;

        self.with_tx(|tx| {
            tx.execute(
                r#"
                INSERT INTO messages (
                    id, account_id, folder_id, uid,
                    message_id_header, in_reply_to, references_header, thread_key,
                    subject, from_name, from_addr,
                    to_json, cc_json, bcc_json, reply_to_json,
                    date_ts, snippet, body_text, body_html, body_fetched,
                    has_attachments, has_inline_images, has_remote_images,
                    is_seen, is_flagged, is_answered, is_draft, is_deleted_local,
                    size_bytes, raw_charset, created_at
                ) VALUES (
                    ?1, ?2, ?3, ?4,
                    ?5, ?6, ?7, ?8,
                    ?9, ?10, ?11,
                    ?12, ?13, ?14, ?15,
                    ?16, ?17, ?18, ?19, ?20,
                    ?21, ?22, ?23,
                    ?24, ?25, ?26, ?27, 0,
                    ?28, ?29, ?30
                )
                ON CONFLICT(folder_id, uid) DO UPDATE SET
                    message_id_header = COALESCE(excluded.message_id_header, messages.message_id_header),
                    in_reply_to = COALESCE(excluded.in_reply_to, messages.in_reply_to),
                    references_header = COALESCE(excluded.references_header, messages.references_header),
                    thread_key = COALESCE(excluded.thread_key, messages.thread_key),
                    subject = excluded.subject,
                    from_name = excluded.from_name,
                    from_addr = excluded.from_addr,
                    to_json = excluded.to_json,
                    cc_json = excluded.cc_json,
                    bcc_json = excluded.bcc_json,
                    reply_to_json = excluded.reply_to_json,
                    date_ts = excluded.date_ts,
                    snippet = CASE WHEN excluded.snippet != '' THEN excluded.snippet ELSE messages.snippet END,
                    body_text = COALESCE(excluded.body_text, messages.body_text),
                    body_html = COALESCE(excluded.body_html, messages.body_html),
                    body_fetched = CASE WHEN excluded.body_fetched = 1 THEN 1 ELSE messages.body_fetched END,
                    has_attachments = excluded.has_attachments,
                    has_inline_images = excluded.has_inline_images,
                    has_remote_images = excluded.has_remote_images,
                    is_seen = excluded.is_seen,
                    is_flagged = excluded.is_flagged,
                    is_answered = excluded.is_answered,
                    is_draft = excluded.is_draft,
                    size_bytes = excluded.size_bytes,
                    raw_charset = COALESCE(excluded.raw_charset, messages.raw_charset)
                "#,
                params![
                    &new_id,
                    &msg.account_id,
                    &msg.folder_id,
                    i64::from(msg.uid),
                    msg.message_id_header.as_deref(),
                    msg.in_reply_to.as_deref(),
                    msg.references_header.as_deref(),
                    msg.thread_key.as_deref(),
                    &msg.subject,
                    msg.from_name.as_deref(),
                    &msg.from_addr,
                    &to_json,
                    &cc_json,
                    &bcc_json,
                    &reply_to_json,
                    msg.date_ts,
                    &msg.snippet,
                    msg.body_text.as_deref(),
                    msg.body_html.as_deref(),
                    if msg.body_fetched { 1_i64 } else { 0_i64 },
                    if msg.has_attachments { 1_i64 } else { 0_i64 },
                    if msg.has_inline_images { 1_i64 } else { 0_i64 },
                    if msg.has_remote_images { 1_i64 } else { 0_i64 },
                    if msg.is_seen { 1_i64 } else { 0_i64 },
                    if msg.is_flagged { 1_i64 } else { 0_i64 },
                    if msg.is_answered { 1_i64 } else { 0_i64 },
                    if msg.is_draft { 1_i64 } else { 0_i64 },
                    i64::try_from(msg.size_bytes).unwrap_or(i64::MAX),
                    msg.raw_charset.as_deref(),
                    now,
                ],
            )?;

            let actual_id: String = tx.query_row(
                "SELECT id FROM messages WHERE folder_id = ?1 AND uid = ?2",
                params![&msg.folder_id, i64::from(msg.uid)],
                |row| row.get(0),
            )?;
            Ok(actual_id)
        })
    }

    pub fn get_message_summary(&self, message_id: &str) -> CoreResult<Option<MessageSummaryDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SUMMARY_COLUMNS} FROM messages m WHERE m.id = ?1"
            ))?;
            Ok(stmt
                .query_row(params![message_id], row_to_message_summary)
                .optional()?)
        })
    }

    pub fn get_messages_by_ids(&self, message_ids: &[String]) -> CoreResult<Vec<MessageSummaryDto>> {
        if message_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = Vec::with_capacity(message_ids.len());
            let mut stmt = conn.prepare(&format!(
                "SELECT {SUMMARY_COLUMNS} FROM messages m WHERE m.id = ?1"
            ))?;
            for id in message_ids {
                if let Some(msg) = stmt
                    .query_row(params![id], row_to_message_summary)
                    .optional()?
                {
                    out.push(msg);
                }
            }
            Ok(out)
        })
    }

    /// Reads full message detail (including attachments metadata; inline image data URLs
    /// are resolved by the MIME/service layer from cached files).
    pub fn get_message_detail(&self, message_id: &str) -> CoreResult<Option<MessageDetailDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.account_id, m.folder_id, m.uid, m.message_id_header,
                        m.in_reply_to, m.references_header, m.thread_key,
                        m.subject, m.from_name, m.from_addr,
                        m.to_json, m.cc_json, m.bcc_json, m.reply_to_json,
                        m.date_ts, m.snippet, m.body_text, m.body_html, m.body_fetched,
                        m.has_attachments, m.has_inline_images, m.has_remote_images,
                        m.is_seen, m.is_flagged, m.is_answered, m.is_draft,
                        m.size_bytes, m.raw_charset
                 FROM messages m
                 WHERE m.id = ?1",
            )?;

            let detail_opt = stmt
                .query_row(params![message_id], |row| {
                    let summary = row_to_message_summary(row)?;
                    let cc_json: String = row.get("cc_json")?;
                    let bcc_json: String = row.get("bcc_json")?;
                    let reply_to_json: String = row.get("reply_to_json")?;
                    Ok(MessageDetailDto {
                        summary,
                        in_reply_to: row.get("in_reply_to")?,
                        references_header: row.get("references_header")?,
                        cc: parse_addresses(&cc_json),
                        bcc: parse_addresses(&bcc_json),
                        reply_to: parse_addresses(&reply_to_json),
                        body_text: row.get("body_text")?,
                        body_html: row.get("body_html")?,
                        raw_charset: row.get("raw_charset")?,
                        attachments: Vec::new(),
                        inline_images: Vec::new(),
                    })
                })
                .optional()?;

            match detail_opt {
                None => Ok(None),
                Some(mut detail) => {
                    let mut att_stmt = conn.prepare(
                        "SELECT id, message_id, part_id, filename, content_type, content_id,
                                disposition, size_bytes, local_path, downloaded_at
                         FROM attachments
                         WHERE message_id = ?1
                         ORDER BY disposition ASC, filename ASC",
                    )?;
                    let rows = att_stmt.query_map(params![message_id], row_to_attachment)?;
                    for item in rows {
                        detail.attachments.push(item?);
                    }
                    Ok(Some(detail))
                }
            }
        })
    }

    pub fn update_message_body(
        &self,
        message_id: &str,
        snippet: &str,
        body_text: Option<&str>,
        body_html: Option<&str>,
        has_attachments: bool,
        has_inline_images: bool,
        has_remote_images: bool,
        raw_charset: Option<&str>,
    ) -> CoreResult<()> {
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE messages SET
                    snippet = ?1,
                    body_text = ?2,
                    body_html = ?3,
                    body_fetched = 1,
                    has_attachments = ?4,
                    has_inline_images = ?5,
                    has_remote_images = ?6,
                    raw_charset = COALESCE(?7, raw_charset)
                 WHERE id = ?8",
                params![
                    snippet,
                    body_text,
                    body_html,
                    if has_attachments { 1_i64 } else { 0_i64 },
                    if has_inline_images { 1_i64 } else { 0_i64 },
                    if has_remote_images { 1_i64 } else { 0_i64 },
                    raw_charset,
                    message_id,
                ],
            )?;
            if affected == 0 {
                return Err(CoreError::NotFound(format!("邮件不存在: {message_id}")));
            }
            Ok(())
        })
    }

    pub fn set_message_flags(
        &self,
        message_ids: &[String],
        seen: Option<bool>,
        flagged: Option<bool>,
        answered: Option<bool>,
    ) -> CoreResult<HashSet<String>> {
        if message_ids.is_empty() {
            return Ok(HashSet::new());
        }
        let touched_folders = self.with_tx(|tx| {
            let mut folders = HashSet::new();
            for id in message_ids {
                if let Some(folder_id) = tx
                    .query_row(
                        "SELECT folder_id FROM messages WHERE id = ?1",
                        params![id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                {
                    folders.insert(folder_id);
                    if let Some(v) = seen {
                        tx.execute(
                            "UPDATE messages SET is_seen = ?1 WHERE id = ?2",
                            params![if v { 1_i64 } else { 0_i64 }, id],
                        )?;
                    }
                    if let Some(v) = flagged {
                        tx.execute(
                            "UPDATE messages SET is_flagged = ?1 WHERE id = ?2",
                            params![if v { 1_i64 } else { 0_i64 }, id],
                        )?;
                    }
                    if let Some(v) = answered {
                        tx.execute(
                            "UPDATE messages SET is_answered = ?1 WHERE id = ?2",
                            params![if v { 1_i64 } else { 0_i64 }, id],
                        )?;
                    }
                }
            }
            Ok(folders)
        })?;

        for folder_id in &touched_folders {
            let _ = self.recompute_folder_counts(folder_id);
        }
        Ok(touched_folders)
    }

    pub fn update_flags_by_uid(
        &self,
        folder_id: &str,
        uid: u32,
        is_seen: bool,
        is_flagged: bool,
        is_answered: bool,
    ) -> CoreResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE messages
                 SET is_seen = ?1, is_flagged = ?2, is_answered = ?3
                 WHERE folder_id = ?4 AND uid = ?5",
                params![
                    if is_seen { 1_i64 } else { 0_i64 },
                    if is_flagged { 1_i64 } else { 0_i64 },
                    if is_answered { 1_i64 } else { 0_i64 },
                    folder_id,
                    i64::from(uid),
                ],
            )?;
            Ok(())
        })
    }

    pub fn list_folder_uids(&self, folder_id: &str) -> CoreResult<Vec<u32>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT uid FROM messages WHERE folder_id = ?1 AND is_deleted_local = 0 ORDER BY uid ASC",
            )?;
            let rows = stmt.query_map(params![folder_id], |row| {
                Ok(u32::try_from(row.get::<_, i64>(0)?).unwrap_or(0))
            })?;
            let mut out = Vec::new();
            for uid in rows {
                out.push(uid?);
            }
            Ok(out)
        })
    }

    pub fn delete_messages_by_uids(&self, folder_id: &str, uids: &[u32]) -> CoreResult<usize> {
        if uids.is_empty() {
            return Ok(0);
        }
        let deleted = self.with_tx(|tx| {
            let mut total = 0usize;
            let mut stmt =
                tx.prepare("DELETE FROM messages WHERE folder_id = ?1 AND uid = ?2")?;
            for uid in uids {
                total += stmt.execute(params![folder_id, i64::from(*uid)])?;
            }
            Ok(total)
        })?;
        let _ = self.recompute_folder_counts(folder_id);
        Ok(deleted)
    }

    pub fn delete_messages_by_ids(&self, message_ids: &[String]) -> CoreResult<usize> {
        if message_ids.is_empty() {
            return Ok(0);
        }
        let (deleted, folders) = self.with_tx(|tx| {
            let mut folders = HashSet::new();
            let mut total = 0usize;
            for id in message_ids {
                if let Some(fid) = tx
                    .query_row(
                        "SELECT folder_id FROM messages WHERE id = ?1",
                        params![id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                {
                    folders.insert(fid);
                }
                total += tx.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
            }
            Ok((total, folders))
        })?;
        for fid in &folders {
            let _ = self.recompute_folder_counts(fid);
        }
        Ok(deleted)
    }

    /// Returns all unread (`is_seen = 0`, non-deleted) message IDs matching the requested scope:
    /// - specific `folder_id`, OR
    /// - `unified_inbox = true` (all enabled accounts' `inbox` folders, optionally filtered by `account_id`), OR
    /// - specific `account_id`, OR
    /// - all enabled accounts.
    pub fn list_unread_message_ids(
        &self,
        account_id: Option<&str>,
        folder_id: Option<&str>,
        unified_inbox: bool,
    ) -> CoreResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut ids = Vec::new();
            if let Some(fid) = folder_id {
                let mut stmt = conn.prepare(
                    "SELECT id FROM messages WHERE folder_id = ?1 AND is_seen = 0 AND is_deleted_local = 0",
                )?;
                let rows = stmt.query_map(params![fid], |row| row.get::<_, String>(0))?;
                for r in rows {
                    ids.push(r?);
                }
            } else if unified_inbox {
                if let Some(aid) = account_id {
                    let mut stmt = conn.prepare(
                        "SELECT m.id FROM messages m
                         JOIN folders f ON f.id = m.folder_id
                         JOIN accounts a ON a.id = m.account_id
                         WHERE m.account_id = ?1 AND f.role = 'inbox' AND a.enabled = 1
                           AND m.is_seen = 0 AND m.is_deleted_local = 0",
                    )?;
                    let rows = stmt.query_map(params![aid], |row| row.get::<_, String>(0))?;
                    for r in rows {
                        ids.push(r?);
                    }
                } else {
                    let mut stmt = conn.prepare(
                        "SELECT m.id FROM messages m
                         JOIN folders f ON f.id = m.folder_id
                         JOIN accounts a ON a.id = m.account_id
                         WHERE f.role = 'inbox' AND a.enabled = 1
                           AND m.is_seen = 0 AND m.is_deleted_local = 0",
                    )?;
                    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                    for r in rows {
                        ids.push(r?);
                    }
                }
            } else if let Some(aid) = account_id {
                let mut stmt = conn.prepare(
                    "SELECT m.id FROM messages m
                     JOIN folders f ON f.id = m.folder_id
                     WHERE m.account_id = ?1 AND f.role IN ('inbox', 'sent')
                       AND m.is_seen = 0 AND m.is_deleted_local = 0",
                )?;
                let rows = stmt.query_map(params![aid], |row| row.get::<_, String>(0))?;
                for r in rows {
                    ids.push(r?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT m.id FROM messages m
                     JOIN accounts a ON a.id = m.account_id
                     WHERE a.enabled = 1 AND m.is_seen = 0 AND m.is_deleted_local = 0",
                )?;
                let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                for r in rows {
                    ids.push(r?);
                }
            }
            Ok(ids)
        })
    }

    pub fn mark_messages_deleted_local(&self, message_ids: &[String]) -> CoreResult<usize> {
        if message_ids.is_empty() {
            return Ok(0);
        }
        let (updated, folders) = self.with_tx(|tx| {
            let mut folders = HashSet::new();
            let mut total = 0usize;
            for id in message_ids {
                if let Some(fid) = tx
                    .query_row(
                        "SELECT folder_id FROM messages WHERE id = ?1",
                        params![id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                {
                    folders.insert(fid);
                }
                total += tx.execute(
                    "UPDATE messages SET is_deleted_local = 1 WHERE id = ?1",
                    params![id],
                )?;
            }
            Ok((total, folders))
        })?;
        for fid in &folders {
            let _ = self.recompute_folder_counts(fid);
        }
        Ok(updated)
    }

    // ========================================================================
    // Attachments CRUD
    // ========================================================================

    pub fn replace_message_attachments(
        &self,
        message_id: &str,
        attachments: &[NewAttachmentRecord],
    ) -> CoreResult<Vec<AttachmentDto>> {
        self.with_tx(|tx| {
            tx.execute(
                "DELETE FROM attachments WHERE message_id = ?1",
                params![message_id],
            )?;
            let mut inserted = Vec::with_capacity(attachments.len());
            for att in attachments {
                let id = att
                    .id
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| Uuid::new_v4().to_string());
                tx.execute(
                    r#"
                    INSERT INTO attachments (
                        id, message_id, part_id, filename, content_type,
                        content_id, disposition, size_bytes, local_path, downloaded_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                    "#,
                    params![
                        &id,
                        message_id,
                        &att.part_id,
                        &att.filename,
                        &att.content_type,
                        att.content_id.as_deref(),
                        att.disposition.as_str(),
                        i64::try_from(att.size_bytes).unwrap_or(i64::MAX),
                        att.local_path.as_deref(),
                        att.downloaded_at,
                    ],
                )?;
                inserted.push(AttachmentDto {
                    id,
                    message_id: message_id.to_string(),
                    part_id: att.part_id.clone(),
                    filename: att.filename.clone(),
                    content_type: att.content_type.clone(),
                    content_id: att.content_id.clone(),
                    disposition: att.disposition,
                    size_bytes: att.size_bytes,
                    local_path: att.local_path.clone(),
                    downloaded_at: att.downloaded_at,
                });
            }
            Ok(inserted)
        })
    }

    pub fn list_attachments_for_message(&self, message_id: &str) -> CoreResult<Vec<AttachmentDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, message_id, part_id, filename, content_type, content_id,
                        disposition, size_bytes, local_path, downloaded_at
                 FROM attachments WHERE message_id = ?1 ORDER BY disposition ASC, filename ASC",
            )?;
            let rows = stmt.query_map(params![message_id], row_to_attachment)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn list_inline_attachments(&self, message_id: &str) -> CoreResult<Vec<AttachmentDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, message_id, part_id, filename, content_type, content_id,
                        disposition, size_bytes, local_path, downloaded_at
                 FROM attachments
                 WHERE message_id = ?1 AND disposition = 'inline' AND content_id IS NOT NULL",
            )?;
            let rows = stmt.query_map(params![message_id], row_to_attachment)?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn get_attachment(&self, attachment_id: &str) -> CoreResult<Option<AttachmentDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, message_id, part_id, filename, content_type, content_id,
                        disposition, size_bytes, local_path, downloaded_at
                 FROM attachments WHERE id = ?1",
            )?;
            Ok(stmt
                .query_row(params![attachment_id], row_to_attachment)
                .optional()?)
        })
    }

    pub fn update_attachment_local_path(
        &self,
        attachment_id: &str,
        local_path: &str,
    ) -> CoreResult<()> {
        let now = Utc::now().timestamp();
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE attachments SET local_path = ?1, downloaded_at = ?2 WHERE id = ?3",
                params![local_path, now, attachment_id],
            )?;
            if affected == 0 {
                return Err(CoreError::NotFound(format!("附件不存在: {attachment_id}")));
            }
            Ok(())
        })
    }

    // ========================================================================
    // Drafts CRUD
    // ========================================================================

    pub fn list_drafts(&self, account_id: Option<&str>) -> CoreResult<Vec<DraftDto>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            if let Some(aid) = account_id {
                let mut stmt = conn.prepare(
                    "SELECT id, account_id, mode, reply_to_message_id,
                            to_json, cc_json, bcc_json, subject,
                            body_html, body_text, attachments_json, updated_at
                     FROM drafts WHERE account_id = ?1 ORDER BY updated_at DESC",
                )?;
                let rows = stmt.query_map(params![aid], row_to_draft)?;
                for item in rows {
                    out.push(item?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, account_id, mode, reply_to_message_id,
                            to_json, cc_json, bcc_json, subject,
                            body_html, body_text, attachments_json, updated_at
                     FROM drafts ORDER BY updated_at DESC",
                )?;
                let rows = stmt.query_map([], row_to_draft)?;
                for item in rows {
                    out.push(item?);
                }
            }
            Ok(out)
        })
    }

    pub fn get_draft(&self, draft_id: &str) -> CoreResult<Option<DraftDto>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, account_id, mode, reply_to_message_id,
                        to_json, cc_json, bcc_json, subject,
                        body_html, body_text, attachments_json, updated_at
                 FROM drafts WHERE id = ?1",
            )?;
            Ok(stmt.query_row(params![draft_id], row_to_draft).optional()?)
        })
    }

    pub fn save_draft(&self, draft: &DraftDto) -> CoreResult<DraftDto> {
        let now = Utc::now().timestamp();
        let id = if draft.id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            draft.id.clone()
        };

        let to_json = serde_json::to_string(&draft.to)?;
        let cc_json = serde_json::to_string(&draft.cc)?;
        let bcc_json = serde_json::to_string(&draft.bcc)?;
        let att_json = serde_json::to_string(&draft.attachments)?;

        self.with_tx(|tx| {
            tx.execute(
                r#"
                INSERT INTO drafts (
                    id, account_id, mode, reply_to_message_id,
                    to_json, cc_json, bcc_json, subject,
                    body_html, body_text, attachments_json, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                ON CONFLICT(id) DO UPDATE SET
                    account_id = excluded.account_id,
                    mode = excluded.mode,
                    reply_to_message_id = excluded.reply_to_message_id,
                    to_json = excluded.to_json,
                    cc_json = excluded.cc_json,
                    bcc_json = excluded.bcc_json,
                    subject = excluded.subject,
                    body_html = excluded.body_html,
                    body_text = excluded.body_text,
                    attachments_json = excluded.attachments_json,
                    updated_at = excluded.updated_at
                "#,
                params![
                    &id,
                    &draft.account_id,
                    draft.mode.as_str(),
                    draft.reply_to_message_id.as_deref(),
                    &to_json,
                    &cc_json,
                    &bcc_json,
                    &draft.subject,
                    &draft.body_html,
                    &draft.body_text,
                    &att_json,
                    now,
                ],
            )?;

            let mut stmt = tx.prepare(
                "SELECT id, account_id, mode, reply_to_message_id,
                        to_json, cc_json, bcc_json, subject,
                        body_html, body_text, attachments_json, updated_at
                 FROM drafts WHERE id = ?1",
            )?;
            Ok(stmt.query_row(params![&id], row_to_draft)?)
        })
    }

    pub fn delete_draft(&self, draft_id: &str) -> CoreResult<bool> {
        self.with_conn(|conn| {
            let affected = conn.execute("DELETE FROM drafts WHERE id = ?1", params![draft_id])?;
            Ok(affected > 0)
        })
    }
}
