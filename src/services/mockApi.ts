import type {
  AccountDto,
  AccountInput,
  ActiveRouteInfo,
  AppSettings,
  ConnectionTestResult,
  DraftDto,
  FolderDto,
  MailDockEventMap,
  MailDockEventName,
  MessageDetailDto,
  MessageSummaryDto,
  NetworkProfileDto,
  NetworkProfileInput,
  PagedMessages,
  ProviderPresetDto,
  SearchQuery,
  SendMailInput,
  TranslateEmailResult,
  UnreadSummaryDto,
} from '../types/ipc';

// Tiny 48x32 valid PNG (clean blue gradient card) encoded as base64 for realistic CID inline image rendering
const SAMPLE_CID_CHART_PNG =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAYAAABU1PscAAAAWElEQVR42u3PMQEAAAwCoNm/9CL4eQ2ggWQmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJib+GQe6AAG92X0XAAAAAElFTkSuQmCC';

const NOW = Math.floor(Date.now() / 1000);
const MIN = 60;
const HOUR = 3600;
const DAY = 86400;

export const PROVIDER_PRESETS: ProviderPresetDto[] = [
  {
    provider: 'netease163',
    label: '网易 163 邮箱',
    imapHost: 'imap.163.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.163.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    defaultAuthKind: 'password',
    requiresImapId: true,
    defaultRouteMode: 'direct',
    notes: '请在 163 邮箱网页版 → 设置 → POP3/SMTP/IMAP 中开启 IMAP 服务并生成「客户端授权密码」（非登录密码）。MailDock 会自动发送 RFC 2971 IMAP ID 避免 Unsafe Login。',
  },
  {
    provider: 'netease126',
    label: '网易 126 邮箱',
    imapHost: 'imap.126.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.126.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    defaultAuthKind: 'password',
    requiresImapId: true,
    defaultRouteMode: 'direct',
    notes: '请在 126 邮箱网页版开启 IMAP/SMTP 并使用客户端授权密码，MailDock 自动发送 RFC 2971 ID。',
  },
  {
    provider: 'yeah',
    label: '网易 Yeah.net',
    imapHost: 'imap.yeah.net',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.yeah.net',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    defaultAuthKind: 'password',
    requiresImapId: true,
    defaultRouteMode: 'direct',
    notes: '请在 Yeah.net 网页版开启 IMAP/SMTP 并使用客户端授权密码。',
  },
  {
    provider: 'qq',
    label: 'QQ 邮箱',
    imapHost: 'imap.qq.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.qq.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    defaultAuthKind: 'password',
    requiresImapId: false,
    defaultRouteMode: 'direct',
    notes: '请在 QQ 邮箱网页版 → 设置 → 账户 → POP3/IMAP/SMTP 服务中开启 IMAP/SMTP，获取 16 位授权码填入密码框。',
  },
  {
    provider: 'gmail',
    label: 'Gmail',
    imapHost: 'imap.gmail.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.gmail.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    defaultAuthKind: 'oauth2',
    requiresImapId: false,
    defaultRouteMode: 'auto_overseas',
    notes: '推荐使用 OAuth2 PKCE 授权（支持本地回环免回调域名），也可使用 Google 应用专用密码。默认开启海外智能分流。',
  },
  {
    provider: 'outlook',
    label: 'Outlook / Microsoft 365',
    imapHost: 'outlook.office365.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.office365.com',
    smtpPort: 587,
    smtpTls: 'starttls',
    defaultAuthKind: 'oauth2',
    requiresImapId: false,
    defaultRouteMode: 'auto_overseas',
    oauthTenant: 'common',
    notes: '微软已全面强制现代认证（OAuth2 XOAUTH2），请配置 Entra ID 公共客户端 Client ID 进行 PKCE 授权。',
  },
  {
    provider: 'custom',
    label: '自定义 IMAP / SMTP',
    imapHost: '',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: '',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    defaultAuthKind: 'password',
    requiresImapId: false,
    defaultRouteMode: 'direct',
    notes: '支持企业自建邮箱（腾讯企业邮、阿里企业邮、Fastmail、自建 Dovecot/Postfix 等）。',
  },
];

type EventHandler<K extends MailDockEventName> = (payload: MailDockEventMap[K]) => void;

class MockEventBus {
  private listeners = new Map<MailDockEventName, Set<EventHandler<MailDockEventName>>>();

  on<K extends MailDockEventName>(event: K, handler: EventHandler<K>): () => void {
    let set = this.listeners.get(event);
    if (!set) {
      set = new Set();
      this.listeners.set(event, set);
    }
    const wrapped = handler as EventHandler<MailDockEventName>;
    set.add(wrapped);
    return () => {
      set?.delete(wrapped);
    };
  }

  emit<K extends MailDockEventName>(event: K, payload: MailDockEventMap[K]): void {
    const set = this.listeners.get(event);
    if (!set) return;
    for (const fn of set) {
      (fn as EventHandler<K>)(payload);
    }
  }
}

const bus = new MockEventBus();

let networkProfiles: NetworkProfileDto[] = [
  {
    id: 'np-clash',
    name: '本地 Clash 代理',
    kind: 'socks5',
    host: '127.0.0.1',
    port: 7890,
    username: null,
    hasSecret: false,
    sshAuthKind: null,
    sshPrivateKeyPath: null,
    hasSshKeyPassphrase: false,
    sshHostKeyFingerprint: null,
    connectTimeoutMs: 2500,
    isDefaultPrimary: true,
    isDefaultFallback: false,
    createdAt: NOW - 10 * DAY,
    updatedAt: NOW - 2 * DAY,
  },
  {
    id: 'np-vps-ssh',
    name: '新加坡 VPS SSH 隧道',
    kind: 'ssh_tunnel',
    host: 'sg-edge.maildock.example',
    port: 22,
    username: 'tunnel',
    hasSecret: false,
    sshAuthKind: 'private_key',
    sshPrivateKeyPath: 'C:\\Users\\demo\\.ssh\\id_ed25519',
    hasSshKeyPassphrase: true,
    sshHostKeyFingerprint: 'SHA256:9xK3mP2vR7wQ4nL8tB5jY1cF6hD0zA3eU2sV7kM4pN8',
    connectTimeoutMs: 4000,
    isDefaultPrimary: false,
    isDefaultFallback: true,
    createdAt: NOW - 10 * DAY,
    updatedAt: NOW - DAY,
  },
  {
    id: 'np-vps-jp',
    name: '东京备用 VPS (未信任指纹)',
    kind: 'ssh_tunnel',
    host: 'jp-backup.maildock.example',
    port: 2222,
    username: 'ops',
    hasSecret: true,
    sshAuthKind: 'password',
    sshPrivateKeyPath: null,
    hasSshKeyPassphrase: false,
    sshHostKeyFingerprint: null,
    connectTimeoutMs: 4000,
    isDefaultPrimary: false,
    isDefaultFallback: false,
    createdAt: NOW - 3 * DAY,
    updatedAt: NOW - 3 * DAY,
  },
];

