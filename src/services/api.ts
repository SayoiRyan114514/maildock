import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { openPath, openUrl } from '@tauri-apps/plugin-opener';
import type {
  AccountDto,
  AccountInput,
  ActiveRouteInfo,
  AppSettings,
  ConnectionTestResult,
  DraftAttachmentDto,
  DraftDto,
  FolderDto,
  MailDockEventMap,
  MailDockEventName,
  MessageDetailDto,
  NetworkProfileDto,
  NetworkProfileInput,
  PagedMessages,
  ProviderPresetDto,
  SearchQuery,
  SendMailInput,
  TranslateEmailResult,
  UnreadSummaryDto,
} from '../types/ipc';
import { mockApi } from './mockApi';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && typeof window.__TAURI_INTERNALS__ !== 'undefined';
}

function guessMimeFromFilename(filename: string): string {
  const lower = filename.toLowerCase();
  if (lower.endsWith('.pdf')) return 'application/pdf';
  if (lower.endsWith('.png')) return 'image/png';
  if (lower.endsWith('.jpg') || lower.endsWith('.jpeg')) return 'image/jpeg';
  if (lower.endsWith('.gif')) return 'image/gif';
  if (lower.endsWith('.webp')) return 'image/webp';
  if (lower.endsWith('.xlsx'))
    return 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';
  if (lower.endsWith('.docx'))
    return 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';
  if (lower.endsWith('.zip')) return 'application/zip';
  if (lower.endsWith('.txt') || lower.endsWith('.md')) return 'text/plain';
  return 'application/octet-stream';
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

export const api = {
  isTauri: isTauriRuntime,

  // =========================================================================
  // Accounts & Auth (§6.2)
  // =========================================================================
  listProviderPresets(): Promise<ProviderPresetDto[]> {
    if (!isTauriRuntime()) return mockApi.listProviderPresets();
    return invoke<ProviderPresetDto[]>('list_provider_presets');
  },

  listAccounts(): Promise<AccountDto[]> {
    if (!isTauriRuntime()) return mockApi.listAccounts();
    return invoke<AccountDto[]>('list_accounts');
  },

  upsertAccount(input: AccountInput): Promise<AccountDto> {
    if (!isTauriRuntime()) return mockApi.upsertAccount(input);
    return invoke<AccountDto>('upsert_account', { input });
  },

  deleteAccount(accountId: string): Promise<void> {
    if (!isTauriRuntime()) return mockApi.deleteAccount(accountId);
    return invoke<void>('delete_account', { accountId });
  },

  startOauthLogin(accountId: string): Promise<AccountDto> {
    if (!isTauriRuntime()) return mockApi.startOauthLogin(accountId);
    return invoke<AccountDto>('start_oauth_login', { accountId });
  },

  testAccountConnection(accountId: string): Promise<ConnectionTestResult> {
    if (!isTauriRuntime()) return mockApi.testAccountConnection(accountId);
    return invoke<ConnectionTestResult>('test_account_connection', { accountId });
  },

  // =========================================================================
  // Network Profiles & VPS Failover (§6.2)
  // =========================================================================
  listNetworkProfiles(): Promise<NetworkProfileDto[]> {
    if (!isTauriRuntime()) return mockApi.listNetworkProfiles();
    return invoke<NetworkProfileDto[]>('list_network_profiles');
  },

  upsertNetworkProfile(input: NetworkProfileInput): Promise<NetworkProfileDto> {
    if (!isTauriRuntime()) return mockApi.upsertNetworkProfile(input);
    return invoke<NetworkProfileDto>('upsert_network_profile', { input });
  },

  deleteNetworkProfile(profileId: string): Promise<void> {
    if (!isTauriRuntime()) return mockApi.deleteNetworkProfile(profileId);
    return invoke<void>('delete_network_profile', { profileId });
  },

  testNetworkProfile(profileId: string): Promise<ConnectionTestResult> {
    if (!isTauriRuntime()) return mockApi.testNetworkProfile(profileId);
    return invoke<ConnectionTestResult>('test_network_profile', { profileId });
  },

  acceptSshHostKey(profileId: string, fingerprint: string): Promise<void> {
    if (!isTauriRuntime()) return mockApi.acceptSshHostKey(profileId, fingerprint);
    return invoke<void>('accept_ssh_host_key', { profileId, fingerprint });
  },

  getRouteStatuses(): Promise<ActiveRouteInfo[]> {
    if (!isTauriRuntime()) return mockApi.getRouteStatuses();
    return invoke<ActiveRouteInfo[]>('get_route_statuses');
  },

  reprobeRoutes(accountId?: string | null): Promise<ActiveRouteInfo[]> {
    if (!isTauriRuntime()) return mockApi.reprobeRoutes(accountId);
    return invoke<ActiveRouteInfo[]>('reprobe_routes', { accountId: accountId ?? null });
  },

  // =========================================================================
  // Folders & Messages (§6.2)
  // =========================================================================
  listFolders(accountId: string): Promise<FolderDto[]> {
    if (!isTauriRuntime()) return mockApi.listFolders(accountId);
    return invoke<FolderDto[]>('list_folders', { accountId });
  },

  listMessages(query: SearchQuery): Promise<PagedMessages> {
    if (!isTauriRuntime()) return mockApi.listMessages(query);
    return invoke<PagedMessages>('list_messages', { query });
  },

  getMessageDetail(messageId: string, forceRefetch = false): Promise<MessageDetailDto> {
    if (!isTauriRuntime()) return mockApi.getMessageDetail(messageId, forceRefetch);
    return invoke<MessageDetailDto>('get_message_detail', { messageId, forceRefetch });
  },

  translateMessage(messageId: string, targetLang: string): Promise<TranslateEmailResult> {
    if (!isTauriRuntime()) return mockApi.translateMessage(messageId, targetLang);
    return invoke<TranslateEmailResult>('translate_message', { messageId, targetLang });
  },

  loadOlderMessages(folderId: string, batchSize?: number | null): Promise<number> {
    if (!isTauriRuntime()) return mockApi.loadOlderMessages(folderId, batchSize);
    return invoke<number>('load_older_messages', {
      folderId,
      batchSize: batchSize ?? null,
    });
  },

  setMessageFlags(
    messageIds: string[],
    seen?: boolean | null,
    flagged?: boolean | null,
  ): Promise<void> {
    if (!isTauriRuntime()) return mockApi.setMessageFlags(messageIds, seen, flagged);
    return invoke<void>('set_message_flags', {
      messageIds,
      seen: seen ?? null,
      flagged: flagged ?? null,
    });
  },

  markAllRead(scope: {
    accountId?: string | null;
    folderId?: string | null;
    unifiedInbox: boolean;
  }): Promise<number> {
    if (!isTauriRuntime()) return mockApi.markAllRead(scope);
    return invoke<number>('mark_all_read', {
      accountId: scope.accountId ?? null,
      folderId: scope.folderId ?? null,
      unifiedInbox: scope.unifiedInbox,
    });
  },

  moveMessages(messageIds: string[], targetFolderId: string): Promise<void> {
    if (!isTauriRuntime()) return mockApi.moveMessages(messageIds, targetFolderId);
    return invoke<void>('move_messages', { messageIds, targetFolderId });
  },

  deleteMessages(messageIds: string[], permanent = false): Promise<void> {
    if (!isTauriRuntime()) return mockApi.deleteMessages(messageIds, permanent);
    return invoke<void>('delete_messages', { messageIds, permanent });
  },

  downloadAttachment(attachmentId: string): Promise<string> {
    if (!isTauriRuntime()) return mockApi.downloadAttachment(attachmentId);
    return invoke<string>('download_attachment', { attachmentId });
  },

  getUnreadSummary(): Promise<UnreadSummaryDto> {
    if (!isTauriRuntime()) return mockApi.getUnreadSummary();
    return invoke<UnreadSummaryDto>('get_unread_summary');
  },

  // =========================================================================
  // Compose & Drafts (§6.2)
  // =========================================================================
  sendMail(input: SendMailInput): Promise<void> {
    if (!isTauriRuntime()) return mockApi.sendMail(input);
    return invoke<void>('send_mail', { input });
  },

  listDrafts(accountId?: string | null): Promise<DraftDto[]> {
    if (!isTauriRuntime()) return mockApi.listDrafts(accountId);
    return invoke<DraftDto[]>('list_drafts', { accountId: accountId ?? null });
  },

  saveDraft(draft: DraftDto): Promise<DraftDto> {
    if (!isTauriRuntime()) return mockApi.saveDraft(draft);
    return invoke<DraftDto>('save_draft', { draft });
  },

  deleteDraft(draftId: string): Promise<void> {
    if (!isTauriRuntime()) return mockApi.deleteDraft(draftId);
    return invoke<void>('delete_draft', { draftId });
  },

  // =========================================================================
  // Sync & Settings (§6.2)
  // =========================================================================
  triggerSync(accountId?: string | null): Promise<void> {
    if (!isTauriRuntime()) return mockApi.triggerSync(accountId);
    return invoke<void>('trigger_sync', { accountId: accountId ?? null });
  },

  getSettings(): Promise<AppSettings> {
    if (!isTauriRuntime()) return mockApi.getSettings();
    return invoke<AppSettings>('get_settings');
  },

  updateSettings(settings: AppSettings): Promise<AppSettings> {
    if (!isTauriRuntime()) return mockApi.updateSettings(settings);
    return invoke<AppSettings>('update_settings', { settings });
  },

  sendTestNotification(): Promise<void> {
    if (!isTauriRuntime()) return mockApi.sendTestNotification();
    return invoke<void>('send_test_notification');
  },

  quitApp(): Promise<void> {
    if (!isTauriRuntime()) return mockApi.quitApp();
    return invoke<void>('quit_app');
  },

  // =========================================================================
  // Tauri Events (§6.3)
  // =========================================================================
  async listenEvent<K extends MailDockEventName>(
    event: K,
    handler: (payload: MailDockEventMap[K]) => void,
  ): Promise<() => void> {
    if (!isTauriRuntime()) {
      return mockApi.listen(event, handler);
    }
    const unlisten = await listen<MailDockEventMap[K]>(event, (ev) => {
      handler(ev.payload);
    });
    return unlisten;
  },

  // =========================================================================
  // Desktop Native Dialog & Opener Helpers
  // =========================================================================
  async pickSshPrivateKeyPath(): Promise<string | null> {
    if (!isTauriRuntime()) {
      return 'C:\\Users\\demo\\.ssh\\id_ed25519';
    }
    const selected = await openFileDialog({
      title: '选择 SSH 私钥文件',
      multiple: false,
      directory: false,
    });
    if (typeof selected === 'string') return selected;
    return null;
  },

  async pickAttachments(): Promise<DraftAttachmentDto[]> {
    if (!isTauriRuntime()) {
      return [
        {
          path: 'C:\\Users\\demo\\Documents\\项目方案_v1.pdf',
          filename: '项目方案_v1.pdf',
          contentType: 'application/pdf',
          sizeBytes: 312400,
        },
      ];
    }
    const selected = await openFileDialog({
      title: '选择邮件附件',
      multiple: true,
      directory: false,
    });
    const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
    return paths.map((p) => {
      const name = basename(p);
      return {
        path: p,
        filename: name,
        contentType: guessMimeFromFilename(name),
        sizeBytes: 0,
      };
    });
  },

  async openExternalUrl(url: string): Promise<void> {
    if (!isTauriRuntime()) {
      window.open(url, '_blank', 'noopener,noreferrer');
      return;
    }
    await openUrl(url);
  },

  async openLocalFile(path: string): Promise<void> {
    if (!isTauriRuntime()) {
      return;
    }
    await openPath(path);
  },
};
