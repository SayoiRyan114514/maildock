// Exact TypeScript mirror of MailDock Rust domain models, IPC commands (§6.1–§6.2), and events (§6.3).
// All JSON fields use camelCase matching #[serde(rename_all = "camelCase")].

export type ProviderKind =
  | 'netease163'
  | 'netease126'
  | 'yeah'
  | 'qq'
  | 'gmail'
  | 'outlook'
  | 'custom';

export type TlsMode = 'implicit_tls' | 'starttls';

export type AuthKind = 'password' | 'oauth2';

export type RouteMode = 'direct' | 'proxy' | 'vps_ssh_tunnel' | 'auto_overseas';

export type NetworkProfileKind = 'socks5' | 'http' | 'ssh_tunnel';

export type SshAuthKind = 'password' | 'private_key';

export type FolderRole =
  | 'inbox'
  | 'sent'
  | 'drafts'
  | 'trash'
  | 'spam'
  | 'archive'
  | 'starred'
  | 'custom';

export type EffectiveRouteKind =
  | 'direct'
  | 'primary_proxy'
  | 'fallback_vps_proxy'
  | 'fallback_vps_ssh'
  | 'configured_vps_ssh';

export type DraftMode = 'new' | 'reply' | 'reply_all' | 'forward';

export type ThemeMode = 'system' | 'light' | 'dark';

export type SyncWorkerState = 'idle' | 'syncing' | 'backoff' | 'error';

export interface EmailAddress {
  name?: string | null;
  addr: string;
}

export interface ProviderPresetDto {
  provider: ProviderKind;
  label: string;
  imapHost: string;
  imapPort: number;
  imapTls: TlsMode;
  smtpHost: string;
  smtpPort: number;
  smtpTls: TlsMode;
  defaultAuthKind: AuthKind;
  requiresImapId: boolean;
  defaultRouteMode: RouteMode;
  oauthTenant?: string | null;
  notes?: string | null;
}

