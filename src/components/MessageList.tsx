import { useEffect, useMemo, useRef } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  CheckCheck,
  Loader2,
  Paperclip,
  Search,
  Star,
  X,
} from 'lucide-react';
import { useMailStore, type FilterChip } from '../store/useMailStore';
import { formatRelativeDate, getAccountAccent } from '../utils/format';

const FILTER_OPTIONS: { id: FilterChip; label: string }[] = [
  { id: 'all', label: '全部' },
  { id: 'unread', label: '未读' },
  { id: 'flagged', label: '星标' },
  { id: 'attachments', label: '含附件' },
];

export function MessageList() {
  const accounts = useMailStore((s) => s.accounts);
  const foldersByAccount = useMailStore((s) => s.foldersByAccount);
  const selection = useMailStore((s) => s.selection);
  const searchText = useMailStore((s) => s.searchText);
  const filterChip = useMailStore((s) => s.filterChip);
  const messages = useMailStore((s) => s.messages);
  const totalMessages = useMailStore((s) => s.totalMessages);
  const hasMoreOlderOnServer = useMailStore((s) => s.hasMoreOlderOnServer);
  const loadingMessages = useMailStore((s) => s.loadingMessages);
  const loadingOlder = useMailStore((s) => s.loadingOlder);
  const markingAllRead = useMailStore((s) => s.markingAllRead);
  const unreadSummary = useMailStore((s) => s.unreadSummary);
  const selectedMessageId = useMailStore((s) => s.selectedMessageId);

  const setSearchText = useMailStore((s) => s.setSearchText);
  const refreshMessages = useMailStore((s) => s.refreshMessages);
  const setFilterChip = useMailStore((s) => s.setFilterChip);
  const selectMessage = useMailStore((s) => s.selectMessage);
  const loadOlderInCurrentView = useMailStore((s) => s.loadOlderInCurrentView);
  const toggleMessageFlag = useMailStore((s) => s.toggleMessageFlag);
  const markAllReadInCurrentView = useMailStore((s) => s.markAllReadInCurrentView);

  const scrollParentRef = useRef<HTMLDivElement | null>(null);
  const isFirstSearchMount = useRef(true);

  // Debounced cross-account FTS5 search
  useEffect(() => {
    if (isFirstSearchMount.current) {
      isFirstSearchMount.current = false;
      return;
    }
    const timer = window.setTimeout(() => {
      void refreshMessages();
    }, 220);
    return () => window.clearTimeout(timer);
  }, [searchText, refreshMessages]);

  const accountMap = useMemo(() => {
    const map = new Map(accounts.map((a) => [a.id, a]));
    return map;
  }, [accounts]);

  const headerTitle = useMemo(() => {
    if (selection.kind === 'unified') return '统一收件箱';
    if (selection.kind === 'account') {
      const acc = accountMap.get(selection.accountId);
      return acc ? `${acc.displayName} · 收发邮件` : '收发邮件';
    }
    const folders = foldersByAccount[selection.accountId] ?? [];
    const folder = folders.find((f) => f.id === selection.folderId);
    const acc = accountMap.get(selection.accountId);
    if (folder && acc) return `${folder.displayName} · ${acc.displayName}`;
    return folder?.displayName ?? '邮件列表';
  }, [selection, foldersByAccount, accountMap]);

  const currentUnreadCount = useMemo(() => {
    if (selection.kind === 'unified') return unreadSummary.totalUnread;
    if (selection.kind === 'account') return unreadSummary.byAccount[selection.accountId] ?? 0;
    return unreadSummary.byFolder[selection.folderId] ?? 0;
  }, [selection, unreadSummary]);

  const showLoadOlderRow = hasMoreOlderOnServer && !searchText.trim();
  const virtualCount = messages.length + (showLoadOlderRow ? 1 : 0);

  const rowVirtualizer = useVirtualizer({
    count: virtualCount,
    getScrollElement: () => scrollParentRef.current,
    estimateSize: (index) => (index < messages.length ? 94 : 56),
    overscan: 6,
  });

  return (
    <section className="list-pane" aria-label="邮件列表">
      <div className="list-header">
        <div className="list-title-row">
          <span className="list-title" title={headerTitle}>
            {headerTitle}
          </span>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
            <span className="list-count">
              {loadingMessages ? '加载中…' : `${totalMessages} 封`}
            </span>
            <button
              type="button"
              className="btn btn-ghost"
              style={{ padding: '3px 8px', fontSize: 12, height: 26, gap: 4 }}
              disabled={markingAllRead || currentUnreadCount === 0}
              title={
                currentUnreadCount > 0
                  ? `将当前视图内 ${currentUnreadCount} 封未读邮件全部标记为已读`
                  : '当前没有未读邮件'
              }
              onClick={() => void markAllReadInCurrentView()}
            >
              {markingAllRead ? (
                <Loader2 size={13} className="spin" />
              ) : (
                <CheckCheck size={13} />
              )}
              <span>全部已读</span>
            </button>
          </div>
        </div>

        <div className="search-box">
          <Search size={14} className="search-icon" />
          <input
            type="text"
            className="input search-input"
            placeholder="全文搜索主题、发件人或正文（支持中文）"
            value={searchText}
            onChange={(e) => setSearchText(e.target.value)}
            aria-label="全文搜索邮件"
          />
          {searchText && (
            <button
              type="button"
              className="search-clear"
              aria-label="清空搜索"
              onClick={() => setSearchText('')}
            >
              <X size={14} />
            </button>
          )}
        </div>

        <div className="filter-chips" role="tablist" aria-label="邮件筛选">
          {FILTER_OPTIONS.map((opt) => (
            <button
              key={opt.id}
              type="button"
              role="tab"
              aria-selected={filterChip === opt.id}
              className={`chip ${filterChip === opt.id ? 'active' : ''}`}
              onClick={() => void setFilterChip(opt.id)}
            >
              {opt.label}
            </button>
          ))}
        </div>
      </div>

      <div ref={scrollParentRef} className="virtual-list-scroll">
        {messages.length === 0 && !loadingMessages ? (
          <div className="empty-state">
            <div style={{ fontSize: 14, fontWeight: 600, color: 'var(--text-secondary)' }}>
              {searchText ? '未找到匹配的邮件' : '当前文件夹暂无邮件'}
            </div>
            <div style={{ fontSize: 12 }}>
              {searchText ? '可尝试缩短关键词或切换筛选条件' : '点击左上角同步按钮获取最新邮件'}
            </div>
          </div>
        ) : (
          <div
            style={{
              height: `${rowVirtualizer.getTotalSize()}px`,
              width: '100%',
              position: 'relative',
            }}
          >
            {rowVirtualizer.getVirtualItems().map((vRow) => {
              const isLoadOlder = vRow.index >= messages.length;
              if (isLoadOlder) {
                return (
                  <div
                    key="load-older"
                    style={{
                      position: 'absolute',
                      top: 0,
                      left: 0,
                      width: '100%',
                      transform: `translateY(${vRow.start}px)`,
                    }}
                    className="load-older-bar"
                  >
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={loadingOlder}
                      onClick={() => void loadOlderInCurrentView()}
                    >
                      {loadingOlder && <Loader2 size={13} className="spin" />}
                      <span>{loadingOlder ? '正在拉取历史邮件…' : '加载更早邮件'}</span>
                    </button>
                  </div>
                );
              }

              const msg = messages[vRow.index];
              if (!msg) return null;
              const acc = accountMap.get(msg.accountId);
              const accentColor = acc ? getAccountAccent(acc.provider, acc.sortOrder) : '#2563eb';
              const isSelected = msg.id === selectedMessageId;

              return (
                <div
                  key={msg.id}
                  data-index={vRow.index}
                  ref={rowVirtualizer.measureElement}
                  style={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    width: '100%',
                    transform: `translateY(${vRow.start}px)`,
                  }}
                >
                  <div
                    className={`msg-row ${!msg.isSeen ? 'unread' : ''} ${isSelected ? 'selected' : ''}`}
                    onClick={() => void selectMessage(msg.id)}
                    role="button"
                    tabIndex={0}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        void selectMessage(msg.id);
                      }
                    }}
                  >
                    <span
                      className="msg-account-bar"
                      style={{ backgroundColor: accentColor }}
                      title={acc?.displayName ?? ''}
                    />

                    <div className="msg-row-top">
                      <div className="msg-sender-wrap">
                        {!msg.isSeen && <span className="unread-dot" aria-label="未读" />}
                        <span className="msg-sender">{msg.fromName || msg.fromAddr}</span>
                      </div>
                      <span className="msg-date">{formatRelativeDate(msg.dateTs)}</span>
                    </div>

                    <div className="msg-row-mid">
                      <span className="msg-subject">{msg.subject || '(无主题)'}</span>
                      <span className="msg-meta-icons">
                        {msg.hasAttachments && <Paperclip size={13} />}
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{
                            border: 'none',
                            background: 'transparent',
                            padding: 2,
                            cursor: 'pointer',
                            display: 'flex',
                            color: msg.isFlagged ? '#eab308' : 'var(--text-muted)',
                          }}
                          title={msg.isFlagged ? '取消星标' : '标星'}
                          onClick={(e) => {
                            e.stopPropagation();
                            void toggleMessageFlag(msg.id, !msg.isFlagged);
                          }}
                        >
                          <Star size={13} fill={msg.isFlagged ? '#eab308' : 'none'} />
                        </button>
                      </span>
                    </div>

                    <div className="msg-snippet">{msg.snippet || '(无正文预览)'}</div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </section>
  );
}
