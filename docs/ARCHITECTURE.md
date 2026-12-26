# MailDock Architecture & Implementation Specification

> **Status**: Baseline v1.0 (Architect: Helium)  
> **Target Platform**: Windows 11 (`x86_64-pc-windows-msvc`) — Tauri v2 + Rust + React/TypeScript/Vite  
> **Workspace Root**: `<repo-root>/maildock`

---

## 0. Architectural Principles & Non-Negotiable Constraints

1. **Zero System C Library Dependencies (Windows MSVC Safe)**:
   - All TLS uses pure-Rust **`rustls` + `ring` + `webpki-roots`** (NO `openssl-sys`, NO `native-tls`).
   - SSH tunneling uses **`russh` with `default-features = false, features = ["ring"]`** (NO `aws-lc-rs`, so no NASM/CMake is required on Windows MSVC).
   - SQLite uses **`rusqlite` with `features = ["bundled"]`** (FTS5 + `trigram` tokenizer compiled in).
2. **Low Background Memory (~15–25 MB Resident)**:
   - Closing the main window **destroys the WebView2 window** (`window.destroy()`) instead of merely hiding it, freeing ~100 MB RAM while keeping only the Tokio runtime, `SyncEngine`, SQLite connection, and system tray alive.
   - Re-clicking the tray icon (or single-instance relaunch) recreates the `main` window from config cleanly.
3. **100% Credential Hygiene**:
   - Passwords, authorization codes, OAuth2 tokens, proxy passwords, SSH passwords, and private key passphrases are stored **only** in Windows Credential Manager via `keyring` (`windows-native`).
   - SQLite stores only non-secret identifiers and `credential_ref` keys — **never plaintext secrets**.
   - Note Windows Credential Manager enforces ~2560-byte blob limits: long SSH private keys MUST be stored as user-ACL-protected files in `%APPDATA%\MailDock\keys\` (path in SQLite, passphrase in keyring), never stuffed into SQLite or truncated in keyring.
   - All secret structs implement redacted `Debug` (`"[REDACTED]"`) and are excluded from logs and error messages.
4. **Safe, Faithful Email Rendering**:
   - Full CJK encoding support (UTF-8, GBK, GB18030, GB2312, Big5, ISO-2022-JP, RFC 2047 headers).
   - Remote tracking images are **blocked by default** with a per-message "加载远程图片" banner.
   - HTML is rendered inside a sandboxed `<iframe sandbox="allow-popups allow-popups-to-escape-sandbox" srcdoc="...">` **without** `allow-scripts` or `allow-same-origin`, after DOMPurify sanitization + strict `<meta http-equiv="Content-Security-Policy">`.
5. **Smart Overseas Routing Without Clash**:
   - `Direct`, `Proxy` (SOCKS5/HTTP CONNECT), `VpsSshTunnel` (in-process `russh` local SOCKS5h server), and `AutoOverseas` (local proxy first → auto-failover to VPS proxy or VPS SSH tunnel).
   - Covers **IMAP**, **SMTP**, and **OAuth2 token exchange/refresh HTTP** uniformly.
   - DNS resolution for tunneled overseas hosts happens **remotely** (`socks5h` / SSH `direct-tcpip` with domain string) to avoid DNS poisoning.
   - Strict TLS certificate verification is **never** disabled.

### Verified Build Environment Notes
- Node.js `20+` (`npm.cmd`).
- PowerShell 5.1 (no `&&`/`||` chaining; use `;` and check `$LASTEXITCODE`).
- `rustup` is present at `%USERPROFILE%\.cargo\bin`, **but a default toolchain was not yet configured** during initial check. Before building, run:
  ```powershell
  $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
  rustup default stable
  ```
- Visual Studio 2022 Build Tools ("Desktop development with C++") provides `cl.exe` / `link.exe` for MSVC builds and `rusqlite` bundled compilation.

---

## 1. Cargo Workspace & Directory Layout

```text
maildock\
├── Cargo.toml                         # Workspace root (members: crates/maildock-core, src-tauri)
├── Cargo.lock
├── package.json                       # Frontend React/TS/Vite dependencies
├── tsconfig.json
├── vite.config.ts
├── index.html
├── docs\
│   └── ARCHITECTURE.md                # This specification
│
├── crates\
│   └── maildock-core\                 # Pure Rust email/network/DB engine (zero Tauri deps, fully unit-testable)
│       ├── Cargo.toml
│       └── src\
│           ├── lib.rs
│           ├── error.rs               # CoreError (thiserror), sanitized user-facing messages
│           ├── models.rs              # Shared domain structs & enums (serde camelCase for IPC parity)
│           ├── secret.rs              # SecretString, KeyringStore trait + WindowsKeyringStore + InMemoryStore (tests)
│           ├── db\
│           │   ├── mod.rs             # DbHandle (SQLite pool/mutex wrapper, WAL, PRAGMAs, migrations)
│           │   ├── schema.rs          # DDL v1 + migration runner
│           │   ├── accounts_repo.rs   # Accounts & folders CRUD
│           │   ├── messages_repo.rs   # Messages, sliding-window pagination, flags, attachments, drafts
│           │   ├── search_repo.rs     # FTS5 trigram (>=3 chars) + LIKE fallback (<3 chars)
│           │   └── network_repo.rs    # Network profiles & SSH host key TOFU fingerprints
│           ├── net\
│           │   ├── mod.rs             # TransportRouter, ActiveRoute, RouteState, RouteEvent callback
│           │   ├── proxy.rs           # ProxyConfig, SOCKS5h & HTTP CONNECT async stream dialers + reqwest builder
│           │   ├── ssh_tunnel.rs      # SshTunnelManager (russh + ring), TOFU host key check, local 127.0.0.1:0 SOCKS5h server
│           │   ├── tls.rs             # Shared rustls ClientConfig (ring + webpki-roots) + TlsConnector
│           │   └── probe.rs           # Connection test helpers (TCP/TLS/proxy/SSH/IMAP/SMTP latency & route report)
│           ├── providers\
│           │   └── mod.rs             # Presets: 163, 126, yeah, QQ, Gmail, Outlook, Custom
│           ├── oauth\
│           │   ├── mod.rs             # OAuth2 PKCE engine, token refresh mutex, loopback callback server
│           │   └── pkce.rs            # S256 verifier/challenge, state CSRF check, HTML callback response page
│           ├── mime\
│           │   ├── mod.rs             # MailParser wrapper, charset normalization (GBK/GB18030/Big5/RFC 2047)
│           │   ├── cid.rs             # Content-ID extraction, MIME allowlist, bounded data: URL resolver
│           │   └── builder.rs         # RFC 5322 outgoing message builder (HTML+plain, inline CID, attachments, In-Reply-To)
│           ├── protocol\
│           │   ├── mod.rs
│           │   ├── imap.rs            # async-imap wrapper: XOAUTH2, LOGIN, RFC 2971 ID (163), UID fetch, IDLE, folders
│           │   └── smtp.rs            # lettre AsyncSmtpConnection over TransportRouter stream, XOAUTH2/PLAIN, TLS/STARTTLS
│           └── sync\
│               ├── mod.rs             # SyncEngine: per-account worker, sliding-window sync, IDLE + fallback polling
│               ├── window.rs          # Latest-200 / 90-day UID windowing + load-older cursor math
│               └── events.rs          # CoreEvent enum (NewMail, SyncStatus, RouteChanged, AuthExpired, etc.)
│
├── src-tauri\                         # Thin Tauri v2 desktop shell
│   ├── Cargo.toml
│   ├── build.rs
│   ├── tauri.conf.json                # No pre-created window? Or main window recreated cleanly (see §6.3)
│   ├── capabilities\
│   │   └── default.json               # Minimal least-privilege permissions
│   ├── icons\                         # App & tray icons (.ico, .png)
│   └── src\
│       ├── main.rs                    # #![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
│       ├── lib.rs                     # Tauri builder, plugins, RunEvent::ExitRequested guard, setup
│       ├── state.rs                   # AppState (DbHandle, KeyringStore, TransportRouter, SyncEngine, exit_requested)
│       ├── tray.rs                    # System tray menu, show/create main window, unread badge tooltip, quit
│       ├── window.rs                  # create_or_focus_main_window(), destroy_main_window()
│       ├── events_bridge.rs           # Forwards CoreEvent -> Tauri emit (if window exists) + native notification
│       └── commands\
│           ├── mod.rs
│           ├── accounts.rs            # CRUD accounts, test connection, provider presets, OAuth2 start/status
│           ├── mail.rs                # List/read/search messages, load older, flags, move/delete, download attachment
│           ├── compose.rs             # Send, reply, reply-all, forward, save/load/delete drafts
│           ├── network.rs             # Network profiles CRUD, route status, force re-probe, SSH TOFU accept
│           ├── sync.rs                # Trigger sync, pause/resume
│           └── settings.rs            # App settings (theme, poll interval, close-to-tray, autostart, remote images)
│
└── src\                               # React 19 / TypeScript / Vite 3-pane Chinese UI
    ├── main.tsx
    ├── App.tsx                        # 3-pane shell + theme provider + modal router
    ├── styles\
    │   └── theme.css                  # CSS variables for Light / Dark / System themes
    ├── types\
    │   └── ipc.ts                     # Exact TypeScript mirrors of Rust models & command payloads
    ├── services\
    │   ├── api.ts                     # Typed Tauri invoke() & listen() wrappers (+ optional dev mock adapter)
    │   └── sanitize.ts                # DOMPurify config + CSP builder + CID rewrite + tracking-image detector
    ├── store\
    │   └── useMailStore.ts            # Zustand state store (accounts, folders, messages, activeMail, routes, settings)
    └── components\
        ├── Sidebar.tsx                # Pane 1: Unified inbox, accounts, folder tree, unread counts, route indicator
        ├── MessageList.tsx            # Pane 2: FTS search bar, filter chips, virtualized list, "加载更早邮件"
        ├── MessageReader.tsx          # Pane 3: Header, remote-image banner, sandboxed iframe, attachment bar, actions
        ├── ComposeModal.tsx           # Rich composer (reply/reply-all/forward/drafts, attachments, HTML editor)
        ├── SettingsModal.tsx          # Tabs: Accounts, OAuth2 Guide (中文), Network/VPS Failover, General
        ├── AccountWizard.tsx          # Add/Edit account preset wizard (163/QQ/Gmail/Outlook/Custom)
        └── RouteBadge.tsx             # Active route pill (直连 / Clash 代理 / VPS SSH 隧道 / 故障切换中)
