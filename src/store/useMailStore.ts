import { create } from 'zustand';
import { api } from '../services/api';
import { buildQuotedReplyHtml } from '../services/sanitize';
import type {
  AccountDto,
  ActiveRouteInfo,
  AppSettings,
  DraftDto,
  DraftMode,
  FolderDto,
  MessageDetailDto,
  MessageSummaryDto,
  NetworkProfileDto,
  ProviderPresetDto,
  SearchQuery,
  SshHostKeyPromptEvent,
  SyncStatusEvent,
  UnreadSummaryDto,
} from '../types/ipc';

export type NavSelection =
  | { kind: 'unified' }
  | { kind: 'account'; accountId: string }
  | { kind: 'folder'; accountId: string; folderId: string };

export type FilterChip = 'all' | 'unread' | 'flagged' | 'attachments';
export type SettingsTab = 'accounts' | 'network' | 'general';

export interface ToastItem {
  id: string;
  tone: 'info' | 'success' | 'warning' | 'error';
  text: string;
}

interface MailStoreState {
  // Core hydrated state
  hydrated: boolean;
  presets: ProviderPresetDto[];
  accounts: AccountDto[];
  foldersByAccount: Record<string, FolderDto[]>;
  networkProfiles: NetworkProfileDto[];
  routesByAccount: Record<string, ActiveRouteInfo>;
  syncStatusByAccount: Record<string, SyncStatusEvent>;
  unreadSummary: UnreadSummaryDto;
  settings: AppSettings;
  resolvedTheme: 'light' | 'dark';

  // Navigation & message list
  selection: NavSelection;
  searchText: string;
  filterChip: FilterChip;
  listLimit: number;
  messages: MessageSummaryDto[];
  totalMessages: number;
  hasMoreOlderOnServer: boolean;
  loadingMessages: boolean;
  loadingOlder: boolean;
  markingAllRead: boolean;
  pendingManualSyncAccounts: Record<string, boolean>;

  // Reader pane
  selectedMessageId: string | null;
  activeMessage: MessageDetailDto | null;
  loadingDetail: boolean;
  allowedRemoteImageIds: Record<string, boolean>;

  // Modals & prompts
  composeOpen: boolean;
  composeDraft: DraftDto | null;
  composeContextMessage: MessageDetailDto | null;
  settingsOpen: boolean;
  settingsTab: SettingsTab;
  wizardOpen: boolean;
  editingAccount: AccountDto | null;
  sshPrompt: SshHostKeyPromptEvent | null;
  toasts: ToastItem[];

  // Actions
  bootstrap: () => Promise<void>;
  subscribeEvents: () => Promise<() => void>;
  refreshAccountsAndFolders: () => Promise<void>;
  refreshNetworkProfiles: () => Promise<void>;
  refreshRouteStatuses: () => Promise<void>;
  refreshMessages: () => Promise<void>;
  selectUnifiedInbox: () => Promise<void>;
  selectAccount: (accountId: string) => Promise<void>;
  selectFolder: (accountId: string, folderId: string) => Promise<void>;
  setSearchText: (text: string) => void;
  setFilterChip: (chip: FilterChip) => Promise<void>;
  selectMessage: (messageId: string | null) => Promise<void>;
  loadOlderInCurrentView: () => Promise<void>;
  allowRemoteImagesForMessage: (messageId: string) => void;
  toggleMessageFlag: (messageId: string, flagged: boolean) => Promise<void>;
  toggleMessageSeen: (messageId: string, seen: boolean) => Promise<void>;
  markAllReadInCurrentView: () => Promise<void>;
  deleteMessage: (messageId: string, permanent?: boolean) => Promise<void>;
  triggerSync: (accountId?: string | null) => Promise<void>;
  reprobeRoutes: (accountId?: string | null) => Promise<void>;
  updateSettings: (next: AppSettings) => Promise<void>;
  setResolvedTheme: (theme: 'light' | 'dark') => void;

  // Modal controls
  openCompose: (mode?: DraftMode, source?: MessageDetailDto | null) => void;
  closeCompose: () => void;
  openSettings: (tab?: SettingsTab) => void;
  closeSettings: () => void;
  openAccountWizard: (account?: AccountDto | null) => void;
  closeAccountWizard: () => void;
  setSshPrompt: (prompt: SshHostKeyPromptEvent | null) => void;
  acceptSshPrompt: () => Promise<void>;
  pushToast: (tone: ToastItem['tone'], text: string) => void;
  dismissToast: (id: string) => void;
}

const DEFAULT_LIST_LIMIT = 200;
const MAX_LIST_LIMIT = 2000;

