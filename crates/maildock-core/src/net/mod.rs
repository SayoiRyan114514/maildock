pub mod probe;
pub mod proxy;
pub mod ssh_tunnel;
pub mod tls;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use tracing::{debug, info, warn};

use crate::error::{CoreError, CoreResult};
use crate::models::{
    AccountRouteSpec, ActiveRouteInfo, EffectiveRouteKind, NetworkProfileKind,
    NetworkProfileRecord, RouteMode,
};
use crate::net::probe::tcp_probe;
use crate::net::proxy::{
    build_reqwest_client_direct, build_reqwest_client_with_proxy, connect_direct,
    connect_via_proxy, ProxyConfig, ProxyKind,
};
use crate::net::ssh_tunnel::SshTunnelManager;
use crate::secret::KeyringStore;

/// Default TTL for caching `AutoOverseas` failover state (§4.4: 90 seconds).
pub const DEFAULT_FAILOVER_CACHE_TTL: Duration = Duration::from_secs(90);

/// Default direct TCP connect timeout.
pub const DEFAULT_DIRECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Clamped fast-fail range for `AutoOverseas` primary local proxy (§4.4: 1000–5000 ms).
const AUTO_PRIMARY_MIN_MS: u32 = 1000;
const AUTO_PRIMARY_MAX_MS: u32 = 5000;

/// Lightweight TCP probe cap for `build_http_client` in `AutoOverseas` mode (§4.4: 1.5s).
const HTTP_PRIMARY_PROBE_MAX: Duration = Duration::from_millis(1500);

/// Trait alias for any boxed async stream returned by `TransportRouter`.
pub trait BoxedStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> BoxedStream for T {}

/// Callback invoked whenever an account's effective route changes or fails over.
pub type RouteEventCallback = Arc<dyn Fn(ActiveRouteInfo) + Send + Sync>;

#[derive(Debug, Clone)]
struct FailoverCacheEntry {
    cached_at: Instant,
    primary_error: String,
}

/// Unified network transport router for IMAP, SMTP, and OAuth2 HTTP requests.
///
/// Supports `Direct`, `Proxy` (SOCKS5h / HTTP CONNECT), `VpsSshTunnel` (`russh` + `ring`),
/// and `AutoOverseas` (primary local proxy with fast-fail automatic failover to VPS).
pub struct TransportRouter {
    keyring: Arc<dyn KeyringStore>,
    ssh_manager: Arc<SshTunnelManager>,
    failover_ttl: Duration,
    failover_cache: RwLock<HashMap<String, FailoverCacheEntry>>,
    active_routes: RwLock<HashMap<String, ActiveRouteInfo>>,
    route_callbacks: RwLock<Vec<RouteEventCallback>>,
}

impl std::fmt::Debug for TransportRouter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransportRouter")
            .field("failover_ttl", &self.failover_ttl)
            .finish()
    }
}

impl TransportRouter {
    pub fn new(keyring: Arc<dyn KeyringStore>) -> Self {
        Self::with_failover_ttl(keyring, DEFAULT_FAILOVER_CACHE_TTL)
    }

    pub fn with_failover_ttl(keyring: Arc<dyn KeyringStore>, failover_ttl: Duration) -> Self {
        tls::ensure_crypto_provider();
        let ssh_manager = Arc::new(SshTunnelManager::new(keyring.clone()));
        Self {
            keyring,
            ssh_manager,
            failover_ttl,
            failover_cache: RwLock::new(HashMap::new()),
            active_routes: RwLock::new(HashMap::new()),
            route_callbacks: RwLock::new(Vec::new()),
        }
    }

    /// Registers a listener invoked on `route:changed` events.
    pub fn on_route_changed(&self, callback: RouteEventCallback) {
        if let Ok(mut guard) = self.route_callbacks.write() {
            guard.push(callback);
        }
    }

    pub fn ssh_manager(&self) -> &Arc<SshTunnelManager> {
        &self.ssh_manager
    }

