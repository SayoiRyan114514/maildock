import { useEffect, useState } from 'react';
import {
  Bell,
  CheckCircle2,
  Edit3,
  Fingerprint,
  FolderOpen,
  Globe,
  KeyRound,
  Loader2,
  Mail,
  Network,
  Plus,
  RefreshCw,
  Server,
  Settings,
  ShieldCheck,
  Sliders,
  Trash2,
  Wifi,
  X,
} from 'lucide-react';
import { api } from '../services/api';
import { useMailStore, type SettingsTab } from '../store/useMailStore';
import type {
  AppSettings,
  ConnectionTestResult,
  NetworkProfileDto,
  NetworkProfileKind,
  SshAuthKind,
  ThemeMode,
} from '../types/ipc';
import { PROVIDER_META } from '../utils/format';
import { RouteBadge } from './RouteBadge';

interface ProfileFormState {
  id: string | null;
  name: string;
  kind: NetworkProfileKind;
  host: string;
  port: number;
  username: string;
  secret: string;
  sshAuthKind: SshAuthKind;
  sshPrivateKeyPath: string;
  sshKeyPassphrase: string;
  connectTimeoutMs: number;
  isDefaultPrimary: boolean;
  isDefaultFallback: boolean;
}

const EMPTY_PROFILE_FORM: ProfileFormState = {
  id: null,
  name: '',
  kind: 'ssh_tunnel',
  host: '',
  port: 22,
  username: 'root',
  secret: '',
  sshAuthKind: 'private_key',
  sshPrivateKeyPath: '',
  sshKeyPassphrase: '',
  connectTimeoutMs: 3000,
  isDefaultPrimary: false,
  isDefaultFallback: false,
};

