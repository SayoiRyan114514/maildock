use std::time::{Duration, Instant};

use tokio::net::TcpStream;

use crate::error::{CoreError, CoreResult};
use crate::models::{
    AccountRouteSpec, ActiveRouteInfo, ConnectionTestResult, NetworkProfileKind,
    NetworkProfileRecord, RouteMode, SshHostKeyPromptPayload,
};
use crate::net::tls::wrap_tls;
use crate::net::TransportRouter;

/// Performs a lightweight TCP connect probe and returns latency in milliseconds.
pub async fn tcp_probe(host: &str, port: u16, timeout: Duration) -> CoreResult<u64> {
    let start = Instant::now();
    tokio::time::timeout(timeout, TcpStream::connect((host, port)))
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "TCP 探测 {host}:{port} 超时 ({}ms)",
                timeout.as_millis()
            ))
        })?
        .map_err(|e| CoreError::Network(format!("TCP 探测 {host}:{port} 失败: {e}")))?;
    Ok(u64::try_from(start.elapsed().as_millis()).unwrap_or(0))
}

/// Tests an individual network profile (`socks5`, `http`, or `ssh_tunnel`) against a target
/// endpoint (for example `imap.gmail.com:993`) and produces a structured `ConnectionTestResult`.
pub async fn test_network_profile(
    router: &TransportRouter,
    profile: &NetworkProfileRecord,
    target_host: &str,
    target_port: u16,
) -> ConnectionTestResult {
    let spec = match profile.kind {
        NetworkProfileKind::Socks5 | NetworkProfileKind::Http => AccountRouteSpec {
            account_id: None,
            route_mode: RouteMode::Proxy,
            primary_profile: Some(profile.clone()),
            fallback_profile: None,
        },
        NetworkProfileKind::SshTunnel => AccountRouteSpec {
            account_id: None,
            route_mode: RouteMode::VpsSshTunnel,
            primary_profile: Some(profile.clone()),
            fallback_profile: None,
        },
    };

    let start = Instant::now();
    match router.connect_stream(&spec, target_host, target_port).await {
        Ok((_stream, route)) => {
            let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(0);
            ConnectionTestResult {
                ok: true,
                latency_ms: Some(latency_ms),
                route: Some(route),
                message: format!(
                    "连接测试成功（{}，延迟 {} ms）",
                    profile.name, latency_ms
                ),
                imap_ok: None,
                smtp_ok: None,
                untrusted_ssh_host_key: None,
            }
        }
        Err(CoreError::SshHostKeyUntrusted {
            profile_id,
            host,
            port,
            fingerprint,
        }) => ConnectionTestResult {
            ok: false,
            latency_ms: None,
            route: None,
            message: format!("首次连接 SSH 主机 {host}:{port}，请核对并确认主机密钥指纹"),
            imap_ok: None,
            smtp_ok: None,
            untrusted_ssh_host_key: Some(SshHostKeyPromptPayload {
                profile_id,
                host,
                port,
                fingerprint,
                expected_fingerprint: None,
            }),
        },
        Err(CoreError::SshHostKeyMismatch {
            profile_id,
            host,
            port,
            expected,
            actual,
        }) => ConnectionTestResult {
            ok: false,
            latency_ms: None,
            route: None,
            message: format!(
                "警告：SSH 主机 {host}:{port} 密钥指纹已变更，已阻止连接以防中间人攻击"
            ),
            imap_ok: None,
            smtp_ok: None,
            untrusted_ssh_host_key: Some(SshHostKeyPromptPayload {
                profile_id,
                host,
                port,
                fingerprint: actual,
                expected_fingerprint: Some(expected),
            }),
        },
        Err(err) => ConnectionTestResult {
            ok: false,
            latency_ms: None,
            route: None,
            message: err.to_user_message(),
            imap_ok: None,
            smtp_ok: None,
            untrusted_ssh_host_key: None,
        },
    }
}

/// Tests connectivity (and optional implicit TLS handshake) to an email endpoint through `TransportRouter`.
pub async fn test_tls_endpoint(
    router: &TransportRouter,
    spec: &AccountRouteSpec,
    host: &str,
    port: u16,
    implicit_tls: bool,
) -> CoreResult<(u64, ActiveRouteInfo)> {
    let start = Instant::now();
    let (stream, route) = router.connect_stream(spec, host, port).await?;
    if implicit_tls {
        let _tls_stream = wrap_tls(stream, host).await?;
    }
    let latency = u64::try_from(start.elapsed().as_millis()).unwrap_or(0);
    Ok((latency, route))
}
