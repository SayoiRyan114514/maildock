use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

// ============================================================================
// Shared Domain Enums (exact parity with SQLite CHECK constraints & IPC §6.1)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    #[serde(rename = "netease163")]
    Netease163,
    #[serde(rename = "netease126")]
    Netease126,
    #[serde(rename = "yeah")]
    Yeah,
    #[serde(rename = "qq")]
    Qq,
    #[serde(rename = "gmail")]
    Gmail,
    #[serde(rename = "outlook")]
    Outlook,
    #[serde(rename = "custom")]
    Custom,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Netease163 => "netease163",
            Self::Netease126 => "netease126",
            Self::Yeah => "yeah",
            Self::Qq => "qq",
            Self::Gmail => "gmail",
            Self::Outlook => "outlook",
            Self::Custom => "custom",
        }
    }
}

impl FromStr for ProviderKind {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "netease163" => Ok(Self::Netease163),
            "netease126" => Ok(Self::Netease126),
            "yeah" => Ok(Self::Yeah),
            "qq" => Ok(Self::Qq),
            "gmail" => Ok(Self::Gmail),
            "outlook" => Ok(Self::Outlook),
            "custom" => Ok(Self::Custom),
            other => Err(CoreError::InvalidInput(format!("未知的邮箱服务商: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TlsMode {
    #[serde(rename = "implicit_tls")]
    ImplicitTls,
    #[serde(rename = "starttls")]
    StartTls,
}

impl TlsMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ImplicitTls => "implicit_tls",
            Self::StartTls => "starttls",
        }
    }
}

impl FromStr for TlsMode {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "implicit_tls" => Ok(Self::ImplicitTls),
            "starttls" => Ok(Self::StartTls),
            other => Err(CoreError::InvalidInput(format!("未知的 TLS 模式: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AuthKind {
    #[serde(rename = "password")]
    Password,
    #[serde(rename = "oauth2")]
    OAuth2,
}

impl AuthKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::OAuth2 => "oauth2",
        }
    }
}

impl FromStr for AuthKind {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "password" => Ok(Self::Password),
            "oauth2" => Ok(Self::OAuth2),
            other => Err(CoreError::InvalidInput(format!("未知的认证方式: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RouteMode {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "proxy")]
    Proxy,
    #[serde(rename = "vps_ssh_tunnel")]
    VpsSshTunnel,
    #[serde(rename = "auto_overseas")]
    AutoOverseas,
}

impl RouteMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Proxy => "proxy",
            Self::VpsSshTunnel => "vps_ssh_tunnel",
            Self::AutoOverseas => "auto_overseas",
        }
    }
}

impl FromStr for RouteMode {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "direct" => Ok(Self::Direct),
            "proxy" => Ok(Self::Proxy),
            "vps_ssh_tunnel" => Ok(Self::VpsSshTunnel),
            "auto_overseas" => Ok(Self::AutoOverseas),
            other => Err(CoreError::InvalidInput(format!("未知的路由模式: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NetworkProfileKind {
    #[serde(rename = "socks5")]
    Socks5,
    #[serde(rename = "http")]
    Http,
    #[serde(rename = "ssh_tunnel")]
    SshTunnel,
}

impl NetworkProfileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Socks5 => "socks5",
            Self::Http => "http",
            Self::SshTunnel => "ssh_tunnel",
        }
    }
}

impl FromStr for NetworkProfileKind {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "socks5" => Ok(Self::Socks5),
            "http" => Ok(Self::Http),
            "ssh_tunnel" => Ok(Self::SshTunnel),
            other => Err(CoreError::InvalidInput(format!("未知的网络配置类型: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SshAuthKind {
    #[serde(rename = "password")]
    Password,
    #[serde(rename = "private_key")]
    PrivateKey,
}

impl SshAuthKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::PrivateKey => "private_key",
        }
    }
}

impl FromStr for SshAuthKind {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "password" => Ok(Self::Password),
            "private_key" => Ok(Self::PrivateKey),
            other => Err(CoreError::InvalidInput(format!("未知的 SSH 认证方式: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FolderRole {
    #[serde(rename = "inbox")]
    Inbox,
    #[serde(rename = "sent")]
    Sent,
    #[serde(rename = "drafts")]
    Drafts,
    #[serde(rename = "trash")]
    Trash,
    #[serde(rename = "spam")]
    Spam,
    #[serde(rename = "archive")]
    Archive,
    #[serde(rename = "starred")]
    Starred,
    #[serde(rename = "custom")]
    Custom,
}

impl FolderRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Trash => "trash",
            Self::Spam => "spam",
            Self::Archive => "archive",
            Self::Starred => "starred",
            Self::Custom => "custom",
        }
    }
}