const DEFAULT_SETTINGS: AppSettings = {
  theme: 'system',
  pollIntervalSecs: 20,
  closeToTray: true,
  autostart: false,
  blockRemoteImagesByDefault: true,
  desktopNotifications: true,
  syncWindowCount: 200,
  syncWindowDays: 90,
};

function computeQuery(state: MailStoreState): SearchQuery {
  const base: SearchQuery = {
    text: state.searchText.trim() || null,
    unreadOnly: state.filterChip === 'unread',
    flaggedOnly: state.filterChip === 'flagged',
    hasAttachmentsOnly: state.filterChip === 'attachments',
    offset: 0,
    limit: state.listLimit,
  };

  if (state.selection.kind === 'unified') {
    base.unifiedInbox = true;
  } else if (state.selection.kind === 'account') {
    base.accountId = state.selection.accountId;
    base.unifiedInbox = false;
  } else {
    base.accountId = state.selection.accountId;
    base.folderId = state.selection.folderId;
  }
  return base;
}

function buildReplyDraft(
  defaultAccountId: string,
  mode: DraftMode,
  source?: MessageDetailDto | null,
): DraftDto {
  if (!source || mode === 'new') {
    return {
      id: null,
      accountId: defaultAccountId,
      mode: 'new',
      replyToMessageId: null,
      to: [],
      cc: [],
      bcc: [],
      subject: '',
      bodyHtml: '',
      bodyText: '',
      attachments: [],
    };
  }

  const accountId = source.accountId || defaultAccountId;
  const dateLabel = new Date(source.dateTs * 1000).toLocaleString('zh-CN');
  const quotedBody = buildQuotedReplyHtml({
    mode,
    dateLabel,
    fromName: source.fromName,
    fromAddr: source.fromAddr,
    subject: source.subject,
    bodyHtml: source.bodyHtml,
    bodyText: source.bodyText,
    inlineImages: source.inlineImages ?? [],
  });
  const quotedText = `\n\n> 在 ${dateLabel}，${source.fromName || source.fromAddr} 写道：\n> ${(source.bodyText ?? source.snippet).replace(/\n/g, '\n> ')}`;

  if (mode === 'forward') {
    const subj = /^fwd?:/i.test(source.subject) ? source.subject : `Fwd: ${source.subject}`;
    return {
      id: null,
      accountId,
      mode: 'forward',
      replyToMessageId: source.id,
      to: [],
      cc: [],
      bcc: [],
      subject: subj,
      bodyHtml: quotedBody,
      bodyText: quotedText,
      attachments: [],
    };
  }

  const subj = /^re:/i.test(source.subject) ? source.subject : `Re: ${source.subject}`;
  const replyTo =
    source.replyTo.length > 0
      ? source.replyTo
      : [{ name: source.fromName ?? null, addr: source.fromAddr }];

  const cc =
    mode === 'reply_all'
      ? [...source.to, ...source.cc].filter(
          (item, idx, arr) =>
            item.addr.toLowerCase() !== source.fromAddr.toLowerCase() &&
            arr.findIndex((other) => other.addr.toLowerCase() === item.addr.toLowerCase()) === idx,
        )
      : [];

  return {
    id: null,
    accountId,
    mode,
    replyToMessageId: source.id,
    to: replyTo,
    cc,
    bcc: [],
    subject: subj,
    bodyHtml: quotedBody,
    bodyText: quotedText,
    attachments: [],
  };
}

