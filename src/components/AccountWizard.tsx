import { useEffect, useState } from 'react';
import {
  BookOpen,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  KeyRound,
  Loader2,
  MailPlus,
  ShieldCheck,
  X,
} from 'lucide-react';
import { api } from '../services/api';
import { useMailStore } from '../store/useMailStore';
import type { AuthKind, ProviderKind, RouteMode, TlsMode } from '../types/ipc';
import { PROVIDER_META } from '../utils/format';

export function AccountWizard() {
  const wizardOpen = useMailStore((s) => s.wizardOpen);
  const editingAccount = useMailStore((s) => s.editingAccount);
  const presets = useMailStore((s) => s.presets);
  const networkProfiles = useMailStore((s) => s.networkProfiles);
  const closeAccountWizard = useMailStore((s) => s.closeAccountWizard);
  const refreshAccountsAndFolders = useMailStore((s) => s.refreshAccountsAndFolders);
  const refreshRouteStatuses = useMailStore((s) => s.refreshRouteStatuses);
  const pushToast = useMailStore((s) => s.pushToast);

  const [provider, setProvider] = useState<ProviderKind>('netease163');
  const [displayName, setDisplayName] = useState('');
  const [email, setEmail] = useState('');
  const [authKind, setAuthKind] = useState<AuthKind>('password');
  const [secret, setSecret] = useState('');
  const [oauthClientId, setOauthClientId] = useState('');
  const [oauthTenant, setOauthTenant] = useState('common');
  const [imapHost, setImapHost] = useState('imap.163.com');
  const [imapPort, setImapPort] = useState(993);
  const [imapTls, setImapTls] = useState<TlsMode>('implicit_tls');
  const [smtpHost, setSmtpHost] = useState('smtp.163.com');
  const [smtpPort, setSmtpPort] = useState(465);
  const [smtpTls, setSmtpTls] = useState<TlsMode>('implicit_tls');
  const [requiresImapId, setRequiresImapId] = useState(true);
  const [routeMode, setRouteMode] = useState<RouteMode>('direct');
  const [primaryProfileId, setPrimaryProfileId] = useState<string>('');
  const [fallbackProfileId, setFallbackProfileId] = useState<string>('');
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [showOauthGuide, setShowOauthGuide] = useState(false);
  const [saving, setSaving] = useState(false);
  const [authorizing, setAuthorizing] = useState(false);

  const defaultPrimary = networkProfiles.find((p) => p.isDefaultPrimary)?.id ?? '';
  const defaultFallback = networkProfiles.find((p) => p.isDefaultFallback)?.id ?? '';

  const applyPreset = (kind: ProviderKind) => {
    setProvider(kind);
    const preset = presets.find((p) => p.provider === kind);
    if (!preset) return;
    setImapHost(preset.imapHost);
    setImapPort(preset.imapPort);
    setImapTls(preset.imapTls);
    setSmtpHost(preset.smtpHost);
    setSmtpPort(preset.smtpPort);
    setSmtpTls(preset.smtpTls);
    setAuthKind(preset.defaultAuthKind);
    setRequiresImapId(preset.requiresImapId);
    setRouteMode(preset.defaultRouteMode);
    setOauthTenant(preset.oauthTenant ?? 'common');
    if (preset.defaultRouteMode === 'auto_overseas') {
      setPrimaryProfileId(defaultPrimary);
      setFallbackProfileId(defaultFallback);
    } else {
      setPrimaryProfileId('');
      setFallbackProfileId('');
    }
    if (kind === 'custom') setShowAdvanced(true);
  };

  useEffect(() => {
    if (!wizardOpen) return;
    if (editingAccount) {
      setProvider(editingAccount.provider);
      setDisplayName(editingAccount.displayName);
      setEmail(editingAccount.email);
      setAuthKind(editingAccount.authKind);
      setSecret('');
      setOauthClientId(editingAccount.oauthClientId ?? '');
      setOauthTenant(editingAccount.oauthTenant ?? 'common');
      setImapHost(editingAccount.imapHost);
      setImapPort(editingAccount.imapPort);
      setImapTls(editingAccount.imapTls);
      setSmtpHost(editingAccount.smtpHost);
      setSmtpPort(editingAccount.smtpPort);
      setSmtpTls(editingAccount.smtpTls);
      setRequiresImapId(editingAccount.requiresImapId);
      setRouteMode(editingAccount.routeMode);
      setPrimaryProfileId(editingAccount.primaryProfileId ?? '');
      setFallbackProfileId(editingAccount.fallbackProfileId ?? '');
      setShowAdvanced(editingAccount.provider === 'custom');
    } else {
      setDisplayName('');
      setEmail('');
      setSecret('');
      setOauthClientId('');
      applyPreset('netease163');
    }
    setShowOauthGuide(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wizardOpen, editingAccount]);

  if (!wizardOpen) return null;

  const activePreset = presets.find((p) => p.provider === provider);

  const handleSave = async (andStartOauth = false) => {
    if (!email.trim() || !email.includes('@')) {
      pushToast('warning', '请输入有效的邮箱地址');
      return;
    }
    if (!imapHost.trim() || !smtpHost.trim()) {
      pushToast('warning', '请填写 IMAP 和 SMTP 服务器地址');
      return;
    }
    if (authKind === 'password' && !editingAccount?.hasSecret && !secret.trim()) {
      pushToast('warning', '请输入授权码或登录密码');
      return;
    }
    if (authKind === 'oauth2' && !oauthClientId.trim()) {
      pushToast('warning', '请先填写 OAuth2 公共客户端 Client ID');
      return;
    }

    setSaving(true);
    try {
      const saved = await api.upsertAccount({
        id: editingAccount?.id ?? null,
        provider,
        displayName: displayName.trim() || email.trim(),
        email: email.trim(),
        imapHost: imapHost.trim(),
        imapPort: Number(imapPort),
        imapTls,
        smtpHost: smtpHost.trim(),
        smtpPort: Number(smtpPort),
        smtpTls,
        authKind,
        requiresImapId,
        oauthClientId: authKind === 'oauth2' ? oauthClientId.trim() : null,
        oauthTenant: authKind === 'oauth2' && provider === 'outlook' ? oauthTenant.trim() || 'common' : null,
        secret: secret.trim() ? secret.trim() : null,
        routeMode,
        primaryProfileId: primaryProfileId || null,
        fallbackProfileId: fallbackProfileId || null,
      });

      if (andStartOauth) {
        setAuthorizing(true);
        await api.startOauthLogin(saved.id);
        pushToast('success', `${saved.email} OAuth2 浏览器授权成功`);
      } else {
        pushToast('success', editingAccount ? '账号配置已更新' : '邮箱账号已添加');
      }

      await Promise.all([refreshAccountsAndFolders(), refreshRouteStatuses()]);
      closeAccountWizard();
    } catch (err) {
      pushToast('error', `保存失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setSaving(false);
      setAuthorizing(false);
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="配置邮箱账号">
      <div className="modal-card" style={{ maxWidth: 680 }}>
        <div className="modal-header">
          <h2 className="modal-title">
            <MailPlus size={16} />
            <span>{editingAccount ? `编辑账号 · ${editingAccount.email}` : '添加邮箱账号'}</span>
          </h2>
          <button type="button" className="btn btn-ghost btn-icon" onClick={closeAccountWizard}>
            <X size={16} />
          </button>
        </div>

        <div className="modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          {/* 1-click provider presets */}
          <div>
            <label className="field-label">选择邮箱服务商（一键预设）</label>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
              {presets.map((p) => {
                const meta = PROVIDER_META[p.provider];
                const active = provider === p.provider;
                return (
                  <button
                    key={p.provider}
                    type="button"
                    className={`btn btn-sm ${active ? 'btn-primary' : 'btn-secondary'}`}
                    onClick={() => applyPreset(p.provider)}
                  >
                    <span
                      style={{
                        width: 7,
                        height: 7,
                        borderRadius: '50%',
                        background: active ? '#fff' : meta.color,
                      }}
                    />
                    <span>{p.label}</span>
                  </button>
                );
              })}
            </div>
          </div>

          {activePreset?.notes && (
            <div className="callout callout-info">{activePreset.notes}</div>
          )}

          <div className="grid-2">
            <div>
              <label className="field-label">邮箱地址 *</label>
              <input
                type="email"
                className="input"
                placeholder="name@example.com"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
              />
            </div>
            <div>
              <label className="field-label">显示名称</label>
              <input
                type="text"
                className="input"
                placeholder="例如：工作邮箱 (163)"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
              />
            </div>
          </div>

          {/* Auth mode */}
          <div>
            <label className="field-label">认证方式</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <button
                type="button"
                className={`btn btn-sm ${authKind === 'password' ? 'btn-primary' : 'btn-secondary'}`}
                onClick={() => setAuthKind('password')}
              >
                <KeyRound size={13} />
                <span>授权码 / 密码</span>
              </button>
              <button
                type="button"
                className={`btn btn-sm ${authKind === 'oauth2' ? 'btn-primary' : 'btn-secondary'}`}
                onClick={() => setAuthKind('oauth2')}
              >
                <ShieldCheck size={13} />
                <span>OAuth2 PKCE 现代认证（Gmail / Outlook 推荐）</span>
              </button>
            </div>
          </div>

          {authKind === 'password' ? (
            <div>
              <label className="field-label">
                {provider === 'qq' || provider === 'netease163' || provider === 'netease126' || provider === 'yeah'
                  ? '客户端授权码（非网页登录密码）'
                  : '密码 / 应用专用密码'}
              </label>
              <input
                type="password"
                className="input"
                placeholder={
                  editingAccount?.hasSecret
                    ? '已安全存入 Windows 凭据管理器（留空则保持不变）'
                    : '请输入授权码或应用专用密码'
                }
                value={secret}
                onChange={(e) => setSecret(e.target.value)}
              />
              <div className="field-hint">
                凭据仅保存于 Windows 凭据管理器（Credential Manager），绝不明文写入 SQLite 或日志。
              </div>
            </div>
          ) : (
            <div className="card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div className="grid-2">
                <div>
                  <label className="field-label">OAuth2 Client ID（公共客户端）*</label>
                  <input
                    type="text"
                    className="input"
                    placeholder={
                      provider === 'gmail'
                        ? 'xxxx.apps.googleusercontent.com'
                        : 'xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx'
                    }
                    value={oauthClientId}
                    onChange={(e) => setOauthClientId(e.target.value)}
                  />
                </div>
                {provider === 'outlook' && (
                  <div>
                    <label className="field-label">Microsoft 租户 (Tenant)</label>
                    <input
                      type="text"
                      className="input"
                      placeholder="common / consumers / 组织租户ID"
                      value={oauthTenant}
                      onChange={(e) => setOauthTenant(e.target.value)}
                    />
                  </div>
                )}
              </div>

              <div>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  style={{ paddingLeft: 0 }}
                  onClick={() => setShowOauthGuide((v) => !v)}
                >
                  <BookOpen size={14} />
                  <span>查看 OAuth2 PKCE 中文详细配置指南（Google Cloud / Microsoft Entra ID）</span>
                  {showOauthGuide ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                </button>

                {showOauthGuide && (
                  <div
                    style={{
                      marginTop: 8,
                      padding: 12,
                      borderRadius: 8,
                      background: 'var(--bg-surface)',
                      border: '1px solid var(--border-subtle)',
                      fontSize: 12.5,
                      lineHeight: 1.65,
                    }}
                  >
                    <div style={{ fontWeight: 700, marginBottom: 4 }}>
                      一、Google Cloud Console（Gmail 本地回环 PKCE）
                    </div>
                    <ol style={{ margin: '0 0 10px', paddingLeft: 18 }}>
                      <li>打开 Google Cloud Console → 创建或选择项目 → 启用 <strong>Gmail API</strong>。</li>
                      <li>进入「OAuth 同意屏幕」→ 选择 <strong>外部 (External)</strong>，在测试用户中加入您的 Gmail 地址。</li>
                      <li>进入「凭据」→ 创建 OAuth 客户端 ID → 应用类型选择 <strong>桌面应用 (Desktop app)</strong>（无需 Client Secret，自动支持 <code>http://127.0.0.1:随机端口/oauth/callback</code>）。</li>
                      <li>复制生成的 <code>Client ID</code> 填入上方输入框，点击「保存并立即 OAuth2 授权」。</li>
                    </ol>

                    <div style={{ fontWeight: 700, marginBottom: 4 }}>
                      二、Microsoft Entra ID（Outlook / Microsoft 365 PKCE）
                    </div>
                    <ol style={{ margin: 0, paddingLeft: 18 }}>
                      <li>打开 Azure Portal → 进入 <strong>Microsoft Entra ID</strong> → 应用注册 → 新注册。</li>
                      <li>受支持的账户类型选择「任何组织目录中的账户和个人 Microsoft 账户」（对应 Tenant = <code>common</code>）。</li>
                      <li>重定向 URI 平台选择 <strong>移动和桌面应用程序</strong>，勾选或添加 <code>http://127.0.0.1</code>。</li>
                      <li>在「API 权限」中为 Microsoft Graph / Office 365 添加委托权限：<code>offline_access</code>、<code>IMAP.AccessAsUser.All</code>、<code>SMTP.Send</code>。</li>
                      <li>在「身份验证」中开启「允许公共客户端流」，复制「应用程序(客户端) ID」填入上方即可。</li>
                    </ol>
                  </div>
                )}
              </div>
            </div>
          )}

          {/* Per-account network routing override */}
          <div className="card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div style={{ fontWeight: 600, fontSize: 13 }}>网络分流路由策略</div>
            <div className="grid-3">
              <div>
                <label className="field-label">路由模式</label>
                <select
                  className="select"
                  value={routeMode}
                  onChange={(e) => setRouteMode(e.target.value as RouteMode)}
                >
                  <option value="direct">直连（国内邮箱推荐）</option>
                  <option value="auto_overseas">海外智能分流（主代理 → VPS 自动接管）</option>
                  <option value="proxy">仅通过指定代理</option>
                  <option value="vps_ssh_tunnel">直走 VPS SSH 隧道</option>
                </select>
              </div>

              {(routeMode === 'auto_overseas' || routeMode === 'proxy') && (
                <div>
                  <label className="field-label">优先主代理（如 Clash）</label>
                  <select
                    className="select"
                    value={primaryProfileId}
                    onChange={(e) => setPrimaryProfileId(e.target.value)}
                  >
                    <option value="">使用全局默认主代理</option>
                    {networkProfiles
                      .filter((p) => p.kind !== 'ssh_tunnel')
                      .map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name} ({p.host}:{p.port})
                        </option>
                      ))}
                  </select>
                </div>
              )}

              {(routeMode === 'auto_overseas' || routeMode === 'vps_ssh_tunnel') && (
                <div>
                  <label className="field-label">备用 / VPS 隧道配置</label>
                  <select
                    className="select"
                    value={fallbackProfileId}
                    onChange={(e) => setFallbackProfileId(e.target.value)}
                  >
                    <option value="">使用全局默认备用 VPS</option>
                    {networkProfiles.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name} ({p.kind === 'ssh_tunnel' ? 'SSH' : p.kind.toUpperCase()})
                      </option>
                    ))}
                  </select>
                </div>
              )}
            </div>
          </div>

          {/* Advanced IMAP / SMTP settings */}
          <div>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              style={{ paddingLeft: 0 }}
              onClick={() => setShowAdvanced((v) => !v)}
            >
              <span>高级服务器设置（IMAP / SMTP / RFC 2971 ID）</span>
              {showAdvanced ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
            </button>

            {showAdvanced && (
              <div className="card" style={{ marginTop: 8, display: 'flex', flexDirection: 'column', gap: 10 }}>
                <div className="grid-3">
                  <div>
                    <label className="field-label">IMAP 服务器</label>
                    <input className="input" value={imapHost} onChange={(e) => setImapHost(e.target.value)} />
                  </div>
                  <div>
                    <label className="field-label">IMAP 端口</label>
                    <input
                      type="number"
                      className="input"
                      value={imapPort}
                      onChange={(e) => setImapPort(Number(e.target.value))}
                    />
                  </div>
                  <div>
                    <label className="field-label">IMAP 加密</label>
                    <select
                      className="select"
                      value={imapTls}
                      onChange={(e) => setImapTls(e.target.value as TlsMode)}
                    >
                      <option value="implicit_tls">SSL/TLS (993)</option>
                      <option value="starttls">STARTTLS (143)</option>
                    </select>
                  </div>
                </div>

                <div className="grid-3">
                  <div>
                    <label className="field-label">SMTP 服务器</label>
                    <input className="input" value={smtpHost} onChange={(e) => setSmtpHost(e.target.value)} />
                  </div>
                  <div>
                    <label className="field-label">SMTP 端口</label>
                    <input
                      type="number"
                      className="input"
                      value={smtpPort}
                      onChange={(e) => setSmtpPort(Number(e.target.value))}
                    />
                  </div>
                  <div>
                    <label className="field-label">SMTP 加密</label>
                    <select
                      className="select"
                      value={smtpTls}
                      onChange={(e) => setSmtpTls(e.target.value as TlsMode)}
                    >
                      <option value="implicit_tls">SSL/TLS (465)</option>
                      <option value="starttls">STARTTLS (587)</option>
                    </select>
                  </div>
                </div>

                <label style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12.5, cursor: 'pointer' }}>
                  <input
                    type="checkbox"
                    checked={requiresImapId}
                    onChange={(e) => setRequiresImapId(e.target.checked)}
                  />
                  <span>登录后发送 RFC 2971 IMAP ID 命令（网易 163 / 126 / Yeah 邮箱必选）</span>
                </label>
              </div>
            )}
          </div>
        </div>

        <div className="modal-footer">
          <button type="button" className="btn btn-secondary" onClick={closeAccountWizard}>
            取消
          </button>
          {authKind === 'oauth2' && (
            <button
              type="button"
              className="btn btn-secondary"
              disabled={saving || authorizing}
              onClick={() => void handleSave(true)}
            >
              {authorizing ? <Loader2 size={14} className="spin" /> : <ExternalLink size={14} />}
              <span>{authorizing ? '等待浏览器授权…' : '保存并立即 OAuth2 授权'}</span>
            </button>
          )}
          <button
            type="button"
            className="btn btn-primary"
            disabled={saving || authorizing}
            onClick={() => void handleSave(false)}
          >
            {saving && <Loader2 size={14} className="spin" />}
            <span>{editingAccount ? '保存修改' : '保存账号'}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