impl FromStr for FolderRole {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "inbox" => Ok(Self::Inbox),
            "sent" => Ok(Self::Sent),
            "drafts" => Ok(Self::Drafts),
            "trash" => Ok(Self::Trash),
            "spam" => Ok(Self::Spam),
            "archive" => Ok(Self::Archive),
            "starred" => Ok(Self::Starred),
            "custom" => Ok(Self::Custom),
            other => Err(CoreError::InvalidInput(format!("未知的文件夹角色: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectiveRouteKind {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "primary_proxy")]
    PrimaryProxy,
    #[serde(rename = "fallback_vps_proxy")]
    FallbackVpsProxy,
    #[serde(rename = "fallback_vps_ssh")]
    FallbackVpsSsh,
    #[serde(rename = "configured_vps_ssh")]
    ConfiguredVpsSsh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DraftMode {
    #[serde(rename = "new")]
    New,
    #[serde(rename = "reply")]
    Reply,
    #[serde(rename = "reply_all")]
    ReplyAll,
    #[serde(rename = "forward")]
    Forward,
}

impl DraftMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Reply => "reply",
            Self::ReplyAll => "reply_all",
            Self::Forward => "forward",
        }
    }
}

impl FromStr for DraftMode {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "new" => Ok(Self::New),
            "reply" => Ok(Self::Reply),
            "reply_all" => Ok(Self::ReplyAll),
            "forward" => Ok(Self::Forward),
            other => Err(CoreError::InvalidInput(format!("未知的草稿模式: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttachmentDisposition {
    #[serde(rename = "attachment")]
    Attachment,
    #[serde(rename = "inline")]
    Inline,
}

impl AttachmentDisposition {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Attachment => "attachment",
            Self::Inline => "inline",
        }
    }
}

impl FromStr for AttachmentDisposition {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "attachment" => Ok(Self::Attachment),
            "inline" => Ok(Self::Inline),
            other => Err(CoreError::InvalidInput(format!("未知的附件类型: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SyncWorkerState {
    #[serde(rename = "idle")]
    Idle,
    #[serde(rename = "syncing")]
    Syncing,
    #[serde(rename = "backoff")]
    Backoff,
    #[serde(rename = "error")]
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThemeMode {
    #[serde(rename = "light")]
    Light,
    #[serde(rename = "dark")]
    Dark,
    #[serde(rename = "system")]
    System,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::System
    }
}

// ============================================================================
// Shared DTOs & Input Structs (camelCase JSON for IPC parity with src/types/ipc.ts)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAddress {
    pub name: Option<String>,
    pub addr: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPresetDto {
    pub provider: ProviderKind,
    pub label: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_tls: TlsMode,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: TlsMode,
    pub default_auth_kind: AuthKind,
    pub requires_imap_id: bool,
    pub default_route_mode: RouteMode,
    pub auth_hint: String,
}

/// Internal DB representation of a network profile (holds keyring key refs, never plaintext secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkProfileRecord {
    pub id: String,
    pub name: String,
    pub kind: NetworkProfileKind,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub secret_ref: Option<String>,
    pub ssh_auth_kind: Option<SshAuthKind>,
    pub ssh_private_key_path: Option<String>,
    pub ssh_key_passphrase_ref: Option<String>,
    pub ssh_host_key_fingerprint: Option<String>,
    pub connect_timeout_ms: u32,
    pub is_default_primary: bool,
    pub is_default_fallback: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl NetworkProfileRecord {
    pub fn to_dto(&self) -> NetworkProfileDto {
        NetworkProfileDto {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            has_secret: self.secret_ref.is_some(),
            ssh_auth_kind: self.ssh_auth_kind,
            ssh_private_key_path: self.ssh_private_key_path.clone(),
            has_ssh_key_passphrase: self.ssh_key_passphrase_ref.is_some(),
            ssh_host_key_fingerprint: self.ssh_host_key_fingerprint.clone(),
            connect_timeout_ms: self.connect_timeout_ms,
            is_default_primary: self.is_default_primary,
            is_default_fallback: self.is_default_fallback,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProfileDto {
    pub id: String,
    pub name: String,
    pub kind: NetworkProfileKind,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub has_secret: bool,
    pub ssh_auth_kind: Option<SshAuthKind>,
    pub ssh_private_key_path: Option<String>,
    pub has_ssh_key_passphrase: bool,
    pub ssh_host_key_fingerprint: Option<String>,
    pub connect_timeout_ms: u32,
    pub is_default_primary: bool,
    pub is_default_fallback: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Input payload for creating/updating a network profile.
/// Implements custom redacted `Debug` so secrets never leak to logs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProfileInput {
    pub id: Option<String>,
    pub name: String,
    pub kind: NetworkProfileKind,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub ssh_auth_kind: Option<SshAuthKind>,
    pub ssh_private_key_path: Option<String>,
    pub ssh_key_passphrase: Option<String>,
    pub ssh_host_key_fingerprint: Option<String>,
    pub connect_timeout_ms: Option<u32>,
    pub is_default_primary: Option<bool>,
    pub is_default_fallback: Option<bool>,
}

impl fmt::Debug for NetworkProfileInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetworkProfileInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("ssh_auth_kind", &self.ssh_auth_kind)
            .field("ssh_private_key_path", &self.ssh_private_key_path)
            .field(
                "ssh_key_passphrase",
                &self.ssh_key_passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("ssh_host_key_fingerprint", &self.ssh_host_key_fingerprint)
            .field("connect_timeout_ms", &self.connect_timeout_ms)
            .field("is_default_primary", &self.is_default_primary)
            .field("is_default_fallback", &self.is_default_fallback)
            .finish()
    }
}

/// Internal DB representation of an account (holds keyring key ref, never plaintext secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRecord {
    pub id: String,
    pub provider: ProviderKind,
    pub display_name: String,
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_tls: TlsMode,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: TlsMode,
    pub auth_kind: AuthKind,
    pub requires_imap_id: bool,
    pub oauth_client_id: Option<String>,
    pub oauth_tenant: Option<String>,
    pub secret_ref: Option<String>,
    pub route_mode: RouteMode,
    pub primary_profile_id: Option<String>,
    pub fallback_profile_id: Option<String>,
    pub sync_window_count: u32,
    pub sync_window_days: u32,
    pub poll_interval_secs: u32,
    pub enabled: bool,
    pub sort_order: i32,
    pub last_sync_at: Option<i64>,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl AccountRecord {
    pub fn to_dto(&self) -> AccountDto {
        AccountDto {
            id: self.id.clone(),
            provider: self.provider,
            display_name: self.display_name.clone(),
            email: self.email.clone(),
            imap_host: self.imap_host.clone(),
            imap_port: self.imap_port,
            imap_tls: self.imap_tls,
            smtp_host: self.smtp_host.clone(),
            smtp_port: self.smtp_port,
            smtp_tls: self.smtp_tls,
            auth_kind: self.auth_kind,
            requires_imap_id: self.requires_imap_id,
            oauth_client_id: self.oauth_client_id.clone(),
            oauth_tenant: self.oauth_tenant.clone(),
            has_credential: self.secret_ref.is_some(),
            route_mode: self.route_mode,
            primary_profile_id: self.primary_profile_id.clone(),
            fallback_profile_id: self.fallback_profile_id.clone(),
            sync_window_count: self.sync_window_count,
            sync_window_days: self.sync_window_days,
            poll_interval_secs: self.poll_interval_secs,
            enabled: self.enabled,
            sort_order: self.sort_order,
            last_sync_at: self.last_sync_at,
            last_error: self.last_error.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDto {
    pub id: String,
    pub provider: ProviderKind,
    pub display_name: String,
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_tls: TlsMode,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: TlsMode,
    pub auth_kind: AuthKind,
    pub requires_imap_id: bool,
    pub oauth_client_id: Option<String>,
    pub oauth_tenant: Option<String>,
    pub has_credential: bool,
    pub route_mode: RouteMode,
    pub primary_profile_id: Option<String>,
    pub fallback_profile_id: Option<String>,
    pub sync_window_count: u32,
    pub sync_window_days: u32,
    pub poll_interval_secs: u32,
    pub enabled: bool,
    pub sort_order: i32,
    pub last_sync_at: Option<i64>,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Input payload for creating/updating a mail account.
/// Implements custom redacted `Debug` so `password` never leaks to logs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    pub id: Option<String>,
    pub provider: ProviderKind,
    pub display_name: String,
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_tls: TlsMode,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: TlsMode,
    pub auth_kind: AuthKind,
    pub requires_imap_id: Option<bool>,
    pub oauth_client_id: Option<String>,
    pub oauth_tenant: Option<String>,
    pub password: Option<String>,
    pub route_mode: RouteMode,
    pub primary_profile_id: Option<String>,
    pub fallback_profile_id: Option<String>,
    pub sync_window_count: Option<u32>,
    pub sync_window_days: Option<u32>,
    pub poll_interval_secs: Option<u32>,
    pub enabled: Option<bool>,
    pub sort_order: Option<i32>,
}

impl fmt::Debug for AccountInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountInput")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("imap_host", &self.imap_host)
            .field("imap_port", &self.imap_port)
            .field("imap_tls", &self.imap_tls)
            .field("smtp_host", &self.smtp_host)
            .field("smtp_port", &self.smtp_port)
            .field("smtp_tls", &self.smtp_tls)
            .field("auth_kind", &self.auth_kind)
            .field("requires_imap_id", &self.requires_imap_id)
            .field("oauth_client_id", &self.oauth_client_id)
            .field("oauth_tenant", &self.oauth_tenant)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("route_mode", &self.route_mode)
            .field("primary_profile_id", &self.primary_profile_id)
            .field("fallback_profile_id", &self.fallback_profile_id)
            .field("sync_window_count", &self.sync_window_count)
            .field("sync_window_days", &self.sync_window_days)
            .field("poll_interval_secs", &self.poll_interval_secs)
            .field("enabled", &self.enabled)
            .field("sort_order", &self.sort_order)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderDto {
    pub id: String,
    pub account_id: String,
    pub remote_name: String,
    pub display_name: String,
    pub role: FolderRole,
    pub delimiter: String,
    pub selectable: bool,
    pub unread_count: u32,
    pub total_count: u32,
    pub sort_order: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStateRecord {
    pub folder_id: String,
    pub uid_validity: Option<u32>,
    pub highest_uid: u32,
    pub lowest_uid: Option<u32>,
    pub highest_modseq: Option<u64>,
    pub server_exists: u32,
    pub has_more_older: bool,
    pub last_full_sync_at: Option<i64>,
    pub last_idle_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSummaryDto {
    pub id: String,
    pub account_id: String,
    pub folder_id: String,
    pub uid: u32,
    pub message_id_header: Option<String>,
    pub thread_key: Option<String>,
    pub subject: String,
    pub from_name: Option<String>,
    pub from_addr: String,
    pub to: Vec<EmailAddress>,
    pub date_ts: i64,
    pub snippet: String,
    pub body_fetched: bool,
    pub has_attachments: bool,
    pub has_inline_images: bool,
    pub has_remote_images: bool,
    pub is_seen: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDto {
    pub id: String,
    pub message_id: String,
    pub part_id: String,
    pub filename: String,
    pub content_type: String,
    pub content_id: Option<String>,
    pub disposition: AttachmentDisposition,
    pub size_bytes: u64,
    pub local_path: Option<String>,
    pub downloaded_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineImageDto {
    pub cid: String,
    pub data_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageDetailDto {
    #[serde(flatten)]
    pub summary: MessageSummaryDto,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub cc: Vec<EmailAddress>,
    pub bcc: Vec<EmailAddress>,
    pub reply_to: Vec<EmailAddress>,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    pub raw_charset: Option<String>,
    pub attachments: Vec<AttachmentDto>,
    pub inline_images: Vec<InlineImageDto>,
}

/// Struct used by `messages_repo` to insert or upsert a synced message.
#[derive(Debug, Clone)]
pub struct NewMessageRecord {
    pub id: Option<String>,
    pub account_id: String,
    pub folder_id: String,
    pub uid: u32,
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub thread_key: Option<String>,
    pub subject: String,
    pub from_name: Option<String>,
    pub from_addr: String,
    pub to: Vec<EmailAddress>,
    pub cc: Vec<EmailAddress>,
    pub bcc: Vec<EmailAddress>,
    pub reply_to: Vec<EmailAddress>,
    pub date_ts: i64,
    pub snippet: String,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    pub body_fetched: bool,
    pub has_attachments: bool,
    pub has_inline_images: bool,
    pub has_remote_images: bool,
    pub is_seen: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
    pub size_bytes: u64,
    pub raw_charset: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewAttachmentRecord {
    pub id: Option<String>,
    pub message_id: String,
    pub part_id: String,
    pub filename: String,
    pub content_type: String,
    pub content_id: Option<String>,
    pub disposition: AttachmentDisposition,
    pub size_bytes: u64,
    pub local_path: Option<String>,
    pub downloaded_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchQuery {
    pub account_id: Option<String>,
    pub folder_id: Option<String>,
    pub unified_inbox: Option<bool>,
    pub query: Option<String>,
    pub unread_only: Option<bool>,
    pub flagged_only: Option<bool>,
    pub has_attachments_only: Option<bool>,
    pub offset: Option<u32>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PagedMessages {
    pub items: Vec<MessageSummaryDto>,
    pub total: u64,
    pub has_more: bool,
    pub has_more_older_on_server: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadSummaryDto {
    pub total_unread: u32,
    pub per_account: HashMap<String, u32>,
    pub per_folder: HashMap<String, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftAttachmentDto {
    pub path: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftDto {
    pub id: String,
    pub account_id: String,
    pub mode: DraftMode,
    pub reply_to_message_id: Option<String>,
    pub to: Vec<EmailAddress>,
    pub cc: Vec<EmailAddress>,
    pub bcc: Vec<EmailAddress>,
    pub subject: String,
    pub body_html: String,
    pub body_text: String,
    pub attachments: Vec<DraftAttachmentDto>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMailInput {
    pub account_id: String,
    pub to: Vec<EmailAddress>,
    pub cc: Vec<EmailAddress>,
    pub bcc: Vec<EmailAddress>,
    pub subject: String,
    pub body_html: String,
    pub body_text: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub attachments: Vec<DraftAttachmentDto>,
    pub draft_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRouteInfo {
    pub account_id: Option<String>,
    pub effective_kind: EffectiveRouteKind,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub is_failover: bool,
    pub last_latency_ms: Option<u64>,
    pub last_error: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostKeyPromptPayload {
    pub profile_id: String,
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub expected_fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub route: Option<ActiveRouteInfo>,
    pub message: String,
    pub imap_ok: Option<bool>,
    pub smtp_ok: Option<bool>,
    pub untrusted_ssh_host_key: Option<SshHostKeyPromptPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub close_to_tray: bool,
    pub autostart: bool,
    pub default_poll_interval_secs: u32,
    pub block_remote_images: bool,
    pub desktop_notifications: bool,
    pub default_sync_window_count: u32,
    pub default_sync_window_days: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            close_to_tray: true,
            autostart: false,
            default_poll_interval_secs: 20,
            block_remote_images: true,
            desktop_notifications: true,
            default_sync_window_count: 200,
            default_sync_window_days: 90,
        }
    }
}

// ============================================================================
// Event Payloads (§6.3)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailNewEventPayload {
    pub account_id: String,
    pub folder_id: String,
    pub count: u32,
    pub latest_subject: String,
    pub latest_from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailUpdatedEventPayload {
    pub account_id: String,
    pub folder_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusEventPayload {
    pub account_id: String,
    pub state: SyncWorkerState,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthExpiredEventPayload {
    pub account_id: String,
    pub email: String,
    pub reason: String,
}

// ============================================================================
// Network Routing Specification (§4.2)
// ============================================================================

#[derive(Debug, Clone)]
pub struct AccountRouteSpec {
    pub account_id: Option<String>,
    pub route_mode: RouteMode,
    pub primary_profile: Option<NetworkProfileRecord>,
    pub fallback_profile: Option<NetworkProfileRecord>,
}

impl AccountRouteSpec {
    pub fn direct(account_id: Option<String>) -> Self {
        Self {
            account_id,
            route_mode: RouteMode::Direct,
            primary_profile: None,
            fallback_profile: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_json_strings_match_architecture_spec() {
        assert_eq!(serde_json::to_string(&ProviderKind::Netease163).unwrap(), "\"netease163\"");
        assert_eq!(serde_json::to_string(&ProviderKind::Netease126).unwrap(), "\"netease126\"");
        assert_eq!(serde_json::to_string(&ProviderKind::Yeah).unwrap(), "\"yeah\"");
        assert_eq!(serde_json::to_string(&ProviderKind::Qq).unwrap(), "\"qq\"");
        assert_eq!(serde_json::to_string(&ProviderKind::Gmail).unwrap(), "\"gmail\"");
        assert_eq!(serde_json::to_string(&ProviderKind::Outlook).unwrap(), "\"outlook\"");
        assert_eq!(serde_json::to_string(&ProviderKind::Custom).unwrap(), "\"custom\"");

        assert_eq!(serde_json::to_string(&TlsMode::ImplicitTls).unwrap(), "\"implicit_tls\"");
        assert_eq!(serde_json::to_string(&TlsMode::StartTls).unwrap(), "\"starttls\"");

        assert_eq!(serde_json::to_string(&AuthKind::Password).unwrap(), "\"password\"");
        assert_eq!(serde_json::to_string(&AuthKind::OAuth2).unwrap(), "\"oauth2\"");

        assert_eq!(serde_json::to_string(&RouteMode::Direct).unwrap(), "\"direct\"");
        assert_eq!(serde_json::to_string(&RouteMode::Proxy).unwrap(), "\"proxy\"");
        assert_eq!(serde_json::to_string(&RouteMode::VpsSshTunnel).unwrap(), "\"vps_ssh_tunnel\"");
        assert_eq!(serde_json::to_string(&RouteMode::AutoOverseas).unwrap(), "\"auto_overseas\"");

        assert_eq!(serde_json::to_string(&NetworkProfileKind::Socks5).unwrap(), "\"socks5\"");
        assert_eq!(serde_json::to_string(&NetworkProfileKind::Http).unwrap(), "\"http\"");
        assert_eq!(serde_json::to_string(&NetworkProfileKind::SshTunnel).unwrap(), "\"ssh_tunnel\"");

        assert_eq!(serde_json::to_string(&SshAuthKind::Password).unwrap(), "\"password\"");
        assert_eq!(serde_json::to_string(&SshAuthKind::PrivateKey).unwrap(), "\"private_key\"");

        assert_eq!(
            serde_json::to_string(&EffectiveRouteKind::FallbackVpsSsh).unwrap(),
            "\"fallback_vps_ssh\""
        );
        assert_eq!(
            serde_json::to_string(&EffectiveRouteKind::ConfiguredVpsSsh).unwrap(),
            "\"configured_vps_ssh\""
        );
    }

    #[test]
    fn input_structs_redact_secrets_in_debug() {
        let acc = AccountInput {
            id: None,
            provider: ProviderKind::Netease163,
            display_name: "测试".into(),
            email: "test@163.com".into(),
            imap_host: "imap.163.com".into(),
            imap_port: 993,
            imap_tls: TlsMode::ImplicitTls,
            smtp_host: "smtp.163.com".into(),
            smtp_port: 465,
            smtp_tls: TlsMode::ImplicitTls,
            auth_kind: AuthKind::Password,
            requires_imap_id: Some(true),
            oauth_client_id: None,
            oauth_tenant: None,
            password: Some("ULTRA_SECRET_AUTH_CODE".into()),
            route_mode: RouteMode::Direct,
            primary_profile_id: None,
            fallback_profile_id: None,
            sync_window_count: None,
            sync_window_days: None,
            poll_interval_secs: None,
            enabled: None,
            sort_order: None,
        };
        let dbg = format!("{acc:?}");
        assert!(!dbg.contains("ULTRA_SECRET_AUTH_CODE"));
        assert!(dbg.contains("[REDACTED]"));

        let prof = NetworkProfileInput {
            id: None,
            name: "VPS".into(),
            kind: NetworkProfileKind::SshTunnel,
            host: "1.2.3.4".into(),
            port: 22,
            username: Some("root".into()),
            password: Some("SSH_PASS_SECRET".into()),
            ssh_auth_kind: Some(SshAuthKind::PrivateKey),
            ssh_private_key_path: Some("C:\\keys\\id_ed25519".into()),
            ssh_key_passphrase: Some("KEY_PASSPHRASE_SECRET".into()),
            ssh_host_key_fingerprint: None,
            connect_timeout_ms: None,
            is_default_primary: None,
            is_default_fallback: None,
        };
        let pdbg = format!("{prof:?}");
        assert!(!pdbg.contains("SSH_PASS_SECRET"));
        assert!(!pdbg.contains("KEY_PASSPHRASE_SECRET"));
        assert!(pdbg.contains("[REDACTED]"));
    }
}
