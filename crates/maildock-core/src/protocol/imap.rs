use std::fmt;
use std::time::{Duration, Instant};

use async_imap::extensions::idle::IdleResponse;
use async_imap::types::{Flag, NameAttribute};
use async_imap::{Authenticator, Client, Session};
use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use futures_util::TryStreamExt;
use tokio::sync::watch;
use tracing::{debug, warn};

use crate::error::{CoreError, CoreResult};
use crate::models::{
    AccountRecord, AccountRouteSpec, ActiveRouteInfo, FolderRole, ProviderKind, TlsMode,
};
use crate::net::tls::wrap_tls;
use crate::net::{BoxedStream, TransportRouter};
use crate::oauth::format_xoauth2_raw;
use crate::protocol::DebugStream;
use crate::secret::SecretString;

/// RFC 2971 IMAP ID command required immediately after LOGIN by 163 / 126 / yeah.net (§5.2).
pub const RFC2971_IMAP_ID_COMMAND: &str =
    r#"ID ("name" "MailDock" "version" "0.1.0" "vendor" "MailDock" "support-email" "support@maildock.local")"#;

/// RFC 2177 IDLE refresh cycle (4 minutes — stays safely under home NAT / proxy / QQ / Gmail
/// silent TCP idle drops so push notifications never stall).
pub const IMAP_IDLE_REFRESH_INTERVAL: Duration = Duration::from_secs(4 * 60);

/// Default per-command IMAP timeout so stalled sockets never hang background workers forever.
const IMAP_OP_TIMEOUT: Duration = Duration::from_secs(45);

/// IMAP authentication material with redacted `Debug`.
#[derive(Clone)]
pub enum ImapAuth {
    Password {
        username: String,
        password: SecretString,
    },
    XOAuth2 {
        email: String,
        access_token: SecretString,
    },
}

impl fmt::Debug for ImapAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { username, .. } => f
                .debug_struct("ImapAuth::Password")
                .field("username", username)
                .field("password", &"[REDACTED]")
                .finish(),
            Self::XOAuth2 { email, .. } => f
                .debug_struct("ImapAuth::XOAuth2")
                .field("email", email)
                .field("access_token", &"[REDACTED]")
                .finish(),
        }
    }
}

struct XOAuth2Authenticator {
    payload: SecretString,
}

impl Authenticator for XOAuth2Authenticator {
    type Response = Vec<u8>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        self.payload.expose_secret().as_bytes().to_vec()
    }
}

/// Discovered remote IMAP folder metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFolder {
    pub remote_name: String,
    pub display_name: String,
    pub role: FolderRole,
    pub delimiter: String,
    pub selectable: bool,
    pub sort_order: i32,
}

/// Metadata returned by `SELECT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedMailbox {
    pub uid_validity: Option<u32>,
    pub exists: u32,
    pub uid_next: Option<u32>,
    pub highest_modseq: Option<u64>,
}

/// Fetched IMAP message flags + raw bytes (full `BODY.PEEK[]` or `BODY.PEEK[HEADER]`).
#[derive(Debug, Clone)]
pub struct FetchedMessage {
    pub uid: u32,
    pub size_bytes: u64,
    pub is_seen: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
    pub raw_bytes: Vec<u8>,
    pub is_full_body: bool,
}

/// Lightweight flags snapshot for incremental flag reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedFlags {
    pub uid: u32,
    pub is_seen: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
}

/// Outcome of a single IMAP IDLE wait cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleOutcome {
    /// Server reported mailbox activity (EXISTS/EXPUNGE/FETCH).
    MailboxChanged,
    /// 24-minute cycle elapsed cleanly; caller should re-issue IDLE or sync.
    RefreshCycle,
    /// Interrupted by local cancel/sync/shutdown trigger.
    Interrupted,
}

/// High-level async IMAP client wrapping `async_imap::Session<DebugStream>`.
pub struct ImapSession {
    session: Session<DebugStream>,
    capabilities: Vec<String>,
    provider: ProviderKind,
}

impl fmt::Debug for ImapSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImapSession")
            .field("provider", &self.provider)
            .field("capabilities_count", &self.capabilities.len())
            .finish()
    }
}

