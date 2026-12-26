use rusqlite::types::Value;
use rusqlite::{params, OptionalExtension};

use crate::db::messages_repo::{row_to_message_summary, SUMMARY_COLUMNS};
use crate::db::DbHandle;
use crate::error::CoreResult;
use crate::models::{FolderRole, PagedMessages, SearchQuery};

/// Escapes `%`, `_`, and `\` for parameterized SQL `LIKE ... ESCAPE '\'` queries.
pub fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Builds a strictly quoted FTS5 `MATCH` expression where every whitespace-separated
/// token is wrapped in double quotes with internal `"` doubled.
/// This prevents any FTS5 operator/column injection (e.g., `foo:bar OR (a`).
pub fn build_fts5_match_expr(tokens: &[&str]) -> String {
    tokens
        .iter()
        .map(|tok| format!("\"{}\"", tok.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

impl DbHandle {
    /// Lists or searches messages using FTS5 `trigram` (>=3 chars per token) with automatic
    /// parameterized `LIKE ... ESCAPE '\'` fallback when any token has <3 Unicode characters
    /// (essential for short Chinese queries such as `"报销"` or `"账单"`).
    pub fn search_messages(&self, query: &SearchQuery) -> CoreResult<PagedMessages> {
        let limit = i64::from(query.limit.unwrap_or(50).clamp(1, 500));
        let offset = i64::from(query.offset.unwrap_or(0));

        let trimmed = query.query.as_deref().map(str::trim).unwrap_or("");
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();

        let use_fts = !tokens.is_empty() && tokens.iter().all(|t| t.chars().count() >= 3);
        let use_like = !tokens.is_empty() && !use_fts;

        self.with_conn(|conn| {
            let mut from_clause = String::from("FROM messages m");
            let mut where_clauses: Vec<String> = vec!["m.is_deleted_local = 0".to_string()];
            let mut bind_values: Vec<Value> = Vec::new();

            if use_fts {
                from_clause.push_str(" INNER JOIN messages_fts ON messages_fts.rowid = m.rowid");
                let fts_expr = build_fts5_match_expr(&tokens);
                where_clauses.push("messages_fts MATCH ?".to_string());
                bind_values.push(Value::Text(fts_expr));
            }

            let has_folder_id = query
                .folder_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            let has_account_id = query
                .account_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());

            if query.unified_inbox.unwrap_or(false) {
                from_clause.push_str(" INNER JOIN folders f ON f.id = m.folder_id");
                where_clauses.push("f.role = ?".to_string());
                bind_values.push(Value::Text(FolderRole::Inbox.as_str().to_string()));
            } else if has_account_id && !has_folder_id {
                // Account-level view ("收发邮件"): aggregate Inbox + Sent without Spam/Trash/All Mail duplicates
                from_clause.push_str(" INNER JOIN folders f ON f.id = m.folder_id");
                where_clauses.push("f.role IN (?, ?)".to_string());
                bind_values.push(Value::Text(FolderRole::Inbox.as_str().to_string()));
                bind_values.push(Value::Text(FolderRole::Sent.as_str().to_string()));
            }

            if let Some(account_id) = query.account_id.as_deref().filter(|s| !s.trim().is_empty()) {
                where_clauses.push("m.account_id = ?".to_string());
                bind_values.push(Value::Text(account_id.to_string()));
            }

            if let Some(folder_id) = query.folder_id.as_deref().filter(|s| !s.trim().is_empty()) {
                where_clauses.push("m.folder_id = ?".to_string());
                bind_values.push(Value::Text(folder_id.to_string()));
            }

            if query.unread_only.unwrap_or(false) {
                where_clauses.push("m.is_seen = 0".to_string());
            }

            if query.flagged_only.unwrap_or(false) {
                where_clauses.push("m.is_flagged = 1".to_string());
            }

            if query.has_attachments_only.unwrap_or(false) {
                where_clauses.push("m.has_attachments = 1".to_string());
            }

            if use_like {
                for tok in &tokens {
                    let pattern = format!("%{}%", escape_like_pattern(tok));
                    where_clauses.push(
                        "(m.subject LIKE ? ESCAPE '\\' OR COALESCE(m.from_name, '') LIKE ? ESCAPE '\\' OR m.from_addr LIKE ? ESCAPE '\\' OR COALESCE(m.body_text, '') LIKE ? ESCAPE '\\')".to_string(),
                    );
                    for _ in 0..4 {
                        bind_values.push(Value::Text(pattern.clone()));
                    }
                }
            }

            let where_sql = where_clauses.join(" AND ");

            let count_sql = format!("SELECT COUNT(*) {from_clause} WHERE {where_sql}");
            let total_i64: i64 = conn.query_row(
                &count_sql,
                rusqlite::params_from_iter(bind_values.iter()),
                |row| row.get(0),
            )?;
            let total = u64::try_from(total_i64).unwrap_or(0);

            let order_sql = if use_fts {
                "ORDER BY m.date_ts DESC, bm25(messages_fts) ASC, m.uid DESC"
            } else {
                "ORDER BY m.date_ts DESC, m.uid DESC"
            };

            let list_sql = format!(
                "SELECT {SUMMARY_COLUMNS} {from_clause} WHERE {where_sql} {order_sql} LIMIT ? OFFSET ?"
            );

            let mut list_binds = bind_values;
            list_binds.push(Value::Integer(limit));
            list_binds.push(Value::Integer(offset));

            let mut stmt = conn.prepare(&list_sql)?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(list_binds.iter()),
                row_to_message_summary,
            )?;

            let mut items = Vec::new();
            for row in rows {
                items.push(row?);
            }

            let fetched_end = u64::try_from(offset).unwrap_or(0) + (items.len() as u64);
            let has_more = fetched_end < total;

            let has_more_older_on_server = if let Some(folder_id) =
                query.folder_id.as_deref().filter(|s| !s.trim().is_empty())
            {
                conn.query_row(
                    "SELECT has_more_older FROM sync_state WHERE folder_id = ?1",
                    params![folder_id],
                    |row| Ok(row.get::<_, i64>(0)? != 0),
                )
                .optional()?
                .unwrap_or(false)
            } else if query.unified_inbox.unwrap_or(false) {
                if let Some(account_id) =
                    query.account_id.as_deref().filter(|s| !s.trim().is_empty())
                {
                    conn.query_row(
                        "SELECT EXISTS (
                            SELECT 1
                            FROM sync_state s
                            INNER JOIN folders f ON f.id = s.folder_id
                            INNER JOIN accounts a ON a.id = f.account_id
                            WHERE a.enabled = 1 AND f.account_id = ?1 AND f.role = ?2 AND s.has_more_older = 1
                        )",
                        params![account_id, FolderRole::Inbox.as_str()],
                        |row| Ok(row.get::<_, i64>(0)? != 0),
                    )?
                } else {
                    conn.query_row(
                        "SELECT EXISTS (
                            SELECT 1
                            FROM sync_state s
                            INNER JOIN folders f ON f.id = s.folder_id
                            INNER JOIN accounts a ON a.id = f.account_id
                            WHERE a.enabled = 1 AND f.role = ?1 AND s.has_more_older = 1
                        )",
                        params![FolderRole::Inbox.as_str()],
                        |row| Ok(row.get::<_, i64>(0)? != 0),
                    )?
                }
            } else if let Some(account_id) =
                query.account_id.as_deref().filter(|s| !s.trim().is_empty())
            {
                conn.query_row(
                    "SELECT EXISTS (
                        SELECT 1
                        FROM sync_state s
                        INNER JOIN folders f ON f.id = s.folder_id
                        INNER JOIN accounts a ON a.id = f.account_id
                        WHERE a.enabled = 1 AND f.account_id = ?1 AND f.role IN (?2, ?3) AND s.has_more_older = 1
                    )",
                    params![
                        account_id,
                        FolderRole::Inbox.as_str(),
                        FolderRole::Sent.as_str()
                    ],
                    |row| Ok(row.get::<_, i64>(0)? != 0),
                )?
            } else {
                false
            };

            Ok(PagedMessages {
                items,
                total,
                has_more,
                has_more_older_on_server,
            })
        })
    }
}