    /// Returns the most recently observed `ActiveRouteInfo` for every tracked account.
    pub fn get_route_statuses(&self) -> Vec<ActiveRouteInfo> {
        match self.active_routes.read() {
            Ok(guard) => guard.values().cloned().collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Returns the active route info for a specific account if available.
    pub fn get_account_route_status(&self, account_id: &str) -> Option<ActiveRouteInfo> {
        self.active_routes
            .read()
            .ok()
            .and_then(|g| g.get(account_id).cloned())
    }

    /// Clears failover cache for one account (or all accounts if `None`) so the next
    /// request immediately re-probes the primary proxy.
    pub async fn reset_route_cache(&self, account_id: Option<&str>) {
        if let Ok(mut guard) = self.failover_cache.write() {
            match account_id {
                Some(id) => {
                    guard.remove(id);
                }
                None => {
                    guard.clear();
                }
            }
        }
    }

    /// Invalidates a cached SSH tunnel after its profile was edited or deleted.
    pub async fn invalidate_ssh_profile(&self, profile_id: &str) {
        self.ssh_manager.invalidate_profile(profile_id).await;
    }

    /// Reaps idle SSH tunnels (e.g. after 5 minutes of inactivity).
    pub async fn reap_idle_ssh_tunnels(&self, max_idle: Duration) {
        self.ssh_manager.reap_idle_tunnels(max_idle).await;
    }

    /// Cleanly shuts down all active SSH tunnels on application exit.
    pub async fn shutdown(&self) {
        self.ssh_manager.shutdown_all().await;
    }

    /// Connects a raw TCP stream to `(host, port)` through the account's resolved route.
    /// Does NOT perform TLS handshake — callers wrap with `net::tls::wrap_tls(stream, host)`.
    pub async fn connect_stream(
        &self,
        spec: &AccountRouteSpec,
        host: &str,
        port: u16,
    ) -> CoreResult<(Box<dyn BoxedStream>, ActiveRouteInfo)> {
        let start = Instant::now();
        match spec.route_mode {
            RouteMode::Direct => {
                let stream = connect_direct(host, port, DEFAULT_DIRECT_TIMEOUT).await?;
                let info = self.record_route(ActiveRouteInfo {
                    account_id: spec.account_id.clone(),
                    effective_kind: EffectiveRouteKind::Direct,
                    profile_id: None,
                    profile_name: Some("直连".into()),
                    is_failover: false,
                    last_latency_ms: Some(elapsed_ms(start)),
                    last_error: None,
                    updated_at: Utc::now().timestamp(),
                });
                Ok((Box::new(stream), info))
            }

            RouteMode::Proxy => {
                let profile = spec.primary_profile.as_ref().ok_or_else(|| {
                    CoreError::InvalidInput("代理模式需要选择一个网络代理配置".into())
                })?;
                let cfg = ProxyConfig::from_profile(profile, self.keyring.as_ref(), None)?;
                let stream = connect_via_proxy(&cfg, host, port).await?;
                let info = self.record_route(ActiveRouteInfo {
                    account_id: spec.account_id.clone(),
                    effective_kind: EffectiveRouteKind::PrimaryProxy,
                    profile_id: Some(profile.id.clone()),
                    profile_name: Some(profile.name.clone()),
                    is_failover: false,
                    last_latency_ms: Some(elapsed_ms(start)),
                    last_error: None,
                    updated_at: Utc::now().timestamp(),
                });
                Ok((stream, info))
            }

            RouteMode::VpsSshTunnel => {
                let profile = spec
                    .primary_profile
                    .as_ref()
                    .or(spec.fallback_profile.as_ref())
                    .ok_or_else(|| {
                        CoreError::InvalidInput("VPS SSH 隧道模式需要选择一个 SSH 配置".into())
                    })?;
                let stream = self
                    .ssh_manager
                    .connect_direct_tcpip(profile, host, port)
                    .await?;
                let info = self.record_route(ActiveRouteInfo {
                    account_id: spec.account_id.clone(),
                    effective_kind: EffectiveRouteKind::ConfiguredVpsSsh,
                    profile_id: Some(profile.id.clone()),
                    profile_name: Some(profile.name.clone()),
                    is_failover: false,
                    last_latency_ms: Some(elapsed_ms(start)),
                    last_error: None,
                    updated_at: Utc::now().timestamp(),
                });
                Ok((stream, info))
            }

            RouteMode::AutoOverseas => {
                self.connect_stream_auto_overseas(spec, host, port).await
            }
        }
    }

    async fn connect_stream_auto_overseas(
        &self,
        spec: &AccountRouteSpec,
        host: &str,
        port: u16,
    ) -> CoreResult<(Box<dyn BoxedStream>, ActiveRouteInfo)> {
        let cache_key = cache_key_for(spec);

        // 1. If failover cache is warm and fallback profile exists, go straight to VPS fallback
        if let Some(cached) = self.get_valid_failover(&cache_key) {
            if let Some(fallback) = spec.fallback_profile.as_ref() {
                debug!(
                    account_id = ?spec.account_id,
                    fallback = %fallback.name,
                    "AutoOverseas 命中故障切换缓存，直接使用备用 VPS"
                );
                match self
                    .connect_via_fallback_profile(
                        spec.account_id.clone(),
                        fallback,
                        host,
                        port,
                        Some(cached.primary_error),
                    )
                    .await
                {
                    Ok(res) => return Ok(res),
                    Err(err) => {
                        // Clear cache on fallback failure so next call re-evaluates cleanly
                        self.clear_failover_key(&cache_key);
                        return Err(err);
                    }
                }
            }
        }

        // 2. Try primary proxy with fast-fail timeout (1000–5000 ms)
        if let Some(primary) = spec.primary_profile.as_ref() {
            let start = Instant::now();
            let fast_timeout = Duration::from_millis(u64::from(
                primary
                    .connect_timeout_ms
                    .clamp(AUTO_PRIMARY_MIN_MS, AUTO_PRIMARY_MAX_MS),
            ));

            let primary_result = match primary.kind {
                NetworkProfileKind::Socks5 | NetworkProfileKind::Http => {
                    match ProxyConfig::from_profile(primary, self.keyring.as_ref(), Some(fast_timeout)) {
                        Ok(cfg) => connect_via_proxy(&cfg, host, port).await,
                        Err(e) => Err(e),
                    }
                }
                NetworkProfileKind::SshTunnel => {
                    self.ssh_manager
                        .connect_direct_tcpip(primary, host, port)
                        .await
                }
            };

            match primary_result {
                Ok(stream) => {
                    self.clear_failover_key(&cache_key);
                    let kind = match primary.kind {
                        NetworkProfileKind::SshTunnel => EffectiveRouteKind::ConfiguredVpsSsh,
                        _ => EffectiveRouteKind::PrimaryProxy,
                    };
                    let info = self.record_route(ActiveRouteInfo {
                        account_id: spec.account_id.clone(),
                        effective_kind: kind,
                        profile_id: Some(primary.id.clone()),
                        profile_name: Some(primary.name.clone()),
                        is_failover: false,
                        last_latency_ms: Some(elapsed_ms(start)),
                        last_error: None,
                        updated_at: Utc::now().timestamp(),
                    });
                    return Ok((stream, info));
                }
                Err(primary_err) => {
                    let primary_msg = primary_err.to_user_message();
                    if let Some(fallback) = spec.fallback_profile.as_ref() {
                        warn!(
                            account_id = ?spec.account_id,
                            primary = %primary.name,
                            fallback = %fallback.name,
                            error = %primary_msg,
                            "主代理不可用，AutoOverseas 自动切换至备用 VPS"
                        );
                        match self
                            .connect_via_fallback_profile(
                                spec.account_id.clone(),
                                fallback,
                                host,
                                port,
                                Some(primary_msg.clone()),
                            )
                            .await
                        {
                            Ok(res) => {
                                self.set_failover(&cache_key, primary_msg);
                                return Ok(res);
                            }
                            Err(fb_err) => {
                                // Preserve SSH TOFU errors verbatim for UI confirmation
                                if matches!(
                                    fb_err,
                                    CoreError::SshHostKeyUntrusted { .. }
                                        | CoreError::SshHostKeyMismatch { .. }
                                ) {
                                    return Err(fb_err);
                                }
                                return Err(CoreError::Network(format!(
                                    "主代理 ({}) 与备用 VPS ({}) 均连接失败。主代理: {}；备用: {}",
                                    primary.name,
                                    fallback.name,
                                    primary_msg,
                                    fb_err.to_user_message()
                                )));
                            }
                        }
                    } else {
                        return Err(primary_err);
                    }
                }
            }
        }

        // 3. No primary configured — use fallback if available, otherwise Direct
        if let Some(fallback) = spec.fallback_profile.as_ref() {
            return self
                .connect_via_fallback_profile(spec.account_id.clone(), fallback, host, port, None)
                .await;
        }

        let start = Instant::now();
        let stream = connect_direct(host, port, DEFAULT_DIRECT_TIMEOUT).await?;
        let info = self.record_route(ActiveRouteInfo {
            account_id: spec.account_id.clone(),
            effective_kind: EffectiveRouteKind::Direct,
            profile_id: None,
            profile_name: Some("直连".into()),
            is_failover: false,
            last_latency_ms: Some(elapsed_ms(start)),
            last_error: None,
            updated_at: Utc::now().timestamp(),
        });
        Ok((Box::new(stream), info))
    }

    async fn connect_via_fallback_profile(
        &self,
        account_id: Option<String>,
        fallback: &NetworkProfileRecord,
        host: &str,
        port: u16,
        primary_error: Option<String>,
    ) -> CoreResult<(Box<dyn BoxedStream>, ActiveRouteInfo)> {
        let start = Instant::now();
        let (stream, effective_kind) = match fallback.kind {
            NetworkProfileKind::Socks5 | NetworkProfileKind::Http => {
                let cfg = ProxyConfig::from_profile(fallback, self.keyring.as_ref(), None)?;
                let s = connect_via_proxy(&cfg, host, port).await?;
                (s, EffectiveRouteKind::FallbackVpsProxy)
            }
            NetworkProfileKind::SshTunnel => {
                let s = self
                    .ssh_manager
                    .connect_direct_tcpip(fallback, host, port)
                    .await?;
                (s, EffectiveRouteKind::FallbackVpsSsh)
            }
        };

        let info = self.record_route(ActiveRouteInfo {
            account_id,
            effective_kind,
            profile_id: Some(fallback.id.clone()),
            profile_name: Some(fallback.name.clone()),
            is_failover: true,
            last_latency_ms: Some(elapsed_ms(start)),
            last_error: primary_error,
            updated_at: Utc::now().timestamp(),
        });
        Ok((stream, info))
    }

    /// Builds a `reqwest::Client` configured with pure-Rust `rustls` + resolved proxy
    /// (or local SSH SOCKS5h endpoint). Used by OAuth2 token exchange and refresh (§4.2, §4.4).
    pub async fn build_http_client(
        &self,
        spec: &AccountRouteSpec,
    ) -> CoreResult<(reqwest::Client, ActiveRouteInfo)> {
        let start = Instant::now();
        match spec.route_mode {
            RouteMode::Direct => {
                let client = build_reqwest_client_direct(DEFAULT_DIRECT_TIMEOUT)?;
                let info = self.record_route(ActiveRouteInfo {
                    account_id: spec.account_id.clone(),
                    effective_kind: EffectiveRouteKind::Direct,
                    profile_id: None,
                    profile_name: Some("直连".into()),
                    is_failover: false,
                    last_latency_ms: Some(elapsed_ms(start)),
                    last_error: None,
                    updated_at: Utc::now().timestamp(),
                });
                Ok((client, info))
            }

            RouteMode::Proxy => {
                let profile = spec.primary_profile.as_ref().ok_or_else(|| {
                    CoreError::InvalidInput("代理模式需要选择一个网络代理配置".into())
                })?;
                let cfg = ProxyConfig::from_profile(profile, self.keyring.as_ref(), None)?;
                let client = build_reqwest_client_with_proxy(&cfg, cfg.connect_timeout)?;
                let info = self.record_route(ActiveRouteInfo {
                    account_id: spec.account_id.clone(),
                    effective_kind: EffectiveRouteKind::PrimaryProxy,
                    profile_id: Some(profile.id.clone()),
                    profile_name: Some(profile.name.clone()),
                    is_failover: false,
                    last_latency_ms: Some(elapsed_ms(start)),
                    last_error: None,
                    updated_at: Utc::now().timestamp(),
                });
                Ok((client, info))
            }

            RouteMode::VpsSshTunnel => {
                let profile = spec
                    .primary_profile
                    .as_ref()
                    .or(spec.fallback_profile.as_ref())
                    .ok_or_else(|| {
                        CoreError::InvalidInput("VPS SSH 隧道模式需要选择一个 SSH 配置".into())
                    })?;
                let (client, _) = self.build_http_client_via_ssh(profile).await?;
                let info = self.record_route(ActiveRouteInfo {
                    account_id: spec.account_id.clone(),
                    effective_kind: EffectiveRouteKind::ConfiguredVpsSsh,
                    profile_id: Some(profile.id.clone()),
                    profile_name: Some(profile.name.clone()),
                    is_failover: false,
                    last_latency_ms: Some(elapsed_ms(start)),
                    last_error: None,
                    updated_at: Utc::now().timestamp(),
                });
                Ok((client, info))
            }

            RouteMode::AutoOverseas => self.build_http_client_auto_overseas(spec).await,
        }
    }

    async fn build_http_client_auto_overseas(
        &self,
        spec: &AccountRouteSpec,
    ) -> CoreResult<(reqwest::Client, ActiveRouteInfo)> {
        let cache_key = cache_key_for(spec);

        // 1. Warm failover cache -> build directly against fallback VPS
        if let Some(cached) = self.get_valid_failover(&cache_key) {
            if let Some(fallback) = spec.fallback_profile.as_ref() {
                match self
                    .build_http_client_via_fallback(
                        spec.account_id.clone(),
                        fallback,
                        Some(cached.primary_error),
                    )
                    .await
                {
                    Ok(res) => return Ok(res),
                    Err(err) => {
                        self.clear_failover_key(&cache_key);
                        return Err(err);
                    }
                }
            }
        }

        // 2. Lightweight TCP probe on primary proxy (<= 1.5s per §4.4)
        if let Some(primary) = spec.primary_profile.as_ref() {
            let probe_timeout = Duration::from_millis(u64::from(
                primary
                    .connect_timeout_ms
                    .clamp(AUTO_PRIMARY_MIN_MS, AUTO_PRIMARY_MAX_MS),
            ))
            .min(HTTP_PRIMARY_PROBE_MAX);

            match tcp_probe(&primary.host, primary.port, probe_timeout).await {
                Ok(latency_ms) => {
                    self.clear_failover_key(&cache_key);
                    let (client, kind) = match primary.kind {
                        NetworkProfileKind::Socks5 | NetworkProfileKind::Http => {
                            let cfg = ProxyConfig::from_profile(primary, self.keyring.as_ref(), None)?;
                            let c = build_reqwest_client_with_proxy(&cfg, cfg.connect_timeout)?;
                            (c, EffectiveRouteKind::PrimaryProxy)
                        }
                        NetworkProfileKind::SshTunnel => {
                            let (c, _) = self.build_http_client_via_ssh(primary).await?;
                            (c, EffectiveRouteKind::ConfiguredVpsSsh)
                        }
                    };
                    let info = self.record_route(ActiveRouteInfo {
                        account_id: spec.account_id.clone(),
                        effective_kind: kind,
                        profile_id: Some(primary.id.clone()),
                        profile_name: Some(primary.name.clone()),
                        is_failover: false,
                        last_latency_ms: Some(latency_ms),
                        last_error: None,
                        updated_at: Utc::now().timestamp(),
                    });
                    return Ok((client, info));
                }
                Err(probe_err) => {
                    let err_msg = probe_err.to_user_message();
                    if let Some(fallback) = spec.fallback_profile.as_ref() {
                        info!(
                            account_id = ?spec.account_id,
                            primary = %primary.name,
                            fallback = %fallback.name,
                            "OAuth2 HTTP 主代理探测不可达，切换至备用 VPS"
                        );
                        let res = self
                            .build_http_client_via_fallback(
                                spec.account_id.clone(),
                                fallback,
                                Some(err_msg.clone()),
                            )
                            .await?;
                        self.set_failover(&cache_key, err_msg);
                        return Ok(res);
                    } else {
                        return Err(probe_err);
                    }
                }
            }
        }

        // 3. No primary configured -> fallback or direct
        if let Some(fallback) = spec.fallback_profile.as_ref() {
            return self
                .build_http_client_via_fallback(spec.account_id.clone(), fallback, None)
                .await;
        }

        let start = Instant::now();
        let client = build_reqwest_client_direct(DEFAULT_DIRECT_TIMEOUT)?;
        let info = self.record_route(ActiveRouteInfo {
            account_id: spec.account_id.clone(),
            effective_kind: EffectiveRouteKind::Direct,
            profile_id: None,
            profile_name: Some("直连".into()),
            is_failover: false,
            last_latency_ms: Some(elapsed_ms(start)),
            last_error: None,
            updated_at: Utc::now().timestamp(),
        });
        Ok((client, info))
    }

    async fn build_http_client_via_fallback(
        &self,
        account_id: Option<String>,
        fallback: &NetworkProfileRecord,
        primary_error: Option<String>,
    ) -> CoreResult<(reqwest::Client, ActiveRouteInfo)> {
        let start = Instant::now();
        let (client, effective_kind) = match fallback.kind {
            NetworkProfileKind::Socks5 | NetworkProfileKind::Http => {
                let cfg = ProxyConfig::from_profile(fallback, self.keyring.as_ref(), None)?;
                let c = build_reqwest_client_with_proxy(&cfg, cfg.connect_timeout)?;
                (c, EffectiveRouteKind::FallbackVpsProxy)
            }
            NetworkProfileKind::SshTunnel => {
                let (c, _) = self.build_http_client_via_ssh(fallback).await?;
                (c, EffectiveRouteKind::FallbackVpsSsh)
            }
        };

        let info = self.record_route(ActiveRouteInfo {
            account_id,
            effective_kind,
            profile_id: Some(fallback.id.clone()),
            profile_name: Some(fallback.name.clone()),
            is_failover: true,
            last_latency_ms: Some(elapsed_ms(start)),
            last_error: primary_error,
            updated_at: Utc::now().timestamp(),
        });
        Ok((client, info))
    }

    async fn build_http_client_via_ssh(
        &self,
        profile: &NetworkProfileRecord,
    ) -> CoreResult<(reqwest::Client, std::net::SocketAddr)> {
        let local_addr = self.ssh_manager.ensure_tunnel(profile).await?;
        let local_proxy = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: local_addr.ip().to_string(),
            port: local_addr.port(),
            username: None,
            password: None,
            connect_timeout: Duration::from_secs(10),
        };
        let client = build_reqwest_client_with_proxy(&local_proxy, Duration::from_secs(10))?;
        Ok((client, local_addr))
    }

    fn get_valid_failover(&self, key: &str) -> Option<FailoverCacheEntry> {
        let guard = self.failover_cache.read().ok()?;
        let entry = guard.get(key)?;
        if entry.cached_at.elapsed() < self.failover_ttl {
            Some(entry.clone())
        } else {
            None
        }
    }

    fn set_failover(&self, key: &str, primary_error: String) {
        if let Ok(mut guard) = self.failover_cache.write() {
            guard.insert(
                key.to_string(),
                FailoverCacheEntry {
                    cached_at: Instant::now(),
                    primary_error,
                },
            );
        }
    }

    fn clear_failover_key(&self, key: &str) {
        if let Ok(mut guard) = self.failover_cache.write() {
            guard.remove(key);
        }
    }

    fn record_route(&self, info: ActiveRouteInfo) -> ActiveRouteInfo {
        let should_notify = if let Some(account_id) = info.account_id.as_deref() {
            match self.active_routes.write() {
                Ok(mut guard) => {
                    let changed = match guard.get(account_id) {
                        None => true,
                        Some(prev) => {
                            prev.effective_kind != info.effective_kind
                                || prev.profile_id != info.profile_id
                                || prev.is_failover != info.is_failover
                        }
                    };
                    guard.insert(account_id.to_string(), info.clone());
                    changed
                }
                Err(_) => false,
            }
        } else {
            false
        };

        if should_notify {
            if let Ok(callbacks) = self.route_callbacks.read() {
                for cb in callbacks.iter() {
                    cb(info.clone());
                }
            }
        }
        info
    }
}

fn cache_key_for(spec: &AccountRouteSpec) -> String {
    spec.account_id
        .clone()
        .unwrap_or_else(|| "__default__".to_string())
}

fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(0)
}