let accounts: AccountDto[] = [
  {
    id: 'acc-163',
    provider: 'netease163',
    displayName: '工作邮箱 (163)',
    email: 'zhangwei@163.com',
    imapHost: 'imap.163.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.163.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    authKind: 'password',
    requiresImapId: true,
    oauthClientId: null,
    oauthTenant: null,
    hasSecret: true,
    routeMode: 'direct',
    primaryProfileId: null,
    fallbackProfileId: null,
    syncWindowCount: 200,
    syncWindowDays: 90,
    pollIntervalSecs: 180,
    enabled: true,
    sortOrder: 0,
    lastSyncAt: NOW - 4 * MIN,
    lastError: null,
    createdAt: NOW - 30 * DAY,
    updatedAt: NOW - 4 * MIN,
  },
  {
    id: 'acc-qq',
    provider: 'qq',
    displayName: '个人 QQ 邮箱',
    email: '28471920@qq.com',
    imapHost: 'imap.qq.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.qq.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    authKind: 'password',
    requiresImapId: false,
    oauthClientId: null,
    oauthTenant: null,
    hasSecret: true,
    routeMode: 'direct',
    primaryProfileId: null,
    fallbackProfileId: null,
    syncWindowCount: 200,
    syncWindowDays: 90,
    pollIntervalSecs: 180,
    enabled: true,
    sortOrder: 1,
    lastSyncAt: NOW - 6 * MIN,
    lastError: null,
    createdAt: NOW - 28 * DAY,
    updatedAt: NOW - 6 * MIN,
  },
  {
    id: 'acc-gmail',
    provider: 'gmail',
    displayName: 'Gmail 国际事务',
    email: 'wei.zhang.dev@gmail.com',
    imapHost: 'imap.gmail.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.gmail.com',
    smtpPort: 465,
    smtpTls: 'implicit_tls',
    authKind: 'oauth2',
    requiresImapId: false,
    oauthClientId: '891234567890-demo.apps.googleusercontent.com',
    oauthTenant: null,
    hasSecret: true,
    routeMode: 'auto_overseas',
    primaryProfileId: 'np-clash',
    fallbackProfileId: 'np-vps-ssh',
    syncWindowCount: 200,
    syncWindowDays: 90,
    pollIntervalSecs: 180,
    enabled: true,
    sortOrder: 2,
    lastSyncAt: NOW - 2 * MIN,
    lastError: null,
    createdAt: NOW - 25 * DAY,
    updatedAt: NOW - 2 * MIN,
  },
  {
    id: 'acc-outlook',
    provider: 'outlook',
    displayName: 'Outlook 微软账号',
    email: 'wei.zhang@outlook.com',
    imapHost: 'outlook.office365.com',
    imapPort: 993,
    imapTls: 'implicit_tls',
    smtpHost: 'smtp.office365.com',
    smtpPort: 587,
    smtpTls: 'starttls',
    authKind: 'oauth2',
    requiresImapId: false,
    oauthClientId: '3f2a1d9b-4c5e-4e8a-9b1c-7e2f8a123456',
    oauthTenant: 'common',
    hasSecret: true,
    routeMode: 'auto_overseas',
    primaryProfileId: 'np-clash',
    fallbackProfileId: 'np-vps-ssh',
    syncWindowCount: 200,
    syncWindowDays: 90,
    pollIntervalSecs: 180,
    enabled: true,
    sortOrder: 3,
    lastSyncAt: NOW - 3 * MIN,
    lastError: null,
    createdAt: NOW - 20 * DAY,
    updatedAt: NOW - 3 * MIN,
  },
];

let clashRunningSim = false; // Start in VPS SSH failover mode so user sees Clash -> VPS automatic failover immediately, and can toggle via "重新检测路由"

function buildRouteStatuses(): ActiveRouteInfo[] {
  const updatedAt = Math.floor(Date.now() / 1000);
  return accounts.map((acc) => {
    if (acc.routeMode === 'direct') {
      return {
        accountId: acc.id,
        effectiveKind: 'direct',
        profileId: null,
        profileName: null,
        isFailover: false,
        lastLatencyMs: acc.provider === 'qq' ? 24 : 31,
        lastError: null,
        updatedAt,
      };
    }
    if (acc.routeMode === 'vps_ssh_tunnel') {
      const fb = networkProfiles.find((p) => p.id === (acc.fallbackProfileId ?? acc.primaryProfileId));
      return {
        accountId: acc.id,
        effectiveKind: 'configured_vps_ssh',
        profileId: fb?.id ?? 'np-vps-ssh',
        profileName: fb?.name ?? '新加坡 VPS SSH 隧道',
        isFailover: false,
        lastLatencyMs: 82,
        lastError: null,
        updatedAt,
      };
    }
    if (acc.routeMode === 'proxy') {
      const primary = networkProfiles.find((p) => p.id === acc.primaryProfileId);
      return {
        accountId: acc.id,
        effectiveKind: 'primary_proxy',
        profileId: primary?.id ?? 'np-clash',
        profileName: primary?.name ?? '本地 Clash 代理',
        isFailover: false,
        lastLatencyMs: 48,
        lastError: null,
        updatedAt,
      };
    }
    // auto_overseas
    if (clashRunningSim) {
      const primary = networkProfiles.find((p) => p.id === acc.primaryProfileId);
      return {
        accountId: acc.id,
        effectiveKind: 'primary_proxy',
        profileId: primary?.id ?? 'np-clash',
        profileName: primary?.name ?? '本地 Clash 代理',
        isFailover: false,
        lastLatencyMs: 54,
        lastError: null,
        updatedAt,
      };
    }
    const fallback = networkProfiles.find((p) => p.id === acc.fallbackProfileId);
    const isSsh = !fallback || fallback.kind === 'ssh_tunnel';
    return {
      accountId: acc.id,
      effectiveKind: isSsh ? 'fallback_vps_ssh' : 'fallback_vps_proxy',
      profileId: fallback?.id ?? 'np-vps-ssh',
      profileName: fallback?.name ?? '新加坡 VPS SSH 隧道',
      isFailover: true,
      lastLatencyMs: acc.provider === 'gmail' ? 79 : 94,
      lastError: '本地 Clash (127.0.0.1:7890) 未启动，已自动接管至 VPS 隧道',
      updatedAt,
    };
  });
}

