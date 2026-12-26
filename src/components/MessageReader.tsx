import { useEffect, useMemo, useState } from 'react';
import {
  CheckCircle2,
  Code2,
  Download,
  ExternalLink,
  Forward,
  Languages,
  Loader2,
  Mail,
  MailOpen,
  Paperclip,
  Reply,
  ReplyAll,
  ShieldAlert,
  Star,
  Trash2,
  X,
} from 'lucide-react';
import { api } from '../services/api';
import {
  buildSideBySideTranslationSrcDoc,
  detectRemoteImages,
  sanitizeEmailHtml,
} from '../services/sanitize';
import { useMailStore } from '../store/useMailStore';
import type { AttachmentDto, TranslateEmailResult } from '../types/ipc';
import {
  formatAddress,
  formatBytes,
  formatFullDateTime,
  getAccountAccent,
  getInitials,
} from '../utils/format';

const TRANSLATE_TARGETS: { code: string; label: string }[] = [
  { code: 'zh-CN', label: '简体中文' },
  { code: 'en', label: 'English' },
  { code: 'ja', label: '日本語' },
  { code: 'ko', label: '한국어' },
  { code: 'zh-TW', label: '繁體中文' },
];

export function MessageReader() {
  const activeMessage = useMailStore((s) => s.activeMessage);
  const loadingDetail = useMailStore((s) => s.loadingDetail);
  const accounts = useMailStore((s) => s.accounts);
  const settings = useMailStore((s) => s.settings);
  const resolvedTheme = useMailStore((s) => s.resolvedTheme);
  const allowedRemoteImageIds = useMailStore((s) => s.allowedRemoteImageIds);

  const allowRemoteImagesForMessage = useMailStore((s) => s.allowRemoteImagesForMessage);
  const toggleMessageFlag = useMailStore((s) => s.toggleMessageFlag);
  const toggleMessageSeen = useMailStore((s) => s.toggleMessageSeen);
  const deleteMessage = useMailStore((s) => s.deleteMessage);
  const openCompose = useMailStore((s) => s.openCompose);
  const pushToast = useMailStore((s) => s.pushToast);

  const [plainTextFallback, setPlainTextFallback] = useState(false);
  const [downloadingIds, setDownloadingIds] = useState<Record<string, boolean>>({});
  const [downloadedPaths, setDownloadedPaths] = useState<Record<string, string>>({});
  const [targetLang, setTargetLang] = useState('zh-CN');
  const [translating, setTranslating] = useState(false);
  const [translationCache, setTranslationCache] = useState<Record<string, TranslateEmailResult>>({});
  const [showTranslation, setShowTranslation] = useState(false);
  const [translationOnly, setTranslationOnly] = useState(false);

  useEffect(() => {
    setPlainTextFallback(false);
    setShowTranslation(false);
    setTranslationOnly(false);
  }, [activeMessage?.id]);

  const allowRemoteImages = useMemo(() => {
    if (!activeMessage) return false;
    if (!settings.blockRemoteImagesByDefault) return true;
    return Boolean(allowedRemoteImageIds[activeMessage.id]);
  }, [activeMessage, settings.blockRemoteImagesByDefault, allowedRemoteImageIds]);

  const sanitized = useMemo(() => {
    if (!activeMessage?.bodyHtml) return null;
    return sanitizeEmailHtml(
      activeMessage.bodyHtml,
      activeMessage.inlineImages ?? [],
      allowRemoteImages,
      { theme: resolvedTheme },
    );
  }, [activeMessage, allowRemoteImages, resolvedTheme]);

  const showRemoteImageBanner = useMemo(() => {
    if (!activeMessage || allowRemoteImages) return false;
    return (
      activeMessage.hasRemoteImages ||
      Boolean(sanitized?.blockedRemoteResources) ||
      detectRemoteImages(activeMessage.bodyHtml ?? '')
    );
  }, [activeMessage, allowRemoteImages, sanitized]);

  if (loadingDetail && !activeMessage) {
    return (
      <main className="reader-pane">
        <div className="empty-state">
          <Loader2 size={24} className="spin" />
          <div>正在加载邮件内容…</div>
        </div>
      </main>
    );
  }

  if (!activeMessage) {
    return (
      <main className="reader-pane">
        <div className="empty-state">
          <Mail size={40} strokeWidth={1.4} />
          <div style={{ fontSize: 15, fontWeight: 600, color: 'var(--text-secondary)' }}>
            选择一封邮件开始阅读
          </div>
          <div style={{ fontSize: 12.5 }}>
            远程追踪图片默认自动拦截 · HTML 邮件运行在严格沙箱 iframe 中
          </div>
        </div>
      </main>
    );
  }

  const acc = accounts.find((a) => a.id === activeMessage.accountId);
  const avatarColor = acc ? getAccountAccent(acc.provider, acc.sortOrder) : '#2563eb';
  const fileAttachments = activeMessage.attachments.filter((a) => a.disposition === 'attachment');
  const translationKey = `${activeMessage.id}:${targetLang}`;
  const currentTranslation = showTranslation ? translationCache[translationKey] ?? null : null;

  const sideBySideSrcDoc =
    currentTranslation && !translationOnly && sanitized && !plainTextFallback
      ? buildSideBySideTranslationSrcDoc({
          sanitized,
          translatedSubject: currentTranslation.translatedSubject,
          translatedText: currentTranslation.translatedText,
          theme: resolvedTheme,
        })
      : null;

  const handleTranslate = async (langOverride?: string) => {
    const lang = langOverride ?? targetLang;
    const key = `${activeMessage.id}:${lang}`;
    if (translationCache[key]) {
      setShowTranslation(true);
      return;
    }
    setTranslating(true);
    try {
      const result = await api.translateMessage(activeMessage.id, lang);
      setTranslationCache((prev) => ({ ...prev, [key]: result }));
      setShowTranslation(true);
    } catch (err) {
      pushToast('error', `翻译失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setTranslating(false);
    }
  };

  const handleAttachmentClick = async (att: AttachmentDto) => {
    const existingPath = downloadedPaths[att.id] ?? att.localPath;
    if (existingPath) {
      try {
        await api.openLocalFile(existingPath);
        pushToast('info', `已打开附件：${att.filename}`);
      } catch (err) {
        pushToast('error', `无法打开文件：${err instanceof Error ? err.message : String(err)}`);
      }
      return;
    }

    setDownloadingIds((prev) => ({ ...prev, [att.id]: true }));
    try {
      const path = await api.downloadAttachment(att.id);
      setDownloadedPaths((prev) => ({ ...prev, [att.id]: path }));
      pushToast('success', `附件已下载：${att.filename}`);
    } catch (err) {
      pushToast('error', `下载附件失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setDownloadingIds((prev) => ({ ...prev, [att.id]: false }));
    }
  };

  return (
    <main className="reader-pane" aria-label="邮件正文阅读器">
      <div className="reader-toolbar">
        <div className="reader-toolbar-group">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => openCompose('reply', activeMessage)}
          >
            <Reply size={14} />
            <span>回复</span>
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => openCompose('reply_all', activeMessage)}
          >
            <ReplyAll size={14} />
            <span>回复全部</span>
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => openCompose('forward', activeMessage)}
          >
            <Forward size={14} />
            <span>转发</span>
          </button>
        </div>

        <div className="reader-toolbar-group">
          <div className="translate-control">
            <select
              className="translate-select"
              aria-label="翻译目标语言"
              value={targetLang}
              disabled={translating}
              onChange={(e) => {
                const nextLang = e.target.value;
                setTargetLang(nextLang);
                if (showTranslation) {
                  void handleTranslate(nextLang);
                }
              }}
            >
              {TRANSLATE_TARGETS.map((item) => (
                <option key={item.code} value={item.code}>
                  {item.label}
                </option>
              ))}
            </select>
            <button
              type="button"
              className={`btn btn-sm ${showTranslation ? 'btn-secondary' : 'btn-ghost'}`}
              disabled={translating}
              title="将当前邮件主题与正文翻译为所选语言（自动走智能代理/VPS 通道）"
              onClick={() => {
                if (showTranslation && currentTranslation) {
                  setShowTranslation(false);
                  setTranslationOnly(false);
                } else {
                  void handleTranslate();
                }
              }}
            >
              {translating ? <Loader2 size={14} className="spin" /> : <Languages size={14} />}
              <span>{translating ? '翻译中…' : showTranslation ? '收起译文' : '翻译'}</span>
            </button>
          </div>
          {activeMessage.bodyHtml && (
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              title="切换 HTML / 纯文本视图"
              onClick={() => setPlainTextFallback((v) => !v)}
            >
              <Code2 size={14} />
              <span>{plainTextFallback ? 'HTML 视图' : '纯文本'}</span>
            </button>
          )}
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            title={activeMessage.isFlagged ? '取消星标' : '标星'}
            onClick={() => void toggleMessageFlag(activeMessage.id, !activeMessage.isFlagged)}
          >
            <Star
              size={15}
              style={{ color: activeMessage.isFlagged ? '#eab308' : undefined }}
              fill={activeMessage.isFlagged ? '#eab308' : 'none'}
            />
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            title={activeMessage.isSeen ? '标记为未读' : '标记为已读'}
            onClick={() => void toggleMessageSeen(activeMessage.id, !activeMessage.isSeen)}
          >
            {activeMessage.isSeen ? <Mail size={15} /> : <MailOpen size={15} />}
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            title="删除邮件"
            onClick={() => void deleteMessage(activeMessage.id, false)}
          >
            <Trash2 size={15} />
          </button>
        </div>
      </div>

      <div className="reader-header">
        <h1 className="reader-subject">{activeMessage.subject || '(无主题)'}</h1>
        <div className="reader-meta-row">
          <div className="reader-sender-block">
            <div className="avatar" style={{ backgroundColor: avatarColor }}>
              {getInitials(activeMessage.fromName, activeMessage.fromAddr)}
            </div>
            <div style={{ minWidth: 0 }}>
              <div className="reader-from-line">
                {activeMessage.fromName || activeMessage.fromAddr}{' '}
                <span style={{ fontWeight: 400, color: 'var(--text-muted)', fontSize: 12 }}>
                  &lt;{activeMessage.fromAddr}&gt;
                </span>
              </div>
              <div className="reader-sub-line">
                收件人：{activeMessage.to.map(formatAddress).join('、') || '(未知)'}
              </div>
              {activeMessage.cc.length > 0 && (
                <div className="reader-sub-line">
                  抄送：{activeMessage.cc.map(formatAddress).join('、')}
                </div>
              )}
            </div>
          </div>

          <div className="reader-date-meta">
            <div>{formatFullDateTime(activeMessage.dateTs)}</div>
            <div style={{ marginTop: 2, fontSize: 11 }}>
              {acc?.displayName ?? ''}
              {activeMessage.rawCharset ? ` · ${activeMessage.rawCharset}` : ''}
            </div>
          </div>
        </div>
      </div>

      {showRemoteImageBanner && (
        <div className="privacy-banner" role="status">
          <div className="privacy-banner-left">
            <ShieldAlert size={15} />
            <span>已阻止远程图片以保护隐私（防止追踪像素泄露您的 IP 与打开时间）</span>
          </div>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => allowRemoteImagesForMessage(activeMessage.id)}
          >
            加载远程图片
          </button>
        </div>
      )}

      {fileAttachments.length > 0 && (
        <div className="attachments-strip" aria-label="邮件附件">
          {fileAttachments.map((att) => {
            const isDownloading = Boolean(downloadingIds[att.id]);
            const localPath = downloadedPaths[att.id] ?? att.localPath;
            return (
              <button
                key={att.id}
                type="button"
                className="attachment-chip"
                disabled={isDownloading}
                onClick={() => void handleAttachmentClick(att)}
                title={localPath ? `已缓存至 ${localPath}，点击打开` : '点击按需下载附件'}
              >
                <Paperclip size={13} style={{ color: 'var(--accent)' }} />
                <span style={{ fontWeight: 500 }}>{att.filename}</span>
                <span style={{ color: 'var(--text-muted)' }}>{formatBytes(att.sizeBytes)}</span>
                {isDownloading ? (
                  <Loader2 size={13} className="spin" />
                ) : localPath ? (
                  <>
                    <CheckCircle2 size={13} style={{ color: 'var(--success)' }} />
                    <ExternalLink size={12} style={{ color: 'var(--text-muted)' }} />
                  </>
                ) : (
                  <Download size={13} style={{ color: 'var(--text-muted)' }} />
                )}
              </button>
            );
          })}
        </div>
      )}

      {currentTranslation && (
        <div className="translation-bar" role="region" aria-label="邮件译文控制栏">
          <div className="translation-header-left">
            <Languages size={14} style={{ color: 'var(--accent)' }} />
            <span style={{ fontWeight: 600 }}>邮件译文</span>
            <span className="translation-meta-pill">
              {(currentTranslation.detectedSourceLang || 'auto').toUpperCase()} →{' '}
              {TRANSLATE_TARGETS.find((t) => t.code === currentTranslation.targetLang)?.label ??
                currentTranslation.targetLang}
            </span>
            <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>
              {currentTranslation.engine}
              {!translationOnly ? ' · 左右同步滚动' : ''}
            </span>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              style={{ height: 24, padding: '0 8px', fontSize: 11.5 }}
              onClick={() => setTranslationOnly((v) => !v)}
            >
              {translationOnly ? '左右对照' : '仅看译文'}
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-icon"
              style={{ width: 24, height: 24 }}
              aria-label="关闭译文"
              onClick={() => {
                setShowTranslation(false);
                setTranslationOnly(false);
              }}
            >
              <X size={13} />
            </button>
          </div>
        </div>
      )}

      {currentTranslation && translationOnly ? (
        <div className="translation-only-wrap" role="region" aria-label="邮件译文">
          {currentTranslation.translatedSubject && (
            <div className="translation-subject">
              <span style={{ color: 'var(--text-muted)', fontWeight: 500 }}>主题：</span>
              {currentTranslation.translatedSubject}
            </div>
          )}
          <div className="translation-body">{currentTranslation.translatedText}</div>
        </div>
      ) : sideBySideSrcDoc ? (
        <div className="reader-body-wrap">
          <iframe
            key={`${activeMessage.id}-split-${targetLang}-${allowRemoteImages ? 'img' : 'noimg'}-${resolvedTheme}`}
            title={activeMessage.subject || '邮件原文与译文对照'}
            className="reader-iframe"
            sandbox="allow-popups allow-popups-to-escape-sandbox"
            referrerPolicy="no-referrer"
            srcDoc={sideBySideSrcDoc}
          />
        </div>
      ) : currentTranslation ? (
        <div className="reader-split-plaintext">
          <div className="split-plain-col">
            <div className="split-plain-badge">原文</div>
            <pre className="split-plain-pre">
              {activeMessage.bodyText || activeMessage.snippet || '(无正文内容)'}
            </pre>
          </div>
          <div className="split-plain-col split-plain-col-tr">
            <div className="split-plain-badge split-plain-badge-tr">译文</div>
            {currentTranslation.translatedSubject && (
              <div className="translation-subject" style={{ padding: '0 0 10px 0' }}>
                <span style={{ color: 'var(--text-muted)', fontWeight: 500 }}>主题：</span>
                {currentTranslation.translatedSubject}
              </div>
            )}
            <div className="split-plain-pre">{currentTranslation.translatedText}</div>
          </div>
        </div>
      ) : (
        <div className="reader-body-wrap">
          {sanitized && !plainTextFallback ? (
            <iframe
              key={`${activeMessage.id}-${allowRemoteImages ? 'img' : 'noimg'}-${resolvedTheme}`}
              title={activeMessage.subject || '邮件正文'}
              className="reader-iframe"
              sandbox="allow-popups allow-popups-to-escape-sandbox"
              referrerPolicy="no-referrer"
              srcDoc={sanitized.srcDoc}
            />
          ) : (
            <pre className="reader-plaintext">
              {activeMessage.bodyText || activeMessage.snippet || '(无正文内容)'}
            </pre>
          )}
        </div>
      )}
    </main>
  );
}