export interface AccountDto {
  id: string;
  provider: ProviderKind;
  displayName: string;
  email: string;
  imapHost: string;
  imapPort: number;
  imapTls: TlsMode;
  smtpHost: string;
  smtpPort: number;
  smtpTls: TlsMode;
  authKind: AuthKind;
  requiresImapId: boolean;
  oauthClientId?: string | null;
  oauthTenant?: string | null;
  hasSecret: boolean;
  routeMode: RouteMode;
  primaryProfileId?: string | null;
  fallbackProfileId?: string | null;
  syncWindowCount: number;
  syncWindowDays: number;
  pollIntervalSecs: number;
  enabled: boolean;
  sortOrder: number;
  lastSyncAt?: number | null;
  lastError?: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface AccountInput {
  id?: string | null;
  provider: ProviderKind;
  displayName: string;
  email: string;
  imapHost: string;
  imapPort: number;
  imapTls: TlsMode;
  smtpHost: string;
  smtpPort: number;
  smtpTls: TlsMode;
  authKind: AuthKind;
  requiresImapId: boolean;
  oauthClientId?: string | null;
  oauthTenant?: string | null;
  /** Plaintext password / authorization code submitted once to store in OS Keyring; never returned. */
  secret?: string | null;
  routeMode: RouteMode;
  primaryProfileId?: string | null;
  fallbackProfileId?: string | null;
  syncWindowCount?: number;
  syncWindowDays?: number;
  pollIntervalSecs?: number;
  enabled?: boolean;
  sortOrder?: number;
}

export interface NetworkProfileDto {
  id: string;
  name: string;
  kind: NetworkProfileKind;
  host: string;
  port: number;
  username?: string | null;
  hasSecret: boolean;
  sshAuthKind?: SshAuthKind | null;
  sshPrivateKeyPath?: string | null;
  hasSshKeyPassphrase: boolean;
  sshHostKeyFingerprint?: string | null;
  connectTimeoutMs: number;
  isDefaultPrimary: boolean;
  isDefaultFallback: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface NetworkProfileInput {
  id?: string | null;
  name: string;
  kind: NetworkProfileKind;
  host: string;
  port: number;
  username?: string | null;
  /** Proxy password or SSH login password, persisted to OS Keyring only. */
  secret?: string | null;
  sshAuthKind?: SshAuthKind | null;
  sshPrivateKeyPath?: string | null;
  /** Optional SSH private key passphrase, persisted to OS Keyring only. */
  sshKeyPassphrase?: string | null;
  connectTimeoutMs?: number;
  isDefaultPrimary?: boolean;
  isDefaultFallback?: boolean;
}

export interface ActiveRouteInfo {
  accountId?: string | null;
  effectiveKind: EffectiveRouteKind;
  profileId?: string | null;
  profileName?: string | null;
  isFailover: boolean;
  lastLatencyMs?: number | null;
  lastError?: string | null;
  updatedAt: number;
}

export interface SshHostKeyUntrustedInfo {
  profileId: string;
  host: string;
  port: number;
  fingerprint: string;
  expectedFingerprint?: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  latencyMs?: number | null;
  message: string;
  route?: ActiveRouteInfo | null;
  imapOk?: boolean | null;
  smtpOk?: boolean | null;
  sshHostKeyUntrusted?: SshHostKeyUntrustedInfo | null;
}

export interface FolderDto {
  id: string;
  accountId: string;
  remoteName: string;
  displayName: string;
  role: FolderRole;
  delimiter: string;
  selectable: boolean;
  unreadCount: number;
  totalCount: number;
  sortOrder: number;
  hasMoreOlder?: boolean;
}

export interface MessageSummaryDto {
  id: string;
  accountId: string;
  folderId: string;
  uid: number;
  threadKey?: string | null;
  subject: string;
  fromName?: string | null;
  fromAddr: string;
  to: EmailAddress[];
  dateTs: number;
  snippet: string;
  hasAttachments: boolean;
  hasInlineImages: boolean;
  hasRemoteImages: boolean;
  isSeen: boolean;
  isFlagged: boolean;
  isAnswered: boolean;
  isDraft: boolean;
  sizeBytes: number;
}

export interface AttachmentDto {
  id: string;
  messageId: string;
  partId: string;
  filename: string;
  contentType: string;
  contentId?: string | null;
  disposition: 'attachment' | 'inline';
  sizeBytes: number;
  localPath?: string | null;
  downloadedAt?: number | null;
}

export interface InlineImageDto {
  cid: string;
  dataUrl: string;
}

export interface TranslateEmailResult {
  messageId: string;
  detectedSourceLang?: string | null;
  targetLang: string;
  translatedSubject?: string | null;
  translatedText: string;
  truncated: boolean;
  engine: string;
}

export interface MessageDetailDto extends MessageSummaryDto {
  messageIdHeader?: string | null;
  inReplyTo?: string | null;
  referencesHeader?: string | null;
  cc: EmailAddress[];
  bcc: EmailAddress[];
  replyTo: EmailAddress[];
  bodyText?: string | null;
  bodyHtml?: string | null;
  bodyFetched: boolean;
  rawCharset?: string | null;
  attachments: AttachmentDto[];
  inlineImages: InlineImageDto[];
}

export interface SearchQuery {
  accountId?: string | null;
  folderId?: string | null;
  /** When true, aggregates all accounts' INBOX folders. */
  unifiedInbox?: boolean;
  text?: string | null;
  unreadOnly?: boolean;
  flaggedOnly?: boolean;
  hasAttachmentsOnly?: boolean;
  offset?: number;
  limit?: number;
}

export interface PagedMessages {
  items: MessageSummaryDto[];
  total: number;
  hasMore: boolean;
  hasMoreOlderOnServer: boolean;
}

export interface UnreadSummaryDto {
  totalUnread: number;
  byAccount: Record<string, number>;
  byFolder: Record<string, number>;
}

export interface DraftAttachmentDto {
  path: string;
  filename: string;
  contentType: string;
  sizeBytes: number;
}

export interface DraftDto {
  id?: string | null;
  accountId: string;
  mode: DraftMode;
  replyToMessageId?: string | null;
  to: EmailAddress[];
  cc: EmailAddress[];
  bcc: EmailAddress[];
  subject: string;
  bodyHtml: string;
  bodyText: string;
  attachments: DraftAttachmentDto[];
  updatedAt?: number;
}

export interface SendMailInput {
  accountId: string;
  draftId?: string | null;
  mode: DraftMode;
  replyToMessageId?: string | null;
  inReplyTo?: string | null;
  references?: string | null;
  to: EmailAddress[];
  cc: EmailAddress[];
  bcc: EmailAddress[];
  subject: string;
  bodyHtml: string;
  bodyText: string;
  attachments: DraftAttachmentDto[];
}

export interface AppSettings {
  theme: ThemeMode;
  pollIntervalSecs: number;
  closeToTray: boolean;
  autostart: boolean;
  blockRemoteImagesByDefault: boolean;
  desktopNotifications: boolean;
  syncWindowCount: number;
  syncWindowDays: number;
}

// ============================================================================
// Tauri Event Payloads (§6.3)
// ============================================================================

export interface MailNewEvent {
  accountId: string;
  folderId: string;
  count: number;
  latestSubject: string;
  latestFrom: string;
}

export interface MailUpdatedEvent {
  accountId: string;
  folderId: string;
}

export interface SyncStatusEvent {
  accountId: string;
  state: SyncWorkerState;
  message?: string | null;
}

export interface AuthExpiredEvent {
  accountId: string;
  email: string;
  reason: string;
}

export interface SshHostKeyPromptEvent {
  profileId: string;
  host: string;
  port: number;
  fingerprint: string;
  expectedFingerprint?: string | null;
}

export interface MailDockEventMap {
  'mail:new': MailNewEvent;
  'mail:updated': MailUpdatedEvent;
  'sync:status': SyncStatusEvent;
  'route:changed': ActiveRouteInfo;
  'auth:expired': AuthExpiredEvent;
  'ssh:host_key_prompt': SshHostKeyPromptEvent;
}

export type MailDockEventName = keyof MailDockEventMap;