let folders: FolderDto[] = [
  // 163
  { id: 'f-163-inbox', accountId: 'acc-163', remoteName: 'INBOX', displayName: '收件箱', role: 'inbox', delimiter: '/', selectable: true, unreadCount: 2, totalCount: 3, sortOrder: 1, hasMoreOlder: true },
  { id: 'f-163-sent', accountId: 'acc-163', remoteName: '&XfJT0ZAB-', displayName: '已发送', role: 'sent', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 1, sortOrder: 2, hasMoreOlder: false },
  { id: 'f-163-drafts', accountId: 'acc-163', remoteName: '&g0l6P3ux-', displayName: '草稿箱', role: 'drafts', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 3, hasMoreOlder: false },
  { id: 'f-163-trash', accountId: 'acc-163', remoteName: '&XfJSIJZk-', displayName: '已删除', role: 'trash', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 4, hasMoreOlder: false },
  // QQ
  { id: 'f-qq-inbox', accountId: 'acc-qq', remoteName: 'INBOX', displayName: '收件箱', role: 'inbox', delimiter: '/', selectable: true, unreadCount: 1, totalCount: 2, sortOrder: 1, hasMoreOlder: true },
  { id: 'f-qq-sent', accountId: 'acc-qq', remoteName: 'Sent Messages', displayName: '已发送', role: 'sent', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 2, hasMoreOlder: false },
  { id: 'f-qq-trash', accountId: 'acc-qq', remoteName: 'Deleted Messages', displayName: '已删除', role: 'trash', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 3, hasMoreOlder: false },
  // Gmail
  { id: 'f-gmail-inbox', accountId: 'acc-gmail', remoteName: 'INBOX', displayName: '收件箱', role: 'inbox', delimiter: '/', selectable: true, unreadCount: 1, totalCount: 2, sortOrder: 1, hasMoreOlder: true },
  { id: 'f-gmail-sent', accountId: 'acc-gmail', remoteName: '[Gmail]/Sent Mail', displayName: '已发送', role: 'sent', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 2, hasMoreOlder: false },
  { id: 'f-gmail-archive', accountId: 'acc-gmail', remoteName: '[Gmail]/All Mail', displayName: '归档邮件', role: 'archive', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 3, hasMoreOlder: false },
  { id: 'f-gmail-trash', accountId: 'acc-gmail', remoteName: '[Gmail]/Trash', displayName: '已删除', role: 'trash', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 4, hasMoreOlder: false },
  // Outlook
  { id: 'f-outlook-inbox', accountId: 'acc-outlook', remoteName: 'INBOX', displayName: '收件箱', role: 'inbox', delimiter: '/', selectable: true, unreadCount: 1, totalCount: 2, sortOrder: 1, hasMoreOlder: false },
  { id: 'f-outlook-sent', accountId: 'acc-outlook', remoteName: 'Sent', displayName: '已发送', role: 'sent', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 2, hasMoreOlder: false },
  { id: 'f-outlook-trash', accountId: 'acc-outlook', remoteName: 'Deleted', displayName: '已删除', role: 'trash', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 3, hasMoreOlder: false },
];

