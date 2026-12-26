import { Globe, ShieldAlert, ShieldCheck, Waypoints } from 'lucide-react';
import type { ActiveRouteInfo, RouteMode } from '../types/ipc';

interface RouteBadgeProps {
  route?: ActiveRouteInfo;
  fallbackMode?: RouteMode;
  compact?: boolean;
  onClick?: () => void;
}

export function RouteBadge({ route, fallbackMode, compact = false, onClick }: RouteBadgeProps) {
  let cls = 'direct';
  let label = '直连';
  let icon = <Globe size={11} />;
  let title = '直连目标邮箱服务器';

  if (route) {
    switch (route.effectiveKind) {
      case 'direct':
        cls = 'direct';
        label = '直连';
        icon = <Globe size={11} />;
        title = route.lastLatencyMs ? `直连 · ${route.lastLatencyMs}ms` : '直连';
        break;
      case 'primary_proxy':
        cls = 'primary';
        label = route.profileName ? route.profileName : 'Clash 代理';
        if (compact && label.length > 10) label = 'Clash 代理';
        icon = <ShieldCheck size={11} />;
        title = `${route.profileName ?? '主代理'}${route.lastLatencyMs ? ` · ${route.lastLatencyMs}ms` : ''}`;
        break;
      case 'fallback_vps_ssh':
        cls = 'failover';
        label = compact ? 'VPS SSH (接管)' : 'VPS SSH 隧道 (自动接管)';
        icon = <ShieldAlert size={11} />;
        title = route.lastError
          ? `${route.lastError}${route.lastLatencyMs ? ` · ${route.lastLatencyMs}ms` : ''}`
          : '主代理不可用，已自动切换至 VPS SSH 隧道';
        break;
      case 'fallback_vps_proxy':
        cls = 'failover';
        label = compact ? 'VPS 代理 (接管)' : 'VPS 代理 (自动接管)';
        icon = <ShieldAlert size={11} />;
        title = route.lastError ?? '主代理不可用，已自动切换至备用 VPS 代理';
        break;
      case 'configured_vps_ssh':
        cls = 'vps';
        label = compact ? 'VPS SSH 隧道' : `${route.profileName ?? 'VPS SSH 隧道'}`;
        icon = <Waypoints size={11} />;
        title = `${route.profileName ?? 'VPS SSH 隧道'}${route.lastLatencyMs ? ` · ${route.lastLatencyMs}ms` : ''}`;
        break;
    }
  } else if (fallbackMode && fallbackMode !== 'direct') {
    cls = fallbackMode === 'vps_ssh_tunnel' ? 'vps' : 'primary';
    label =
      fallbackMode === 'auto_overseas'
        ? '海外智能分流'
        : fallbackMode === 'vps_ssh_tunnel'
          ? 'VPS SSH 隧道'
          : '代理连接';
    icon = <Waypoints size={11} />;
    title = label;
  }

  return (
    <span
      className={`route-badge ${cls}`}
      title={title}
      onClick={onClick}
      style={onClick ? { cursor: 'pointer' } : undefined}
    >
      {icon}
      <span style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{label}</span>
    </span>
  );
}
