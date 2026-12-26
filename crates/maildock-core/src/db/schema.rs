use chrono::Utc;
use rusqlite::{params, Connection};

use crate::error::{CoreError, CoreResult};

pub const CURRENT_SCHEMA_VERSION: i64 = 1;

const PRAGMAS_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA cache_size = -16000;
PRAGMA temp_store = MEMORY;
"#;

const DDL_V1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_meta (
    version     INTEGER PRIMARY KEY,
    applied_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
    key         TEXT PRIMARY KEY,
    value_json  TEXT NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS network_profiles (
    id                          TEXT PRIMARY KEY,
    name                        TEXT NOT NULL,
    kind                        TEXT NOT NULL CHECK (kind IN ('socks5', 'http', 'ssh_tunnel')),
    host                        TEXT NOT NULL,
    port                        INTEGER NOT NULL,
    username                    TEXT,
    secret_ref                  TEXT,
    ssh_auth_kind               TEXT CHECK (ssh_auth_kind IN ('password', 'private_key')),
    ssh_private_key_path        TEXT,
    ssh_key_passphrase_ref      TEXT,
    ssh_host_key_fingerprint    TEXT,
    connect_timeout_ms          INTEGER NOT NULL DEFAULT 3000,
    is_default_primary          INTEGER NOT NULL DEFAULT 0,
    is_default_fallback         INTEGER NOT NULL DEFAULT 0,
    created_at                  INTEGER NOT NULL,
    updated_at                  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS accounts (
    id                      TEXT PRIMARY KEY,
    provider                TEXT NOT NULL CHECK (provider IN ('netease163', 'netease126', 'yeah', 'qq', 'gmail', 'outlook', 'custom')),
    display_name            TEXT NOT NULL,
    email                   TEXT NOT NULL UNIQUE,
    imap_host               TEXT NOT NULL,
    imap_port               INTEGER NOT NULL,
    imap_tls                TEXT NOT NULL CHECK (imap_tls IN ('implicit_tls', 'starttls')),
    smtp_host               TEXT NOT NULL,
    smtp_port               INTEGER NOT NULL,
    smtp_tls                TEXT NOT NULL CHECK (smtp_tls IN ('implicit_tls', 'starttls')),
    auth_kind               TEXT NOT NULL CHECK (auth_kind IN ('password', 'oauth2')),
    requires_imap_id        INTEGER NOT NULL DEFAULT 0,
    oauth_client_id         TEXT,
    oauth_tenant            TEXT DEFAULT 'common',
    secret_ref              TEXT,
    route_mode              TEXT NOT NULL CHECK (route_mode IN ('direct', 'proxy', 'vps_ssh_tunnel', 'auto_overseas')),
    primary_profile_id      TEXT REFERENCES network_profiles(id) ON DELETE SET NULL,
    fallback_profile_id     TEXT REFERENCES network_profiles(id) ON DELETE SET NULL,
    sync_window_count       INTEGER NOT NULL DEFAULT 200,
    sync_window_days        INTEGER NOT NULL DEFAULT 90,
    poll_interval_secs      INTEGER NOT NULL DEFAULT 180,
    enabled                 INTEGER NOT NULL DEFAULT 1,
    sort_order              INTEGER NOT NULL DEFAULT 0,
    last_sync_at            INTEGER,
    last_error              TEXT,
    created_at              INTEGER NOT NULL,
    updated_at              INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS folders (
    id              TEXT PRIMARY KEY,
    account_id      TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    remote_name     TEXT NOT NULL,
    display_name    TEXT NOT NULL,
    role            TEXT NOT NULL CHECK (role IN ('inbox', 'sent', 'drafts', 'trash', 'spam', 'archive', 'starred', 'custom')),
    delimiter       TEXT NOT NULL DEFAULT '/',
    selectable      INTEGER NOT NULL DEFAULT 1,
    unread_count    INTEGER NOT NULL DEFAULT 0,
    total_count     INTEGER NOT NULL DEFAULT 0,
    sort_order      INTEGER NOT NULL DEFAULT 100,
    UNIQUE(account_id, remote_name)
);

CREATE INDEX IF NOT EXISTS idx_folders_account ON folders(account_id);

CREATE TABLE IF NOT EXISTS sync_state (
    folder_id           TEXT PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
    uid_validity        INTEGER,
    highest_uid         INTEGER NOT NULL DEFAULT 0,
    lowest_uid          INTEGER,
    highest_modseq      INTEGER,
    server_exists       INTEGER NOT NULL DEFAULT 0,
    has_more_older      INTEGER NOT NULL DEFAULT 1,
    last_full_sync_at   INTEGER,
    last_idle_at        INTEGER,
    last_error          TEXT
);

CREATE TABLE IF NOT EXISTS messages (
    id                  TEXT PRIMARY KEY,
    account_id          TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id           TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    uid                 INTEGER NOT NULL,
    message_id_header   TEXT,
    in_reply_to         TEXT,
    references_header   TEXT,
    thread_key          TEXT,
    subject             TEXT NOT NULL DEFAULT '',
    from_name           TEXT,
    from_addr           TEXT NOT NULL DEFAULT '',
    to_json             TEXT NOT NULL DEFAULT '[]',
    cc_json             TEXT NOT NULL DEFAULT '[]',
    bcc_json            TEXT NOT NULL DEFAULT '[]',
    reply_to_json       TEXT NOT NULL DEFAULT '[]',
    date_ts             INTEGER NOT NULL,
    snippet             TEXT NOT NULL DEFAULT '',
    body_text           TEXT,
    body_html           TEXT,
    body_fetched        INTEGER NOT NULL DEFAULT 0,
    has_attachments     INTEGER NOT NULL DEFAULT 0,
    has_inline_images   INTEGER NOT NULL DEFAULT 0,
    has_remote_images   INTEGER NOT NULL DEFAULT 0,
    is_seen             INTEGER NOT NULL DEFAULT 0,
    is_flagged          INTEGER NOT NULL DEFAULT 0,
    is_answered         INTEGER NOT NULL DEFAULT 0,
    is_draft            INTEGER NOT NULL DEFAULT 0,
    is_deleted_local    INTEGER NOT NULL DEFAULT 0,
    size_bytes          INTEGER NOT NULL DEFAULT 0,
    raw_charset         TEXT,
    created_at          INTEGER NOT NULL,
    UNIQUE(folder_id, uid)
);

CREATE INDEX IF NOT EXISTS idx_messages_folder_date ON messages(folder_id, date_ts DESC, uid DESC);
CREATE INDEX IF NOT EXISTS idx_messages_account_date ON messages(account_id, date_ts DESC);
CREATE INDEX IF NOT EXISTS idx_messages_inbox_unified ON messages(date_ts DESC) WHERE is_deleted_local = 0;
CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(account_id, thread_key);
CREATE INDEX IF NOT EXISTS idx_messages_msgid ON messages(message_id_header);

CREATE TABLE IF NOT EXISTS attachments (
    id                  TEXT PRIMARY KEY,
    message_id          TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    part_id             TEXT NOT NULL,
    filename            TEXT NOT NULL,
    content_type        TEXT NOT NULL,
    content_id          TEXT,
    disposition         TEXT NOT NULL CHECK (disposition IN ('attachment', 'inline')),
    size_bytes          INTEGER NOT NULL DEFAULT 0,
    local_path          TEXT,
    downloaded_at       INTEGER
);

CREATE INDEX IF NOT EXISTS idx_attachments_message ON attachments(message_id);
CREATE INDEX IF NOT EXISTS idx_attachments_cid ON attachments(message_id, content_id) WHERE content_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS drafts (
    id                  TEXT PRIMARY KEY,
    account_id          TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    mode                TEXT NOT NULL CHECK (mode IN ('new', 'reply', 'reply_all', 'forward')),
    reply_to_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    to_json             TEXT NOT NULL DEFAULT '[]',
    cc_json             TEXT NOT NULL DEFAULT '[]',
    bcc_json            TEXT NOT NULL DEFAULT '[]',
    subject             TEXT NOT NULL DEFAULT '',
    body_html           TEXT NOT NULL DEFAULT '',
    body_text           TEXT NOT NULL DEFAULT '',
    attachments_json    TEXT NOT NULL DEFAULT '[]',
    updated_at          INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    subject,
    from_name,
    from_addr,
    body_text,
    content='messages',
    content_rowid='rowid',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS messages_fts_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body_text)
    VALUES (new.rowid, new.subject, COALESCE(new.from_name, ''), new.from_addr, COALESCE(new.body_text, ''));
END;

CREATE TRIGGER IF NOT EXISTS messages_fts_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body_text)
    VALUES ('delete', old.rowid, old.subject, COALESCE(old.from_name, ''), old.from_addr, COALESCE(old.body_text, ''));
END;

CREATE TRIGGER IF NOT EXISTS messages_fts_au AFTER UPDATE OF subject, from_name, from_addr, body_text ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body_text)
    VALUES ('delete', old.rowid, old.subject, COALESCE(old.from_name, ''), old.from_addr, COALESCE(old.body_text, ''));
    INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body_text)
    VALUES (new.rowid, new.subject, COALESCE(new.from_name, ''), new.from_addr, COALESCE(new.body_text, ''));