let messages: MessageDetailDto[] = [
  {
    id: 'msg-1',
    accountId: 'acc-163',
    folderId: 'f-163-inbox',
    uid: 1042,
    threadKey: 'th-reimbursement',
    messageIdHeader: '<reimburse-20261226@corp.example.cn>',
    inReplyTo: null,
    referencesHeader: null,
    subject: '【财务通知】12月差旅报销审批已通过（含 GB18030 附件明细）',
    fromName: '林晓燕 · 财务部',
    fromAddr: 'linxiaoyan@corp.example.cn',
    to: [{ name: '张伟', addr: 'zhangwei@163.com' }],
    cc: [{ name: '项目组', addr: 'pm@corp.example.cn' }],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 18 * MIN,
    snippet: '张伟你好，你提交的「上海出差及客户拜访」报销单（编号 BX-20261224-08）已审批通过，款项预计今日 17:00 前打入工资卡，内含汇总图表与 PDF 电子回单。',
    bodyText:
      '张伟你好，\n\n你提交的「上海出差及客户拜访」报销单（编号 BX-20261224-08）已审批通过，报销总额 ¥3,480.50，预计今日 17:00 前打入工资卡。\n\n请查收下方内嵌结算统计图及附件 PDF 电子回单。\n\n祝工作顺利，\n林晓燕 | 财务部',
    bodyHtml: `
      <div>
        <p>张伟你好：</p>
        <p>你提交的 <strong>「上海出差及客户拜访」报销单</strong>（编号 <code>BX-20261224-08</code>）已由部门负责人及财务终审通过，详情如下：</p>
        <table style="border:1px solid #d0d7de; width:100%; margin:12px 0;">
          <tr style="background:#f6f8fa;">
            <th style="padding:8px; text-align:left; border-bottom:1px solid #d0d7de;">费用类目</th>
            <th style="padding:8px; text-align:right; border-bottom:1px solid #d0d7de;">核准金额 (CNY)</th>
          </tr>
          <tr>
            <td style="padding:8px; border-bottom:1px solid #eaeef2;">往返高铁票（北京南 ↔ 上海虹桥）</td>
            <td style="padding:8px; text-align:right; border-bottom:1px solid #eaeef2;">¥1,324.00</td>
          </tr>
          <tr>
            <td style="padding:8px; border-bottom:1px solid #eaeef2;">酒店住宿（3 晚 · 含税专票）</td>
            <td style="padding:8px; text-align:right; border-bottom:1px solid #eaeef2;">¥1,890.00</td>
          </tr>
          <tr>
            <td style="padding:8px;">市内交通与餐补</td>
            <td style="padding:8px; text-align:right;">¥266.50</td>
          </tr>
          <tr style="font-weight:600;">
            <td style="padding:8px; border-top:1px solid #d0d7de;">合计打款金额</td>
            <td style="padding:8px; text-align:right; border-top:1px solid #d0d7de; color:#2563eb;">¥3,480.50</td>
          </tr>
        </table>
        <p>以下为内嵌 CID 图片（已通过安全位图白名单解析，无需外网加载）：</p>
        <p><img src="cid:chart-q4@maildock" alt="Q4 报销趋势图" style="border-radius:8px; border:1px solid #e5e7eb;" /></p>
        <p>电子回单已随附件发送，如有疑问请直接回复本邮件。</p>
        <blockquote>此邮件原始编码为 GB18030，已由 MailDock MIME 引擎自动无损解码为 UTF-8。</blockquote>
      </div>
    `,
    bodyFetched: true,
    hasAttachments: true,
    hasInlineImages: true,
    hasRemoteImages: false,
    isSeen: false,
    isFlagged: true,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 184320,
    rawCharset: 'GB18030',
    attachments: [
      {
        id: 'att-1',
        messageId: 'msg-1',
        partId: '1.2',
        filename: 'BX-20261224-08_电子回单.pdf',
        contentType: 'application/pdf',
        contentId: null,
        disposition: 'attachment',
        sizeBytes: 245760,
        localPath: null,
        downloadedAt: null,
      },
      {
        id: 'att-2',
        messageId: 'msg-1',
        partId: '1.3',
        filename: '差旅费用明细表_12月.xlsx',
        contentType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
        contentId: null,
        disposition: 'attachment',
        sizeBytes: 51200,
        localPath: null,
        downloadedAt: null,
      },
    ],
    inlineImages: [{ cid: 'chart-q4@maildock', dataUrl: SAMPLE_CID_CHART_PNG }],
  },
  {
    id: 'msg-2',
    accountId: 'acc-gmail',
    folderId: 'f-gmail-inbox',
    uid: 5189,
    threadKey: 'th-github-release',
    messageIdHeader: '<release-v2@github.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: '[GitHub] Rustls 0.23 & Tauri v2 Weekly Security Digest',
    fromName: 'GitHub Security Digest',
    fromAddr: 'noreply@github.com',
    to: [{ name: 'Wei Zhang', addr: 'wei.zhang.dev@gmail.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 52 * MIN,
    snippet: 'Weekly roundup of your watched repositories: rustls/rustls, tauri-apps/tauri, and russh. Contains remote newsletter banners (blocked by default).',
    bodyText:
      'Weekly roundup of your watched repositories:\n- rustls/rustls: Pure-Rust TLS ring backend updates\n- tauri-apps/tauri: Windows WebView2 low-memory lifecycle best practices\n- russh: SSH direct-tcpip performance improvements',
    bodyHtml: `
      <div>
        <div style="margin-bottom:14px;">
          <img src="https://github.githubassets.com/images/modules/logos_page/GitHub-Mark.png" width="40" height="40" alt="GitHub Banner" />
        </div>
        <h2 style="margin:0 0 8px;">Weekly Security &amp; Release Digest</h2>
        <p>Hi Wei, here is what happened across your watched Rust &amp; Desktop repositories this week:</p>
        <ul>
          <li><strong>rustls / ring</strong> — Zero-OpenSSL MSVC build pipeline verified across Windows 11.</li>
          <li><strong>tauri-apps / tauri</strong> — Destroy WebView2 window on close-to-tray to reduce resident memory to ~20 MB.</li>
          <li><strong>russh</strong> — Improved multiplexed <code>direct-tcpip</code> keepalive stability for SSH tunnels.</li>
        </ul>
        <p>
          <a href="https://github.com/tauri-apps/tauri/releases">View full release notes on GitHub →</a>
        </p>
        <img src="https://tracker.github.example/open-pixel.png" width="1" height="1" alt="" />
      </div>
    `,
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: true,
    isSeen: false,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 28410,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
  {
    id: 'msg-3',
    accountId: 'acc-outlook',
    folderId: 'f-outlook-inbox',
    uid: 809,
    threadKey: 'th-azure-entra',
    messageIdHeader: '<entra-notice@microsoft.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: 'Microsoft Entra ID：您的公共客户端 OAuth2 PKCE 应用配置已生效',
    fromName: 'Microsoft Account Team',
    fromAddr: 'account-security-noreply@accountprotection.microsoft.com',
    to: [{ name: 'Wei Zhang', addr: 'wei.zhang@outlook.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 3 * HOUR,
    snippet: '您的桌面应用「MailDock Desktop」已完成本地回环重定向 URI 授权，当前已启用 IMAP.AccessAsUser.All 与 SMTP.Send 权限。',
    bodyText:
      '您的桌面应用「MailDock Desktop」已完成本地回环重定向 URI (http://localhost) 授权，当前已启用 offline_access、IMAP.AccessAsUser.All 与 SMTP.Send 委托权限。',
    bodyHtml: `
      <div>
        <h3 style="margin-top:0;">现代认证（OAuth2 PKCE）已就绪</h3>
        <p>您的桌面应用 <strong>MailDock Desktop</strong> 已成功通过 Microsoft Entra ID 授权。</p>
        <p>已授予的委托范围（Scopes）：</p>
        <pre>offline_access
https://outlook.office.com/IMAP.AccessAsUser.All
https://outlook.office.com/SMTP.Send</pre>
        <p>SMTP 通道将通过 <code>smtp.office365.com:587 (STARTTLS)</code> 并经由您的海外智能分流路由进行加密投递。</p>
      </div>
    `,
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: false,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 12900,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
  {
    id: 'msg-4',
    accountId: 'acc-qq',
    folderId: 'f-qq-inbox',
    uid: 3321,
    threadKey: 'th-invoice',
    messageIdHeader: '<invoice-elec@jd.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: '增值税电子普通发票开具成功通知 — 机械键盘及显示器支架',
    fromName: '京东电子发票服务',
    fromAddr: 'invoice@jd.com',
    to: [{ name: '张伟', addr: '28471920@qq.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 5 * HOUR,
    snippet: '尊敬的客户，您订购的商品已开具电子发票（发票代码 011002600111），点击附件即可下载 PDF / OFD 发票文件用于报销。',
    bodyText: '尊敬的客户，您订购的商品已开具电子发票，金额 ¥699.00，请查收 PDF 附件。',
    bodyHtml: `
      <div>
        <p>尊敬的客户，您好：</p>
        <p>您的订单 <strong>#289401228311</strong> 电子发票已开具完成，发票金额 <strong>¥699.00</strong>。</p>
        <p>请下载随邮件附带的 PDF 发票文件，可用于公司财务报销归档。</p>
      </div>
    `,
    bodyFetched: true,
    hasAttachments: true,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: false,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 98400,
    rawCharset: 'GBK',
    attachments: [
      {
        id: 'att-3',
        messageId: 'msg-4',
        partId: '1.2',
        filename: '电子发票_011002600111.pdf',
        contentType: 'application/pdf',
        contentId: null,
        disposition: 'attachment',
        sizeBytes: 92160,
        localPath: null,
        downloadedAt: null,
      },
    ],
    inlineImages: [],
  },
  {
    id: 'msg-5',
    accountId: 'acc-163',
    folderId: 'f-163-inbox',
    uid: 1041,
    threadKey: 'th-weekly-sync',
    messageIdHeader: '<weekly-sync-52@corp.example.cn>',
    inReplyTo: null,
    referencesHeader: null,
    subject: 'Re: MailDock 桌面端架构评审与 Windows 内存优化方案',
    fromName: '陈志远 · 技术架构',
    fromAddr: 'chenzhiyuan@corp.example.cn',
    to: [{ name: '张伟', addr: 'zhangwei@163.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 1 * DAY - 2 * HOUR,
    snippet: '方案非常清晰！关闭窗口时直接销毁 WebView2 进程把常驻内存压到 20MB 以内这个设计很关键，另外本地 Clash 断开自动切 VPS SSH 隧道也很实用。',
    bodyText:
      '张伟：\n\n方案非常清晰！关闭窗口时直接销毁 WebView2 进程把常驻内存压到 20MB 以内这个设计很关键，另外本地 Clash 断开自动切 VPS SSH 隧道也很实用。\n\n下周一我们可以拉个 15 分钟快速对齐会。\n\n—— 志远',
    bodyHtml: `
      <div>
        <p>张伟：</p>
        <p>方案非常清晰！有两个亮点特别认可：</p>
        <ol>
          <li>关闭主窗口时直接销毁 WebView2，仅保留托盘与 Tokio 后台同步，常驻内存稳定在 20 MB 左右；</li>
          <li>海外邮箱支持「本地 Clash 优先 → 断开自动无缝切换至自建 VPS SSH 隧道」，彻底摆脱开着 Clash 才能收 Gmail/Outlook 的烦恼。</li>
        </ol>
        <p>下周一上午 10:00 我们快速对齐一下发布节奏。</p>
        <p>—— 志远</p>
      </div>
    `,
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: false,
    isFlagged: true,
    isAnswered: true,
    isDraft: false,
    sizeBytes: 15200,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
  {
    id: 'msg-6',
    accountId: 'acc-gmail',
    folderId: 'f-gmail-inbox',
    uid: 5188,
    threadKey: 'th-vps-bill',
    messageIdHeader: '<billing-dec@cloud.example.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: 'Your Singapore Edge VPS Monthly Invoice ($5.00 USD)',
    fromName: 'CloudEdge Billing',
    fromAddr: 'billing@cloud.example.com',
    to: [{ name: 'Wei Zhang', addr: 'wei.zhang.dev@gmail.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 2 * DAY,
    snippet: 'Thank you for your payment of $5.00 USD for sg-edge.maildock.example (1 vCPU, 1 GB RAM, Singapore Region).',
    bodyText:
      'Thank you for your payment of $5.00 USD for sg-edge.maildock.example (1 vCPU, 1 GB RAM, Singapore Region).',
    bodyHtml: `
      <div>
        <p>Hello Wei,</p>
        <p>Your monthly invoice for <strong>sg-edge.maildock.example</strong> has been paid automatically.</p>
        <p>Amount paid: <strong>$5.00 USD</strong> · Status: <span style="color:#16a34a;font-weight:600;">PAID</span></p>
      </div>
    `,
    bodyFetched: true,
    hasAttachments: true,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: true,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 44100,
    rawCharset: 'UTF-8',
    attachments: [
      {
        id: 'att-4',
        messageId: 'msg-6',
        partId: '1.2',
        filename: 'CloudEdge_Invoice_2026_12.pdf',
        contentType: 'application/pdf',
        contentId: null,
        disposition: 'attachment',
        sizeBytes: 41200,
        localPath: null,
        downloadedAt: null,
      },
    ],
    inlineImages: [],
  },
  {
    id: 'msg-7',
    accountId: 'acc-163',
    folderId: 'f-163-inbox',
    uid: 1039,
    threadKey: 'th-163-security',
    messageIdHeader: '<imap-notice@163.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: '网易邮箱安全提示：新客户端已通过授权码登录 IMAP 服务',
    fromName: '网易邮箱中心',
    fromAddr: 'mailservice@163.com',
    to: [{ name: '张伟', addr: 'zhangwei@163.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 3 * DAY,
    snippet: '您的 163 邮箱已由桌面客户端 MailDock 通过 RFC 2971 客户端标识及授权码成功连接 IMAP，如非本人操作请及时重置授权码。',
    bodyText: '您的 163 邮箱已由桌面客户端 MailDock 通过授权码成功登录 IMAP。',
    bodyHtml: '<p>您的 163 邮箱已由桌面客户端 <strong>MailDock 0.1.0</strong> 通过客户端授权码安全连接。</p>',
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: true,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 8400,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
  {
    id: 'msg-8',
    accountId: 'acc-qq',
    folderId: 'f-qq-inbox',
    uid: 3319,
    threadKey: 'th-qq-trip',
    messageIdHeader: '<flight-1228@air.example.cn>',
    inReplyTo: null,
    referencesHeader: null,
    subject: '行程单确认：北京首都 PEK → 深圳宝安 SZX（航班 CA1315）',
    fromName: '航旅出行提醒',
    fromAddr: 'service@air.example.cn',
    to: [{ name: '张伟', addr: '28471920@qq.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 4 * DAY,
    snippet: '您预订的 12月28日 09:30 起飞航班 CA1315 已出票，电子客票号 999-2847192045，请提前 90 分钟抵达 T3 航站楼办理值机。',
    bodyText: '您预订的 12月28日 09:30 起飞航班 CA1315 已出票，电子客票号 999-2847192045。',
    bodyHtml: '<p>航班 <strong>CA1315</strong>（PEK T3 → SZX）已出票，起飞时间 <strong>12月28日 09:30</strong>。</p>',
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: true,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 11200,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
  {
    id: 'msg-9',
    accountId: 'acc-outlook',
    folderId: 'f-outlook-inbox',
    uid: 805,
    threadKey: 'th-m365',
    messageIdHeader: '<digest@office365.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: '本周日程汇总与待办提醒（3 项会议）',
    fromName: 'Microsoft Viva 每日简报',
    fromAddr: 'viva-noreply@microsoft.com',
    to: [{ name: 'Wei Zhang', addr: 'wei.zhang@outlook.com' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 5 * DAY,
    snippet: '下周共有 3 场重点会议需要提前准备：MailDock 架构对齐会、Q1 预算评审、安全审计复核。',
    bodyText: '下周共有 3 场重点会议：MailDock 架构对齐会、Q1 预算评审、安全审计复核。',
    bodyHtml: '<p>下周共有 <strong>3 场重点会议</strong>，点击日历可查看详细议程。</p>',
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: true,
    isSeen: true,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 19200,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
  {
    id: 'msg-10',
    accountId: 'acc-163',
    folderId: 'f-163-sent',
    uid: 201,
    threadKey: 'th-weekly-sync',
    messageIdHeader: '<sent-arch@163.com>',
    inReplyTo: null,
    referencesHeader: null,
    subject: 'MailDock 桌面端架构评审与 Windows 内存优化方案',
    fromName: '张伟',
    fromAddr: 'zhangwei@163.com',
    to: [{ name: '陈志远', addr: 'chenzhiyuan@corp.example.cn' }],
    cc: [],
    bcc: [],
    replyTo: [],
    dateTs: NOW - 1 * DAY - 5 * HOUR,
    snippet: '志远，附上 MailDock 桌面端基于 Tauri v2 + Rust 的完整架构设计，重点说明了无 OpenSSL 构建、WebView2 销毁保活与 VPS 自动分流。',
    bodyText: '志远，附上 MailDock 桌面端架构设计文档，请审阅。',
    bodyHtml: '<p>志远，附上 MailDock 桌面端架构设计文档，欢迎提出修改建议。</p>',
    bodyFetched: true,
    hasAttachments: false,
    hasInlineImages: false,
    hasRemoteImages: false,
    isSeen: true,
    isFlagged: false,
    isAnswered: false,
    isDraft: false,
    sizeBytes: 9100,
    rawCharset: 'UTF-8',
    attachments: [],
    inlineImages: [],
  },
];

let drafts: DraftDto[] = [];

let settings: AppSettings = {
  theme: 'system',
  pollIntervalSecs: 180,
  closeToTray: true,
  autostart: false,
  blockRemoteImagesByDefault: true,
  desktopNotifications: true,
  syncWindowCount: 200,
  syncWindowDays: 90,
};

let olderBatchCounter = 0;

function recomputeFolderCounts(): void {
  for (const folder of folders) {
    const inFolder = messages.filter((m) => m.folderId === folder.id);
    folder.totalCount = inFolder.length;
    folder.unreadCount = inFolder.filter((m) => !m.isSeen).length;
  }
}

function toSummary(detail: MessageDetailDto): MessageSummaryDto {
  return {
    id: detail.id,
    accountId: detail.accountId,
    folderId: detail.folderId,
    uid: detail.uid,
    threadKey: detail.threadKey,
    subject: detail.subject,
    fromName: detail.fromName,
    fromAddr: detail.fromAddr,
    to: detail.to,
    dateTs: detail.dateTs,
    snippet: detail.snippet,
    hasAttachments: detail.hasAttachments,
    hasInlineImages: detail.hasInlineImages,
    hasRemoteImages: detail.hasRemoteImages,
    isSeen: detail.isSeen,
    isFlagged: detail.isFlagged,
    isAnswered: detail.isAnswered,
    isDraft: detail.isDraft,
    sizeBytes: detail.sizeBytes,
  };
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function newId(prefix: string): string {
  return `${prefix}-${Math.random().toString(36).slice(2, 10)}`;
}

recomputeFolderCounts();

export const mockApi = {
  // Event subscription
  listen<K extends MailDockEventName>(
    event: K,
    handler: (payload: MailDockEventMap[K]) => void,
  ): Promise<() => void> {
    const unsub = bus.on(event, handler);
    return Promise.resolve(unsub);
  },

  // Accounts & Auth
  async listProviderPresets(): Promise<ProviderPresetDto[]> {
    return PROVIDER_PRESETS;
  },

  async listAccounts(): Promise<AccountDto[]> {
    return [...accounts].sort((a, b) => a.sortOrder - b.sortOrder);
  },

  async upsertAccount(input: AccountInput): Promise<AccountDto> {
    const now = Math.floor(Date.now() / 1000);
    const existingIdx = input.id ? accounts.findIndex((a) => a.id === input.id) : -1;
    if (existingIdx >= 0) {
      const prev = accounts[existingIdx]!;
      const updated: AccountDto = {
        ...prev,
        provider: input.provider,
        displayName: input.displayName,
        email: input.email,
        imapHost: input.imapHost,
        imapPort: input.imapPort,
        imapTls: input.imapTls,
        smtpHost: input.smtpHost,
        smtpPort: input.smtpPort,
        smtpTls: input.smtpTls,
        authKind: input.authKind,
        requiresImapId: input.requiresImapId,
        oauthClientId: input.oauthClientId ?? prev.oauthClientId,
        oauthTenant: input.oauthTenant ?? prev.oauthTenant,
        hasSecret: prev.hasSecret || Boolean(input.secret),
        routeMode: input.routeMode,
        primaryProfileId: input.primaryProfileId ?? null,
        fallbackProfileId: input.fallbackProfileId ?? null,
        syncWindowCount: input.syncWindowCount ?? prev.syncWindowCount,
        syncWindowDays: input.syncWindowDays ?? prev.syncWindowDays,
        pollIntervalSecs: input.pollIntervalSecs ?? prev.pollIntervalSecs,
        enabled: input.enabled ?? prev.enabled,
        sortOrder: input.sortOrder ?? prev.sortOrder,
        updatedAt: now,
      };
      accounts[existingIdx] = updated;
      return updated;
    }

    const id = newId('acc');
    const created: AccountDto = {
      id,
      provider: input.provider,
      displayName: input.displayName,
      email: input.email,
      imapHost: input.imapHost,
      imapPort: input.imapPort,
      imapTls: input.imapTls,
      smtpHost: input.smtpHost,
      smtpPort: input.smtpPort,
      smtpTls: input.smtpTls,
      authKind: input.authKind,
      requiresImapId: input.requiresImapId,
      oauthClientId: input.oauthClientId ?? null,
      oauthTenant: input.oauthTenant ?? null,
      hasSecret: Boolean(input.secret),
      routeMode: input.routeMode,
      primaryProfileId: input.primaryProfileId ?? null,
      fallbackProfileId: input.fallbackProfileId ?? null,
      syncWindowCount: input.syncWindowCount ?? 200,
      syncWindowDays: input.syncWindowDays ?? 90,
      pollIntervalSecs: input.pollIntervalSecs ?? 180,
      enabled: input.enabled ?? true,
      sortOrder: input.sortOrder ?? accounts.length,
      lastSyncAt: null,
      lastError: null,
      createdAt: now,
      updatedAt: now,
    };
    accounts.push(created);

    // Create default folders for new account
    folders.push(
      { id: `${id}-inbox`, accountId: id, remoteName: 'INBOX', displayName: '收件箱', role: 'inbox', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 1, hasMoreOlder: false },
      { id: `${id}-sent`, accountId: id, remoteName: 'Sent', displayName: '已发送', role: 'sent', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 2, hasMoreOlder: false },
      { id: `${id}-trash`, accountId: id, remoteName: 'Trash', displayName: '已删除', role: 'trash', delimiter: '/', selectable: true, unreadCount: 0, totalCount: 0, sortOrder: 3, hasMoreOlder: false },
    );

    return created;
  },

  async deleteAccount(accountId: string): Promise<void> {
    accounts = accounts.filter((a) => a.id !== accountId);
    folders = folders.filter((f) => f.accountId !== accountId);
    messages = messages.filter((m) => m.accountId !== accountId);
    drafts = drafts.filter((d) => d.accountId !== accountId);
  },

  async startOauthLogin(accountId: string): Promise<AccountDto> {
    await delay(700);
    const acc = accounts.find((a) => a.id === accountId);
    if (!acc) throw new Error('账号不存在');
    acc.hasSecret = true;
    acc.lastError = null;
    acc.updatedAt = Math.floor(Date.now() / 1000);
    return { ...acc };
  },

  async testAccountConnection(accountId: string): Promise<ConnectionTestResult> {
    await delay(500);
    const acc = accounts.find((a) => a.id === accountId);
    if (!acc) throw new Error('账号不存在');
    const route = buildRouteStatuses().find((r) => r.accountId === accountId) ?? null;
    return {
      ok: true,
      latencyMs: route?.lastLatencyMs ?? 42,
      imapOk: true,
      smtpOk: true,
      route,
      message: route?.isFailover
        ? `IMAP & SMTP 均连通（经由 ${route.profileName ?? 'VPS 隧道'} 自动接管，耗时 ${route.lastLatencyMs ?? 80}ms）`
        : `IMAP (${acc.imapHost}:${acc.imapPort}) 与 SMTP (${acc.smtpHost}:${acc.smtpPort}) 均连接正常`,
    };
  },

  // Network Profiles & VPS Failover
  async listNetworkProfiles(): Promise<NetworkProfileDto[]> {
    return [...networkProfiles];
  },

  async upsertNetworkProfile(input: NetworkProfileInput): Promise<NetworkProfileDto> {
    const now = Math.floor(Date.now() / 1000);
    if (input.isDefaultPrimary) {
      networkProfiles = networkProfiles.map((p) => ({ ...p, isDefaultPrimary: false }));
    }
    if (input.isDefaultFallback) {
      networkProfiles = networkProfiles.map((p) => ({ ...p, isDefaultFallback: false }));
    }

    const idx = input.id ? networkProfiles.findIndex((p) => p.id === input.id) : -1;
    if (idx >= 0) {
      const prev = networkProfiles[idx]!;
      const updated: NetworkProfileDto = {
        ...prev,
        name: input.name,
        kind: input.kind,
        host: input.host,
        port: input.port,
        username: input.username ?? null,
        hasSecret: prev.hasSecret || Boolean(input.secret),
        sshAuthKind: input.sshAuthKind ?? prev.sshAuthKind,
        sshPrivateKeyPath: input.sshPrivateKeyPath ?? prev.sshPrivateKeyPath,
        hasSshKeyPassphrase: prev.hasSshKeyPassphrase || Boolean(input.sshKeyPassphrase),
        connectTimeoutMs: input.connectTimeoutMs ?? prev.connectTimeoutMs,
        isDefaultPrimary: input.isDefaultPrimary ?? prev.isDefaultPrimary,
        isDefaultFallback: input.isDefaultFallback ?? prev.isDefaultFallback,
        updatedAt: now,
      };
      networkProfiles[idx] = updated;
      return updated;
    }

    const created: NetworkProfileDto = {
      id: newId('np'),
      name: input.name,
      kind: input.kind,
      host: input.host,
      port: input.port,
      username: input.username ?? null,
      hasSecret: Boolean(input.secret),
      sshAuthKind: input.sshAuthKind ?? null,
      sshPrivateKeyPath: input.sshPrivateKeyPath ?? null,
      hasSshKeyPassphrase: Boolean(input.sshKeyPassphrase),
      sshHostKeyFingerprint: null,
      connectTimeoutMs: input.connectTimeoutMs ?? 3000,
      isDefaultPrimary: input.isDefaultPrimary ?? false,
      isDefaultFallback: input.isDefaultFallback ?? false,
      createdAt: now,
      updatedAt: now,
    };
    networkProfiles.push(created);
    return created;
  },

  async deleteNetworkProfile(profileId: string): Promise<void> {
    networkProfiles = networkProfiles.filter((p) => p.id !== profileId);
  },

  async testNetworkProfile(profileId: string): Promise<ConnectionTestResult> {
    await delay(450);
    const profile = networkProfiles.find((p) => p.id === profileId);
    if (!profile) throw new Error('网络配置不存在');

    if (profile.kind === 'ssh_tunnel' && !profile.sshHostKeyFingerprint) {
      const generatedFp = 'SHA256:7tR9kL2pW4mN8vX1cQ6yZ3bH5fJ0dS8aG2uE4iO9nK1';
      return {
        ok: false,
        latencyMs: 92,
        message: '首次连接该 VPS，请核对并确认 SSH 主机公钥指纹（TOFU）',
        sshHostKeyUntrusted: {
          profileId: profile.id,
          host: profile.host,
          port: profile.port,
          fingerprint: generatedFp,
          expectedFingerprint: null,
        },
      };
    }

    if (profile.id === 'np-clash' && !clashRunningSim) {
      return {
        ok: false,
        latencyMs: 12,
        message: '本地 Clash (127.0.0.1:7890) 连接被拒绝 — AutoOverseas 已自动切换至备用 VPS SSH 隧道（点击「重新检测路由」可模拟切换 Clash 状态）',
      };
    }

    return {
      ok: true,
      latencyMs: profile.kind === 'ssh_tunnel' ? 78 : 35,
      message: `${profile.name} 连接测试通过（延迟 ${profile.kind === 'ssh_tunnel' ? 78 : 35}ms）`,
    };
  },

  async acceptSshHostKey(profileId: string, fingerprint: string): Promise<void> {
    const profile = networkProfiles.find((p) => p.id === profileId);
    if (!profile) throw new Error('网络配置不存在');
    profile.sshHostKeyFingerprint = fingerprint;
    profile.updatedAt = Math.floor(Date.now() / 1000);
  },

  async getRouteStatuses(): Promise<ActiveRouteInfo[]> {
    return buildRouteStatuses();
  },

  async reprobeRoutes(accountId?: string | null): Promise<ActiveRouteInfo[]> {
    await delay(420);
    // In browser mock mode, toggle simulated Clash availability so reviewers can test Clash <-> VPS SSH failover live!
    clashRunningSim = !clashRunningSim;
    const statuses = buildRouteStatuses();
    for (const s of statuses) {
      if (!accountId || s.accountId === accountId) {
        bus.emit('route:changed', s);
      }
    }
    return statuses;
  },

  // Folders & Messages
  async listFolders(accountId: string): Promise<FolderDto[]> {
    recomputeFolderCounts();
    return folders
      .filter((f) => f.accountId === accountId)
      .sort((a, b) => a.sortOrder - b.sortOrder);
  },

  async listMessages(query: SearchQuery): Promise<PagedMessages> {
    let list = [...messages];

    if (query.unifiedInbox) {
      const inboxIds = new Set(folders.filter((f) => f.role === 'inbox').map((f) => f.id));
      list = list.filter((m) => inboxIds.has(m.folderId));
    } else if (query.folderId) {
      list = list.filter((m) => m.folderId === query.folderId);
    } else if (query.accountId) {
      list = list.filter((m) => m.accountId === query.accountId);
    }

    if (query.unreadOnly) {
      list = list.filter((m) => !m.isSeen);
    }
    if (query.flaggedOnly) {
      list = list.filter((m) => m.isFlagged);
    }
    if (query.hasAttachmentsOnly) {
      list = list.filter((m) => m.hasAttachments);
    }

    const q = query.text?.trim().toLowerCase();
    if (q) {
      const tokens = q.split(/\s+/).filter(Boolean);
      list = list.filter((m) => {
        const haystack = `${m.subject} ${m.fromName ?? ''} ${m.fromAddr} ${m.bodyText ?? ''} ${m.snippet}`.toLowerCase();
        return tokens.every((t) => haystack.includes(t));
      });
    }

    list.sort((a, b) => b.dateTs - a.dateTs);
    const offset = query.offset ?? 0;
    const limit = query.limit ?? 100;
    const sliced = list.slice(offset, offset + limit).map(toSummary);

    let hasMoreOlderOnServer = false;
    if (query.folderId) {
      hasMoreOlderOnServer = Boolean(folders.find((f) => f.id === query.folderId)?.hasMoreOlder);
    } else if (query.unifiedInbox) {
      hasMoreOlderOnServer = folders.some((f) => f.role === 'inbox' && f.hasMoreOlder);
    }

    return {
      items: sliced,
      total: list.length,
      hasMore: offset + sliced.length < list.length,
      hasMoreOlderOnServer,
    };
  },

  async getMessageDetail(messageId: string, _forceRefetch: boolean): Promise<MessageDetailDto> {
    const found = messages.find((m) => m.id === messageId);
    if (!found) throw new Error('邮件不存在或已被删除');
    return { ...found };
  },

  async translateMessage(messageId: string, targetLang: string): Promise<TranslateEmailResult> {
    await delay(300);
    const found = messages.find((m) => m.id === messageId);
    if (!found) throw new Error('邮件不存在或已被删除');
    return {
      messageId,
      detectedSourceLang: 'en',
      targetLang,
      translatedSubject: `[演示译文 → ${targetLang}] ${found.subject}`,
      translatedText: `（预览模式模拟译文 → ${targetLang}）\n\n${found.bodyText || found.snippet}`,
      truncated: false,
      engine: 'Google 翻译（预览）',
    };
  },

  async loadOlderMessages(folderId: string, batchSize?: number | null): Promise<number> {
    await delay(500);
    const folder = folders.find((f) => f.id === folderId);
    if (!folder || !folder.hasMoreOlder) return 0;

    olderBatchCounter += 1;
    const count = Math.min(batchSize ?? 3, 3);
    for (let i = 0; i < count; i += 1) {
      const idx = olderBatchCounter * 10 + i;
      messages.push({
        id: `msg-older-${folderId}-${idx}`,
        accountId: folder.accountId,
        folderId: folder.id,
        uid: 500 - idx,
        threadKey: `th-older-${idx}`,
        messageIdHeader: `<older-${idx}@maildock.local>`,
        inReplyTo: null,
        referencesHeader: null,
        subject: `历史归档邮件 #${idx}：历史项目周报与会议纪要`,
        fromName: '历史项目归档',
        fromAddr: 'archive@corp.example.cn',
        to: [{ name: '张伟', addr: accounts.find((a) => a.id === folder.accountId)?.email ?? 'user@example.com' }],
        cc: [],
        bcc: [],
        replyTo: [],
        dateTs: NOW - (12 + idx) * DAY,
        snippet: '这是通过「加载更早邮件」按需从 IMAP 滑动窗口之外拉取的历史邮件记录。',
        bodyText: '这是按需拉取的历史邮件正文。',
        bodyHtml: '<p>这是通过滑动窗口 <code>load_older_messages</code> 按需拉取的历史归档邮件。</p>',
        bodyFetched: true,
        hasAttachments: false,
        hasInlineImages: false,
        hasRemoteImages: false,
        isSeen: true,
        isFlagged: false,
        isAnswered: false,
        isDraft: false,
        sizeBytes: 6400,
        rawCharset: 'UTF-8',
        attachments: [],
        inlineImages: [],
      });
    }
    if (olderBatchCounter >= 2) {
      folder.hasMoreOlder = false;
    }
    recomputeFolderCounts();
    bus.emit('mail:updated', { accountId: folder.accountId, folderId: folder.id });
    return count;
  },

  async setMessageFlags(
    messageIds: string[],
    seen?: boolean | null,
    flagged?: boolean | null,
  ): Promise<void> {
    const touched = new Map<string, string>();
    for (const id of messageIds) {
      const m = messages.find((item) => item.id === id);
      if (!m) continue;
      if (typeof seen === 'boolean') m.isSeen = seen;
      if (typeof flagged === 'boolean') m.isFlagged = flagged;
      touched.set(m.folderId, m.accountId);
    }
    recomputeFolderCounts();
    for (const [folderId, accountId] of touched.entries()) {
      bus.emit('mail:updated', { accountId, folderId });
    }
  },

  async markAllRead(scope: {
    accountId?: string | null;
    folderId?: string | null;
    unifiedInbox: boolean;
  }): Promise<number> {
    let count = 0;
    const touched = new Map<string, string>();
    for (const m of messages) {
      if (m.isSeen) continue;
      if (scope.folderId && m.folderId !== scope.folderId) continue;
      if (scope.accountId && m.accountId !== scope.accountId) continue;
      m.isSeen = true;
      count += 1;
      touched.set(m.folderId, m.accountId);
    }
    if (count > 0) {
      recomputeFolderCounts();
      for (const [folderId, accountId] of touched.entries()) {
        bus.emit('mail:updated', { accountId, folderId });
      }
    }
    return count;
  },

  async moveMessages(messageIds: string[], targetFolderId: string): Promise<void> {
    const target = folders.find((f) => f.id === targetFolderId);
    if (!target) throw new Error('目标文件夹不存在');
    for (const id of messageIds) {
      const m = messages.find((item) => item.id === id);
      if (m) m.folderId = target.id;
    }
    recomputeFolderCounts();
    bus.emit('mail:updated', { accountId: target.accountId, folderId: target.id });
  },

  async deleteMessages(messageIds: string[], permanent: boolean): Promise<void> {
    const affected = new Set<string>();
    for (const id of messageIds) {
      const m = messages.find((item) => item.id === id);
      if (!m) continue;
      affected.add(`${m.accountId}:${m.folderId}`);
      const trash = folders.find((f) => f.accountId === m.accountId && f.role === 'trash');
      if (permanent || !trash || m.folderId === trash.id) {
        messages = messages.filter((item) => item.id !== id);
      } else {
        m.folderId = trash.id;
        m.isSeen = true;
      }
    }
    recomputeFolderCounts();
    for (const key of affected) {
      const [accountId, folderId] = key.split(':');
      if (accountId && folderId) {
        bus.emit('mail:updated', { accountId, folderId });
      }
    }
  },

  async downloadAttachment(attachmentId: string): Promise<string> {
    await delay(500);
    for (const m of messages) {
      const att = m.attachments.find((a) => a.id === attachmentId);
      if (att) {
        const fakePath = `C:\\Users\\demo\\AppData\\Roaming\\MailDock\\cache\\att\\${m.accountId}\\${att.id}_${att.filename}`;
        att.localPath = fakePath;
        att.downloadedAt = Math.floor(Date.now() / 1000);
        return fakePath;
      }
    }
    throw new Error('附件不存在');
  },

  async getUnreadSummary(): Promise<UnreadSummaryDto> {
    recomputeFolderCounts();
    const byAccount: Record<string, number> = {};
    const byFolder: Record<string, number> = {};
    let totalUnread = 0;

    for (const f of folders) {
      byFolder[f.id] = f.unreadCount;
      if (f.role === 'inbox') {
        byAccount[f.accountId] = (byAccount[f.accountId] ?? 0) + f.unreadCount;
        totalUnread += f.unreadCount;
      }
    }
    return { totalUnread, byAccount, byFolder };
  },

  // Compose & Drafts
  async sendMail(input: SendMailInput): Promise<void> {
    await delay(550);
    const acc = accounts.find((a) => a.id === input.accountId);
    if (!acc) throw new Error('发件账号不存在');
    const sentFolder = folders.find((f) => f.accountId === acc.id && f.role === 'sent');
    const now = Math.floor(Date.now() / 1000);

    if (sentFolder) {
      messages.unshift({
        id: newId('msg'),
        accountId: acc.id,
        folderId: sentFolder.id,
        uid: Math.floor(Math.random() * 10000) + 5000,
        threadKey: input.replyToMessageId ?? newId('th'),
        messageIdHeader: `<${newId('mid')}@maildock.local>`,
        inReplyTo: input.inReplyTo ?? null,
        referencesHeader: input.references ?? null,
        subject: input.subject || '(无主题)',
        fromName: acc.displayName,
        fromAddr: acc.email,
        to: input.to,
        cc: input.cc,
        bcc: input.bcc,
        replyTo: [],
        dateTs: now,
        snippet: input.bodyText.slice(0, 140),
        bodyText: input.bodyText,
        bodyHtml: input.bodyHtml,
        bodyFetched: true,
        hasAttachments: input.attachments.length > 0,
        hasInlineImages: false,
        hasRemoteImages: false,
        isSeen: true,
        isFlagged: false,
        isAnswered: false,
        isDraft: false,
        sizeBytes: input.bodyHtml.length + 2048,
        rawCharset: 'UTF-8',
        attachments: input.attachments.map((a, idx) => ({
          id: newId('att'),
          messageId: '',
          partId: `1.${idx + 2}`,
          filename: a.filename,
          contentType: a.contentType,
          contentId: null,
          disposition: 'attachment',
          sizeBytes: a.sizeBytes,
          localPath: a.path,
          downloadedAt: now,
        })),
        inlineImages: [],
      });
      recomputeFolderCounts();
      bus.emit('mail:updated', { accountId: acc.id, folderId: sentFolder.id });
    }

    if (input.draftId) {
      drafts = drafts.filter((d) => d.id !== input.draftId);
    }
  },

  async listDrafts(accountId?: string | null): Promise<DraftDto[]> {
    return accountId ? drafts.filter((d) => d.accountId === accountId) : [...drafts];
  },

  async saveDraft(draft: DraftDto): Promise<DraftDto> {
    const now = Math.floor(Date.now() / 1000);
    const id = draft.id || newId('draft');
    const saved: DraftDto = { ...draft, id, updatedAt: now };
    const idx = drafts.findIndex((d) => d.id === id);
    if (idx >= 0) {
      drafts[idx] = saved;
    } else {
      drafts.unshift(saved);
    }
    return saved;
  },

  async deleteDraft(draftId: string): Promise<void> {
    drafts = drafts.filter((d) => d.id !== draftId);
  },

  // Sync & Settings
  async triggerSync(accountId?: string | null): Promise<void> {
    const targets = accountId
      ? accounts.filter((a) => a.id === accountId)
      : accounts.filter((a) => a.enabled);

    for (const acc of targets) {
      bus.emit('sync:status', { accountId: acc.id, state: 'syncing', message: '正在同步最新邮件…' });
    }
    await delay(650);
    const now = Math.floor(Date.now() / 1000);
    for (const acc of targets) {
      acc.lastSyncAt = now;
      bus.emit('sync:status', { accountId: acc.id, state: 'idle', message: null });
    }
  },

  async getSettings(): Promise<AppSettings> {
    return { ...settings };
  },

  async updateSettings(next: AppSettings): Promise<AppSettings> {
    settings = { ...next };
    return { ...settings };
  },

  async sendTestNotification(): Promise<void> {
    // No-op in standalone browser preview
  },

  async quitApp(): Promise<void> {
    // No-op in standalone browser preview
  },
};