export const useMailStore = create<MailStoreState>((set, get) => ({
  hydrated: false,
  presets: [],
  accounts: [],
  foldersByAccount: {},
  networkProfiles: [],
  routesByAccount: {},
  syncStatusByAccount: {},
  unreadSummary: { totalUnread: 0, byAccount: {}, byFolder: {} },
  settings: DEFAULT_SETTINGS,
  resolvedTheme: 'light',

  selection: { kind: 'unified' },
  searchText: '',
  filterChip: 'all',
  listLimit: DEFAULT_LIST_LIMIT,
  messages: [],
  totalMessages: 0,
  hasMoreOlderOnServer: false,
  loadingMessages: false,
  loadingOlder: false,
  markingAllRead: false,
  pendingManualSyncAccounts: {},

  selectedMessageId: null,
  activeMessage: null,
  loadingDetail: false,
  allowedRemoteImageIds: {},

  composeOpen: false,
  composeDraft: null,
  composeContextMessage: null,
  settingsOpen: false,
  settingsTab: 'accounts',
  wizardOpen: false,
  editingAccount: null,
  sshPrompt: null,
  toasts: [],

  pushToast(tone, text) {
    const id = `toast-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, tone, text }] }));
    setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, 4000);
  },

  dismissToast(id) {
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
  },

  setResolvedTheme(theme) {
    set({ resolvedTheme: theme });
  },

  async bootstrap() {
    try {
      const [presets, settings, networkProfiles] = await Promise.all([
        api.listProviderPresets(),
        api.getSettings(),
        api.listNetworkProfiles(),
      ]);
      set({ presets, settings, networkProfiles });
      await Promise.all([
        get().refreshAccountsAndFolders(),
        get().refreshRouteStatuses(),
      ]);
      await get().refreshMessages();
      const first = get().messages[0];
      if (first) {
        await get().selectMessage(first.id);
      }
      set({ hydrated: true });
    } catch (err) {
      get().pushToast('error', `初始化数据失败：${err instanceof Error ? err.message : String(err)}`);
      set({ hydrated: true });
    }
  },

  async subscribeEvents() {
    const unsubs = await Promise.all([
      api.listenEvent('mail:new', (ev) => {
        get().pushToast('info', `新邮件 (${ev.count})：${ev.latestSubject}`);
        void get().refreshAccountsAndFolders();
        void get().refreshMessages();
      }),
      api.listenEvent('mail:updated', () => {
        void get().refreshAccountsAndFolders();
        void get().refreshMessages();
      }),
      api.listenEvent('sync:status', (ev) => {
        const wasPending = Boolean(get().pendingManualSyncAccounts[ev.accountId]);
        let completedManualSync = false;

        set((s) => {
          const nextPending = { ...s.pendingManualSyncAccounts };
          if (wasPending && (ev.state === 'idle' || ev.state === 'error')) {
            delete nextPending[ev.accountId];
            if (ev.state === 'idle' && Object.keys(nextPending).length === 0) {
              completedManualSync = true;
            }
          }
          return {
            syncStatusByAccount: {
              ...s.syncStatusByAccount,
              [ev.accountId]: ev,
            },
            pendingManualSyncAccounts: nextPending,
          };
        });

        if (wasPending && ev.state === 'idle') {
          void get().refreshAccountsAndFolders();
          void get().refreshMessages();
          if (completedManualSync) {
            get().pushToast('success', '邮箱同步已完成');
          }
        } else if (wasPending && ev.state === 'error') {
          get().pushToast('error', ev.message ? `同步失败：${ev.message}` : '邮箱同步出错');
        }
      }),
      api.listenEvent('route:changed', (info) => {
        if (!info.accountId) return;
        const accId = info.accountId;
        set((s) => ({
          routesByAccount: {
            ...s.routesByAccount,
            [accId]: info,
          },
        }));
      }),
      api.listenEvent('auth:expired', (ev) => {
        get().pushToast('warning', `${ev.email} 认证已过期：${ev.reason}`);
      }),
      api.listenEvent('ssh:host_key_prompt', (ev) => {
        set({ sshPrompt: ev });
      }),
    ]);

    return () => {
      for (const unsub of unsubs) {
        unsub();
      }
    };
  },

  async refreshAccountsAndFolders() {
    const [accounts, unreadSummary] = await Promise.all([
      api.listAccounts(),
      api.getUnreadSummary(),
    ]);
    const folderEntries = await Promise.all(
      accounts.map(async (acc) => [acc.id, await api.listFolders(acc.id)] as const),
    );
    const foldersByAccount: Record<string, FolderDto[]> = {};
    for (const [accId, list] of folderEntries) {
      foldersByAccount[accId] = list;
    }
    set({ accounts, foldersByAccount, unreadSummary });
  },

  async refreshNetworkProfiles() {
    const networkProfiles = await api.listNetworkProfiles();
    set({ networkProfiles });
  },

  async refreshRouteStatuses() {
    const list = await api.getRouteStatuses();
    const map: Record<string, ActiveRouteInfo> = {};
    for (const item of list) {
      if (item.accountId) {
        map[item.accountId] = item;
      }
    }
    set({ routesByAccount: map });
  },

  async refreshMessages() {
    set({ loadingMessages: true });
    try {
      const paged = await api.listMessages(computeQuery(get()));
      set({
        messages: paged.items,
        totalMessages: paged.total,
        hasMoreOlderOnServer: paged.hasMoreOlderOnServer,
        loadingMessages: false,
      });
    } catch (err) {
      set({ loadingMessages: false });
      get().pushToast('error', `加载邮件列表失败：${err instanceof Error ? err.message : String(err)}`);
    }
  },

  async selectUnifiedInbox() {
    set({ selection: { kind: 'unified' }, listLimit: DEFAULT_LIST_LIMIT });
    await get().refreshMessages();
  },

  async selectAccount(accountId) {
    set({ selection: { kind: 'account', accountId }, listLimit: DEFAULT_LIST_LIMIT });
    await get().refreshMessages();
  },

  async selectFolder(accountId, folderId) {
    set({ selection: { kind: 'folder', accountId, folderId }, listLimit: DEFAULT_LIST_LIMIT });
    await get().refreshMessages();
  },

  setSearchText(text) {
    set({ searchText: text, listLimit: DEFAULT_LIST_LIMIT });
  },

  async setFilterChip(chip) {
    set({ filterChip: chip, listLimit: DEFAULT_LIST_LIMIT });
    await get().refreshMessages();
  },

  async selectMessage(messageId) {
    if (!messageId) {
      set({ selectedMessageId: null, activeMessage: null });
      return;
    }
    set({ selectedMessageId: messageId, loadingDetail: true });
    try {
      const detail = await api.getMessageDetail(messageId, false);
      set({ activeMessage: detail, loadingDetail: false });

      if (!detail.isSeen) {
        await api.setMessageFlags([detail.id], true, null);
        set((s) => ({
          activeMessage:
            s.activeMessage?.id === detail.id ? { ...s.activeMessage, isSeen: true } : s.activeMessage,
          messages: s.messages.map((m) => (m.id === detail.id ? { ...m, isSeen: true } : m)),
        }));
        void get().refreshAccountsAndFolders();
      }
    } catch (err) {
      set({ loadingDetail: false });
      get().pushToast('error', `读取邮件详情失败：${err instanceof Error ? err.message : String(err)}`);
    }
  },

  async loadOlderInCurrentView() {
    const sel = get().selection;
    let targetFolderId: string | null = null;
    if (sel.kind === 'folder') {
      targetFolderId = sel.folderId;
    } else if (sel.kind === 'account') {
      const folders = get().foldersByAccount[sel.accountId] ?? [];
      const inbox = folders.find((f) => f.role === 'inbox' && f.hasMoreOlder);
      const sent = folders.find((f) => f.role === 'sent' && f.hasMoreOlder);
      targetFolderId = inbox?.id ?? sent?.id ?? null;
    } else {
      // Pick first inbox with more older messages
      for (const folders of Object.values(get().foldersByAccount)) {
        const inbox = folders.find((f) => f.role === 'inbox' && f.hasMoreOlder);
        if (inbox) {
          targetFolderId = inbox.id;
          break;
        }
      }
    }
    if (!targetFolderId) return;

    set({ loadingOlder: true });
    try {
      const loaded = await api.loadOlderMessages(targetFolderId, 100);
      if (loaded > 0) {
        set((s) => ({
          listLimit: Math.min(MAX_LIST_LIMIT, s.listLimit + loaded),
        }));
        get().pushToast('success', `已加载 ${loaded} 封更早邮件`);
      } else {
        get().pushToast('info', '没有更多历史邮件了');
      }
      await Promise.all([get().refreshMessages(), get().refreshAccountsAndFolders()]);
    } catch (err) {
      get().pushToast('error', `加载历史邮件失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      set({ loadingOlder: false });
    }
  },

  allowRemoteImagesForMessage(messageId) {
    set((s) => ({
      allowedRemoteImageIds: { ...s.allowedRemoteImageIds, [messageId]: true },
    }));
  },

  async toggleMessageFlag(messageId, flagged) {
    await api.setMessageFlags([messageId], null, flagged);
    set((s) => ({
      messages: s.messages.map((m) => (m.id === messageId ? { ...m, isFlagged: flagged } : m)),
      activeMessage:
        s.activeMessage?.id === messageId ? { ...s.activeMessage, isFlagged: flagged } : s.activeMessage,
    }));
  },

  async toggleMessageSeen(messageId, seen) {
    await api.setMessageFlags([messageId], seen, null);
    set((s) => ({
      messages: s.messages.map((m) => (m.id === messageId ? { ...m, isSeen: seen } : m)),
      activeMessage:
        s.activeMessage?.id === messageId ? { ...s.activeMessage, isSeen: seen } : s.activeMessage,
    }));
    await get().refreshAccountsAndFolders();
  },

  async markAllReadInCurrentView() {
    if (get().markingAllRead) return;
    const sel = get().selection;
    const scope =
      sel.kind === 'unified'
        ? { unifiedInbox: true, accountId: null, folderId: null }
        : sel.kind === 'account'
          ? { unifiedInbox: false, accountId: sel.accountId, folderId: null }
          : { unifiedInbox: false, accountId: sel.accountId, folderId: sel.folderId };

    set({ markingAllRead: true });
    try {
      const marked = await api.markAllRead(scope);
      if (marked > 0) {
        set((s) => ({
          messages: s.messages.map((m) => ({ ...m, isSeen: true })),
          activeMessage: s.activeMessage ? { ...s.activeMessage, isSeen: true } : null,
        }));
        await Promise.all([get().refreshAccountsAndFolders(), get().refreshMessages()]);
        get().pushToast('success', `已将 ${marked} 封未读邮件标记为已读`);
      } else {
        get().pushToast('info', '当前没有未读邮件');
      }
    } catch (err) {
      get().pushToast(
        'error',
        `全部已读失败：${err instanceof Error ? err.message : String(err)}`,
      );
    } finally {
      set({ markingAllRead: false });
    }
  },

  async deleteMessage(messageId, permanent = false) {
    await api.deleteMessages([messageId], permanent);
    const remaining = get().messages.filter((m) => m.id !== messageId);
    set({
      messages: remaining,
      activeMessage: get().activeMessage?.id === messageId ? null : get().activeMessage,
      selectedMessageId: get().selectedMessageId === messageId ? null : get().selectedMessageId,
    });
    await get().refreshAccountsAndFolders();
    get().pushToast('info', permanent ? '已彻底删除邮件' : '已移至已删除');
  },

  async triggerSync(accountId) {
    try {
      const targetAccountIds = accountId
        ? [accountId]
        : get()
            .accounts.filter((acc) => acc.enabled)
            .map((acc) => acc.id);
      if (targetAccountIds.length > 0) {
        set((s) => {
          const next = { ...s.pendingManualSyncAccounts };
          for (const id of targetAccountIds) {
            next[id] = true;
          }
          return { pendingManualSyncAccounts: next };
        });
      }
      await api.triggerSync(accountId ?? null);
      get().pushToast('info', '已触发同步，正在后台拉取...');
    } catch (err) {
      if (accountId) {
        set((s) => {
          const next = { ...s.pendingManualSyncAccounts };
          delete next[accountId];
          return { pendingManualSyncAccounts: next };
        });
      } else {
        set({ pendingManualSyncAccounts: {} });
      }
      get().pushToast('error', `触发同步失败：${err instanceof Error ? err.message : String(err)}`);
    }
  },

  async reprobeRoutes(accountId) {
    try {
      const updated = await api.reprobeRoutes(accountId ?? null);
      const map: Record<string, ActiveRouteInfo> = { ...get().routesByAccount };
      for (const info of updated) {
        if (info.accountId) map[info.accountId] = info;
      }
      set({ routesByAccount: map });
      const failoverCount = updated.filter((r) => r.isFailover).length;
      get().pushToast(
        failoverCount > 0 ? 'warning' : 'success',
        failoverCount > 0
          ? `检测到本地代理离线，${failoverCount} 个海外账号已由 VPS 隧道自动接管`
          : '路由检测完成：海外账号优先路径已恢复直连/主代理',
      );
    } catch (err) {
      get().pushToast('error', `重新检测路由失败：${err instanceof Error ? err.message : String(err)}`);
    }
  },

  async updateSettings(next) {
    const saved = await api.updateSettings(next);
    set({ settings: saved });
    get().pushToast('success', '常规设置已保存');
  },

  openCompose(mode = 'new', source = null) {
    const defaultAccountId =
      source?.accountId ??
      (get().selection.kind === 'folder'
        ? (get().selection as { kind: 'folder'; accountId: string; folderId: string }).accountId
        : get().accounts[0]?.id ?? '');
    set({
      composeOpen: true,
      composeContextMessage: source,
      composeDraft: buildReplyDraft(defaultAccountId, mode, source),
    });
  },

  closeCompose() {
    set({ composeOpen: false, composeDraft: null, composeContextMessage: null });
  },

  openSettings(tab = 'accounts') {
    set({ settingsOpen: true, settingsTab: tab });
  },

  closeSettings() {
    set({ settingsOpen: false });
  },

  openAccountWizard(account = null) {
    set({ wizardOpen: true, editingAccount: account });
  },

  closeAccountWizard() {
    set({ wizardOpen: false, editingAccount: null });
  },

  setSshPrompt(prompt) {
    set({ sshPrompt: prompt });
  },

  async acceptSshPrompt() {
    const prompt = get().sshPrompt;
    if (!prompt) return;
    await api.acceptSshHostKey(prompt.profileId, prompt.fingerprint);
    set({ sshPrompt: null });
    await get().refreshNetworkProfiles();
    get().pushToast('success', '已信任并保存该 VPS 的 SSH 主机指纹');
  },
}));