impl ImapSession {
    /// Connects to the account's IMAP server through `TransportRouter`, upgrades TLS
    /// (`ImplicitTls` or `StartTls`), authenticates (`LOGIN` or `XOAUTH2`), and immediately
    /// sends RFC 2971 `ID` when `account.requires_imap_id == true`.
    pub async fn connect(
        router: &TransportRouter,
        spec: &AccountRouteSpec,
        account: &AccountRecord,
        auth: &ImapAuth,
    ) -> CoreResult<(Self, ActiveRouteInfo)> {
        let (raw_stream, route_info) = router
            .connect_stream(spec, &account.imap_host, account.imap_port)
            .await?;

        let client: Client<DebugStream> = match account.imap_tls {
            TlsMode::ImplicitTls => {
                let tls_stream = wrap_tls(raw_stream, &account.imap_host).await?;
                let mut c = Client::new(DebugStream::new(Box::new(tls_stream)));
                read_greeting(&mut c).await?;
                c
            }
            TlsMode::StartTls => {
                let mut plain = Client::new(DebugStream::new(raw_stream));
                read_greeting(&mut plain).await?;
                tokio::time::timeout(
                    IMAP_OP_TIMEOUT,
                    plain.run_command_and_check_ok("STARTTLS", None),
                )
                .await
                .map_err(|_| CoreError::Timeout("IMAP STARTTLS 协商超时".into()))?
                .map_err(|e| CoreError::Tls(format!("IMAP STARTTLS 命令被拒绝: {e}")))?;

                let plain_stream = plain.into_inner().into_inner();
                let tls_stream = wrap_tls(plain_stream, &account.imap_host).await?;
                Client::new(DebugStream::new(Box::new(tls_stream)))
            }
        };

        let imap = Self::authenticate_and_init(
            client,
            account.provider,
            account.requires_imap_id,
            auth,
        )
        .await?;

        Ok((imap, route_info))
    }

    /// Connects an already-established stream (used by mock TCP IMAP server tests).
    pub async fn connect_with_stream(
        stream: Box<dyn BoxedStream>,
        provider: ProviderKind,
        requires_imap_id: bool,
        auth: &ImapAuth,
    ) -> CoreResult<Self> {
        let mut client = Client::new(DebugStream::new(stream));
        read_greeting(&mut client).await?;
        Self::authenticate_and_init(client, provider, requires_imap_id, auth).await
    }

    async fn authenticate_and_init(
        client: Client<DebugStream>,
        provider: ProviderKind,
        requires_imap_id: bool,
        auth: &ImapAuth,
    ) -> CoreResult<Self> {
        let mut session = match auth {
            ImapAuth::Password { username, password } => tokio::time::timeout(
                IMAP_OP_TIMEOUT,
                client.login(username.trim(), password.expose_secret()),
            )
            .await
            .map_err(|_| CoreError::Timeout("IMAP LOGIN 认证超时".into()))?
            .map_err(|(e, _)| classify_imap_auth_error(e, provider))?,

            ImapAuth::XOAuth2 {
                email,
                access_token,
            } => {
                let authenticator = XOAuth2Authenticator {
                    payload: format_xoauth2_raw(email.trim(), access_token),
                };
                tokio::time::timeout(
                    IMAP_OP_TIMEOUT,
                    client.authenticate("XOAUTH2", authenticator),
                )
                .await
                .map_err(|_| CoreError::Timeout("IMAP XOAUTH2 认证超时".into()))?
                .map_err(|(e, _)| classify_imap_auth_error(e, provider))?
            }
        };

        // Mandatory RFC 2971 IMAP ID immediately after login and BEFORE LIST/SELECT (§5.2)
        if requires_imap_id {
            debug!(provider = %provider.as_str(), "发送 RFC 2971 IMAP ID 命令");
            let id_res = tokio::time::timeout(
                IMAP_OP_TIMEOUT,
                session.run_command_and_check_ok(RFC2971_IMAP_ID_COMMAND),
            )
            .await
            .map_err(|_| CoreError::Timeout("IMAP ID 命令超时".into()))?;

            if let Err(err) = id_res {
                if matches!(
                    provider,
                    ProviderKind::Netease163 | ProviderKind::Netease126 | ProviderKind::Yeah
                ) {
                    warn!(
                        provider = %provider.as_str(),
                        error = %err,
                        "网易邮箱 IMAP ID 命令返回非 OK，后续 SELECT 可能受限"
                    );
                } else {
                    warn!(
                        provider = %provider.as_str(),
                        error = %err,
                        "服务器不支持 RFC 2971 IMAP ID，继续执行"
                    );
                }
            }
        }

        let capabilities = match tokio::time::timeout(IMAP_OP_TIMEOUT, session.capabilities()).await {
            Ok(Ok(caps)) => caps
                .iter()
                .map(|c| format!("{c:?}").to_ascii_uppercase())
                .collect(),
            _ => Vec::new(),
        };

        Ok(Self {
            session,
            capabilities,
            provider,
        })
    }

    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    pub fn supports_idle(&self) -> bool {
        self.capabilities
            .iter()
            .any(|c| c == "IDLE" || c.contains("\"IDLE\""))
    }

    pub fn supports_move(&self) -> bool {
        self.capabilities
            .iter()
            .any(|c| c == "MOVE" || c.contains("\"MOVE\""))
    }