export function SettingsModal() {
  const settingsOpen = useMailStore((s) => s.settingsOpen);
  const settingsTab = useMailStore((s) => s.settingsTab);
  const accounts = useMailStore((s) => s.accounts);
  const networkProfiles = useMailStore((s) => s.networkProfiles);
  const routesByAccount = useMailStore((s) => s.routesByAccount);
  const settings = useMailStore((s) => s.settings);

  const openSettings = useMailStore((s) => s.openSettings);
  const closeSettings = useMailStore((s) => s.closeSettings);
  const openAccountWizard = useMailStore((s) => s.openAccountWizard);
  const refreshAccountsAndFolders = useMailStore((s) => s.refreshAccountsAndFolders);
  const refreshNetworkProfiles = useMailStore((s) => s.refreshNetworkProfiles);
  const refreshRouteStatuses = useMailStore((s) => s.refreshRouteStatuses);
  const reprobeRoutes = useMailStore((s) => s.reprobeRoutes);
  const updateSettings = useMailStore((s) => s.updateSettings);
  const setSshPrompt = useMailStore((s) => s.setSshPrompt);
  const pushToast = useMailStore((s) => s.pushToast);

  // Account tab state
  const [testingAccountId, setTestingAccountId] = useState<string | null>(null);
  const [accountTestResults, setAccountTestResults] = useState<Record<string, ConnectionTestResult>>({});

  // Network tab state
  const [reprobing, setReprobing] = useState(false);
  const [testingProfileId, setTestingProfileId] = useState<string | null>(null);
  const [profileTestResults, setProfileTestResults] = useState<Record<string, ConnectionTestResult>>({});
  const [showProfileEditor, setShowProfileEditor] = useState(false);
  const [profileForm, setProfileForm] = useState<ProfileFormState>(EMPTY_PROFILE_FORM);
  const [savingProfile, setSavingProfile] = useState(false);

  // General settings local draft
  const [generalDraft, setGeneralDraft] = useState<AppSettings>(settings);
  const [savingGeneral, setSavingGeneral] = useState(false);
  const [testingNotification, setTestingNotification] = useState(false);

  const handleTestNotification = async () => {
    setTestingNotification(true);
    try {
      await api.sendTestNotification();
      pushToast('success', '已弹出 MailDock 右下角悬浮提醒卡片');
    } catch (err) {
      pushToast('error', `通知发送失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setTestingNotification(false);
    }
  };

  useEffect(() => {
    setGeneralDraft(settings);
  }, [settings, settingsOpen]);

  if (!settingsOpen) return null;

  // =========================================================================
  // Account handlers
  // =========================================================================
  const handleTestAccount = async (accountId: string) => {
    setTestingAccountId(accountId);
    try {
      const res = await api.testAccountConnection(accountId);
      setAccountTestResults((prev) => ({ ...prev, [accountId]: res }));
      if (res.sshHostKeyUntrusted) {
        setSshPrompt(res.sshHostKeyUntrusted);
      } else {
        pushToast(res.ok ? 'success' : 'error', res.message);
      }
      await refreshRouteStatuses();
    } catch (err) {
      pushToast('error', `连接测试异常：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setTestingAccountId(null);
    }
  };

  const handleOauthReauth = async (accountId: string) => {
    try {
      await api.startOauthLogin(accountId);
      pushToast('success', 'OAuth2 授权已刷新');
      await refreshAccountsAndFolders();
    } catch (err) {
      pushToast('error', `OAuth2 授权失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleDeleteAccount = async (accountId: string, email: string) => {
    if (!window.confirm(`确定要移除账号「${email}」及其本地缓存邮件吗？`)) return;
    try {
      await api.deleteAccount(accountId);
      await Promise.all([refreshAccountsAndFolders(), refreshRouteStatuses()]);
      pushToast('info', `已移除账号 ${email}`);
    } catch (err) {
      pushToast('error', `移除失败：${err instanceof Error ? err.message : String(err)}`);
    }
  };

  // =========================================================================
  // Network Profile handlers
  // =========================================================================
  const startCreateProfile = (kind: NetworkProfileKind) => {
    setProfileForm({
      ...EMPTY_PROFILE_FORM,
      kind,
      name: kind === 'ssh_tunnel' ? '自建 VPS SSH 隧道' : '本地 Clash 代理',
      host: kind === 'ssh_tunnel' ? '' : '127.0.0.1',
      port: kind === 'ssh_tunnel' ? 22 : 7890,
      connectTimeoutMs: kind === 'ssh_tunnel' ? 4000 : 2500,
    });
    setShowProfileEditor(true);
  };

  const startEditProfile = (profile: NetworkProfileDto) => {
    setProfileForm({
      id: profile.id,
      name: profile.name,
      kind: profile.kind,
      host: profile.host,
      port: profile.port,
      username: profile.username ?? '',
      secret: '',
      sshAuthKind: profile.sshAuthKind ?? 'private_key',
      sshPrivateKeyPath: profile.sshPrivateKeyPath ?? '',
      sshKeyPassphrase: '',
      connectTimeoutMs: profile.connectTimeoutMs,
      isDefaultPrimary: profile.isDefaultPrimary,
      isDefaultFallback: profile.isDefaultFallback,
    });
    setShowProfileEditor(true);
  };

  const handlePickSshKey = async () => {
    const path = await api.pickSshPrivateKeyPath();
    if (path) {
      setProfileForm((prev) => ({ ...prev, sshPrivateKeyPath: path }));
    }
  };

  const handleSaveProfile = async () => {
    if (!profileForm.name.trim() || !profileForm.host.trim()) {
      pushToast('warning', '请填写配置名称和主机地址');
      return;
    }
    setSavingProfile(true);
    try {
      await api.upsertNetworkProfile({
        id: profileForm.id,
        name: profileForm.name.trim(),
        kind: profileForm.kind,
        host: profileForm.host.trim(),
        port: Number(profileForm.port),
        username: profileForm.username.trim() || null,
        secret: profileForm.secret.trim() || null,
        sshAuthKind: profileForm.kind === 'ssh_tunnel' ? profileForm.sshAuthKind : null,
        sshPrivateKeyPath:
          profileForm.kind === 'ssh_tunnel' && profileForm.sshAuthKind === 'private_key'
            ? profileForm.sshPrivateKeyPath.trim() || null
            : null,
        sshKeyPassphrase:
          profileForm.kind === 'ssh_tunnel' && profileForm.sshKeyPassphrase.trim()
            ? profileForm.sshKeyPassphrase.trim()
            : null,
        connectTimeoutMs: Number(profileForm.connectTimeoutMs) || 3000,
        isDefaultPrimary: profileForm.isDefaultPrimary,
        isDefaultFallback: profileForm.isDefaultFallback,
      });
      await Promise.all([refreshNetworkProfiles(), refreshRouteStatuses()]);
      setShowProfileEditor(false);
      pushToast('success', '网络配置已保存');
    } catch (err) {
      pushToast('error', `保存网络配置失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setSavingProfile(false);
    }
  };

  const handleDeleteProfile = async (profile: NetworkProfileDto) => {
    if (!window.confirm(`确定要删除网络配置「${profile.name}」吗？`)) return;
    await api.deleteNetworkProfile(profile.id);
    await Promise.all([refreshNetworkProfiles(), refreshRouteStatuses()]);
    pushToast('info', `已删除 ${profile.name}`);
  };

  const handleTestProfile = async (profileId: string) => {
    setTestingProfileId(profileId);
    try {
      const res = await api.testNetworkProfile(profileId);
      setProfileTestResults((prev) => ({ ...prev, [profileId]: res }));
      if (res.sshHostKeyUntrusted) {
        setSshPrompt(res.sshHostKeyUntrusted);
      } else {
        pushToast(res.ok ? 'success' : 'warning', res.message);
      }
    } catch (err) {
      pushToast('error', `测试失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setTestingProfileId(null);
    }
  };

  const handleReprobeAll = async () => {
    setReprobing(true);
    try {
      await reprobeRoutes(null);
    } finally {
      setReprobing(false);
    }
  };

  // =========================================================================
  // General settings handlers
  // =========================================================================
  const handleSaveGeneral = async () => {
    setSavingGeneral(true);
    try {
      await updateSettings(generalDraft);
    } finally {
      setSavingGeneral(false);
    }
  };

  const TABS: { id: SettingsTab; label: string; icon: React.ReactNode }[] = [
    { id: 'accounts', label: '邮箱账号', icon: <Mail size={15} /> },
    { id: 'network', label: '网络与 VPS 分流', icon: <Network size={15} /> },
    { id: 'general', label: '常规设置', icon: <Sliders size={15} /> },
  ];

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="MailDock 设置">
      <div className="modal-card" style={{ maxWidth: 880 }}>
        <div className="modal-header">
          <h2 className="modal-title">
            <Settings size={16} />
            <span>MailDock 设置</span>
          </h2>
          <button type="button" className="btn btn-ghost btn-icon" onClick={closeSettings} aria-label="关闭设置">
            <X size={16} />
          </button>
        </div>

        <div className="settings-layout">
          <nav className="settings-nav" aria-label="设置分类">
            {TABS.map((t) => (
              <button
                key={t.id}
                type="button"
                className={`nav-item ${settingsTab === t.id ? 'active' : ''}`}
                onClick={() => openSettings(t.id)}
              >
                <span className="nav-item-left">
                  {t.icon}
                  <span>{t.label}</span>
                </span>
              </button>
            ))}
          </nav>

          <div className="settings-content">
            {/* TAB 1: ACCOUNTS */}
            {settingsTab === 'accounts' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
                  <div>
                    <div style={{ fontSize: 15, fontWeight: 700 }}>已配置的邮箱账号</div>
                    <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                      支持 163 / 126 / Yeah / QQ 授权码及 Gmail / Outlook OAuth2 PKCE 现代认证
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => openAccountWizard(null)}
                  >
                    <Plus size={14} />
                    <span>添加邮箱</span>
                  </button>
                </div>

                {accounts.map((acc) => {
                  const meta = PROVIDER_META[acc.provider];
                  const route = routesByAccount[acc.id];
                  const testRes = accountTestResults[acc.id];

                  return (
                    <div key={acc.id} className="card" style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                          <span
                            className="provider-chip"
                            style={{ color: meta.color, backgroundColor: meta.bgTint, fontSize: 11 }}
                          >
                            {meta.shortLabel}
                          </span>
                          <div style={{ minWidth: 0 }}>
                            <div style={{ fontWeight: 700, fontSize: 13.5 }}>{acc.displayName}</div>
                            <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                              {acc.email} · {acc.authKind === 'oauth2' ? 'OAuth2 PKCE' : '授权码/密码'}
                              {acc.requiresImapId ? ' · RFC 2971 ID' : ''}
                            </div>
                          </div>
                        </div>

                        <RouteBadge route={route} fallbackMode={acc.routeMode} />
                      </div>

                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', flexWrap: 'wrap', gap: 8 }}>
                        <span style={{ fontSize: 11.5, color: 'var(--text-muted)', fontFamily: 'var(--font-mono)' }}>
                          IMAP {acc.imapHost}:{acc.imapPort} · SMTP {acc.smtpHost}:{acc.smtpPort}
                        </span>

                        <div style={{ display: 'flex', gap: 6 }}>
                          <button
                            type="button"
                            className="btn btn-secondary btn-sm"
                            disabled={testingAccountId === acc.id}
                            onClick={() => void handleTestAccount(acc.id)}
                          >
                            {testingAccountId === acc.id ? (
                              <Loader2 size={13} className="spin" />
                            ) : (
                              <Wifi size={13} />
                            )}
                            <span>测试连接</span>
                          </button>

                          {acc.authKind === 'oauth2' && (
                            <button
                              type="button"
                              className="btn btn-secondary btn-sm"
                              onClick={() => void handleOauthReauth(acc.id)}
                            >
                              <KeyRound size={13} />
                              <span>重新授权</span>
                            </button>
                          )}

                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            onClick={() => openAccountWizard(acc)}
                          >
                            <Edit3 size={13} />
                            <span>编辑</span>
                          </button>

                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            style={{ color: 'var(--danger)' }}
                            onClick={() => void handleDeleteAccount(acc.id, acc.email)}
                          >
                            <Trash2 size={13} />
                          </button>
                        </div>
                      </div>

                      {testRes && (
                        <div
                          className={`callout ${testRes.ok ? 'callout-info' : 'callout-danger'}`}
                          style={{ padding: '7px 10px', fontSize: 12 }}
                        >
                          {testRes.message}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}

            {/* TAB 2: NETWORK & VPS AUTO FAILOVER */}
            {settingsTab === 'network' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
                  <div>
                    <div style={{ fontSize: 15, fontWeight: 700 }}>智能海外分流与 VPS SSH 自动接管</div>
                    <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                      海外账号（Gmail / Outlook）优先尝试本地 Clash 代理，未启动时自动无缝切换至内置 russh VPS 隧道（统一覆盖 IMAP / SMTP / OAuth2）
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={reprobing}
                    onClick={() => void handleReprobeAll()}
                  >
                    <RefreshCw size={13} className={reprobing ? 'spin' : undefined} />
                    <span>重新检测路由</span>
                  </button>
                </div>

                {/* Live route status dashboard */}
                <div className="card" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div style={{ fontSize: 12.5, fontWeight: 700, display: 'flex', alignItems: 'center', gap: 6 }}>
                    <Globe size={14} style={{ color: 'var(--accent)' }} />
                    <span>实时路由状态面板</span>
                  </div>
                  {accounts.map((acc) => {
                    const route = routesByAccount[acc.id];
                    return (
                      <div
                        key={acc.id}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          padding: '6px 8px',
                          borderRadius: 6,
                          background: 'var(--bg-surface)',
                          border: '1px solid var(--border-subtle)',
                          gap: 10,
                        }}
                      >
                        <div style={{ minWidth: 0 }}>
                          <span style={{ fontWeight: 600, fontSize: 12.5 }}>{acc.displayName}</span>
                          <span style={{ fontSize: 11.5, color: 'var(--text-muted)', marginLeft: 6 }}>
                            {acc.email}
                          </span>
                        </div>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                          {route?.lastLatencyMs != null && (
                            <span style={{ fontSize: 11, color: 'var(--text-muted)', fontFamily: 'var(--font-mono)' }}>
                              {route.lastLatencyMs}ms
                            </span>
                          )}
                          <RouteBadge route={route} fallbackMode={acc.routeMode} />
                        </div>
                      </div>
                    );
                  })}
                </div>

                {/* Network profiles list */}
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
                  <div style={{ fontSize: 14, fontWeight: 700 }}>代理与 VPS 隧道配置</div>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => startCreateProfile('socks5')}
                    >
                      <Plus size={13} />
                      <span>添加本地代理</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-primary btn-sm"
                      onClick={() => startCreateProfile('ssh_tunnel')}
                    >
                      <Server size={13} />
                      <span>添加 VPS SSH 隧道</span>
                    </button>
                  </div>
                </div>

                {networkProfiles.map((profile) => {
                  const testRes = profileTestResults[profile.id];
                  return (
                    <div key={profile.id} className="card" style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                          <span style={{ fontWeight: 700, fontSize: 13.5 }}>{profile.name}</span>
                          <span className="route-badge direct" style={{ fontFamily: 'var(--font-mono)' }}>
                            {profile.kind === 'ssh_tunnel' ? 'SSH 隧道' : profile.kind.toUpperCase()}
                          </span>
                          {profile.isDefaultPrimary && (
                            <span className="route-badge primary">默认主代理 (Primary)</span>
                          )}
                          {profile.isDefaultFallback && (
                            <span className="route-badge vps">默认接管备用 (Fallback)</span>
                          )}
                        </div>

                        <div style={{ display: 'flex', gap: 6 }}>
                          <button
                            type="button"
                            className="btn btn-secondary btn-sm"
                            disabled={testingProfileId === profile.id}
                            onClick={() => void handleTestProfile(profile.id)}
                          >
                            {testingProfileId === profile.id ? (
                              <Loader2 size={13} className="spin" />
                            ) : (
                              <Wifi size={13} />
                            )}
                            <span>测试连接</span>
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            onClick={() => startEditProfile(profile)}
                          >
                            <Edit3 size={13} />
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            style={{ color: 'var(--danger)' }}
                            onClick={() => void handleDeleteProfile(profile)}
                          >
                            <Trash2 size={13} />
                          </button>
                        </div>
                      </div>

                      <div style={{ fontSize: 12, color: 'var(--text-muted)', fontFamily: 'var(--font-mono)' }}>
                        {profile.username ? `${profile.username}@` : ''}
                        {profile.host}:{profile.port} · 超时 {profile.connectTimeoutMs}ms
                      </div>

                      {profile.kind === 'ssh_tunnel' && (
                        <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 11.5, color: 'var(--text-secondary)' }}>
                          <Fingerprint size={13} />
                          {profile.sshHostKeyFingerprint ? (
                            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                              <CheckCircle2 size={12} style={{ color: 'var(--success)' }} />
                              <span>已信任 TOFU 指纹：</span>
                              <code style={{ fontFamily: 'var(--font-mono)' }}>
                                {profile.sshHostKeyFingerprint.slice(0, 32)}…
                              </code>
                            </span>
                          ) : (
                            <span style={{ color: 'var(--warning)' }}>
                              尚未信任 SSH 主机指纹（点击「测试连接」触发首次 TOFU 核对）
                            </span>
                          )}
                        </div>
                      )}

                      {testRes && (
                        <div
                          className={`callout ${testRes.ok ? 'callout-info' : 'callout-warning'}`}
                          style={{ padding: '7px 10px', fontSize: 12 }}
                        >
                          {testRes.message}
                        </div>
                      )}
                    </div>
                  );
                })}

                {/* Inline Create/Edit NetworkProfile Form */}
                {showProfileEditor && (
                  <div
                    className="card"
                    style={{
                      background: 'var(--bg-surface)',
                      borderColor: 'var(--accent)',
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 12,
                    }}
                  >
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                      <strong style={{ fontSize: 13.5 }}>
                        {profileForm.id ? '编辑网络配置' : '新建代理 / VPS SSH 配置'}
                      </strong>
                      <button
                        type="button"
                        className="btn btn-ghost btn-icon"
                        onClick={() => setShowProfileEditor(false)}
                      >
                        <X size={14} />
                      </button>
                    </div>

                    <div className="grid-3">
                      <div>
                        <label className="field-label">配置名称 *</label>
                        <input
                          className="input"
                          value={profileForm.name}
                          onChange={(e) => setProfileForm((p) => ({ ...p, name: e.target.value }))}
                          placeholder="例如：新加坡 VPS SSH"
                        />
                      </div>
                      <div>
                        <label className="field-label">协议类型</label>
                        <select
                          className="select"
                          value={profileForm.kind}
                          onChange={(e) => {
                            const kind = e.target.value as NetworkProfileKind;
                            setProfileForm((p) => ({
                              ...p,
                              kind,
                              port: kind === 'ssh_tunnel' ? 22 : 7890,
                            }));
                          }}
                        >
                          <option value="socks5">SOCKS5h 代理 (Clash / V2Ray)</option>
                          <option value="http">HTTP CONNECT 代理</option>
                          <option value="ssh_tunnel">VPS SSH 隧道 (内置 russh)</option>
                        </select>
                      </div>
                      <div>
                        <label className="field-label">快速超时 (ms)</label>
                        <input
                          type="number"
                          className="input"
                          value={profileForm.connectTimeoutMs}
                          onChange={(e) =>
                            setProfileForm((p) => ({ ...p, connectTimeoutMs: Number(e.target.value) }))
                          }
                        />
                      </div>
                    </div>

                    <div className="grid-3">
                      <div style={{ gridColumn: 'span 2' }}>
                        <label className="field-label">主机地址 / IP *</label>
                        <input
                          className="input"
                          value={profileForm.host}
                          onChange={(e) => setProfileForm((p) => ({ ...p, host: e.target.value }))}
                          placeholder={profileForm.kind === 'ssh_tunnel' ? 'vps.example.com' : '127.0.0.1'}
                        />
                      </div>
                      <div>
                        <label className="field-label">端口 *</label>
                        <input
                          type="number"
                          className="input"
                          value={profileForm.port}
                          onChange={(e) => setProfileForm((p) => ({ ...p, port: Number(e.target.value) }))}
                        />
                      </div>
                    </div>

                    <div className="grid-2">
                      <div>
                        <label className="field-label">
                          {profileForm.kind === 'ssh_tunnel' ? 'SSH 用户名 *' : '代理用户名（可选）'}
                        </label>
                        <input
                          className="input"
                          value={profileForm.username}
                          onChange={(e) => setProfileForm((p) => ({ ...p, username: e.target.value }))}
                        />
                      </div>

                      {profileForm.kind === 'ssh_tunnel' ? (
                        <div>
                          <label className="field-label">SSH 认证方式</label>
                          <select
                            className="select"
                            value={profileForm.sshAuthKind}
                            onChange={(e) =>
                              setProfileForm((p) => ({ ...p, sshAuthKind: e.target.value as SshAuthKind }))
                            }
                          >
                            <option value="private_key">SSH 私钥文件（推荐）</option>
                            <option value="password">SSH 密码登录</option>
                          </select>
                        </div>
                      ) : (
                        <div>
                          <label className="field-label">代理密码（可选，存入系统凭据库）</label>
                          <input
                            type="password"
                            className="input"
                            value={profileForm.secret}
                            onChange={(e) => setProfileForm((p) => ({ ...p, secret: e.target.value }))}
                            placeholder="留空表示无密码或保持不变"
                          />
                        </div>
                      )}
                    </div>

                    {profileForm.kind === 'ssh_tunnel' && profileForm.sshAuthKind === 'private_key' && (
                      <div className="grid-2">
                        <div>
                          <label className="field-label">私钥文件路径（不存入 SQLite）</label>
                          <div style={{ display: 'flex', gap: 6 }}>
                            <input
                              className="input"
                              value={profileForm.sshPrivateKeyPath}
                              onChange={(e) =>
                                setProfileForm((p) => ({ ...p, sshPrivateKeyPath: e.target.value }))
                              }
                              placeholder="C:\Users\...\id_ed25519"
                            />
                            <button
                              type="button"
                              className="btn btn-secondary btn-sm"
                              onClick={() => void handlePickSshKey()}
                            >
                              <FolderOpen size={14} />
                              <span>浏览</span>
                            </button>
                          </div>
                        </div>
                        <div>
                          <label className="field-label">私钥口令 Passphrase（可选）</label>
                          <input
                            type="password"
                            className="input"
                            value={profileForm.sshKeyPassphrase}
                            onChange={(e) =>
                              setProfileForm((p) => ({ ...p, sshKeyPassphrase: e.target.value }))
                            }
                            placeholder="若私钥无口令可留空"
                          />
                        </div>
                      </div>
                    )}

                    {profileForm.kind === 'ssh_tunnel' && profileForm.sshAuthKind === 'password' && (
                      <div>
                        <label className="field-label">SSH 登录密码（仅存入 Windows 凭据管理器）</label>
                        <input
                          type="password"
                          className="input"
                          value={profileForm.secret}
                          onChange={(e) => setProfileForm((p) => ({ ...p, secret: e.target.value }))}
                          placeholder={profileForm.id ? '留空保持原密码不变' : '请输入 SSH 密码'}
                        />
                      </div>
                    )}

                    <div style={{ display: 'flex', gap: 18, flexWrap: 'wrap' }}>
                      <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, cursor: 'pointer' }}>
                        <input
                          type="checkbox"
                          checked={profileForm.isDefaultPrimary}
                          onChange={(e) =>
                            setProfileForm((p) => ({ ...p, isDefaultPrimary: e.target.checked }))
                          }
                        />
                        <span>设为 AutoOverseas 默认优先代理（如本地 Clash）</span>
                      </label>
                      <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, cursor: 'pointer' }}>
                        <input
                          type="checkbox"
                          checked={profileForm.isDefaultFallback}
                          onChange={(e) =>
                            setProfileForm((p) => ({ ...p, isDefaultFallback: e.target.checked }))
                          }
                        />
                        <span>设为 AutoOverseas 默认接管 VPS（断网兜底）</span>
                      </label>
                    </div>

                    <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() => setShowProfileEditor(false)}
                      >
                        取消
                      </button>
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        disabled={savingProfile}
                        onClick={() => void handleSaveProfile()}
                      >
                        {savingProfile && <Loader2 size={13} className="spin" />}
                        <span>保存配置</span>
                      </button>
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* TAB 3: GENERAL SETTINGS */}
            {settingsTab === 'general' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div style={{ fontSize: 15, fontWeight: 700 }}>外观与后台运行</div>

                <div className="card" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                  <div className="grid-2">
                    <div>
                      <label className="field-label">界面主题</label>
                      <select
                        className="select"
                        value={generalDraft.theme}
                        onChange={(e) =>
                          setGeneralDraft((prev) => ({ ...prev, theme: e.target.value as ThemeMode }))
                        }
                      >
                        <option value="system">跟随 Windows 系统</option>
                        <option value="light">浅色模式</option>
                        <option value="dark">深色模式</option>
                      </select>
                    </div>

                    <div>
                      <label className="field-label">非 IDLE 邮箱轮询间隔（如 163 邮箱）</label>
                      <select
                        className="select"
                        value={generalDraft.pollIntervalSecs}
                        onChange={(e) =>
                          setGeneralDraft((prev) => ({
                            ...prev,
                            pollIntervalSecs: Number(e.target.value),
                          }))
                        }
                      >
                        <option value={10}>每 10 秒（极速）</option>
                        <option value={20}>每 20 秒（推荐）</option>
                        <option value={30}>每 30 秒</option>
                        <option value={60}>每 1 分钟</option>
                        <option value={180}>每 3 分钟</option>
                        <option value={300}>每 5 分钟</option>
                      </select>
                    </div>
                  </div>

                  <div className="grid-2">
                    <div>
                      <label className="field-label">初始滑动窗口条数</label>
                      <input
                        type="number"
                        className="input"
                        min={50}
                        max={2000}
                        value={generalDraft.syncWindowCount}
                        onChange={(e) =>
                          setGeneralDraft((prev) => ({
                            ...prev,
                            syncWindowCount: Number(e.target.value),
                          }))
                        }
                      />
                    </div>
                    <div>
                      <label className="field-label">初始同步最近天数</label>
                      <input
                        type="number"
                        className="input"
                        min={7}
                        max={365}
                        value={generalDraft.syncWindowDays}
                        onChange={(e) =>
                          setGeneralDraft((prev) => ({
                            ...prev,
                            syncWindowDays: Number(e.target.value),
                          }))
                        }
                      />
                    </div>
                  </div>
                </div>

                <div className="card" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                  <label style={{ display: 'flex', alignItems: 'flex-start', gap: 10, cursor: 'pointer' }}>
                    <input
                      type="checkbox"
                      style={{ marginTop: 3 }}
                      checked={generalDraft.closeToTray}
                      onChange={(e) =>
                        setGeneralDraft((prev) => ({ ...prev, closeToTray: e.target.checked }))
                      }
                    />
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 13 }}>
                        关闭窗口时最小化至系统托盘（销毁 WebView2 极速省内存）
                      </div>
                      <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                        销毁渲染进程将常驻内存降至 ~15–25 MB，同时后台 Rust Tokio 同步引擎与新邮件系统通知保持运行。
                      </div>
                    </div>
                  </label>

                  <label style={{ display: 'flex', alignItems: 'flex-start', gap: 10, cursor: 'pointer' }}>
                    <input
                      type="checkbox"
                      style={{ marginTop: 3 }}
                      checked={generalDraft.autostart}
                      onChange={(e) =>
                        setGeneralDraft((prev) => ({ ...prev, autostart: e.target.checked }))
                      }
                    />
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 13 }}>Windows 开机自动启动</div>
                      <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                        系统登录后自动在后台启动 MailDock 并接收新邮件提醒。
                      </div>
                    </div>
                  </label>

                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'flex-start',
                      justifyContent: 'space-between',
                      gap: 12,
                      flexWrap: 'wrap',
                    }}
                  >
                    <label style={{ display: 'flex', alignItems: 'flex-start', gap: 10, cursor: 'pointer', flex: 1 }}>
                      <input
                        type="checkbox"
                        style={{ marginTop: 3 }}
                        checked={generalDraft.desktopNotifications}
                        onChange={(e) =>
                          setGeneralDraft((prev) => ({
                            ...prev,
                            desktopNotifications: e.target.checked,
                          }))
                        }
                      />
                      <div>
                        <div style={{ fontWeight: 600, fontSize: 13, display: 'flex', alignItems: 'center', gap: 6 }}>
                          <Bell size={14} style={{ color: 'var(--accent)' }} />
                          <span>开启新邮件软件右下角独立弹窗提醒</span>
                        </div>
                        <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                          使用 MailDock 自绘右下角悬浮卡片提醒（不依赖 Windows 系统通知，不受勿扰模式拦截），关闭自动销毁不占后台内存。
                        </div>
                      </div>
                    </label>
                    <button
                      type="button"
                      className="btn btn-secondary"
                      disabled={testingNotification}
                      onClick={() => void handleTestNotification()}
                    >
                      {testingNotification ? <Loader2 size={14} className="spin" /> : <Bell size={14} />}
                      <span>测试右下角弹窗</span>
                    </button>
                  </div>

                  <label style={{ display: 'flex', alignItems: 'flex-start', gap: 10, cursor: 'pointer' }}>
                    <input
                      type="checkbox"
                      style={{ marginTop: 3 }}
                      checked={generalDraft.blockRemoteImagesByDefault}
                      onChange={(e) =>
                        setGeneralDraft((prev) => ({
                          ...prev,
                          blockRemoteImagesByDefault: e.target.checked,
                        }))
                      }
                    />
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 13, display: 'flex', alignItems: 'center', gap: 6 }}>
                        <ShieldCheck size={14} style={{ color: 'var(--success)' }} />
                        <span>默认阻止邮件中的远程图片（强烈推荐）</span>
                      </div>
                      <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                        防止营销追踪像素泄露您的 IP、打开时间与设备信息；阅读时可按单封邮件一键放行。
                      </div>
                    </div>
                  </label>
                </div>

                <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={savingGeneral}
                    onClick={() => void handleSaveGeneral()}
                  >
                    {savingGeneral && <Loader2 size={14} className="spin" />}
                    <span>保存常规设置</span>
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
