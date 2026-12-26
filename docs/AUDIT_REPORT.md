# MailDock Strict Code, Security & Integration Audit Report

> **Auditor**: Helium (Lead Architect & Strict Code Reviewer)  
> **Scope**: `crates/maildock-core/**`, `src-tauri/**`, `src/**`, `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`, `Cargo.toml`  
> **Baseline Verified**: `cargo tree` confirms **zero** `openssl-sys`, **zero** `native-tls`, **zero** `aws-lc-sys`! Pure-Rust `rustls` + `ring` + `russh` (`ring`) + `rusqlite` (`bundled`) verified.  
> **Verdict**: **`CHANGES_REQUESTED`** (3 × P0 Critical, 7 × P1 High, 5 × P2 Minor)

---

## Executive Summary

Overall engineering quality is high — IPC/DTO field parity via `src-tauri/src/ipc.rs` is clean (all 28 commands and 6 events match verbatim), `SecretString` redaction & Windows Credential Manager integration are solid, SQLite FTS5 `trigram` + escaped `<3`-char CJK `LIKE` fallback works cleanly, RFC 2971 IMAP `ID` ordering for 163/126/Yeah is verified by mock server test, Outlook SMTP `STARTTLS` (587) checks buffer emptiness against injection, SSH TOFU fails closed on mismatch, and `tray.png` is compile-time embedded (`include_bytes!`).

However, the audit uncovered **3 P0 Critical** issues and **7 P1 High** issues that must be fixed before v1 release sign-off.

---

## P0 — Critical Findings

