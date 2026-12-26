import { useState } from 'react';
import {
  Archive,
  ChevronDown,
  ChevronRight,
  FileText,
  Folder as FolderIcon,
  Inbox,
  Mail,
  PenSquare,
  Plus,
  RefreshCw,
  Send,
  Settings,
  ShieldAlert,
  Star,
  Trash2,
} from 'lucide-react';
import { api } from '../services/api';
import { useMailStore } from '../store/useMailStore';
import type { FolderRole } from '../types/ipc';
import { PROVIDER_META } from '../utils/format';
import { RouteBadge } from './RouteBadge';

function FolderRoleIcon({ role }: { role: FolderRole }) {
  switch (role) {
    case 'inbox':
      return <Inbox size={15} />;
    case 'sent':
      return <Send size={15} />;
    case 'drafts':
      return <FileText size={15} />;
    case 'trash':
      return <Trash2 size={15} />;
    case 'spam':
      return <ShieldAlert size={15} />;
    case 'archive':
      return <Archive size={15} />;
    case 'starred':
      return <Star size={15} />;
    default:
      return <FolderIcon size={15} />;
  }
}

export function Sidebar() {
  const accounts = useMailStore((s) => s.accounts);
  const foldersByAccount = useMailStore((s) => s.foldersByAccount);
  const routesByAccount = useMailStore((s) => s.routesByAccount);
  const syncStatusByAccount = useMailStore((s) => s.syncStatusByAccount);
  const unreadSummary = useMailStore((s) => s.unreadSummary);
  const selection = useMailStore((s) => s.selection);

  const selectUnifiedInbox = useMailStore((s) => s.selectUnifiedInbox);
  const selectAccount = useMailStore((s) => s.selectAccount);
  const selectFolder = useMailStore((s) => s.selectFolder);
  const openCompose = useMailStore((s) => s.openCompose);
  const openSettings = useMailStore((s) => s.openSettings);
  const openAccountWizard = useMailStore((s) => s.openAccountWizard);
  const triggerSync = useMailStore((s) => s.triggerSync);

  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [syncingAll, setSyncingAll] = useState(false);

  const toggleAccount = (accountId: string) => {
    setExpanded((prev) => ({ ...prev, [accountId]: !prev[accountId] }));
  };

  const handleSyncAll = async () => {
    setSyncingAll(true);
    try {
      await triggerSync(null);
    } finally {
      setSyncingAll(false);
    }
  };

  const isMock = !api.isTauri();

  return (
    <aside className="sidebar" aria-label="邮箱导航">
      <div className="sidebar-header">
        <div className="brand-row">
          <div className="brand-logo" aria-hidden="true">
            <Mail size={15} />
          </div>
          <span className="brand-name">MailDock</span>
          {isMock && (
            <span className="mode-pill" title="当前为浏览器预览模式，自动加载模拟数据">
              演示
            </span>
          )}
        </div>

        <button
          type="button"
          className="btn btn-ghost btn-icon"
          title="同步所有邮箱"
          onClick={() => void handleSyncAll()}
          disabled={syncingAll}
        >
          <RefreshCw size={15} className={syncingAll ? 'spin' : undefined} />
        </button>
      </div>

      <div className="sidebar-compose-wrap">
        <button
          type="button"
          className="btn btn-primary"
          style={{ width: '100%' }}
          onClick={() => openCompose('new')}
        >
          <PenSquare size={15} />
          <span>写邮件</span>
        </button>
      </div>

      <div className="sidebar-scroll">
        <button
          type="button"
          className={`nav-item ${selection.kind === 'unified' ? 'active' : ''}`}
          onClick={() => void selectUnifiedInbox()}
        >
          <span className="nav-item-left">
            <Inbox size={16} />
            <span className="nav-item-label">统一收件箱</span>
          </span>
          {unreadSummary.totalUnread > 0 && (
            <span className="unread-badge">{unreadSummary.totalUnread}</span>
          )}
        </button>

        <div className="sidebar-section-label">邮箱账号 ({accounts.length})</div>

        {accounts.map((acc) => {
          const isExpanded = Boolean(expanded[acc.id]);
          const isAccountActive =
            selection.kind === 'account' && selection.accountId === acc.id;
          const folders = foldersByAccount[acc.id] ?? [];
          const route = routesByAccount[acc.id];
          const syncState = syncStatusByAccount[acc.id];
          const meta = PROVIDER_META[acc.provider];
          const accountUnread = unreadSummary.byAccount[acc.id] ?? 0;
          const showRoutePill =
            acc.routeMode !== 'direct' || (route && route.effectiveKind !== 'direct');

          return (
            <div key={acc.id} className="account-group">
              <div
                className={`account-header ${isAccountActive ? 'active' : ''}`}
                onClick={() => void selectAccount(acc.id)}
                role="button"
                tabIndex={0}
                title={`点击查看 ${acc.displayName} 的收发邮件`}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    void selectAccount(acc.id);
                  }
                }}
              >
                <div className="account-header-main">
                  <button
                    type="button"
                    className="account-chevron-btn"
                    aria-label={isExpanded ? '收起文件夹' : '展开细分文件夹'}
                    title={isExpanded ? '收起文件夹' : '展开细分文件夹'}
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleAccount(acc.id);
                    }}
                  >
                    {isExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                  </button>
                  <span
                    className="provider-chip"
                    style={{ color: meta.color, backgroundColor: meta.bgTint }}
                  >
                    {meta.shortLabel}
                  </span>
                  <span className="account-title" title={acc.displayName}>
                    {acc.displayName}
                  </span>
                </div>

                {syncState?.state === 'syncing' ? (
                  <RefreshCw size={12} className="spin" style={{ color: 'var(--accent)' }} />
                ) : accountUnread > 0 ? (
                  <span className="unread-badge">{accountUnread}</span>
                ) : null}
              </div>

              <div className="account-subrow">
                <span className="account-email" title={acc.email}>
                  {acc.email}
                </span>
                {showRoutePill && (
                  <RouteBadge
                    route={route}
                    fallbackMode={acc.routeMode}
                    compact
                    onClick={() => openSettings('network')}
                  />
                )}
              </div>

              {isExpanded && (
                <div className="folder-tree">
                  {folders.map((folder) => {
                    const isActive =
                      selection.kind === 'folder' && selection.folderId === folder.id;
                    return (
                      <button
                        key={folder.id}
                        type="button"
                        className={`nav-item ${isActive ? 'active' : ''}`}
                        onClick={() => void selectFolder(acc.id, folder.id)}
                      >
                        <span className="nav-item-left">
                          <FolderRoleIcon role={folder.role} />
                          <span className="nav-item-label">{folder.displayName}</span>
                        </span>
                        {folder.unreadCount > 0 && (
                          <span className="unread-badge">{folder.unreadCount}</span>
                        )}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          );
        })}

        {accounts.length === 0 && (
          <div style={{ padding: '16px 10px', textAlign: 'center', color: 'var(--text-muted)' }}>
            <div style={{ fontSize: 12, marginBottom: 8 }}>尚未添加任何邮箱</div>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => openAccountWizard(null)}
            >
              <Plus size={13} />
              <span>添加第一个账号</span>
            </button>
          </div>
        )}
      </div>

      <div className="sidebar-footer">
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={() => openAccountWizard(null)}
          title="添加邮箱账号"
        >
          <Plus size={14} />
          <span>添加邮箱</span>
        </button>

        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={() => openSettings('accounts')}
          title="设置与网络分流"
        >
          <Settings size={14} />
          <span>设置</span>
        </button>
      </div>
    </aside>
  );
}
