import type { EmailAddress, ProviderKind } from '../types/ipc';

export const PROVIDER_META: Record<
  ProviderKind,
  { shortLabel: string; color: string; bgTint: string }
> = {
  netease163: { shortLabel: '163', color: '#d93025', bgTint: 'rgba(217, 48, 37, 0.12)' },
  netease126: { shortLabel: '126', color: '#0b8043', bgTint: 'rgba(11, 128, 67, 0.12)' },
  yeah: { shortLabel: 'Yeah', color: '#e37400', bgTint: 'rgba(227, 116, 0, 0.12)' },
  qq: { shortLabel: 'QQ', color: '#1a73e8', bgTint: 'rgba(26, 115, 232, 0.12)' },
  gmail: { shortLabel: 'Gmail', color: '#ea4335', bgTint: 'rgba(234, 67, 53, 0.12)' },
  outlook: { shortLabel: 'Outlook', color: '#0078d4', bgTint: 'rgba(0, 120, 212, 0.12)' },
  custom: { shortLabel: 'IMAP', color: '#6b7280', bgTint: 'rgba(107, 114, 128, 0.14)' },
};

const ACCOUNT_PALETTE = ['#2563eb', '#e11d48', '#059669', '#d97706', '#7c3aed', '#0891b2'];

export function getAccountAccent(provider: ProviderKind, sortOrder = 0): string {
  return PROVIDER_META[provider]?.color ?? ACCOUNT_PALETTE[sortOrder % ACCOUNT_PALETTE.length]!;
}

export function formatRelativeDate(epochSecs: number): string {
  const date = new Date(epochSecs * 1000);
  const now = new Date();
  const isSameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();

  if (isSameDay) {
    return date.toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false });
  }

  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate()
  ) {
    return '昨天';
  }

  if (date.getFullYear() === now.getFullYear()) {
    return `${date.getMonth() + 1}月${date.getDate()}日`;
  }
  return `${date.getFullYear()}/${String(date.getMonth() + 1).padStart(2, '0')}/${String(date.getDate()).padStart(2, '0')}`;
}

export function formatFullDateTime(epochSecs: number): string {
  const date = new Date(epochSecs * 1000);
  return date.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function formatAddress(addr: EmailAddress): string {
  if (addr.name && addr.name.trim()) {
    return `${addr.name.trim()} <${addr.addr}>`;
  }
  return addr.addr;
}

export function parseAddressInput(raw: string): EmailAddress[] {
  return raw
    .split(/[,;，；\n]+/)
    .map((part) => part.trim())
    .filter(Boolean)
    .map((entry) => {
      const match = /^(.+?)\s*<([^>]+)>$/.exec(entry);
      if (match && match[1] && match[2]) {
        return { name: match[1].replace(/^["']|["']$/g, '').trim(), addr: match[2].trim() };
      }
      return { name: null, addr: entry };
    });
}

export function getInitials(name?: string | null, email?: string): string {
  const source = (name && name.trim()) || email || '?';
  const first = Array.from(source)[0] ?? '?';
  return first.toUpperCase();
}