```

---

## 2. Exact Dependencies

### 2.1 Rust Workspace (`Cargo.toml`)

> **Rule**: Verify `default-features = false` on TLS/HTTP/SSH crates so `openssl-sys` / `native-tls` / `aws-lc-rs` never enter `Cargo.lock`.

```toml
[workspace]
resolver = "2"
members = ["crates/maildock-core", "src-tauri"]

[workspace.package]
version = "0.1.0"
edition = "2021"
license = "MIT"

[workspace.dependencies]
# Async runtime & utilities
tokio = { version = "1", features = ["rt-multi-thread", "macros", "net", "io-util", "time", "sync", "fs", "signal"] }
futures-util = "0.3"
async-trait = "0.1"
thiserror = "2"
anyhow = "1"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
uuid = { version = "1", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
base64 = "0.22"
sha2 = "0.10"
hex = "0.4"
rand = "0.8"
zeroize = { version = "1", features = ["derive"] }
url = "2"

# Pure-Rust TLS (ring backend — NO OpenSSL, NO NASM/CMake)
rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12", "logging"] }
tokio-rustls = { version = "0.26", default-features = false, features = ["ring", "tls12", "logging"] }
webpki-roots = "0.26"
rustls-pki-types = "1"

# HTTP client for OAuth2 (pure rustls + socks5/http proxy)
reqwest = { version = "0.12", default-features = false, features = ["rustls-tls-webpki-roots", "socks", "json", "charset"] }

# Proxy & SSH tunneling (pure Rust, ring backend)
tokio-socks = "0.5"
russh = { version = "0.50", default-features = false, features = ["ring"] }
russh-keys = { version = "0.49", default-features = false, features = ["ring"] }
# Note to Neon: if Cargo resolves russh >= 0.51 where ssh-key replaces russh-keys,
# use `russh = { version = "0.5x", default-features = false, features = ["ring"] }`
# and its re-exported `keys` / `ssh-key` crate — keep `ring` and NO `aws-lc-rs`!

# Email protocols & MIME parsing
async-imap = { version = "0.10", default-features = false, features = ["runtime-tokio"] }
# Note to Neon: `async-imap` 0.10–0.12 all support `runtime-tokio`; pick latest that resolves cleanly with `tokio`.
lettre = { version = "0.11", default-features = false, features = ["tokio1", "tokio1-rustls-tls", "builder", "smtp-transport", "hostname"] }
mail-parser = { version = "0.11", features = ["full_encoding"] }
encoding_rs = "0.8"
mail-builder = "0.3"
mime_guess = "2"

# Storage & OS Keyring
rusqlite = { version = "0.32", features = ["bundled", "chrono", "uuid"] }
# Note to Neon: rusqlite 0.32–0.39 with `bundled` all include FTS5 + trigram tokenizer.
keyring = { version = "3", features = ["windows-native"] }
# Note to Neon: if using keyring 4.x, adapt to `Entry::new` / store config per v4 API; stay on v3 if simpler on Windows.

# Internal crate
maildock-core = { path = "crates/maildock-core" }
```

**Verification gate (WP1)**: Neon MUST run `cargo tree -i openssl-sys; cargo tree -i native-tls; cargo tree -i aws-lc-sys` and confirm none of them are in the dependency graph (if `russh` or `lettre` accidentally pulls `aws-lc-rs`, switch feature flags immediately so `ring` is the sole crypto provider).

### 2.2 Tauri Shell (`src-tauri/Cargo.toml`)

```toml
[dependencies]
maildock-core = { workspace = true }
tauri = { version = "2", features = ["tray-icon", "image-png"] }
tauri-plugin-notification = "2"
tauri-plugin-dialog = "2"
tauri-plugin-opener = "2"
tauri-plugin-autostart = "2"
tauri-plugin-single-instance = "2"
tokio = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
tracing = { workspace = true }
tracing-subscriber = { workspace = true }
chrono = { workspace = true }
uuid = { workspace = true }
base64 = { workspace = true }
```

### 2.3 Frontend (`package.json`)

| Package | Purpose |
|---------|---------|
| `react` / `react-dom` (`^19.0.0`) | UI framework |
| `typescript` (`^5.7.0`) | Type safety |
| `vite` + `@vitejs/plugin-react` (`^6.0.0`) | Fast dev/build |
| `@tauri-apps/api` (`^2.0.0`) | IPC `invoke` & event `listen` |
| `@tauri-apps/plugin-dialog` (`^2.0.0`) | File open/save dialogs (attachments, SSH key) |
| `@tauri-apps/plugin-opener` (`^2.0.0`) | Open OAuth2 auth URL & email links in system browser |
| `zustand` (`^5.0.0`) | Lightweight state management |
| `dompurify` + `@types/dompurify` (`^3.2.0`) | Strict HTML email sanitization |
| `lucide-react` (`^0.470.0`) | Clean monochrome icons |
| `@tanstack/react-virtual` (`^3.11.0`) | Smooth scrolling for large email lists |

---

## 3. SQLite + FTS5 Schema (`schema.rs`)

### 3.1 PRAGMAs (Executed on every connection open)
```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA cache_size = -16000;      -- ~16 MB page cache cap for low RAM
PRAGMA temp_store = MEMORY;
```

### 3.2 DDL v1

```sql
CREATE TABLE IF NOT EXISTS schema_meta (
    version     INTEGER PRIMARY KEY,
    applied_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
    key         TEXT PRIMARY KEY,
    value_json  TEXT NOT NULL,
    updated_at  INTEGER NOT NULL
);

-- Reusable network proxy / VPS SSH profiles
CREATE TABLE IF NOT EXISTS network_profiles (
    id                          TEXT PRIMARY KEY,       -- UUID
    name                        TEXT NOT NULL,          -- e.g. "本地 Clash", "自建 VPS SSH"
    kind                        TEXT NOT NULL CHECK (kind IN ('socks5', 'http', 'ssh_tunnel')),
    host                        TEXT NOT NULL,
    port                        INTEGER NOT NULL,
    username                    TEXT,                   -- optional proxy user or SSH user
    secret_ref                  TEXT,                   -- keyring key: net_profile:{id}:proxy_password or ssh_password
    ssh_auth_kind               TEXT CHECK (ssh_auth_kind IN ('password', 'private_key')),
    ssh_private_key_path        TEXT,                   -- local path (never key content in SQLite)
    ssh_key_passphrase_ref      TEXT,                   -- keyring key: net_profile:{id}:ssh_key_passphrase
    ssh_host_key_fingerprint    TEXT,                   -- TOFU SHA-256 fingerprint (e.g. "SHA256:...")
    connect_timeout_ms          INTEGER NOT NULL DEFAULT 3000,
    is_default_primary          INTEGER NOT NULL DEFAULT 0,
    is_default_fallback         INTEGER NOT NULL DEFAULT 0,
    created_at                  INTEGER NOT NULL,
    updated_at                  INTEGER NOT NULL
);

-- Mail accounts (NO plaintext secrets!)
CREATE TABLE IF NOT EXISTS accounts (
    id                      TEXT PRIMARY KEY,           -- UUID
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
    requires_imap_id        INTEGER NOT NULL DEFAULT 0, -- 1 for 163/126/yeah (RFC 2971)
    oauth_client_id         TEXT,                       -- user-configured public PKCE Client ID
    oauth_tenant            TEXT DEFAULT 'common',      -- Outlook tenant
    secret_ref              TEXT,                       -- keyring key: account:{id}:imap_secret or oauth_refresh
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

-- IMAP folders per account
CREATE TABLE IF NOT EXISTS folders (
    id              TEXT PRIMARY KEY,                   -- UUID
    account_id      TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    remote_name     TEXT NOT NULL,                      -- exact IMAP mailbox name (modified UTF-7/UTF-8)
    display_name    TEXT NOT NULL,                      -- localized Chinese label for special-use
    role            TEXT NOT NULL CHECK (role IN ('inbox', 'sent', 'drafts', 'trash', 'spam', 'archive', 'starred', 'custom')),
    delimiter       TEXT NOT NULL DEFAULT '/',
    selectable      INTEGER NOT NULL DEFAULT 1,
    unread_count    INTEGER NOT NULL DEFAULT 0,
    total_count     INTEGER NOT NULL DEFAULT 0,
    sort_order      INTEGER NOT NULL DEFAULT 100,
    UNIQUE(account_id, remote_name)
);

CREATE INDEX IF NOT EXISTS idx_folders_account ON folders(account_id);

-- Per-folder sliding-window sync cursor
CREATE TABLE IF NOT EXISTS sync_state (
    folder_id           TEXT PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
    uid_validity        INTEGER,
    highest_uid         INTEGER NOT NULL DEFAULT 0,     -- newest synced UID
    lowest_uid          INTEGER,                        -- oldest synced UID (for "Load Older")
    highest_modseq      INTEGER,                        -- if CONDSTORE supported
    server_exists       INTEGER NOT NULL DEFAULT 0,
    has_more_older      INTEGER NOT NULL DEFAULT 1,
    last_full_sync_at   INTEGER,
    last_idle_at        INTEGER,
    last_error          TEXT
);

-- Cached email messages
CREATE TABLE IF NOT EXISTS messages (
    id                  TEXT PRIMARY KEY,               -- UUID (or "{account_id}:{folder_id}:{uid}"? Prefer UUID for stable FK across moves)
    account_id          TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id           TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    uid                 INTEGER NOT NULL,
    message_id_header   TEXT,                           -- RFC 5322 Message-ID
    in_reply_to         TEXT,
    references_header   TEXT,
    thread_key          TEXT,                           -- derived root Message-ID or normalized subject
    subject             TEXT NOT NULL DEFAULT '',
    from_name           TEXT,
    from_addr           TEXT NOT NULL DEFAULT '',
    to_json             TEXT NOT NULL DEFAULT '[]',     -- JSON Vec<{name?, addr}>
    cc_json             TEXT NOT NULL DEFAULT '[]',
    bcc_json            TEXT NOT NULL DEFAULT '[]',
    reply_to_json       TEXT NOT NULL DEFAULT '[]',
    date_ts             INTEGER NOT NULL,               -- Unix epoch seconds (UTC)
    snippet             TEXT NOT NULL DEFAULT '',       -- plain-text preview (~160 chars)
    body_text           TEXT,                           -- decoded UTF-8 plain text (lazy if headers-only)
    body_html           TEXT,                           -- decoded UTF-8 raw HTML (sanitized on read/UI)
    body_fetched        INTEGER NOT NULL DEFAULT 0,     -- 0 = envelope only, 1 = full body fetched
    has_attachments     INTEGER NOT NULL DEFAULT 0,
    has_inline_images   INTEGER NOT NULL DEFAULT 0,
    has_remote_images   INTEGER NOT NULL DEFAULT 0,     -- precomputed flag for privacy banner
    is_seen             INTEGER NOT NULL DEFAULT 0,
    is_flagged          INTEGER NOT NULL DEFAULT 0,
    is_answered         INTEGER NOT NULL DEFAULT 0,
    is_draft            INTEGER NOT NULL DEFAULT 0,
    is_deleted_local    INTEGER NOT NULL DEFAULT 0,
    size_bytes          INTEGER NOT NULL DEFAULT 0,
    raw_charset         TEXT,                           -- detected original charset for diagnostics
    created_at          INTEGER NOT NULL,
    UNIQUE(folder_id, uid)
);

CREATE INDEX IF NOT EXISTS idx_messages_folder_date ON messages(folder_id, date_ts DESC, uid DESC);
CREATE INDEX IF NOT EXISTS idx_messages_account_date ON messages(account_id, date_ts DESC);
CREATE INDEX IF NOT EXISTS idx_messages_inbox_unified ON messages(date_ts DESC) WHERE is_deleted_local = 0;
CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(account_id, thread_key);
CREATE INDEX IF NOT EXISTS idx_messages_msgid ON messages(message_id_header);

-- Attachments & CID inline images (metadata in SQLite, blobs cached on disk)
CREATE TABLE IF NOT EXISTS attachments (
    id                  TEXT PRIMARY KEY,               -- UUID
    message_id          TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    part_id             TEXT NOT NULL,                  -- MIME part path (e.g. "1.2") for on-demand fetch
    filename            TEXT NOT NULL,
    content_type        TEXT NOT NULL,
    content_id          TEXT,                           -- stripped angle brackets, lowercase for cid: lookup
    disposition         TEXT NOT NULL CHECK (disposition IN ('attachment', 'inline')),
    size_bytes          INTEGER NOT NULL DEFAULT 0,
    local_path          TEXT,                           -- path under %APPDATA%\MailDock\cache\att\... once downloaded
    downloaded_at       INTEGER
);

CREATE INDEX IF NOT EXISTS idx_attachments_message ON attachments(message_id);
CREATE INDEX IF NOT EXISTS idx_attachments_cid ON attachments(message_id, content_id) WHERE content_id IS NOT NULL;

-- Local drafts (independent from server IMAP UIDs until synced/sent)
CREATE TABLE IF NOT EXISTS drafts (
    id                  TEXT PRIMARY KEY,               -- UUID
    account_id          TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    mode                TEXT NOT NULL CHECK (mode IN ('new', 'reply', 'reply_all', 'forward')),
    reply_to_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    to_json             TEXT NOT NULL DEFAULT '[]',
    cc_json             TEXT NOT NULL DEFAULT '[]',
    bcc_json            TEXT NOT NULL DEFAULT '[]',
    subject             TEXT NOT NULL DEFAULT '',
    body_html           TEXT NOT NULL DEFAULT '',
    body_text           TEXT NOT NULL DEFAULT '',
    attachments_json    TEXT NOT NULL DEFAULT '[]',     -- JSON Vec<{path, filename, contentType, sizeBytes}>
    updated_at          INTEGER NOT NULL
);

-- FTS5 virtual table using `trigram` tokenizer for CJK substring search
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    subject,
    from_name,
    from_addr,
    body_text,
    content='messages',
    content_rowid='rowid',
    tokenize='trigram'
);

-- Keep FTS5 synchronized via triggers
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
```

### 3.3 FTS5 Trigram Search Strategy (CJK Short-Query Edge Case)
SQLite's `trigram` tokenizer matches substrings of **≥ 3 Unicode characters**. A 1- or 2-character Chinese query like `"报销"` or `"账单"` returns 0 rows under pure `MATCH`.
Therefore, `search_repo.rs` **MUST** implement:
1. Trim query. If empty, return standard list query.
2. Escape FTS5 syntax strictly by quoting each whitespace-separated token as `"token"` with internal `"` doubled (`""`). Never interpolate raw user input into `MATCH`.
3. **If ANY query token has `token.chars().count() < 3`**: use parameterized `LIKE` with `ESCAPE '\'` (`subject LIKE ? ESCAPE '\' OR from_name LIKE ? ESCAPE '\' OR from_addr LIKE ? ESCAPE '\' OR body_text LIKE ? ESCAPE '\'`), escaping `%`, `_`, and `\`.
4. **If ALL query tokens have `chars().count() >= 3`**: query `messages_fts MATCH ?1` joined with `messages` on `rowid`, ordered by `bm25(messages_fts)` or `date_ts DESC`.
5. Support optional filters (`account_id`, `folder_id`, `unread_only`, `has_attachments_only`, `offset`, `limit`).

---

## 4. Network & VPS Failover Architecture

### 4.1 Core Routing Model

```mermaid
flowchart TD
    Caller["IMAP / SMTP / OAuth2 reqwest"] --> Router["TransportRouter"]
    Router -->|"Direct"| DirectTCP["Direct TcpStream / reqwest no_proxy"]
    Router -->|"Proxy"| ProxyConn["Primary Proxy (SOCKS5h / HTTP CONNECT)"]
    Router -->|"VpsSshTunnel"| SshMgr["SshTunnelManager (russh + ring)"]
    Router -->|"AutoOverseas"| Cache{"Cached route valid?"}
    Cache -->|"Yes (VPS active, TTL < 90s)"| FallbackExec["Fallback VPS Profile"]
    Cache -->|"No / Primary"| TryPrimary["Try Primary Proxy (fast-fail 2.5s)"]
    TryPrimary -->|"OK"| ActivePrimary["Emit route:changed -> PrimaryProxy"]
    TryPrimary -->|"Refused / Timeout / Reset"| Failover["Record cooldown + Fail over"]
    Failover --> FallbackExec
    FallbackExec -->|"Kind = socks5/http"| VpsProxy["VPS SOCKS5h / HTTP CONNECT"]
    FallbackExec -->|"Kind = ssh_tunnel"| SshMgr
    SshMgr --> LocalSocks["Local SOCKS5h Server (127.0.0.1:ephemeral)"]
    LocalSocks -->|"channel_open_direct_tcpip(host, port)"| VPS["Remote VPS sshd"]
    VPS --> Target["imap.gmail.com:993 / smtp.office365.com:587 / oauth2.googleapis.com:443"]
```

### 4.2 Unified Consumption API (`net/mod.rs`)

```rust
pub trait BoxedStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> BoxedStream for T {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRouteInfo {
    pub account_id: Option<String>,
    pub effective_kind: EffectiveRouteKind, // Direct | PrimaryProxy | FallbackVpsProxy | FallbackVpsSsh | ConfiguredVpsSsh
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub is_failover: bool,
    pub last_latency_ms: Option<u64>,
    pub last_error: Option<String>,
    pub updated_at: i64,
}

impl TransportRouter {
    /// Connects a raw TCP stream to (host, port) through the account's resolved route.
    /// Does NOT perform TLS handshake — callers wrap with `net::tls::wrap_tls(stream, host)`.
    pub async fn connect_stream(
        &self,
        spec: &AccountRouteSpec,
        host: &str,
        port: u16,
    ) -> Result<(Box<dyn BoxedStream>, ActiveRouteInfo), CoreError>;

    /// Builds a `reqwest::Client` configured with `rustls` + resolved proxy (or local SSH SOCKS5h endpoint).
    /// Used by OAuth2 token exchange and token refresh.
    pub async fn build_http_client(
        &self,
        spec: &AccountRouteSpec,
    ) -> Result<(reqwest::Client, ActiveRouteInfo), CoreError>;

    /// Clears failover cache for an account (or all accounts) so the next request re-probes primary proxy.
    pub async fn reset_route_cache(&self, account_id: Option<&str>);
}
```

### 4.3 `SshTunnelManager` (`net/ssh_tunnel.rs`) Design
- Uses **`russh` (`ring` feature)** to maintain at most **one** multiplexed SSH connection per `network_profile.id` (reference-counted / lazily established / auto-reconnected on channel failure).
- **Local SOCKS5h Proxy**:
  - Binds strictly to `127.0.0.1:0` (ephemeral loopback port, zero LAN exposure).
  - Implements minimal RFC 1928 SOCKS5 `NO AUTH` handshake + `CMD = CONNECT` supporting ATYP `0x01` (IPv4), `0x03` (Domain — passed directly to SSH `direct-tcpip` for remote DNS!), and `0x04` (IPv6).
  - Opens SSH channel `handle.channel_open_direct_tcpip(target_host, target_port as u32, "127.0.0.1", 0)` and relays bidirectionally with `tokio::io::copy_bidirectional`.
  - **Keepalive**: SSH keepalive ping every 30s (`inactivity_timeout` + graceful drop/reconnect).
  - **Clean shutdown**: Cancels listener + disconnects SSH session when profile is updated/deleted or app exits.
- **Host Key Security (TOFU — Trust On First Use)**:
  - `check_server_key` computes SHA-256 fingerprint (`SHA256:<base64-no-pad>`).
  - If `network_profiles.ssh_host_key_fingerprint` is `NULL`: return a specific error `CoreError::SshHostKeyUntrusted { profile_id, fingerprint }` so the UI shows a confirmation dialog ("首次连接 VPS，请核对指纹") and saves it via `accept_ssh_host_key`.
  - If it **matches**: accept.
  - If it **differs**: **FAIL CLOSED** with `CoreError::SshHostKeyMismatch { expected, actual }`. Never silently bypass!
- **Auth modes**:
  - Password (loaded from `keyring`).
  - Private key (loaded from `ssh_private_key_path` + optional passphrase from `keyring`).

### 4.4 `AutoOverseas` Failover Rules
- Primary local proxy connect timeout: `profile.connect_timeout_ms` clamped to `[1000, 5000]` ms (default 2500 ms). When Clash is closed, Windows returns `ConnectionRefused` in <10 ms.
- On primary failure, immediately switch to `fallback_profile` (`socks5` / `http` / `ssh_tunnel`) within the same call.
- Cache fallback state for **90 seconds** per account (avoids paying timeout on every fetch when Clash is intentionally closed).
- When `AutoOverseas` succeeds via fallback, emit `CoreEvent::RouteChanged` with `is_failover: true` so UI displays `VPS SSH 隧道 (自动接管 Clash)`.
- When the 90s TTL expires (or user clicks "重新检测"), next connect probes primary Clash again; if Clash is back, emit `CoreEvent::RouteChanged` with `is_failover: false` and close idle SSH tunnel after 5 min inactivity to save memory & server sockets.
- **OAuth2 special note**: `reqwest` cannot inspect proxy failure without sending the HTTP request. For `build_http_client` in `AutoOverseas` mode, perform a lightweight TCP probe to `primary_profile.host:port` (timeout 1.5s) first; if refused/timed out, build `reqwest::Client` directly pointing at `socks5h://127.0.0.1:<ssh_port>` or fallback VPS proxy. If the HTTP call itself fails with a connect error on primary, retry once on fallback.

---

## 5. Protocol & MIME Engine Design

### 5.1 Provider Presets (`providers/mod.rs`)

| Provider | IMAP Host:Port (TLS) | SMTP Host:Port (TLS) | Auth Default | `requires_imap_id` | Default Route |
|----------|---------------------|---------------------|--------------|--------------------|---------------|
| `netease163` (163邮箱) | `imap.163.com:993` (`implicit_tls`) | `smtp.163.com:465` (`implicit_tls`) | `password` (授权码) | **`true`** | `direct` |
| `netease126` (126邮箱) | `imap.126.com:993` (`implicit_tls`) | `smtp.126.com:465` (`implicit_tls`) | `password` (授权码) | **`true`** | `direct` |
| `yeah` (Yeah.net) | `imap.yeah.net:993` (`implicit_tls`) | `smtp.yeah.net:465` (`implicit_tls`) | `password` (授权码) | **`true`** | `direct` |
| `qq` (QQ邮箱) | `imap.qq.com:993` (`implicit_tls`) | `smtp.qq.com:465` (`implicit_tls`) | `password` (授权码) | `false` | `direct` |
| `gmail` (Gmail) | `imap.gmail.com:993` (`implicit_tls`) | `smtp.gmail.com:465` (`implicit_tls`) | `oauth2` (fallback: App Password) | `false` | `auto_overseas` |
| `outlook` (Outlook) | `outlook.office365.com:993` (`implicit_tls`) | `smtp.office365.com:587` (`starttls`) | `oauth2` | `false` | `auto_overseas` |
| `custom` | User-specified | User-specified | User-specified | User-toggle | User-specified |

### 5.2 163 Mail RFC 2971 IMAP `ID` Quirk
Immediately after successful `LOGIN` (and **before** `LIST`, `SELECT`, or `EXAMINE`), when `account.requires_imap_id == true`:
```text
ID ("name" "MailDock" "version" "0.1.0" "vendor" "MailDock" "support-email" "support@maildock.local")
```
Executed via `session.run_command_and_check_ok(...)`. If the server returns `NO` / `BAD` on a custom account where `ID` isn't advertised, log a warning and continue; for `netease163`/`netease126`/`yeah`, surface a clear Chinese error if `SELECT` later fails with `Unsafe Login`.

### 5.3 OAuth2 PKCE + `XOAUTH2` SASL
- **PKCE**: 64-byte CSPRNG `code_verifier` (base64url no-pad), `code_challenge = BASE64URL(SHA256(verifier))`, `code_challenge_method = S256`, 32-byte CSRF `state`.
- **Loopback listener**: Bind `TcpListener::bind("127.0.0.1:0")`, redirect URI = `http://127.0.0.1:{port}/oauth/callback`, 3-minute timeout, single request accepted, verify `state` strictly, return friendly Chinese HTML ("授权成功，您可以关闭此页面返回 MailDock").
- **Endpoints & Scopes**:
  - **Gmail**:
    - Auth: `https://accounts.google.com/o/oauth2/v2/auth` (`access_type=offline&prompt=consent`)
    - Token: `https://oauth2.googleapis.com/token`
    - Scope: `https://mail.google.com/`
  - **Outlook**:
    - Auth: `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize`
    - Token: `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token`
    - Scope: `offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send`
- **Token refresh**: Per-account `tokio::sync::Mutex` prevents thundering-herd refreshes. Refresh proactively when `expires_at - now < 120s`. Persist updated `refresh_token` (if rotated by server) to `keyring`.
- **XOAUTH2 SASL wire format**:
  ```text
  base64("user={email}\x01auth=Bearer {access_token}\x01\x01")
  ```
  Implement `async_imap::Authenticator` and `lettre` `XOAUTH2` mechanism. Never log this string!

### 5.4 SMTP over `TransportRouter` (`protocol/smtp.rs`)
- Resolve `(stream, route)` via `TransportRouter::connect_stream`.
- If `smtp_tls == ImplicitTls` (port 465): wrap `stream` with `net::tls::wrap_tls(stream, host)` BEFORE `AsyncSmtpConnection::connect_with_transport`.
- If `smtp_tls == StartTls` (port 587, Outlook): connect plain via `connect_with_transport`, send `EHLO`, send `STARTTLS`, upgrade underlying stream via `net::tls::wrap_tls`, re-`EHLO`, then authenticate (`XOAUTH2` or `PLAIN`/`LOGIN`) and send.
  - *Implementation note for Neon*: If `lettre`'s `AsyncSmtpConnection` doesn't expose raw stream extraction for manual `STARTTLS` upgrade, implement a minimal ~100-line async SMTP `EHLO -> STARTTLS -> rustls wrap` helper before handing the TLS stream to `AsyncSmtpConnection::connect_with_transport` (or use a small dedicated `STARTTLS` SMTP session helper for port 587). Either way, **zero** bypass of `TransportRouter` and **zero** bypass of TLS verification.

### 5.5 Sliding-Window Incremental Sync + IMAP IDLE (`sync/`)
- **Folder discovery**: `LIST "" "*"`, detect special-use attributes (`\Inbox`, `\Sent`, `\Drafts`, `\Trash`, `\Junk`, `\Archive`, `\Flagged`) plus Chinese fallback names (`已发送`, `草稿箱`, `已删除`, `垃圾邮件`). Decode modified UTF-7 (RFC 3501) mailbox names for `display_name` while storing exact `remote_name` for IMAP commands.
- **Initial sync per folder** (default `sync_window_count = 200`, `sync_window_days = 90`):
  1. `SELECT folder` → read `UIDVALIDITY` and `EXISTS`. If `UIDVALIDITY` changed from `sync_state`, clear stale folder cache rows inside a transaction and reset `highest_uid = 0`.
  2. Compute `UID SEARCH ALL` (or `SINCE <90d ago>`) → take newest `sync_window_count` UIDs.
  3. Fetch lightweight headers/flags/body structure first (or full `BODY.PEEK[]` for messages `< 512 KB`, envelope-only for larger messages and attachments > on-demand). Using `BODY.PEEK[]` avoids accidentally setting `\Seen`!
  4. Record `highest_uid`, `lowest_uid`, `has_more_older = (lowest_uid > min_server_uid)`.
- **Incremental sync**:
  - `UID FETCH (highest_uid+1):*` for new arrivals.
  - Re-sync `\Seen` / `\Flagged` / `\Answered` flags for cached window UIDs (or use `CONDSTORE`/`CHANGEDSINCE` if advertised).
  - Detect deletions in cached window (`UID SEARCH` diff against local UIDs) and purge removed rows.
- **Load Older pagination**:
  - Fetch next batch of `100` UIDs strictly `< lowest_uid` and update `lowest_uid` / `has_more_older`.
- **Real-time background updates**:
  - One worker task per enabled account.
  - If server advertises `IDLE` (RFC 2177), keep one dedicated IMAP session idling on `INBOX` (re-issued every **24 minutes** — safely under RFC 2177's 29-min limit).
  - On `EXISTS`/`RECENT` notification or `poll_interval_secs` fallback timer (if IDLE unsupported or dropped), run incremental sync.
  - Exponential backoff on network failure: `5s → 15s → 45s → 120s → 300s` (reset immediately on manual sync or route change).
  - When new unseen messages arrive, emit `CoreEvent::NewMail` (triggers native notification even when WebView2 is destroyed!).

### 5.6 MIME Parsing, Chinese Encodings & CID Inline Images (`mime/`)
- Parse raw RFC 822 bytes with `mail_parser::MessageParser::default().parse(raw)` (`full_encoding` feature enables `encoding_rs` decoding for GBK, GB18030, GB2312, Big5, ISO-2022-JP, Shift_JIS, EUC-KR, Windows-1252, etc.).
- **Extra Chinese safety net**: If a part declares `gb2312` or `gbk`, treat it as **GB18030** (superset — fixes rare chars like `€`, `·`, uncommon Chinese names that fail strict GB2312). Check both MIME part `Content-Type` charset and HTML `<meta charset=...>` when header charset is absent/ascii.
- **RFC 2047**: Ensure encoded-word headers with mixed charsets, line folding, or trailing spaces decode cleanly.
- **CID inline images**:
  - Extract inline parts with `Content-ID` (strip `<`/`>`, lowercase).
  - Store metadata in `attachments` with `disposition = 'inline'`.
  - When `get_message_detail` is called, read cached inline blobs (fetching from IMAP on demand if missing), enforce strict MIME allowlist (`image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/bmp`, `image/x-icon` — **explicitly exclude `image/svg+xml`** to prevent SVG script vectors), enforce size cap (5 MB per inline image, 15 MB total per message), and return `inline_images: Vec<InlineImageData { cid, data_url }>` alongside `body_html`.
  - Frontend replaces `src="cid:..."` with the matching `data_url` *before* handing sanitized HTML to the sandboxed `srcdoc` iframe.
- **Remote image detection**: Set `has_remote_images = true` if HTML contains `<img`, `<picture`, `<source`, `background=`, or CSS `url(` referencing `http://`, `https://`, or protocol-relative `//`.
- **On-demand attachment download**: Large non-inline attachments are NOT downloaded during sync; `download_attachment(attachment_id)` fetches the exact MIME part over IMAP (or full message fallback), caches to `%APPDATA%\MailDock\cache\att\{account_id}\{attachment_id}_{sanitized_filename}`, updates `local_path`, and returns the verified path. **Sanitize filenames** against path traversal (`..`, `/`, `\`, Windows reserved names `CON`/`NUL`/`PRN`).

---

## 6. Tauri v2 IPC Contract & Tray/WebView Lifecycle

### 6.1 Shared Domain Types (Rust `serde(rename_all = "camelCase")` ↔ TypeScript `src/types/ipc.ts`)

Core enums & DTOs:
- `ProviderKind`: `'netease163' | 'netease126' | 'yeah' | 'qq' | 'gmail' | 'outlook' | 'custom'`
- `TlsMode`: `'implicit_tls' | 'starttls'`
- `AuthKind`: `'password' | 'oauth2'`
- `RouteMode`: `'direct' | 'proxy' | 'vps_ssh_tunnel' | 'auto_overseas'`
- `NetworkProfileKind`: `'socks5' | 'http' | 'ssh_tunnel'`
- `SshAuthKind`: `'password' | 'private_key'`
- `FolderRole`: `'inbox' | 'sent' | 'drafts' | 'trash' | 'spam' | 'archive' | 'starred' | 'custom'`
- `EffectiveRouteKind`: `'direct' | 'primary_proxy' | 'fallback_vps_proxy' | 'fallback_vps_ssh' | 'configured_vps_ssh'`
- `AccountDto`, `AccountInput`, `ProviderPresetDto`, `NetworkProfileDto`, `NetworkProfileInput`
- `FolderDto`, `MessageSummaryDto`, `MessageDetailDto`, `AttachmentDto`, `InlineImageDto`, `EmailAddress`
- `SearchQuery`, `PagedMessages`, `DraftDto`, `SendMailInput`, `ConnectionTestResult`, `ActiveRouteInfo`, `AppSettings`

### 6.2 Tauri Commands (`invoke`)

```rust
// Accounts & Auth
#[tauri::command] fn list_provider_presets() -> Vec<ProviderPresetDto>;
#[tauri::command] async fn list_accounts() -> Result<Vec<AccountDto>, String>;
#[tauri::command] async fn upsert_account(input: AccountInput) -> Result<AccountDto, String>;
#[tauri::command] async fn delete_account(account_id: String) -> Result<(), String>;
#[tauri::command] async fn start_oauth_login(account_id: String) -> Result<AccountDto, String>;
#[tauri::command] async fn test_account_connection(account_id: String) -> Result<ConnectionTestResult, String>;

// Network Profiles & VPS Failover
#[tauri::command] async fn list_network_profiles() -> Result<Vec<NetworkProfileDto>, String>;
#[tauri::command] async fn upsert_network_profile(input: NetworkProfileInput) -> Result<NetworkProfileDto, String>;
#[tauri::command] async fn delete_network_profile(profile_id: String) -> Result<(), String>;
#[tauri::command] async fn test_network_profile(profile_id: String) -> Result<ConnectionTestResult, String>;
#[tauri::command] async fn accept_ssh_host_key(profile_id: String, fingerprint: String) -> Result<(), String>;
#[tauri::command] async fn get_route_statuses() -> Result<Vec<ActiveRouteInfo>, String>;
#[tauri::command] async fn reprobe_routes(account_id: Option<String>) -> Result<Vec<ActiveRouteInfo>, String>;

// Folders & Messages
#[tauri::command] async fn list_folders(account_id: String) -> Result<Vec<FolderDto>, String>;
#[tauri::command] async fn list_messages(query: SearchQuery) -> Result<PagedMessages, String>;
#[tauri::command] async fn get_message_detail(message_id: String, force_refetch: bool) -> Result<MessageDetailDto, String>;
#[tauri::command] async fn load_older_messages(folder_id: String, batch_size: Option<u32>) -> Result<u32, String>;
#[tauri::command] async fn set_message_flags(message_ids: Vec<String>, seen: Option<bool>, flagged: Option<bool>) -> Result<(), String>;
#[tauri::command] async fn move_messages(message_ids: Vec<String>, target_folder_id: String) -> Result<(), String>;
#[tauri::command] async fn delete_messages(message_ids: Vec<String>, permanent: bool) -> Result<(), String>;
#[tauri::command] async fn download_attachment(attachment_id: String) -> Result<String, String>; // returns local path
#[tauri::command] async fn get_unread_summary() -> Result<UnreadSummaryDto, String>;

// Compose & Drafts
#[tauri::command] async fn send_mail(input: SendMailInput) -> Result<(), String>;
#[tauri::command] async fn list_drafts(account_id: Option<String>) -> Result<Vec<DraftDto>, String>;
#[tauri::command] async fn save_draft(draft: DraftDto) -> Result<DraftDto, String>;
#[tauri::command] async fn delete_draft(draft_id: String) -> Result<(), String>;

// Sync & Settings
#[tauri::command] async fn trigger_sync(account_id: Option<String>) -> Result<(), String>;
#[tauri::command] async fn get_settings() -> Result<AppSettings, String>;
#[tauri::command] async fn update_settings(settings: AppSettings) -> Result<AppSettings, String>;
#[tauri::command] async fn quit_app() -> Result<(), String>;
```

### 6.3 Tauri Events (Backend → Frontend, emitted only if `main` window exists)

| Event Name | Payload | Trigger |
|------------|---------|---------|
| `mail:new` | `{ accountId, folderId, count, latestSubject, latestFrom }` | New email synced (also fires native notification if window closed or unfocused) |
| `mail:updated` | `{ accountId, folderId }` | Flags/moves/deletes/sync changed folder list |
| `sync:status` | `{ accountId, state: 'idle' \| 'syncing' \| 'backoff' \| 'error', message? }` | Sync worker transitions |
| `route:changed` | `ActiveRouteInfo` | Route switched or VPS failover activated/recovered |
| `auth:expired` | `{ accountId, email, reason }` | OAuth2 refresh failed or auth code rejected |
| `ssh:host_key_prompt` | `{ profileId, host, port, fingerprint, expectedFingerprint? }` | First-time TOFU or changed VPS host key |

### 6.4 Destroy-WebView-on-Close Tray Lifecycle (Critical!)

1. **Window config (`tauri.conf.json`)**: Main window label `"main"`, `width: 1280`, `height: 820`, `minWidth: 960`, `minHeight: 620`, `title: "MailDock"`.
2. **Close interception (`window.rs`)**:
   - Attach `.on_window_event(|window, event| { ... })` on the `"main"` window (both initial and recreated instances!).
   - On `WindowEvent::CloseRequested { api, .. }`:
     - If `settings.close_to_tray && !state.exit_requested.load(Ordering::SeqCst)`:
       - Call `api.prevent_close()`.
       - Call `let _ = window.destroy();` — **destroys WebView2 completely**! Memory drops from ~130–180 MB down to ~15–25 MB.
3. **Prevent Tauri auto-exit when zero windows exist (CRITICAL Tauri v2 gotcha)**:
   - Use `.build(tauri::generate_context!()).expect(...).run(|app_handle, event| { ... })`.
   - On `RunEvent::ExitRequested { api, .. }`:
     - If `!state.exit_requested.load(Ordering::SeqCst)`: call `api.prevent_exit()`.
4. **Recreate window on tray click / single-instance relaunch**:
   - Check `if let Some(w) = app.get_webview_window("main") { w.unminimize(); w.show(); w.set_focus(); } else { WebviewWindowBuilder::from_config(app, &main_config)?.build()?; }` and re-attach `on_window_event` close handler!
   - On recreate, frontend hydrates all state freshly from SQLite via IPC (`list_accounts`, `list_messages`, `get_route_statuses`, `get_settings`) — zero stale JS memory needed.
5. **Tray menu (Chinese)**:
   - `打开 MailDock` (recreate/focus)
   - `立即同步所有邮箱`
   - `---`
   - `退出` (sets `exit_requested = true`, shuts down `SshTunnelManager` & `SyncEngine`, calls `app.exit(0)`)
   - Left-click on tray icon calls `create_or_focus_main_window`.
   - Update tray tooltip with unread count (`MailDock — 3 封未读`).
6. **HTML Rendering Privacy & Security (`src/services/sanitize.ts`)**:
   - Step 1: Parse HTML with `DOMPurify.sanitize(html, { WHOLE_DOCUMENT: false, FORBID_TAGS: ['script','iframe','object','embed','form','input','button','textarea','select','meta','base','link'], FORBID_ATTR: ['onerror','onload','onclick','onmouseover','srcdoc'] })`.
   - Step 2: Replace `cid:<id>` attributes using `inlineImages` map (already MIME-allowlisted on Rust side).
   - Step 3: Build strict CSP `<meta http-equiv="Content-Security-Policy" content="...">`:
     - **Blocked (default)**: `default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:;`
     - **User clicked "加载远程图片"**: `default-src 'none'; img-src data: https: http:; style-src 'unsafe-inline'; font-src data:;`
   - Step 4: Render inside `<iframe sandbox="allow-popups allow-popups-to-escape-sandbox" referrerPolicy="no-referrer" srcDoc={wrappedDoc} />` (links carry `target="_blank" rel="noopener noreferrer"`).

---

## 7. Parallelizable Work Packages (Task Directives for Neon)

### Execution Order

```mermaid
flowchart LR
    WP1["WP1: Workspace + Core DB/Keyring/Net + SSH Failover"] --> WP2["WP2: Providers + OAuth2 + MIME + IMAP/SMTP + SyncEngine"]
    WP4["WP4: React/TS/Vite 3-Pane Chinese UI"] --> WP3["WP3: Tauri v2 Shell + Tray Destroy/Recreate + IPC Wiring"]
    WP2 --> WP3
```

- **Phase 1 (Parallel — zero file overlap)**: Dispatch **WP1** and **WP4** simultaneously.
- **Phase 2**: Dispatch **WP2** once WP1 compiles & passes tests.
- **Phase 3**: Dispatch **WP3** once WP2 and WP4 are ready (integrates `maildock-core` + `dist/`).

---

### WP1 — Workspace Scaffold, Core Storage, Keyring & Network/VPS Failover
- **Owned files (exclusive)**:
  - `Cargo.toml`
  - `crates/maildock-core/Cargo.toml`
  - `crates/maildock-core/src/{lib.rs,error.rs,models.rs,secret.rs}`
  - `crates/maildock-core/src/db/**`
  - `crates/maildock-core/src/net/**`
- **Do NOT touch**: `src/**`, `package.json`, `src-tauri/**`.
- **Deliverables**:
  1. Workspace compiles cleanly on `x86_64-pc-windows-msvc` with zero `openssl-sys`, `native-tls`, or `aws-lc-sys` in `cargo tree`.
  2. Full SQLite schema v1 + migrations + repositories (`accounts_repo`, `messages_repo`, `search_repo`, `network_repo`).
  3. `search_repo` implements FTS5 `trigram` for ≥3-char tokens AND safe parameterized `LIKE` fallback for <3-char CJK queries (e.g., `"报销"`).
  4. `SecretString` (redacted `Debug`, `ZeroizeOnDrop`) + `KeyringStore` trait (`WindowsKeyringStore` using `keyring` + `InMemoryKeyringStore` for unit tests).
  5. `TransportRouter` with `Direct`, `Proxy` (SOCKS5h + HTTP CONNECT), `VpsSshTunnel` (`russh` + `ring`, TOFU host-key check, local `127.0.0.1:0` SOCKS5h server), and `AutoOverseas` failover (fast-fail primary → fallback VPS, 90s TTL cache, route change event callback).
  6. `net::tls` shared `rustls` config (`ring` + `webpki-roots`).
- **Acceptance criteria & tests**:
  - `cargo test -p maildock-core` passes:
    - Schema migration idempotency + foreign-key cascade delete.
    - FTS5 trigram search (`"测试项目"`) AND short CJK LIKE fallback (`"报销"`) AND malicious FTS syntax (`"foo:bar OR (a"`).
    - Local mock SOCKS5/HTTP proxy dialer test + **AutoOverseas failover test** (unreachable primary port → succeeds via mock fallback proxy → reports `is_failover: true` → resets cache on `reset_route_cache`).
    - SSH host-key TOFU mismatch test (fails closed).
    - `SecretString` `Debug` output never contains secret material.
  - `cargo tree -p maildock-core -i openssl-sys` and `-i native-tls` and `-i aws-lc-sys` return empty / not found.

---

### WP2 — Providers, OAuth2 PKCE, MIME/CJK Engine, IMAP/SMTP & SyncEngine
- **Depends on**: WP1 merged and passing.
- **Owned files (exclusive)**:
  - `crates/maildock-core/src/providers/**`
  - `crates/maildock-core/src/oauth/**`
  - `crates/maildock-core/src/mime/**`
  - `crates/maildock-core/src/protocol/**`
  - `crates/maildock-core/src/sync/**`
  - Small additive re-export edits to `crates/maildock-core/src/lib.rs` (only module lines).
- **Do NOT touch**: `src/**`, `src-tauri/**`, `db/**`, `net/**` (unless proposing a tiny bugfix).
- **Deliverables**:
  1. Provider presets (`netease163`, `netease126`, `yeah`, `qq`, `gmail`, `outlook`, `custom`).
  2. OAuth2 PKCE engine + loopback `127.0.0.1:0` callback listener + token refresh mutex + `TransportRouter::build_http_client` usage.
  3. MIME parser (`mail-parser` + GB18030 superset fix for GBK/GB2312 + Big5 + RFC 2047) + CID inline image extractor (strict allowlist excluding `image/svg+xml`, bounded `data:` URLs) + `has_remote_images` detector + safe attachment filename sanitizer + outgoing RFC 5322 `mail-builder`.
  4. IMAP wrapper (`async-imap`): `LOGIN`, `XOAUTH2`, mandatory RFC 2971 `ID` command after login for `requires_imap_id`, modified UTF-7 folder decode, `BODY.PEEK[]` fetch, `IDLE` (24-min refresh), flag updates, move/delete, on-demand attachment fetch.
  5. SMTP wrapper (`lettre` + custom stream from `TransportRouter`): implicit TLS (465) and `STARTTLS` (587, Outlook), `XOAUTH2` and `PLAIN`/`LOGIN`.
  6. `SyncEngine`: per-account worker, sliding window (200 msgs / 90 days), `UIDVALIDITY` reset, load-older cursor, IDLE + polling fallback with exponential backoff, `CoreEvent` broadcast channel.
- **Acceptance criteria & tests**:
  - `cargo test -p maildock-core` passes:
    - MIME decoding fixtures: GBK, GB18030, GB2312, Big5, RFC 2047 mixed-charset subject, `cid:` inline PNG (allowed) vs `cid:` SVG (blocked/ignored), remote tracking pixel detection.
    - Attachment filename traversal sanitization (`..\..\evil.exe` → `evil.exe`).
    - PKCE S256 challenge matches RFC 7636 test vector; loopback CSRF `state` mismatch rejected.
    - Sliding-window UID calculation unit tests (`has_more_older`, `load_older`, `UIDVALIDITY` reset).
    - RFC 2971 `ID` command emitted before `SELECT` when `requires_imap_id = true` (mock TCP IMAP server test).
    - Modified UTF-7 folder name decoding test.

---

### WP3 — Tauri v2 Shell, Destroy-WebView Tray Lifecycle & IPC Wiring
- **Depends on**: WP2 + WP4 ready.
- **Owned files (exclusive)**:
  - `src-tauri/**`
- **Do NOT touch**: `crates/maildock-core/**` (except reporting bugs), `src/**`.
- **Deliverables**:
  1. `src-tauri/Cargo.toml`, `tauri.conf.json`, `capabilities/default.json`, `icons/`, `build.rs`.
  2. `AppState` initializing SQLite in `%APPDATA%\MailDock\maildock.db`, `WindowsKeyringStore`, `TransportRouter`, and `SyncEngine`.
  3. All Tauri commands matching §6.2 + event bridge (§6.3) forwarding `CoreEvent` to window (when alive) AND firing native Windows toast notifications (`tauri-plugin-notification`) on `NewMail`.
  4. **Destroy-WebView-on-Close** lifecycle (§6.4): `WindowEvent::CloseRequested` destroys `"main"`, `RunEvent::ExitRequested` calls `api.prevent_exit()` unless `exit_requested == true`, tray left-click / menu recreates `"main"` with close handler re-attached, single-instance focuses/recreates window, autostart plugin wired.
  5. Tray tooltip displays live unread count.
- **Acceptance criteria & tests**:
  - `cargo check --workspace` and `npm.cmd run build` pass.
  - `cargo tauri build` (or dev run) starts cleanly on Windows:
    - Closing window destroys WebView2 process in Task Manager while tray stays responsive and background sync continues.
    - Clicking tray icon cleanly recreates the window with fresh state from SQLite.
    - Clicking tray "退出" cleanly shuts down SSH tunnel, sync tasks, and exits process.

---

### WP4 — React/TypeScript/Vite 3-Pane Chinese UI (Parallel with WP1)
- **Owned files (exclusive)**:
  - `package.json`, `package-lock.json`, `tsconfig.json`, `vite.config.ts`, `index.html`
  - `src/**`
- **Do NOT touch**: `Cargo.toml`, `crates/**`, `src-tauri/**`.
- **Deliverables**:
  1. `src/types/ipc.ts` matching §6.1–§6.3 **100% exactly**.
  2. `src/services/api.ts` with typed `invoke` / `listen` wrappers AND a clean fallback mock mode when `window.__TAURI_INTERNALS__` is absent (so UI can be visually verified with `vite dev` before WP3 finishes).
  3. `src/services/sanitize.ts` implementing DOMPurify + CID `data:` URL replacement + strict CSP injection (remote images blocked by default, enabled per-message on click).
  4. Modern 3-pane Chinese UI (Light / Dark / System themes):
     - **Sidebar**: Unified Inbox (统一收件箱), per-account collapsible folder tree with unread badges, active route indicator pill (`直连` / `Clash 代理` / `VPS SSH 隧道`), Settings & Compose buttons.
     - **MessageList**: FTS search bar (instant debounce), filter chips (`全部` / `未读` / `含附件`), virtualized list (`@tanstack/react-virtual`), "加载更早邮件" button.
     - **MessageReader**: Sender/recipients/date/subject, privacy banner ("已阻止远程图片以保护隐私 — 加载远程图片"), sandboxed `<iframe>`, attachment chips with one-click download/open, Reply / Reply All / Forward / Star / Read / Delete actions.
     - **ComposeModal**: Account selector, To/Cc/Bcc, subject, rich HTML editor, attachment picker, auto-save draft, Send.
     - **SettingsModal**:
       - Accounts management + `AccountWizard` (163/QQ/Gmail/Outlook/Custom presets, auth-code tips, OAuth2 Client ID input + **detailed Chinese setup guide** for Google Cloud & Azure AD loopback PKCE).
       - Network & VPS Failover profiles (`Direct`, `Proxy`, `VpsSshTunnel`, `AutoOverseas`), SSH key file picker, TOFU host-key confirmation modal, active route indicator + one-click "测试连接" / "重新检测".
       - General settings (theme, poll interval, close-to-tray toggle, autostart).
- **Acceptance criteria & tests**:
  - `npm.cmd run build` and `npx tsc --noEmit` pass with zero errors.
  - Sanitization unit check (can use Vitest or node test script): `<script>`, `onerror=`, `javascript:`, `<iframe>`, and blocked `https://tracker/pixel.png` under default CSP are all neutralized; `cid:` inline PNG renders properly.
  - Zero TypeScript `any` leaks across `src/types/ipc.ts` and `src/services/api.ts`.

---

## 8. Security & Review Checklist (Helium Audit Gate)

Before v1 sign-off, Helium will audit every WP against:
- [ ] Zero `openssl-sys`, `native-tls`, `aws-lc-sys` in `Cargo.lock`.
- [ ] Zero `danger_accept_invalid_certs` or skipped SSH host-key verification.
- [ ] Zero plaintext secrets in SQLite, logs, `Debug` output, or frontend `localStorage`.
- [ ] All SQL uses bound parameters; FTS5 escapes quotes; `LIKE` escapes `%`, `_`, `\`.
- [ ] Attachment filenames sanitized against path traversal before disk write.
- [ ] Sandboxed `<iframe>` omits `allow-scripts` and `allow-same-origin`; CSP blocks remote images by default; `image/svg+xml` excluded from inline CID `data:` URLs.
- [ ] `RunEvent::ExitRequested` prevented when `close_to_tray` destroys the last window.
- [ ] `AutoOverseas` fails over cleanly when local Clash (`127.0.0.1:7890`) is stopped, covering IMAP, SMTP, **and** OAuth2 HTTP calls.