END;
"#;

/// Applies required SQLite PRAGMAs on every connection open (§3.1).
pub fn apply_pragmas(conn: &Connection) -> CoreResult<()> {
    conn.execute_batch(PRAGMAS_SQL)
        .map_err(|e| CoreError::Migration(format!("应用 SQLite PRAGMA 失败: {e}")))
}

/// Runs idempotent schema migrations up to `CURRENT_SCHEMA_VERSION`.
pub fn migrate(conn: &mut Connection) -> CoreResult<i64> {
    apply_pragmas(conn)?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_meta (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);",
    )
    .map_err(|e| CoreError::Migration(format!("初始化 schema_meta 失败: {e}")))?;

    let current: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_meta",
            [],
            |row| row.get(0),
        )
        .map_err(|e| CoreError::Migration(format!("读取数据库版本失败: {e}")))?;

    if current > CURRENT_SCHEMA_VERSION {
        return Err(CoreError::Migration(format!(
            "数据库版本 ({current}) 高于当前程序支持版本 ({CURRENT_SCHEMA_VERSION})"
        )));
    }

    if current < 1 {
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::Migration(format!("开启迁移事务失败: {e}")))?;
        tx.execute_batch(DDL_V1)
            .map_err(|e| CoreError::Migration(format!("执行 DDL v1 失败: {e}")))?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_meta (version, applied_at) VALUES (?1, ?2)",
            params![1_i64, Utc::now().timestamp()],
        )
        .map_err(|e| CoreError::Migration(format!("写入 schema_meta 失败: {e}")))?;
        tx.commit()
            .map_err(|e| CoreError::Migration(format!("提交迁移事务失败: {e}")))?;
    }

    Ok(CURRENT_SCHEMA_VERSION)
}