    /// Lists all remote IMAP folders, decoding modified UTF-7 names and classifying special-use roles.
    pub async fn list_folders(&mut self) -> CoreResult<Vec<RemoteFolder>> {
        let stream = tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.list(Some(""), Some("*")))
            .await
            .map_err(|_| CoreError::Timeout("IMAP LIST 获取文件夹超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("IMAP LIST 失败: {e}")))?;

        let names: Vec<_> = stream
            .try_collect()
            .await
            .map_err(|e| CoreError::Protocol(format!("读取 IMAP 文件夹列表失败: {e}")))?;

        let mut folders = Vec::with_capacity(names.len());
        for item in names {
            let remote_name = item.name().to_string();
            let delimiter = item.delimiter().unwrap_or("/").to_string();
            let attrs: Vec<String> = item
                .attributes()
                .iter()
                .map(name_attribute_to_str)
                .collect();
            let selectable = !item
                .attributes()
                .iter()
                .any(|a| matches!(a, NameAttribute::NoSelect));

            let decoded_name = decode_modified_utf7(&remote_name);
            let (role, display_name, sort_order) =
                classify_folder_role(&remote_name, &decoded_name, &attrs);

            folders.push(RemoteFolder {
                remote_name,
                display_name,
                role,
                delimiter,
                selectable,
                sort_order,
            });
        }

        // Ensure INBOX is always present if the server returned an empty list
        if folders.is_empty() {
            folders.push(RemoteFolder {
                remote_name: "INBOX".into(),
                display_name: "收件箱".into(),
                role: FolderRole::Inbox,
                delimiter: "/".into(),
                selectable: true,
                sort_order: 0,
            });
        }

        folders.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        Ok(folders)
    }

    /// Selects an IMAP mailbox and returns its `UIDVALIDITY` / `EXISTS` metadata.
    pub async fn select_folder(&mut self, remote_name: &str) -> CoreResult<SelectedMailbox> {
        let mbox = tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.select(remote_name))
            .await
            .map_err(|_| CoreError::Timeout(format!("IMAP SELECT '{remote_name}' 超时")))?
            .map_err(|e| {
                let msg = e.to_string();
                if msg.contains("Unsafe Login")
                    && matches!(
                        self.provider,
                        ProviderKind::Netease163 | ProviderKind::Netease126 | ProviderKind::Yeah
                    )
                {
                    CoreError::Auth(
                        "网易邮箱返回 Unsafe Login：请确认已在网页端开启 IMAP 服务并使用客户端授权码"
                            .into(),
                    )
                } else {
                    CoreError::Protocol(format!("IMAP SELECT '{remote_name}' 失败: {e}"))
                }
            })?;

        Ok(SelectedMailbox {
            uid_validity: mbox.uid_validity,
            exists: mbox.exists,
            uid_next: mbox.uid_next,
            highest_modseq: mbox.highest_modseq,
        })
    }

    /// Executes `UID SEARCH <criteria>` and returns sorted ascending UIDs.
    pub async fn search_uids(&mut self, criteria: &str) -> CoreResult<Vec<u32>> {
        let uid_set = tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.uid_search(criteria))
            .await
            .map_err(|_| CoreError::Timeout("IMAP UID SEARCH 超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("IMAP UID SEARCH 失败: {e}")))?;

        let mut uids: Vec<u32> = uid_set.into_iter().collect();
        uids.sort_unstable();
        Ok(uids)
    }

    /// Fetches messages for the given UIDs using `BODY.PEEK[]` (full body) or
    /// `BODY.PEEK[HEADER]` (headers only) so `\Seen` is NEVER implicitly set!
    pub async fn fetch_messages(
        &mut self,
        uids: &[u32],
        fetch_full_body: bool,
    ) -> CoreResult<Vec<FetchedMessage>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }

        // Fetch in chunks of 25 (full body) or 80 (headers) to avoid server command-length limits
        let chunk_size = if fetch_full_body { 25 } else { 80 };
        let query = if fetch_full_body {
            "(UID FLAGS RFC822.SIZE BODY.PEEK[])"
        } else {
            "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER])"
        };

        let mut results = Vec::with_capacity(uids.len());
        for chunk in uids.chunks(chunk_size) {
            let seq = format_uid_set(chunk);
            let stream = tokio::time::timeout(
                Duration::from_secs(90),
                self.session.uid_fetch(&seq, query),
            )
            .await
            .map_err(|_| CoreError::Timeout("IMAP UID FETCH 拉取邮件超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("IMAP UID FETCH 失败: {e}")))?;

            let fetches: Vec<_> = stream
                .try_collect()
                .await
                .map_err(|e| CoreError::Protocol(format!("读取 IMAP FETCH 流失败: {e}")))?;

            for fetch in fetches {
                let Some(uid) = fetch.uid else {
                    continue;
                };
                let (is_seen, is_flagged, is_answered, is_draft) = parse_flags(fetch.flags());
                let raw_bytes = if fetch_full_body {
                    fetch
                        .body()
                        .or_else(|| fetch.header())
                        .map(|b| b.to_vec())
                        .unwrap_or_default()
                } else {
                    fetch
                        .header()
                        .or_else(|| fetch.body())
                        .map(|b| b.to_vec())
                        .unwrap_or_default()
                };
                let size_bytes = fetch
                    .size
                    .map(u64::from)
                    .unwrap_or(raw_bytes.len() as u64);

                results.push(FetchedMessage {
                    uid,
                    size_bytes,
                    is_seen,
                    is_flagged,
                    is_answered,
                    is_draft,
                    raw_bytes,
                    is_full_body: fetch_full_body && !results_body_missing(&fetch),
                });
            }
        }

        Ok(results)
    }

    /// Fetches only `(UID FLAGS)` for the given UIDs to synchronize read/star/answered state.
    pub async fn fetch_flags(&mut self, uids: &[u32]) -> CoreResult<Vec<FetchedFlags>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }

