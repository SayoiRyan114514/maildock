import { useEffect, useRef, useState } from 'react';
import {
  Bold,
  Italic,
  Link as LinkIcon,
  List,
  ListOrdered,
  Loader2,
  Paperclip,
  Save,
  Send,
  Trash2,
  Underline,
  X,
} from 'lucide-react';
import { api } from '../services/api';
import { sanitizeHtmlForComposer } from '../services/sanitize';
import { useMailStore } from '../store/useMailStore';
import type { DraftAttachmentDto } from '../types/ipc';
import { formatAddress, formatBytes, parseAddressInput } from '../utils/format';

export function buildReplyReferences(
  referencesHeader?: string | null,
  messageIdHeader?: string | null,
): string | null {
  const tokens: string[] = [];
  const seen = new Set<string>();

  const pushToken = (raw: string) => {
    const trimmed = raw.trim();
    if (!trimmed) return;
    if (!seen.has(trimmed)) {
      seen.add(trimmed);
      tokens.push(trimmed);
    }
  };

  if (referencesHeader) {
    for (const part of referencesHeader.split(/\s+/)) {
      pushToken(part);
    }
  }
  if (messageIdHeader) {
    pushToken(messageIdHeader);
  }

  return tokens.length > 0 ? tokens.join(' ') : null;
}

