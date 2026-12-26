//! IPC DTO adapters ensuring 100% verbatim JSON field parity with `src/types/ipc.ts`
//! without altering `maildock-core` domain structs.

use std::collections::HashMap;
use std::fmt;

use maildock_core::models::{
    AccountDto as CoreAccountDto, AccountInput as CoreAccountInput, ActiveRouteInfo,
    AppSettings as CoreAppSettings, AuthKind, ConnectionTestResult as CoreConnectionTestResult,
    DraftAttachmentDto, DraftDto as CoreDraftDto, DraftMode, EmailAddress, FolderDto as CoreFolderDto,
    FolderRole, NetworkProfileInput as CoreNetworkProfileInput, NetworkProfileKind,
    ProviderKind, ProviderPresetDto as CoreProviderPresetDto, RouteMode,
    SearchQuery as CoreSearchQuery, SendMailInput as CoreSendMailInput, SshAuthKind,
    SshHostKeyPromptPayload, ThemeMode, TlsMode, UnreadSummaryDto as CoreUnreadSummaryDto,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcProviderPresetDto {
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
    pub oauth_tenant: Option<String>,
    pub notes: Option<String>,
}

impl From<CoreProviderPresetDto> for IpcProviderPresetDto {
    fn from(p: CoreProviderPresetDto) -> Self {
        let oauth_tenant = if p.provider == ProviderKind::Outlook {
            Some("common".to_string())
        } else {
            None
        };
        Self {
            provider: p.provider,
            label: p.label,
            imap_host: p.imap_host,
            imap_port: p.imap_port,
            imap_tls: p.imap_tls,
            smtp_host: p.smtp_host,
            smtp_port: p.smtp_port,
            smtp_tls: p.smtp_tls,
            default_auth_kind: p.default_auth_kind,
            requires_imap_id: p.requires_imap_id,
            default_route_mode: p.default_route_mode,
            oauth_tenant,
            notes: if p.auth_hint.is_empty() {
                None
            } else {
                Some(p.auth_hint)
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcAccountDto {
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
    pub has_secret: bool,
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

impl From<CoreAccountDto> for IpcAccountDto {
    fn from(a: CoreAccountDto) -> Self {
        Self {
            id: a.id,
            provider: a.provider,
            display_name: a.display_name,
            email: a.email,
            imap_host: a.imap_host,
            imap_port: a.imap_port,
            imap_tls: a.imap_tls,
            smtp_host: a.smtp_host,
            smtp_port: a.smtp_port,
            smtp_tls: a.smtp_tls,
            auth_kind: a.auth_kind,
            requires_imap_id: a.requires_imap_id,
            oauth_client_id: a.oauth_client_id,
            oauth_tenant: a.oauth_tenant,
            has_secret: a.has_credential,
            route_mode: a.route_mode,
            primary_profile_id: a.primary_profile_id,
            fallback_profile_id: a.fallback_profile_id,
            sync_window_count: a.sync_window_count,
            sync_window_days: a.sync_window_days,
            poll_interval_secs: a.poll_interval_secs,
            enabled: a.enabled,
            sort_order: a.sort_order,
            last_sync_at: a.last_sync_at,
            last_error: a.last_error,
            created_at: a.created_at,
            updated_at: a.updated_at,
        }
    }
}

/// Account upsert payload matching `src/types/ipc.ts` `AccountInput`.
/// Implements custom redacted `Debug` so secrets are never logged.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcAccountInput {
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
    #[serde(alias = "password")]
    pub secret: Option<String>,
    pub route_mode: RouteMode,
    pub primary_profile_id: Option<String>,
    pub fallback_profile_id: Option<String>,
    pub sync_window_count: Option<u32>,
    pub sync_window_days: Option<u32>,
    pub poll_interval_secs: Option<u32>,
    pub enabled: Option<bool>,
    pub sort_order: Option<i32>,
}

impl fmt::Debug for IpcAccountInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IpcAccountInput")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("auth_kind", &self.auth_kind)
            .field("secret", &self.secret.as_ref().map(|_| "[REDACTED]"))
            .field("route_mode", &self.route_mode)
            .finish()
    }
}

impl IpcAccountInput {
    pub fn into_core(self, resolved_id: String) -> (CoreAccountInput, Option<String>) {
        let secret = self.secret.filter(|s| !s.is_empty());
        let core_input = CoreAccountInput {
            id: Some(resolved_id),
            provider: self.provider,
            display_name: self.display_name,
            email: self.email,
            imap_host: self.imap_host,
            imap_port: self.imap_port,
            imap_tls: self.imap_tls,
            smtp_host: self.smtp_host,
            smtp_port: self.smtp_port,
            smtp_tls: self.smtp_tls,
            auth_kind: self.auth_kind,
            requires_imap_id: self.requires_imap_id,
            oauth_client_id: self.oauth_client_id,
            oauth_tenant: self.oauth_tenant,
            password: None, // Never pass plaintext secrets into DB layer
            route_mode: self.route_mode,
            primary_profile_id: self.primary_profile_id,
            fallback_profile_id: self.fallback_profile_id,
            sync_window_count: self.sync_window_count,
            sync_window_days: self.sync_window_days,
            poll_interval_secs: self.poll_interval_secs,
            enabled: self.enabled,
            sort_order: self.sort_order,
        };
        (core_input, secret)
    }
}

/// Network profile upsert payload matching `src/types/ipc.ts` `NetworkProfileInput`.
/// Implements custom redacted `Debug` so secrets are never logged.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcNetworkProfileInput {
    pub id: Option<String>,
    pub name: String,
    pub kind: NetworkProfileKind,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    #[serde(alias = "password")]
    pub secret: Option<String>,
    pub ssh_auth_kind: Option<SshAuthKind>,
    pub ssh_private_key_path: Option<String>,
    pub ssh_key_passphrase: Option<String>,
    pub ssh_host_key_fingerprint: Option<String>,
    pub connect_timeout_ms: Option<u32>,
    pub is_default_primary: Option<bool>,
    pub is_default_fallback: Option<bool>,
}

impl fmt::Debug for IpcNetworkProfileInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IpcNetworkProfileInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("secret", &self.secret.as_ref().map(|_| "[REDACTED]"))
            .field("ssh_auth_kind", &self.ssh_auth_kind)
            .field("ssh_private_key_path", &self.ssh_private_key_path)
            .field(
                "ssh_key_passphrase",
                &self.ssh_key_passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl IpcNetworkProfileInput {
    pub fn into_core(
        self,
        resolved_id: String,
    ) -> (CoreNetworkProfileInput, Option<String>, Option<String>) {
        let secret = self.secret.filter(|s| !s.is_empty());
        let passphrase = self.ssh_key_passphrase.filter(|s| !s.is_empty());
        let core_input = CoreNetworkProfileInput {
            id: Some(resolved_id),
            name: self.name,
            kind: self.kind,
            host: self.host,
            port: self.port,
            username: self.username,
            password: None, // Never pass plaintext secrets into DB layer
            ssh_auth_kind: self.ssh_auth_kind,
            ssh_private_key_path: self.ssh_private_key_path,
            ssh_key_passphrase: None, // Stored in keyring only
            ssh_host_key_fingerprint: self.ssh_host_key_fingerprint,
            connect_timeout_ms: self.connect_timeout_ms,
            is_default_primary: self.is_default_primary,
            is_default_fallback: self.is_default_fallback,
        };
        (core_input, secret, passphrase)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcConnectionTestResult {
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub message: String,
    pub route: Option<ActiveRouteInfo>,
    pub imap_ok: Option<bool>,
    pub smtp_ok: Option<bool>,
    pub ssh_host_key_untrusted: Option<SshHostKeyPromptPayload>,
}

impl From<CoreConnectionTestResult> for IpcConnectionTestResult {
    fn from(r: CoreConnectionTestResult) -> Self {
        Self {
            ok: r.ok,
            latency_ms: r.latency_ms,
            message: r.message,
            route: r.route,
            imap_ok: r.imap_ok,
            smtp_ok: r.smtp_ok,
            ssh_host_key_untrusted: r.untrusted_ssh_host_key,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcFolderDto {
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
    pub has_more_older: bool,
}

impl IpcFolderDto {
    pub fn from_core(f: CoreFolderDto, has_more_older: bool) -> Self {
        Self {
            id: f.id,
            account_id: f.account_id,
            remote_name: f.remote_name,
            display_name: f.display_name,
            role: f.role,
            delimiter: f.delimiter,
            selectable: f.selectable,
            unread_count: f.unread_count,
            total_count: f.total_count,
            sort_order: f.sort_order,
            has_more_older,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcSearchQuery {
    pub account_id: Option<String>,
    pub folder_id: Option<String>,
    pub unified_inbox: Option<bool>,
    #[serde(alias = "query")]
    pub text: Option<String>,
    pub unread_only: Option<bool>,
    pub flagged_only: Option<bool>,
    pub has_attachments_only: Option<bool>,
    pub offset: Option<u32>,
    pub limit: Option<u32>,
}

impl From<IpcSearchQuery> for CoreSearchQuery {
    fn from(q: IpcSearchQuery) -> Self {
        Self {
            account_id: q.account_id,
            folder_id: q.folder_id,
            unified_inbox: q.unified_inbox,
            query: q.text,
            unread_only: q.unread_only,
            flagged_only: q.flagged_only,
            has_attachments_only: q.has_attachments_only,
            offset: q.offset,
            limit: q.limit,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcUnreadSummaryDto {
    pub total_unread: u32,
    pub by_account: HashMap<String, u32>,
    pub by_folder: HashMap<String, u32>,
}

impl From<CoreUnreadSummaryDto> for IpcUnreadSummaryDto {
    fn from(u: CoreUnreadSummaryDto) -> Self {
        Self {
            total_unread: u.total_unread,
            by_account: u.per_account,
            by_folder: u.per_folder,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcDraftDto {
    pub id: Option<String>,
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
    pub updated_at: Option<i64>,
}

impl From<CoreDraftDto> for IpcDraftDto {
    fn from(d: CoreDraftDto) -> Self {
        Self {
            id: Some(d.id),
            account_id: d.account_id,
            mode: d.mode,
            reply_to_message_id: d.reply_to_message_id,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            body_html: d.body_html,
            body_text: d.body_text,
            attachments: d.attachments,
            updated_at: Some(d.updated_at),
        }
    }
}

impl From<IpcDraftDto> for CoreDraftDto {
    fn from(d: IpcDraftDto) -> Self {
        Self {
            id: d.id.unwrap_or_default(),
            account_id: d.account_id,
            mode: d.mode,
            reply_to_message_id: d.reply_to_message_id,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            body_html: d.body_html,
            body_text: d.body_text,
            attachments: d.attachments,
            updated_at: d.updated_at.unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcSendMailInput {
    pub account_id: String,
    pub draft_id: Option<String>,
    #[serde(default)]
    pub mode: Option<DraftMode>,
    pub reply_to_message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub to: Vec<EmailAddress>,
    #[serde(default)]
    pub cc: Vec<EmailAddress>,
    #[serde(default)]
    pub bcc: Vec<EmailAddress>,
    pub subject: String,
    pub body_html: String,
    pub body_text: Option<String>,
    #[serde(default)]
    pub attachments: Vec<DraftAttachmentDto>,
}

impl From<IpcSendMailInput> for CoreSendMailInput {
    fn from(s: IpcSendMailInput) -> Self {
        Self {
            account_id: s.account_id,
            to: s.to,
            cc: s.cc,
            bcc: s.bcc,
            subject: s.subject,
            body_html: s.body_html,
            body_text: s.body_text,
            in_reply_to: s.in_reply_to,
            references: s.references,
            attachments: s.attachments,
            draft_id: s.draft_id,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcAppSettings {
    pub theme: ThemeMode,
    pub poll_interval_secs: u32,
    pub close_to_tray: bool,
    pub autostart: bool,
    pub block_remote_images_by_default: bool,
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
    pub sync_window_count: u32,
    pub sync_window_days: u32,
}

impl From<CoreAppSettings> for IpcAppSettings {
    fn from(s: CoreAppSettings) -> Self {
        Self {
            theme: s.theme,
            poll_interval_secs: s.default_poll_interval_secs,
            close_to_tray: s.close_to_tray,
            autostart: s.autostart,
            block_remote_images_by_default: s.block_remote_images,
            desktop_notifications: s.desktop_notifications,
            sync_window_count: s.default_sync_window_count,
            sync_window_days: s.default_sync_window_days,
        }
    }
}

impl IpcAppSettings {
    pub fn into_core(self, _existing: Option<&CoreAppSettings>) -> CoreAppSettings {
        CoreAppSettings {
            theme: self.theme,
            close_to_tray: self.close_to_tray,
            autostart: self.autostart,
            default_poll_interval_secs: self.poll_interval_secs.clamp(10, 3600),
            block_remote_images: self.block_remote_images_by_default,
            desktop_notifications: self.desktop_notifications,
            default_sync_window_count: self.sync_window_count.clamp(20, 5000),
            default_sync_window_days: self.sync_window_days.clamp(7, 3650),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_app_settings_matches_frontend_json_keys() {
        let json = r#"{
            "theme": "dark",
            "pollIntervalSecs": 120,
            "closeToTray": true,
            "autostart": false,
            "blockRemoteImagesByDefault": true,
            "syncWindowCount": 200,
            "syncWindowDays": 90
        }"#;
        let parsed: IpcAppSettings = serde_json::from_str(json).expect("deserialize IpcAppSettings");
        assert_eq!(parsed.theme, ThemeMode::Dark);
        assert_eq!(parsed.poll_interval_secs, 120);
        assert!(parsed.close_to_tray);
        assert!(parsed.block_remote_images_by_default);

        let core = parsed.clone().into_core(None);
        assert!(core.desktop_notifications);
        let roundtrip = IpcAppSettings::from(core);
        assert_eq!(roundtrip, parsed);
    }

    #[test]
    fn ipc_search_query_accepts_text_field_from_frontend() {
        let json = r#"{
            "unifiedInbox": true,
            "text": "报销",
            "unreadOnly": true,
            "limit": 50
        }"#;
        let parsed: IpcSearchQuery = serde_json::from_str(json).expect("deserialize IpcSearchQuery");
        let core: CoreSearchQuery = parsed.into();
        assert_eq!(core.query.as_deref(), Some("报销"));
        assert_eq!(core.unified_inbox, Some(true));
        assert_eq!(core.unread_only, Some(true));
    }

    #[test]
    fn ipc_draft_accepts_null_id_and_missing_updated_at() {
        let json = r#"{
            "id": null,
            "accountId": "acc-1",
            "mode": "new",
            "to": [{"addr": "a@example.com"}],
            "cc": [],
            "bcc": [],
            "subject": "你好",
            "bodyHtml": "<p>测试</p>",
            "bodyText": "测试",
            "attachments": []
        }"#;
        let parsed: IpcDraftDto = serde_json::from_str(json).expect("deserialize IpcDraftDto");
        let core: CoreDraftDto = parsed.into();
        assert_eq!(core.id, "");
        assert_eq!(core.updated_at, 0);
    }

    #[test]
    fn ipc_inputs_redact_secrets_in_debug() {
        let acc: IpcAccountInput = serde_json::from_str(
            r#"{
                "provider": "netease163",
                "displayName": "Test",
                "email": "test@163.com",
                "imapHost": "imap.163.com",
                "imapPort": 993,
                "imapTls": "implicit_tls",
                "smtpHost": "smtp.163.com",
                "smtpPort": 465,
                "smtpTls": "implicit_tls",
                "authKind": "password",
                "requiresImapId": true,
                "secret": "TOP_SECRET_163_AUTH",
                "routeMode": "direct"
            }"#,
        )
        .expect("deserialize IpcAccountInput");
        let dbg = format!("{acc:?}");
        assert!(!dbg.contains("TOP_SECRET_163_AUTH"));
        assert!(dbg.contains("[REDACTED]"));

        let prof: IpcNetworkProfileInput = serde_json::from_str(
            r#"{
                "name": "My VPS",
                "kind": "ssh_tunnel",
                "host": "1.2.3.4",
                "port": 22,
                "username": "root",
                "secret": "SSH_PASSWORD_SECRET",
                "sshKeyPassphrase": "PASSPHRASE_SECRET"
            }"#,
        )
        .expect("deserialize IpcNetworkProfileInput");
        let pdbg = format!("{prof:?}");
        assert!(!pdbg.contains("SSH_PASSWORD_SECRET"));
        assert!(!pdbg.contains("PASSPHRASE_SECRET"));
        assert!(pdbg.contains("[REDACTED]"));
    }
}