        let mut out = Vec::with_capacity(uids.len());
        for chunk in uids.chunks(150) {
            let seq = format_uid_set(chunk);
            let stream = tokio::time::timeout(
                IMAP_OP_TIMEOUT,
                self.session.uid_fetch(&seq, "(UID FLAGS)"),
            )
            .await
            .map_err(|_| CoreError::Timeout("IMAP UID FETCH FLAGS 超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("IMAP FETCH FLAGS 失败: {e}")))?;

            let fetches: Vec<_> = stream
                .try_collect()
                .await
                .map_err(|e| CoreError::Protocol(format!("读取 IMAP FLAGS 失败: {e}")))?;

            for fetch in fetches {
                if let Some(uid) = fetch.uid {
                    let (is_seen, is_flagged, is_answered, is_draft) = parse_flags(fetch.flags());
                    out.push(FetchedFlags {
                        uid,
                        is_seen,
                        is_flagged,
                        is_answered,
                        is_draft,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Fetches the complete raw RFC 5322 bytes of a single message by UID using `BODY.PEEK[]`.
    pub async fn fetch_raw_body_by_uid(&mut self, uid: u32) -> CoreResult<Option<Vec<u8>>> {
        let uid_str = uid.to_string();
        let stream = tokio::time::timeout(
            Duration::from_secs(90),
            self.session.uid_fetch(&uid_str, "(UID BODY.PEEK[])"),
        )
        .await
        .map_err(|_| CoreError::Timeout("拉取完整邮件正文超时".into()))?
        .map_err(|e| CoreError::Protocol(format!("拉取邮件 UID {uid} 失败: {e}")))?;

        let fetches: Vec<_> = stream
            .try_collect()
            .await
            .map_err(|e| CoreError::Protocol(format!("读取邮件 UID {uid} 响应失败: {e}")))?;

        Ok(fetches
            .into_iter()
            .find_map(|f| f.body().map(|b| b.to_vec())))
    }

    /// Downloads raw message bytes for extracting a specific attachment/inline part on demand.
    pub async fn download_attachment_part(
        &mut self,
        uid: u32,
        _part_id: &str,
    ) -> CoreResult<Option<Vec<u8>>> {
        // Fetching full BODY.PEEK[] and parsing with our CJK-safe MIME engine guarantees
        // consistent transfer decoding (base64/quoted-printable) across all IMAP server quirks
        // (163, QQ, Gmail, Outlook).
        self.fetch_raw_body_by_uid(uid).await
    }

    /// Sets or clears `\Seen` and/or `\Flagged` flags on the given UIDs via `UID STORE`.
    pub async fn set_flags(
        &mut self,
        uids: &[u32],
        seen: Option<bool>,
        flagged: Option<bool>,
    ) -> CoreResult<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let seq = format_uid_set(uids);

        let mut add_flags = Vec::new();
        let mut rem_flags = Vec::new();
        if let Some(s) = seen {
            if s {
                add_flags.push("\\Seen");
            } else {
                rem_flags.push("\\Seen");
            }
        }
        if let Some(fl) = flagged {
            if fl {
                add_flags.push("\\Flagged");
            } else {
                rem_flags.push("\\Flagged");
            }
        }

        if !add_flags.is_empty() {
            let query = format!("+FLAGS.SILENT ({})", add_flags.join(" "));
            let stream = tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.uid_store(&seq, query))
                .await
                .map_err(|_| CoreError::Timeout("IMAP UID STORE (+FLAGS) 超时".into()))?
                .map_err(|e| CoreError::Protocol(format!("设置邮件标记失败: {e}")))?;
            let _: Vec<_> = stream
                .try_collect()
                .await
                .map_err(|e| CoreError::Protocol(format!("读取标记更新响应失败: {e}")))?;
        }

        if !rem_flags.is_empty() {
            let query = format!("-FLAGS.SILENT ({})", rem_flags.join(" "));
            let stream = tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.uid_store(&seq, query))
                .await
                .map_err(|_| CoreError::Timeout("IMAP UID STORE (-FLAGS) 超时".into()))?
                .map_err(|e| CoreError::Protocol(format!("取消邮件标记失败: {e}")))?;
            let _: Vec<_> = stream
                .try_collect()
                .await
                .map_err(|e| CoreError::Protocol(format!("读取标记更新响应失败: {e}")))?;
        }

        Ok(())
    }

    /// Moves messages to `target_remote_folder` using `UID MOVE` (RFC 6851) when advertised,
    /// falling back to `UID COPY` + `\Deleted` + `EXPUNGE`.
    pub async fn move_messages(
        &mut self,
        uids: &[u32],
        target_remote_folder: &str,
    ) -> CoreResult<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let seq = format_uid_set(uids);

        if self.supports_move() {
            let mv_res = tokio::time::timeout(
                IMAP_OP_TIMEOUT,
                self.session.uid_mv(&seq, target_remote_folder),
            )
            .await
            .map_err(|_| CoreError::Timeout("IMAP UID MOVE 超时".into()))?;
            if mv_res.is_ok() {
                return Ok(());
            }
            warn!("IMAP UID MOVE 执行失败，回退至 UID COPY + EXPUNGE");
        }

        tokio::time::timeout(
            IMAP_OP_TIMEOUT,
            self.session.uid_copy(&seq, target_remote_folder),
        )
        .await
        .map_err(|_| CoreError::Timeout("IMAP UID COPY 超时".into()))?
        .map_err(|e| CoreError::Protocol(format!("复制邮件至目标文件夹失败: {e}")))?;

        self.delete_messages(uids).await
    }

    /// Permanently deletes messages in the currently selected mailbox (`\Deleted` + `EXPUNGE`).
    pub async fn delete_messages(&mut self, uids: &[u32]) -> CoreResult<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let seq = format_uid_set(uids);

        let stream = tokio::time::timeout(
            IMAP_OP_TIMEOUT,
            self.session.uid_store(&seq, "+FLAGS.SILENT (\\Deleted)"),
        )
        .await
        .map_err(|_| CoreError::Timeout("IMAP 标记删除超时".into()))?
        .map_err(|e| CoreError::Protocol(format!("标记邮件删除失败: {e}")))?;
        let _: Vec<_> = stream
            .try_collect()
            .await
            .map_err(|e| CoreError::Protocol(format!("读取删除标记响应失败: {e}")))?;

        let exp_stream = tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.expunge())
            .await
            .map_err(|_| CoreError::Timeout("IMAP EXPUNGE 超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("IMAP EXPUNGE 失败: {e}")))?;
        let _: Vec<_> = exp_stream
            .try_collect()
            .await
            .map_err(|e| CoreError::Protocol(format!("读取 EXPUNGE 响应失败: {e}")))?;

        Ok(())
    }

    /// Best-effort appends a sent RFC 5322 message to the remote Sent folder with `\Seen`.
    pub async fn append_sent(&mut self, sent_remote_folder: &str, raw: &[u8]) -> CoreResult<()> {
        tokio::time::timeout(
            IMAP_OP_TIMEOUT,
            self.session
                .append(sent_remote_folder, Some("(\\Seen)"), None, raw),
        )
        .await
        .map_err(|_| CoreError::Timeout("保存已发送邮件至服务器超时".into()))?
        .map_err(|e| CoreError::Protocol(format!("IMAP APPEND 已发送失败: {e}")))?;
        Ok(())
    }

    /// Issues an IMAP `NOOP` keepalive / health check.
    pub async fn noop(&mut self) -> CoreResult<()> {
        tokio::time::timeout(IMAP_OP_TIMEOUT, self.session.noop())
            .await
            .map_err(|_| CoreError::Timeout("IMAP NOOP 超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("IMAP NOOP 失败: {e}")))
    }

    /// Runs a single RFC 2177 `IDLE` wait cycle on the currently selected mailbox (typically `INBOX`),
    /// returning `(self, IdleOutcome)` cleanly so the session can be reused or refreshed every 24 minutes.
    pub async fn idle_inbox(
        self,
        cycle_duration: Duration,
        mut interrupt_rx: watch::Receiver<u64>,
    ) -> CoreResult<(Self, IdleOutcome)> {
        let provider = self.provider;
        let capabilities = self.capabilities;
        let mut handle = self.session.idle();

        tokio::time::timeout(IMAP_OP_TIMEOUT, handle.init())
            .await
            .map_err(|_| CoreError::Timeout("启动 IMAP IDLE 超时".into()))?
            .map_err(|e| CoreError::Protocol(format!("启动 IMAP IDLE 失败: {e}")))?;

        let (wait_fut, stop_source) = handle.wait_with_timeout(cycle_duration);

        let outcome = tokio::select! {
            res = wait_fut => {
                match res {
                    Ok(IdleResponse::NewData(_)) => IdleOutcome::MailboxChanged,
                    Ok(IdleResponse::Timeout) => IdleOutcome::RefreshCycle,
                    Ok(IdleResponse::ManualInterrupt) => IdleOutcome::Interrupted,
                    Err(e) => return Err(CoreError::Network(format!("IMAP IDLE 连接中断: {e}"))),
                }
            }
            _ = interrupt_rx.changed() => {
                drop(stop_source);
                IdleOutcome::Interrupted
            }
        };

        let session = tokio::time::timeout(Duration::from_secs(15), handle.done())
            .await
            .map_err(|_| CoreError::Timeout("结束 IMAP IDLE 超时".into()))?
            .map_err(|e| CoreError::Network(format!("结束 IMAP IDLE 失败: {e}")))?;

        Ok((
            Self {
                session,
                capabilities,
                provider,
            },
            outcome,
        ))
    }

    /// Cleanly logs out from the IMAP server.
    pub async fn logout(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.session.logout()).await;
    }
}

/// Tests full IMAP connectivity, TLS, authentication, optional RFC 2971 ID, and `NOOP`
/// through `TransportRouter`.
pub async fn test_imap_connection(
    router: &TransportRouter,
    spec: &AccountRouteSpec,
    account: &AccountRecord,
    auth: &ImapAuth,
) -> CoreResult<(u64, ActiveRouteInfo)> {
    let start = Instant::now();
    let (mut session, route) = ImapSession::connect(router, spec, account, auth).await?;
    session.noop().await?;
    session.logout().await;
    let latency = u64::try_from(start.elapsed().as_millis()).unwrap_or(0);
    Ok((latency, route))
}

async fn read_greeting(client: &mut Client<DebugStream>) -> CoreResult<()> {
    let greeting = tokio::time::timeout(IMAP_OP_TIMEOUT, client.read_response())
        .await
        .map_err(|_| CoreError::Timeout("等待 IMAP 服务器欢迎响应超时".into()))?;
    match greeting {
        Some(Ok(_)) => Ok(()),
        Some(Err(e)) => Err(CoreError::Network(format!("读取 IMAP 欢迎响应失败: {e}"))),
        None => Err(CoreError::Network("IMAP 服务器在发送欢迎响应前关闭了连接".into())),
    }
}

fn classify_imap_auth_error(err: async_imap::error::Error, provider: ProviderKind) -> CoreError {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("auth")
        || lower.contains("login")
        || lower.contains("password")
        || lower.contains("credential")
        || lower.contains("invalid")
        || lower.contains("no ")
    {
        match provider {
            ProviderKind::Netease163 | ProviderKind::Netease126 | ProviderKind::Yeah => {
                CoreError::Auth(
                    "网易邮箱认证失败：请确认使用的是「客户端授权密码」而非网页登录密码，且已开启 IMAP 服务"
                        .into(),
                )
            }
            ProviderKind::Qq => CoreError::Auth(
                "QQ 邮箱认证失败：请确认使用的是 16 位 IMAP 授权码而非 QQ 密码".into(),
            ),
            ProviderKind::Gmail | ProviderKind::Outlook => CoreError::Auth(format!(
                "IMAP 认证失败，请检查 OAuth2 授权状态或凭据是否有效 ({msg})"
            )),
            ProviderKind::Custom => CoreError::Auth(format!("IMAP 身份验证失败: {msg}")),
        }
    } else {
        CoreError::Protocol(format!("IMAP 登录错误: {msg}"))
    }
}

fn results_body_missing(fetch: &async_imap::types::Fetch) -> bool {
    fetch.body().is_none()
}

fn parse_flags<'a>(flags: impl Iterator<Item = Flag<'a>>) -> (bool, bool, bool, bool) {
    let mut seen = false;
    let mut flagged = false;
    let mut answered = false;
    let mut draft = false;
    for flag in flags {
        match flag {
            Flag::Seen => seen = true,
            Flag::Flagged => flagged = true,
            Flag::Answered => answered = true,
            Flag::Draft => draft = true,
            _ => {}
        }
    }
    (seen, flagged, answered, draft)
}

fn format_uid_set(uids: &[u32]) -> String {
    uids.iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn name_attribute_to_str(attr: &NameAttribute<'_>) -> String {
    match attr {
        NameAttribute::NoInferiors => "\\Noinferiors".into(),
        NameAttribute::NoSelect => "\\Noselect".into(),
        NameAttribute::Marked => "\\Marked".into(),
        NameAttribute::Unmarked => "\\Unmarked".into(),
        NameAttribute::All => "\\All".into(),
        NameAttribute::Archive => "\\Archive".into(),
        NameAttribute::Drafts => "\\Drafts".into(),
        NameAttribute::Flagged => "\\Flagged".into(),
        NameAttribute::Junk => "\\Junk".into(),
        NameAttribute::Sent => "\\Sent".into(),
        NameAttribute::Trash => "\\Trash".into(),
        NameAttribute::Extension(cow) => cow.to_string(),
        other => format!("{other:?}"),
    }
}

/// Decodes RFC 3501 §5.1.3 Modified UTF-7 mailbox names (e.g. `&XfJT0ZAB-` -> `已发送`,
/// `&g0l6P3ux-` -> `草稿箱`, `A&-B` -> `A&B`).
pub fn decode_modified_utf7(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_end) = bytes[i + 1..].iter().position(|&b| b == b'-') {
                let end = i + 1 + rel_end;
                if rel_end == 0 {
                    // `&-` encodes literal `&`
                    out.push('&');
                } else {
                    let b64_slice = &input[i + 1..end];
                    let std_b64 = b64_slice.replace(',', "/");
                    if let Ok(decoded_bytes) = STANDARD_NO_PAD.decode(std_b64.as_bytes()) {
                        let utf16_units: Vec<u16> = decoded_bytes
                            .chunks_exact(2)
                            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                            .collect();
                        let decoded_str = String::from_utf16_lossy(&utf16_units);
                        out.push_str(&decoded_str);
                    } else {
                        // Malformed sequence: preserve verbatim without panicking
                        out.push_str(&input[i..=end]);
                    }
                }
                i = end + 1;
                continue;
            }
        }
        // Copy remaining UTF-8 char safely
        let ch = input[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Classifies an IMAP folder into a `FolderRole`, localized Chinese `display_name`,
/// and sidebar `sort_order` using RFC 6154 special-use attributes + Chinese/English fallbacks.
pub fn classify_folder_role(
    remote_name: &str,
    decoded_name: &str,
    attributes: &[String],
) -> (FolderRole, String, i32) {
    let attr_lower: Vec<String> = attributes.iter().map(|a| a.to_ascii_lowercase()).collect();

    if remote_name.eq_ignore_ascii_case("INBOX")
        || attr_lower.iter().any(|a| a == "\\inbox")
    {
        return (FolderRole::Inbox, "收件箱".into(), 0);
    }
    if attr_lower.iter().any(|a| a == "\\flagged") {
        return (FolderRole::Starred, "星标邮件".into(), 10);
    }
    if attr_lower.iter().any(|a| a == "\\sent") {
        return (FolderRole::Sent, "已发送".into(), 20);
    }
    if attr_lower.iter().any(|a| a == "\\drafts") {
        return (FolderRole::Drafts, "草稿箱".into(), 30);
    }
    if attr_lower.iter().any(|a| a == "\\archive") {
        return (FolderRole::Archive, "归档".into(), 40);
    }
    if attr_lower.iter().any(|a| a == "\\junk") {
        return (FolderRole::Spam, "垃圾邮件".into(), 50);
    }
    if attr_lower.iter().any(|a| a == "\\trash") {
        return (FolderRole::Trash, "已删除".into(), 60);
    }

    // Fallback matching on decoded leaf name (covers 163/126/QQ servers without SPECIAL-USE)
    let leaf = decoded_name
        .rsplit(['/', '.'])
        .next()
        .unwrap_or(decoded_name)
        .trim();
    let leaf_lower = leaf.to_ascii_lowercase();

    match leaf_lower.as_str() {
        "inbox" | "收件箱" => (FolderRole::Inbox, "收件箱".into(), 0),
        "starred" | "flagged" | "星标邮件" | "已加星标" => {
            (FolderRole::Starred, "星标邮件".into(), 10)
        }
        "sent" | "sent items" | "sent messages" | "sent mail" | "已发送" | "发件箱" => {
            (FolderRole::Sent, "已发送".into(), 20)
        }
        "drafts" | "draft" | "草稿箱" | "草稿" => (FolderRole::Drafts, "草稿箱".into(), 30),
        "archive" | "all mail" | "归档" | "所有邮件" => {
            (FolderRole::Archive, "归档".into(), 40)
        }
        "junk" | "junk email" | "spam" | "垃圾邮件" | "垃圾箱" => {
            (FolderRole::Spam, "垃圾邮件".into(), 50)
        }
        "trash" | "deleted" | "deleted items" | "deleted messages" | "bin" | "已删除"
        | "废纸篓" => (FolderRole::Trash, "已删除".into(), 60),
        _ => (FolderRole::Custom, decoded_name.to_string(), 100),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};

    #[test]
    fn modified_utf7_decoding_handles_chinese_folders_and_ampersand() {
        assert_eq!(decode_modified_utf7("INBOX"), "INBOX");
        assert_eq!(decode_modified_utf7("&XfJT0ZAB-"), "已发送");
        assert_eq!(decode_modified_utf7("&g0l6P3ux-"), "草稿箱");
        assert_eq!(decode_modified_utf7("&XfJSIJZk-"), "已删除");
        assert_eq!(decode_modified_utf7("&V4NXPpCuTvY-"), "垃圾邮件");
        assert_eq!(decode_modified_utf7("R&-D/Reports"), "R&D/Reports");

        let (role, disp, _) = classify_folder_role("&XfJT0ZAB-", "已发送", &[]);
        assert_eq!(role, FolderRole::Sent);
        assert_eq!(disp, "已发送");

        let (role2, disp2, _) = classify_folder_role("[Gmail]/Trash", "[Gmail]/Trash", &["\\Trash".into()]);
        assert_eq!(role2, FolderRole::Trash);
        assert_eq!(disp2, "已删除");
    }

    #[tokio::test]
    async fn mock_imap_server_verifies_rfc2971_id_sent_after_login_and_before_select() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let received_commands = Arc::new(Mutex::new(Vec::<String>::new()));
        let cmds_server = received_commands.clone();

        let server_task = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            let (read_half, mut write_half) = socket.into_split();
            write_half
                .write_all(b"* OK [CAPABILITY IMAP4rev1 ID IDLE MOVE] Mock 163 IMAP Ready\r\n")
                .await
                .expect("greeting");

            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            let mut id_seen = false;

            loop {
                line.clear();
                let n = reader.read_line(&mut line).await.expect("read line");
                if n == 0 {
                    break;
                }
                let trimmed = line.trim();
                let mut parts = trimmed.splitn(2, ' ');
                let tag = parts.next().unwrap_or("A0");
                let cmd = parts.next().unwrap_or("");
                cmds_server.lock().unwrap().push(cmd.to_string());

                let upper = cmd.to_ascii_uppercase();
                if upper.starts_with("LOGIN ") {
                    write_half
                        .write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes())
                        .await
                        .unwrap();
                } else if upper.starts_with("ID ") {
                    id_seen = true;
                    write_half
                        .write_all(b"* ID (\"name\" \"163-mock\")\r\n")
                        .await
                        .unwrap();
                    write_half
                        .write_all(format!("{tag} OK ID completed\r\n").as_bytes())
                        .await
                        .unwrap();
                } else if upper == "CAPABILITY" {
                    write_half
                        .write_all(b"* CAPABILITY IMAP4rev1 ID IDLE MOVE\r\n")
                        .await
                        .unwrap();
                    write_half
                        .write_all(format!("{tag} OK CAPABILITY completed\r\n").as_bytes())
                        .await
                        .unwrap();
                } else if upper.starts_with("SELECT ") {
                    if !id_seen {
                        write_half
                            .write_all(
                                format!("{tag} NO SELECT Unsafe Login. Please contact kefu@188.com\r\n")
                                    .as_bytes(),
                            )
                            .await
                            .unwrap();
                    } else {
                        write_half
                            .write_all(
                                format!(
                                    "* 3 EXISTS\r\n* OK [UIDVALIDITY 123456] UIDs valid\r\n* OK [UIDNEXT 10] Predicted next UID\r\n{tag} OK [READ-WRITE] SELECT completed\r\n"
                                )
                                .as_bytes(),
                            )
                            .await
                            .unwrap();
                    }
                } else if upper == "LOGOUT" {
                    write_half
                        .write_all(format!("* BYE Logging out\r\n{tag} OK LOGOUT completed\r\n").as_bytes())
                        .await
                        .unwrap();
                    break;
                } else {
                    write_half
                        .write_all(format!("{tag} OK done\r\n").as_bytes())
                        .await
                        .unwrap();
                }
            }
        });

        let stream = TcpStream::connect(addr).await.expect("connect mock");
        let auth = ImapAuth::Password {
            username: "tester@163.com".into(),
            password: SecretString::new("mock-auth-code"),
        };

        let mut session = ImapSession::connect_with_stream(
            Box::new(stream),
            ProviderKind::Netease163,
            true,
            &auth,
        )
        .await
        .expect("connect and login with ID");

        let selected = session.select_folder("INBOX").await.expect("select INBOX");
        assert_eq!(selected.exists, 3);
        assert_eq!(selected.uid_validity, Some(123456));
        session.logout().await;
        server_task.await.expect("server task");

        let cmds = received_commands.lock().unwrap().clone();
        let login_idx = cmds
            .iter()
            .position(|c| c.to_ascii_uppercase().starts_with("LOGIN "))
            .expect("LOGIN must be sent");
        let id_idx = cmds
            .iter()
            .position(|c| c.starts_with(r#"ID ("name" "MailDock""#))
            .expect("RFC 2971 ID must be sent");
        let select_idx = cmds
            .iter()
            .position(|c| c.to_ascii_uppercase().starts_with("SELECT "))
            .expect("SELECT must be sent");

        assert_eq!(
            id_idx,
            login_idx + 1,
            "ID must be sent immediately after LOGIN (cmds: {cmds:?})"
        );
        assert!(id_idx < select_idx, "ID must precede SELECT");
    }
}