export function ComposeModal() {
  const composeOpen = useMailStore((s) => s.composeOpen);
  const composeDraft = useMailStore((s) => s.composeDraft);
  const composeContextMessage = useMailStore((s) => s.composeContextMessage);
  const accounts = useMailStore((s) => s.accounts);
  const closeCompose = useMailStore((s) => s.closeCompose);
  const pushToast = useMailStore((s) => s.pushToast);
  const refreshMessages = useMailStore((s) => s.refreshMessages);

  const [accountId, setAccountId] = useState('');
  const [draftId, setDraftId] = useState<string | null>(null);
  const [toRaw, setToRaw] = useState('');
  const [ccRaw, setCcRaw] = useState('');
  const [bccRaw, setBccRaw] = useState('');
  const [showCcBcc, setShowCcBcc] = useState(false);
  const [subject, setSubject] = useState('');
  const [bodyHtml, setBodyHtml] = useState('');
  const [attachments, setAttachments] = useState<DraftAttachmentDto[]>([]);
  const [sending, setSending] = useState(false);
  const [draftStatus, setDraftStatus] = useState<string>('');

  const editorRef = useRef<HTMLDivElement | null>(null);
  const dirtyRef = useRef(false);

  // Initialize fields whenever compose modal opens
  useEffect(() => {
    if (!composeOpen || !composeDraft) return;
    setAccountId(composeDraft.accountId || accounts[0]?.id || '');
    setDraftId(composeDraft.id ?? null);
    setToRaw(composeDraft.to.map(formatAddress).join(', '));
    setCcRaw(composeDraft.cc.map(formatAddress).join(', '));
    setBccRaw(composeDraft.bcc.map(formatAddress).join(', '));
    setShowCcBcc(composeDraft.cc.length > 0 || composeDraft.bcc.length > 0);
    const safeInitialHtml = sanitizeHtmlForComposer(
      composeDraft.bodyHtml,
      composeContextMessage?.inlineImages ?? [],
    );
    setSubject(composeDraft.subject);
    setBodyHtml(safeInitialHtml);
    setAttachments(composeDraft.attachments);
    setDraftStatus('');
    dirtyRef.current = false;

    if (editorRef.current) {
      editorRef.current.innerHTML = safeInitialHtml;
    }
  }, [composeOpen, composeDraft, composeContextMessage, accounts]);

  // Debounced auto-save draft
  useEffect(() => {
    if (!composeOpen || !accountId) return;
    if (!dirtyRef.current) return;

    const timer = window.setTimeout(async () => {
      try {
        const plain = editorRef.current?.innerText ?? '';
        const saved = await api.saveDraft({
          id: draftId,
          accountId,
          mode: composeDraft?.mode ?? 'new',
          replyToMessageId: composeDraft?.replyToMessageId ?? null,
          to: parseAddressInput(toRaw),
          cc: parseAddressInput(ccRaw),
          bcc: parseAddressInput(bccRaw),
          subject,
          bodyHtml,
          bodyText: plain,
          attachments,
        });
        setDraftId(saved.id ?? null);
        setDraftStatus(`草稿已自动保存 · ${new Date().toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit' })}`);
      } catch {
        setDraftStatus('自动保存草稿失败');
      }
    }, 1500);

    return () => window.clearTimeout(timer);
  }, [composeOpen, accountId, draftId, toRaw, ccRaw, bccRaw, subject, bodyHtml, attachments, composeDraft]);

  if (!composeOpen || !composeDraft) return null;

  const execFormat = (command: string, value?: string) => {
    editorRef.current?.focus();
    document.execCommand(command, false, value);
    if (editorRef.current) {
      dirtyRef.current = true;
      setBodyHtml(editorRef.current.innerHTML);
    }
  };

  const handleInsertLink = () => {
    const url = window.prompt('请输入链接地址 (https://...)：', 'https://');
    if (url && /^https?:\/\//i.test(url.trim())) {
      execFormat('createLink', url.trim());
    }
  };

  const handlePickAttachments = async () => {
    try {
      const picked = await api.pickAttachments();
      if (picked.length > 0) {
        dirtyRef.current = true;
        setAttachments((prev) => [...prev, ...picked]);
      }
    } catch (err) {
      pushToast('error', `选择附件失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleSaveDraftNow = async () => {
    if (!accountId) return;
    try {
      const plain = editorRef.current?.innerText ?? '';
      const saved = await api.saveDraft({
        id: draftId,
        accountId,
        mode: composeDraft.mode,
        replyToMessageId: composeDraft.replyToMessageId ?? null,
        to: parseAddressInput(toRaw),
        cc: parseAddressInput(ccRaw),
        bcc: parseAddressInput(bccRaw),
        subject,
        bodyHtml,
        bodyText: plain,
        attachments,
      });
      setDraftId(saved.id ?? null);
      setDraftStatus('草稿已保存');
      pushToast('success', '已保存到草稿箱');
    } catch (err) {
      pushToast('error', `保存草稿失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleDiscard = async () => {
    if (draftId) {
      await api.deleteDraft(draftId).catch(() => {});
    }
    closeCompose();
  };

  const handleSend = async () => {
    const to = parseAddressInput(toRaw);
    const cc = parseAddressInput(ccRaw);
    const bcc = parseAddressInput(bccRaw);

    if (!accountId) {
      pushToast('warning', '请先选择发件账号');
      return;
    }
    if (to.length === 0) {
      pushToast('warning', '请至少填写一位收件人');
      return;
    }

    setSending(true);
    try {
      const currentHtml = editorRef.current?.innerHTML ?? bodyHtml;
      const currentText = editorRef.current?.innerText ?? '';
      await api.sendMail({
        accountId,
        draftId,
        mode: composeDraft.mode,
        replyToMessageId: composeDraft.replyToMessageId ?? null,
        inReplyTo: composeContextMessage?.messageIdHeader ?? null,
        references: buildReplyReferences(
          composeContextMessage?.referencesHeader,
          composeContextMessage?.messageIdHeader,
        ),
        to,
        cc,
        bcc,
        subject: subject.trim() || '(无主题)',
        bodyHtml: currentHtml,
        bodyText: currentText,
        attachments,
      });
      pushToast('success', '邮件已发送');
      closeCompose();
      await refreshMessages();
    } catch (err) {
      pushToast('error', `发送失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setSending(false);
    }
  };

  const modeTitle =
    composeDraft.mode === 'reply'
      ? '回复邮件'
      : composeDraft.mode === 'reply_all'
        ? '回复全部'
        : composeDraft.mode === 'forward'
          ? '转发邮件'
          : '写新邮件';

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label={modeTitle}>
      <div className="modal-card" style={{ maxWidth: 760 }}>
        <div className="modal-header">
          <h2 className="modal-title">
            <Send size={15} />
            <span>{modeTitle}</span>
            {draftStatus && (
              <span style={{ fontSize: 11.5, fontWeight: 400, color: 'var(--text-muted)', marginLeft: 8 }}>
                {draftStatus}
              </span>
            )}
          </h2>
          <button type="button" className="btn btn-ghost btn-icon" onClick={closeCompose} aria-label="关闭">
            <X size={16} />
          </button>
        </div>

        <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <label className="field-label" style={{ width: 64, margin: 0, flexShrink: 0 }}>
              发件人
            </label>
            <select
              className="select"
              value={accountId}
              onChange={(e) => {
                dirtyRef.current = true;
                setAccountId(e.target.value);
              }}
            >
              {accounts.map((acc) => (
                <option key={acc.id} value={acc.id}>
                  {acc.displayName} &lt;{acc.email}&gt;
                </option>
              ))}
            </select>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <label className="field-label" style={{ width: 64, margin: 0, flexShrink: 0 }}>
              收件人
            </label>
            <input
              type="text"
              className="input"
              placeholder="多个邮箱请用逗号或分号分隔，如 alice@example.com, bob@163.com"
              value={toRaw}
              onChange={(e) => {
                dirtyRef.current = true;
                setToRaw(e.target.value);
              }}
            />
            {!showCcBcc && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => setShowCcBcc(true)}
              >
                抄送/密送
              </button>
            )}
          </div>

          {showCcBcc && (
            <>
              <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                <label className="field-label" style={{ width: 64, margin: 0, flexShrink: 0 }}>
                  抄送
                </label>
                <input
                  type="text"
                  className="input"
                  placeholder="抄送邮箱（可选）"
                  value={ccRaw}
                  onChange={(e) => {
                    dirtyRef.current = true;
                    setCcRaw(e.target.value);
                  }}
                />
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                <label className="field-label" style={{ width: 64, margin: 0, flexShrink: 0 }}>
                  密送
                </label>
                <input
                  type="text"
                  className="input"
                  placeholder="密送邮箱（可选）"
                  value={bccRaw}
                  onChange={(e) => {
                    dirtyRef.current = true;
                    setBccRaw(e.target.value);
                  }}
                />
              </div>
            </>
          )}

          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <label className="field-label" style={{ width: 64, margin: 0, flexShrink: 0 }}>
              主题
            </label>
            <input
              type="text"
              className="input"
              placeholder="请输入邮件主题"
              value={subject}
              onChange={(e) => {
                dirtyRef.current = true;
                setSubject(e.target.value);
              }}
            />
          </div>

          <div>
            <div className="compose-editor-toolbar">
              <button type="button" className="btn btn-ghost btn-icon" title="加粗" onClick={() => execFormat('bold')}>
                <Bold size={14} />
              </button>
              <button type="button" className="btn btn-ghost btn-icon" title="斜体" onClick={() => execFormat('italic')}>
                <Italic size={14} />
              </button>
              <button type="button" className="btn btn-ghost btn-icon" title="下划线" onClick={() => execFormat('underline')}>
                <Underline size={14} />
              </button>
              <button type="button" className="btn btn-ghost btn-icon" title="无序列表" onClick={() => execFormat('insertUnorderedList')}>
                <List size={14} />
              </button>
              <button type="button" className="btn btn-ghost btn-icon" title="有序列表" onClick={() => execFormat('insertOrderedList')}>
                <ListOrdered size={14} />
              </button>
              <button type="button" className="btn btn-ghost btn-icon" title="插入链接" onClick={handleInsertLink}>
                <LinkIcon size={14} />
              </button>
              <div style={{ flex: 1 }} />
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => void handlePickAttachments()}>
                <Paperclip size={14} />
                <span>添加附件</span>
              </button>
            </div>
            <div
              ref={editorRef}
              className="compose-editor-area"
              contentEditable
              suppressContentEditableWarning
              onInput={() => {
                dirtyRef.current = true;
                setBodyHtml(editorRef.current?.innerHTML ?? '');
              }}
            />
          </div>

          {attachments.length > 0 && (
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
              {attachments.map((att, idx) => (
                <span key={`${att.path}-${idx}`} className="attachment-chip" style={{ cursor: 'default' }}>
                  <Paperclip size={12} style={{ color: 'var(--accent)' }} />
                  <span>{att.filename}</span>
                  {att.sizeBytes > 0 && (
                    <span style={{ color: 'var(--text-muted)' }}>{formatBytes(att.sizeBytes)}</span>
                  )}
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ border: 'none', background: 'transparent', cursor: 'pointer', padding: 0, display: 'flex' }}
                    onClick={() => {
                      dirtyRef.current = true;
                      setAttachments((prev) => prev.filter((_, i) => i !== idx));
                    }}
                    aria-label={`移除 ${att.filename}`}
                  >
                    <X size={13} />
                  </button>
                </span>
              ))}
            </div>
          )}
        </div>

        <div className="modal-footer" style={{ justifyContent: 'space-between' }}>
          <div style={{ display: 'flex', gap: 6 }}>
            <button type="button" className="btn btn-ghost btn-sm" onClick={() => void handleDiscard()}>
              <Trash2 size={14} />
              <span>舍弃</span>
            </button>
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleSaveDraftNow()}>
              <Save size={14} />
              <span>存草稿</span>
            </button>
          </div>

          <button
            type="button"
            className="btn btn-primary"
            disabled={sending}
            onClick={() => void handleSend()}
          >
            {sending ? <Loader2 size={14} className="spin" /> : <Send size={14} />}
            <span>{sending ? '正在发送…' : '发送邮件'}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
