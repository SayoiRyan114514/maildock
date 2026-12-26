import { useState } from 'react';
import { AlertTriangle, Fingerprint, Loader2, ShieldAlert, X } from 'lucide-react';
import { useMailStore } from '../store/useMailStore';

export function SshHostKeyModal() {
  const sshPrompt = useMailStore((s) => s.sshPrompt);
  const setSshPrompt = useMailStore((s) => s.setSshPrompt);
  const acceptSshPrompt = useMailStore((s) => s.acceptSshPrompt);
  const pushToast = useMailStore((s) => s.pushToast);

  const [submitting, setSubmitting] = useState(false);

  if (!sshPrompt) return null;

  const isMismatch = Boolean(sshPrompt.expectedFingerprint);

  const handleAccept = async () => {
    setSubmitting(true);
    try {
      await acceptSshPrompt();
    } catch (err) {
      pushToast('error', `保存 SSH 指纹失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="SSH 主机指纹确认">
      <div className="modal-card" style={{ maxWidth: 540 }}>
        <div className="modal-header">
          <h2 className="modal-title" style={{ color: isMismatch ? 'var(--danger)' : undefined }}>
            {isMismatch ? <ShieldAlert size={17} /> : <Fingerprint size={17} />}
            <span>{isMismatch ? '警告：VPS SSH 主机指纹发生变化！' : '首次连接 VPS：请核对 SSH 主机指纹'}</span>
          </h2>
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            onClick={() => setSshPrompt(null)}
            aria-label="关闭"
          >
            <X size={16} />
          </button>
        </div>

        <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          {isMismatch ? (
            <div className="callout callout-danger" style={{ display: 'flex', gap: 10 }}>
              <AlertTriangle size={18} style={{ flexShrink: 0, marginTop: 2 }} />
              <div>
                <strong>安全警告（TOFU 校验失败）：</strong>该 VPS 返回的公钥指纹与此前保存的指纹不一致，可能遭遇中间人攻击（MITM）或服务器重装了系统。除非您确认主动更换了服务器密钥，否则请立即取消！
              </div>
            </div>
          ) : (
            <div className="callout callout-info">
              MailDock 严格启用 SSH <strong>TOFU（首次信任）</strong> 主机公钥校验，绝不静默跳过。请在您的 VPS 终端运行{' '}
              <code>ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub</code> 核对以下指纹。
            </div>
          )}

          <div className="card" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>目标主机</div>
            <div style={{ fontFamily: 'var(--font-mono)', fontWeight: 600 }}>
              {sshPrompt.host}:{sshPrompt.port}
            </div>

            {sshPrompt.expectedFingerprint && (
              <>
                <div style={{ fontSize: 12, color: 'var(--text-muted)', marginTop: 4 }}>
                  本地已信任的旧指纹
                </div>
                <div
                  style={{
                    fontFamily: 'var(--font-mono)',
                    fontSize: 12,
                    wordBreak: 'break-all',
                    padding: '6px 8px',
                    borderRadius: 6,
                    background: 'var(--bg-surface)',
                    border: '1px solid var(--border-subtle)',
                  }}
                >
                  {sshPrompt.expectedFingerprint}
                </div>
              </>
            )}

            <div style={{ fontSize: 12, color: 'var(--text-muted)', marginTop: 4 }}>
              服务器当前提供的 SHA-256 指纹
            </div>
            <div
              style={{
                fontFamily: 'var(--font-mono)',
                fontSize: 12,
                wordBreak: 'break-all',
                padding: '8px 10px',
                borderRadius: 6,
                background: 'var(--bg-surface)',
                border: `1px solid ${isMismatch ? 'var(--danger)' : 'var(--accent)'}`,
                color: isMismatch ? 'var(--danger)' : 'var(--accent)',
                fontWeight: 600,
              }}
            >
              {sshPrompt.fingerprint}
            </div>
          </div>
        </div>

        <div className="modal-footer">
          <button type="button" className="btn btn-secondary" onClick={() => setSshPrompt(null)}>
            拒绝并取消
          </button>
          <button
            type="button"
            className={isMismatch ? 'btn btn-danger' : 'btn btn-primary'}
            disabled={submitting}
            onClick={() => void handleAccept()}
          >
            {submitting && <Loader2 size={14} className="spin" />}
            <span>{isMismatch ? '确认密钥已轮换，覆盖信任' : '信任并保存指纹'}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