### P0-1: Unsanitized Untrusted Email HTML & Addresses Injected into `ComposeModal` `innerHTML` (Stored/Reflected XSS + Remote Tracker Leak)
- **Locations**:
  - [useMailStore.ts](../src/store/useMailStore.ts#L154-L155)
  - [ComposeModal.tsx](../src/components/ComposeModal.tsx#L58)
- **Root Cause**:
  When clicking **Reply / Reply All / Forward**, `buildReplyDraft()` interpolates raw, unsanitized `source.bodyHtml`, unescaped `source.fromName`, unescaped `source.fromAddr`, and unescaped `source.bodyText` directly into `quotedBody`:
  ```ts
  const quotedBody = `<br/><br/><blockquote><p>在 ...，${source.fromName || source.fromAddr} &lt;${source.fromAddr}&gt; 写道：</p>${source.bodyHtml || `<pre>${source.bodyText ?? ''}</pre>`}</blockquote>`;
  ```
  `ComposeModal.tsx` then assigns that directly into the privileged main WebView2 DOM:
  ```ts
  editorRef.current.innerHTML = composeDraft.bodyHtml;
  ```
  This executes inside the main Tauri window (outside the sandboxed iframe). Even though Tauri's outer CSP blocks inline scripts, this is a **critical trust-boundary violation**:
  1. It risks XSS / DOM clobbering / UI redressing inside the privileged IPC-capable window.
  2. Once P0-2 enables `img-src https: http:` in the outer CSP for the reader, remote tracking pixels in `source.bodyHtml` will **immediately leak the user's IP/timestamp** the moment they click Reply/Forward!
- **Fix Directive**:
  1. In `useMailStore.ts` `buildReplyDraft()`, HTML-escape `fromName`, `fromAddr`, and `bodyText`, and pass `source.bodyHtml` through `sanitizeEmailHtml(source.bodyHtml, source.inlineImages ?? [], false).sanitizedBodyHtml` (strictly blocking remote images, `<script>`, `on*`, `<iframe>`, `<form>`, and SVGs).
  2. In `ComposeModal.tsx`, sanitize `composeDraft.bodyHtml` through DOMPurify (same strict `FORBID_TAGS`/`FORBID_ATTR` + remote-image stripping) before setting `editorRef.current.innerHTML`.

### P0-2: Outer Tauri CSP Blocks "加载远程图片" Inside `<iframe srcDoc>`
- **Location**: [tauri.conf.json](../src-tauri/tauri.conf.json#L24)
- **Current CSP**:
  ```json
  "csp": "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; frame-src 'self' data: blob: about:; connect-src 'self' ipc: http://ipc.localhost"
  ```
- **Root Cause**:
  Per W3C CSP Level 3, `<iframe srcdoc="...">` **inherits the parent document's CSP list** and intersects it with the iframe's own `<meta http-equiv="Content-Security-Policy">`. Because the outer CSP restricts `img-src` to `'self' data: blob:` (no `https:` / `http:`), even when the user explicitly clicks **"加载远程图片"** and the inner meta CSP relaxes to `img-src data: https: http:;`, WebView2 **still blocks all remote images**.
- **Fix Directive**:
  Change `img-src` in `src-tauri/tauri.conf.json` to:
  ```json
  "csp": "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https: http:; font-src 'self' data:; frame-src 'self' data: blob: about:; connect-src 'self' ipc: http://ipc.localhost"
  ```
  The outer React shell never renders untrusted email HTML (after P0-1 is fixed), and the inner `<iframe srcdoc>` `<meta>` CSP enforces `default-src 'none'; img-src data:; ...` by default so remote tracking images remain 100% blocked unless the user clicks "加载远程图片" for that specific message.

### P0-3: Synchronous `window.destroy()` Inside `CloseRequested` Risks WebView2 Deadlock/Panic on Windows
- **Location**: [window.rs](../src-tauri/src/window.rs#L31-L36)
- **Root Cause**:
  `WindowEvent::CloseRequested` fires synchronously inside the Win32 `WM_CLOSE` handler on the main thread. Calling `win_clone.destroy()` directly inside that synchronous callback on Windows WebView2 (`tao`/`wry`) can cause re-entrant teardown deadlocks, hangs, or panics.
- **Fix Directive**:
  Defer destruction cleanly out of the `WM_CLOSE` frame using `tauri::async_runtime::spawn`:
  ```rust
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
  ```

---

## P1 — High Severity Findings

### P1-1: Switching Account `auth_kind` (`password` ↔ `oauth2`) Leaves Stale `secret_ref`
- **Locations**:
  - [accounts_repo.rs](../crates/maildock-core/src/db/accounts_repo.rs#L202-L203)
  - [accounts.rs](../src-tauri/src/commands/accounts.rs#L38-L55)
  - [oauth/mod.rs](../crates/maildock-core/src/oauth/mod.rs#L169-L183)
- **Root Cause**:
  If a Gmail account is first configured with an App Password (`secret_ref = "account:{id}:imap_secret"`) and later edited to switch to `OAuth2` (or vice versa without entering a new password), `upsert_account` preserves `existing.secret_ref`. `OAuthManager::load_token` then reads the plaintext password string and fails permanently with `"已保存的 OAuth2 凭证格式无效"`, instead of treating the account as needing OAuth2 login.
- **Fix Directive**:
  In `upsert_account` (or `commands/accounts.rs`), when `existing.auth_kind != input.auth_kind` and no new `secret_ref` is supplied, reset `effective_secret_ref = None` (and delete/clear the obsolete key in `KeyringStore` if appropriate — or use separate fixed keyring keys per auth kind in `resolve_imap_auth` / `OAuthManager::token_keyring_key`).

### P1-2: `sync_window_days` (Default 90 Days) Is Never Enforced During Initial Sync
- **Location**: [sync/mod.rs](../crates/maildock-core/src/sync/mod.rs#L703)
- **Root Cause**:
  `account.sync_window_days` is stored in SQLite and exposed in `SettingsModal`, yet `sync_folder_with_session` unconditionally runs `session.search_uids("ALL")` and ignores `sync_window_days`. Also `sync_window_count` / `sync_window_days` in `SettingsModal` (`General` tab) only affect app defaults rather than existing accounts.
- **Fix Directive**:
  On initial sync (`is_initial == true`), compute the cutoff date `Utc::now() - Duration::days(sync_window_days)` and issue `UID SEARCH SINCE <DD-Mon-YYYY>` (ASCII English month names per RFC 3501), intersected with `sync_window_count` (falling back to `ALL` if the server rejects `SINCE` or returns 0 UIDs? Wait: if 0 UIDs are within 90 days, falling back to `compute_initial_window(&all_uids, window_count)` or keeping `has_more_older = true` so "加载更早邮件" works is even better). Keep `search_uids("ALL")` for `load_older_messages` so older history remains reachable.

### P1-3: `triggerSync` Shows "邮箱同步已完成" Immediately Before Sync Runs
- **Locations**:
  - [commands/sync.rs](../src-tauri/src/commands/sync.rs#L6-L11)
  - [useMailStore.ts](../src/store/useMailStore.ts#L376-L386)
- **Root Cause**:
  `trigger_sync` only bumps the `watch` channel (`wake_tx`) and returns `Ok(())` in <1 ms, while the frontend immediately reloads SQLite and displays `"邮箱同步已完成"`.
- **Fix Directive**:
  Update the toast in `useMailStore.ts` to `"已触发后台同步…"` (info tone), relying on the existing `sync:status` and `mail:updated` events to reflect actual completion.

### P1-4: Reply `References` Header Omits Parent `Message-ID`
- **Location**: [ComposeModal.tsx](../src/components/ComposeModal.tsx#L167-L168)
- **Root Cause**:
  ```ts
  references: composeContextMessage?.referencesHeader ?? composeContextMessage?.messageIdHeader ?? null,
  ```
  When replying to a message that already has `References: <A>` and `Message-ID: <B>`, RFC 5322 requires the reply to set `References: <A> <B>`. Dropping `<B>` breaks conversation threading in Gmail/Outlook/Apple Mail.
- **Fix Directive**:
  Build `references` by appending `composeContextMessage.messageIdHeader` to `composeContextMessage.referencesHeader` (if not already present).

### P1-5: `<a target="_blank">` Inside Sandboxed `<iframe>` Opens Unmanaged WebView2 Popup Window on Windows
- **Locations**:
  - [MessageReader.tsx](../src/components/MessageReader.tsx#L291)
  - [window.rs](../src-tauri/src/window.rs#L67)
- **Root Cause**:
  With `sandbox="allow-popups allow-popups-to-escape-sandbox"`, clicking an email link opens a raw secondary WebView2 popup window on Windows rather than the user's default browser.
- **Fix Directive**:
  Attach `.on_new_window(|url, _features| ...)` on the `WebviewWindowBuilder` (for recreated windows — or intercept links via `tauri_plugin_opener` for `http`/`https`/`mailto` schemes only, rejecting `javascript:`/`file:`/`data:`) and return `NewWindowResponse::Deny`.

### P1-6: `loadOlderInCurrentView` Reloads With Hardcoded `limit: 200` — Newly Loaded Older Emails Are Invisible
- **Location**: [useMailStore.ts](../src/store/useMailStore.ts#L127)
- **Root Cause**:
  `computeQuery` hardcodes `limit: 200`. After clicking **"加载更早邮件"** (which fetches +100 older messages into SQLite, e.g., 300 total), `refreshMessages()` still queries only the newest 200 rows.
- **Fix Directive**:
  Add `listLimit: number` (default `200`) to `MailStoreState`, reset to `200` when switching folder/filter/search, and increment `listLimit` by `loaded` (capped at e.g. `2000`) when `loadOlderInCurrentView` succeeds.

### P1-7: `reprobe_routes` Silently Swallows `SshHostKeyUntrusted` / `SshHostKeyMismatch`
- **Location**: [commands/network.rs](../src-tauri/src/commands/network.rs#L179-L185)
- **Root Cause**:
  When clicking "重新检测路由", `reprobe_routes` logs any `connect_stream` error at `debug!` and swallows SSH TOFU errors instead of emitting `ssh:host_key_prompt` to the UI.
- **Fix Directive**:
  Match `CoreError::SshHostKeyUntrusted` / `CoreError::SshHostKeyMismatch` in `reprobe_routes` and emit `EVENT_SSH_HOST_KEY_PROMPT` via `emit_to_main_if_alive`.

---

## P2 — Minor / Polish Findings

1. **`search_repo.rs:138-150` — `hasMoreOlderOnServer` always `false` in Unified Inbox**:
   When `unified_inbox == true` and `folder_id` is `None`, query `EXISTS (SELECT 1 FROM sync_state s INNER JOIN folders f ON f.id = s.folder_id WHERE f.role = 'inbox' AND s.has_more_older = 1)` so "加载更早邮件" works in Unified Inbox too.
2. **`mime/cid.rs:41-46` — `normalize_cid` unmatched bracket edge case**:
   If `raw` is `"<foo@bar"` (unclosed `<`), `.strip_suffix('>')` returns `None` and `.unwrap_or(trimmed)` restores `"<foo@bar"`. Replace with `trimmed.trim_matches(|c| c == '<' || c == '>').trim()`.
3. **`net/ssh_tunnel.rs:344-346` & `handle_socks5h_client:514-565` — Async hygiene**:
   - Wrap synchronous `load_secret_key(...)` in `tokio::task::spawn_blocking`.
   - Add bounded timeouts (e.g., 15s) to `handle_socks5h_client` header reads and `channel_open_direct_tcpip`, plus explicit `stream.flush().await?` after greeting & CONNECT replies.
4. **`sync/mod.rs:1165` (`persist_parsed_attachments`) & `commands/accounts.rs:70` (`delete_account`) — Cache persistence & cleanup**:
   - `replace_message_attachments` drops previously downloaded non-inline attachment `local_path` and UUIDs on `force_refetch`; preserve `local_path`/`downloaded_at` keyed by `(part_id, filename)`.
   - `delete_account` removes SQLite & keyring entries, but should also best-effort remove `%APPDATA%\MailDock\cache\att\{account_id}` and `inline\{account_id}` on disk.
5. **`MessageReader.tsx:48` — `plainTextFallback` persists across message selection**:
   Reset `setPlainTextFallback(false)` when `activeMessage?.id` changes.

*(Also minor note: `src-tauri/src/ipc.rs` preserves `desktop_notifications` without exposing a UI toggle in `SettingsModal` yet; `protocol/imap.rs:260` uses `format!("{c:?}")` for capability matching — acceptable for v1.)*

---

## Integration Parity Matrix (Verified)

| Layer | Status | Notes |
|-------|--------|-------|
| Rust Dependency Tree (`openssl-sys` / `native-tls` / `aws-lc-sys`) | **PASS** | None present; pure-Rust `rustls` + `ring` + `russh (ring)` + `rusqlite (bundled)` |
| 28 Tauri IPC Commands & Arg Names | **PASS** | 100% camelCase parity across `commands/*.rs`, `ipc.rs`, `types/ipc.ts`, `api.ts` |
| 6 Tauri Event Payloads | **PASS** | `mail:new`, `mail:updated`, `sync:status`, `route:changed`, `auth:expired`, `ssh:host_key_prompt` |
| SQLite FTS5 `trigram` + `<3`-char CJK `LIKE` Fallback | **PASS** | Parameterized, quotes & `%`/`_`/`\` properly escaped |
| RFC 2971 IMAP `ID` (163/126/Yeah) | **PASS** | Sent immediately after `LOGIN` and before `SELECT` |
| Outlook SMTP `STARTTLS` (587) | **PASS** | Plaintext buffer emptiness asserted before TLS upgrade |
| OAuth2 PKCE + Loopback + Refresh Mutex | **PASS** | RFC 7636 S256, constant-time CSRF check, `TransportRouter` HTTP |
| GBK / GB18030 / GB2312 / Big5 / RFC 2047 | **PASS** | GB18030 superset + HTML `<meta charset>` fallback |
| CID Inline Images & SVG Rejection | **PASS** | Strict raster allowlist (`image/svg+xml` rejected), 5 MB/15 MB caps |
| Attachment Filename Path Traversal | **PASS** | Strips `..`, `/`, `\`, controls, Windows reserved device names |
| Credential Storage & `Debug` Redaction | **PASS** | Keyring-only secrets, `SecretString` zeroize + `[REDACTED]` |
| SSH TOFU Verification | **PASS** | Fails closed on mismatch, prompts on first connect |
| Tray Icon Loading (Dev & Release) | **PASS** | Compile-time `include_bytes!("../icons/tray.png")` |
| `RunEvent::ExitRequested` Guard | **PASS** | Keeps process alive when `exit_requested == false` |
| Outer CSP + `srcdoc` Remote Images | **FAIL (P0-2)** | Outer `img-src` blocks user-requested remote images |
| `ComposeModal` Reply HTML Sanitization | **FAIL (P0-1)** | Raw untrusted HTML assigned to privileged `innerHTML` |
| Deferred `window.destroy()` on Windows | **FAIL (P0-3)** | Synchronous destroy inside `WM_CLOSE` callback |

---

## Neon Fix Dispatch Summary

Please fix **P0-1, P0-2, P0-3, P1-1 through P1-7**, and optionally P2-1/P2-2/P2-5 in one focused pass, add regression unit tests for:
1. `sanitize.ts`: reply quote builder escapes sender/bodyText and strips XSS/trackers from quoted `bodyHtml`.
2. `accounts_repo.rs`: switching `auth_kind` clears stale `secret_ref` when no new credential is provided.
3. `search_repo.rs`: `has_more_older_on_server` in Unified Inbox returns `true` when any inbox has `has_more_older = 1`.
4. `mime/cid.rs`: `normalize_cid("<unclosed@id")` yields `"unclosed@id"`.

Then re-run `cargo test --workspace`, `npm.cmd run build`, and `npm.cmd test`, and notify Helium for final re-audit sign-off.

---

## Re-Audit Verdict (Final Sign-Off)

> **Re-Auditor**: Helium  
> **Reported Build/Test Status**: `cargo test --workspace` 46/46 passing (0 warnings); `npm.cmd test` 8/8 passing; `npm.cmd run build` passing.  
> **Final Verdict**: **`APPROVED`**

Every single finding from the initial audit has been inspected directly in source and verified fixed:

| ID | Severity | Verification |
|----|----------|--------------|
| P0-1 | Critical | **VERIFIED FIXED** — `buildQuotedReplyHtml()` escapes sender/date/subject/bodyText; `sanitizeHtmlForComposer()` strips scripts, SVGs, iframes, forms, styles, event handlers, and all remote URLs/CSS `url()`; `ComposeModal.tsx` runs a second defense-in-depth pass before setting `innerHTML`. |
| P0-2 | Critical | **VERIFIED FIXED** — `tauri.conf.json` outer CSP allows `img-src 'self' data: blob: https: http:;`, while inner `<iframe srcdoc>` `<meta>` CSP stays `img-src data:;` by default. |
| P0-3 | Critical | **VERIFIED FIXED** — `window.rs` defers `window.destroy()` via `tauri::async_runtime::spawn` with `exit_requested` re-check. |
| P1-1 | High | **VERIFIED FIXED** — Both `accounts_repo.rs` and `commands/accounts.rs` clear stale `secret_ref` and delete obsolete keyring entries when `auth_kind` switches (`password` ↔ `oauth2`). |
| P1-2 | High | **VERIFIED FIXED** — `sync_window_days` is enforced via RFC 3501 `format_imap_since_criteria` + `compute_initial_window_with_since` with safe fallback to `ALL` and accurate `has_more_older` cursor math. |
| P1-3 | High | **VERIFIED FIXED** — `triggerSync` tracks `pendingManualSyncAccounts`, toasts `"已触发同步，正在后台拉取..."`, and reports completion/error on actual `sync:status` transitions. |
| P1-4 | High | **VERIFIED FIXED** — `buildReplyReferences()` deduplicates and appends parent `messageIdHeader` to `referencesHeader`. |
| P1-5 | High | **VERIFIED FIXED** — `tauri.conf.json` sets `"create": false` so both initial launch and tray recreation go through `create_or_focus_main_window()`, attaching `.on_new_window()` (`http`/`https`/`mailto` allowlist -> `opener().open_url`, returns `NewWindowResponse::Deny`). |
| P1-6 | High | **VERIFIED FIXED** — `useMailStore.ts` tracks dynamic `listLimit` (default 200, increments by `loaded`, resets on folder/search/filter change). |
| P1-7 | High | **VERIFIED FIXED** — `reprobe_routes` emits `ssh:host_key_prompt` on both `SshHostKeyUntrusted` and `SshHostKeyMismatch`. |
| P2-1 | Minor | **VERIFIED FIXED** — `search_repo.rs` computes `has_more_older_on_server` via `EXISTS(...)` across enabled accounts' Inbox folders in Unified Inbox mode. |
| P2-2 | Minor | **VERIFIED FIXED** — `normalize_cid()` uses `trim_matches(\|c\| c == '<' \|\| c == '>')` before and after stripping `cid:`. |
| P2-3 | Minor | **VERIFIED FIXED** — `ssh_tunnel.rs` runs `load_secret_key` via `tokio::task::spawn_blocking`, adds 15s `SOCKS5_HANDSHAKE_TIMEOUT` on handshake & `channel_open_direct_tcpip`, and flushes greeting/reply writes. |
| P2-4 | Minor | **VERIFIED FIXED** — `persist_parsed_attachments()` preserves non-inline `id`/`local_path`/`downloaded_at` on `force_refetch`; `delete_account()` cleans up `%APPDATA%\MailDock\cache\{att,inline}\{account_id}`. |
| P2-5 | Minor | **VERIFIED FIXED** — `MessageReader.tsx` resets `plainTextFallback` to `false` when `activeMessage?.id` changes. |

MailDock v1.0 is cleared for Windows desktop runtime verification and release packaging.
