use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use russh::keys::{Algorithm, HashAlg, PrivateKey};
use russh::server::{Auth, Msg, Server as _, Session};
use russh::Channel;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::error::CoreError;
use crate::models::{
    AccountRouteSpec, ActiveRouteInfo, EffectiveRouteKind, NetworkProfileKind,
    NetworkProfileRecord, RouteMode, SshAuthKind,
};
use crate::net::proxy::{connect_via_socks5, ProxyConfig, ProxyKind};
use crate::net::ssh_tunnel::verify_tofu_fingerprint;
use crate::net::TransportRouter;
use crate::secret::{net_profile_secret_key, InMemoryKeyringStore, KeyringStore, SecretString};

/// Spins up a simple loopback TCP echo server and returns its bound address.
async fn spawn_echo_server() -> SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                loop {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if sock.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    addr
}

/// Spins up a mock RFC 1928 SOCKS5 server (supports NO AUTH or username/password auth).
async fn spawn_mock_socks5_server(
    expected_auth: Option<(String, String)>,
) -> SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    spawn_mock_socks5_on_listener(listener, expected_auth).await
}

async fn spawn_mock_socks5_on_listener(
    listener: TcpListener,
    expected_auth: Option<(String, String)>,
) -> SocketAddr {
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let expected_auth = expected_auth.clone();
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                if client.read_exact(&mut head).await.is_err() || head[0] != 0x05 {
                    return;
                }
                let mut methods = vec![0u8; usize::from(head[1])];
                if client.read_exact(&mut methods).await.is_err() {
                    return;
                }

                if let Some((exp_u, exp_p)) = expected_auth {
                    if !methods.contains(&0x02) {
                        let _ = client.write_all(&[0x05, 0xFF]).await;
                        return;
                    }
                    let _ = client.write_all(&[0x05, 0x02]).await;
                    let mut auth_head = [0u8; 2];
                    if client.read_exact(&mut auth_head).await.is_err() {
                        return;
                    }
                    let mut u = vec![0u8; usize::from(auth_head[1])];
                    if client.read_exact(&mut u).await.is_err() {
                        return;
                    }
                    let mut plen = [0u8; 1];
                    if client.read_exact(&mut plen).await.is_err() {
                        return;
                    }
                    let mut p = vec![0u8; usize::from(plen[0])];
                    if client.read_exact(&mut p).await.is_err() {
                        return;
                    }
                    if u == exp_u.as_bytes() && p == exp_p.as_bytes() {
                        let _ = client.write_all(&[0x01, 0x00]).await;
                    } else {
                        let _ = client.write_all(&[0x01, 0x01]).await;
                        return;
                    }
                } else {
                    let _ = client.write_all(&[0x05, 0x00]).await;
                }

                let mut req = [0u8; 4];
                if client.read_exact(&mut req).await.is_err() || req[1] != 0x01 {
                    return;
                }
                let host = match req[3] {
                    0x01 => {
                        let mut ip = [0u8; 4];
                        if client.read_exact(&mut ip).await.is_err() {
                            return;
                        }
                        Ipv4Addr::from(ip).to_string()
                    }
                    0x03 => {
                        let mut l = [0u8; 1];
                        if client.read_exact(&mut l).await.is_err() {
                            return;
                        }
                        let mut d = vec![0u8; usize::from(l[0])];
                        if client.read_exact(&mut d).await.is_err() {
                            return;
                        }
                        String::from_utf8_lossy(&d).to_string()
                    }
                    _ => return,
                };
                let mut port_b = [0u8; 2];
                if client.read_exact(&mut port_b).await.is_err() {
                    return;
                }
                let port = u16::from_be_bytes(port_b);

                // Resolve mock remote domain names to 127.0.0.1 (simulates remote VPS/proxy DNS)
                let resolved_host = if host == "localhost" || host.ends_with(".test") {
                    "127.0.0.1"
                } else {
                    host.as_str()
                };

                match TcpStream::connect((resolved_host, port)).await {
                    Ok(mut upstream) => {
                        let _ = client
                            .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                            .await;
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    }
                    Err(_) => {
                        let _ = client
                            .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                            .await;
                    }
                }
            });
        }
    });
    addr
}

/// Spins up a mock HTTP CONNECT proxy (supports optional Basic auth).
async fn spawn_mock_http_connect_server(expected_auth: Option<(String, String)>) -> SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let expected_auth = expected_auth.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 512];
                let header_end = loop {
                    match client.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos;
                            }
                        }
                    }
                };
                let header = String::from_utf8_lossy(&buf[..header_end]);
                if let Some((u, p)) = expected_auth {
                    let expected_hdr = format!(
                        "Proxy-Authorization: Basic {}",
                        BASE64_STANDARD.encode(format!("{u}:{p}"))
                    );
                    if !header.lines().any(|l| l.eq_ignore_ascii_case(&expected_hdr)) {
                        let _ = client
                            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                            .await;
                        return;
                    }
                }

                let first_line = header.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("");
                match TcpStream::connect(target).await {
                    Ok(mut upstream) => {
                        let _ = client
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .await;
                        let leftover = &buf[header_end + 4..];
                        if !leftover.is_empty() {
                            let _ = upstream.write_all(leftover).await;
                        }
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    }
                    Err(_) => {
                        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
                    }
                }
            });
        }
    });
    addr
}

fn make_profile(
    id: &str,
    name: &str,
    kind: NetworkProfileKind,
    host: &str,
    port: u16,
) -> NetworkProfileRecord {
    NetworkProfileRecord {
        id: id.into(),
        name: name.into(),
        kind,
        host: host.into(),
        port,
        username: None,
        secret_ref: None,
        ssh_auth_kind: None,
        ssh_private_key_path: None,
        ssh_key_passphrase_ref: None,
        ssh_host_key_fingerprint: None,
        connect_timeout_ms: 1500,
        is_default_primary: false,
        is_default_fallback: false,
        created_at: 0,
        updated_at: 0,
    }
}

#[tokio::test]
async fn socks5_proxy_dialer_with_auth_roundtrip() {
    let echo_addr = spawn_echo_server().await;
    let proxy_addr =
        spawn_mock_socks5_server(Some(("proxyuser".into(), "proxypass".into()))).await;

    let keyring = Arc::new(InMemoryKeyringStore::new());
    let secret_key = net_profile_secret_key("p-socks");
    keyring
        .set_secret(&secret_key, &SecretString::new("proxypass"))
        .unwrap();

    let mut profile = make_profile(
        "p-socks",
        "本地 SOCKS5",
        NetworkProfileKind::Socks5,
        "127.0.0.1",
        proxy_addr.port(),
    );
    profile.username = Some("proxyuser".into());
    profile.secret_ref = Some(secret_key);

    let router = TransportRouter::new(keyring);
    let spec = AccountRouteSpec {
        account_id: Some("acc-socks".into()),
        route_mode: RouteMode::Proxy,
        primary_profile: Some(profile),
        fallback_profile: None,
    };

    // Use a non-existent `.test` domain to prove SOCKS5h remote DNS (zero local DNS resolution)
    let (mut stream, route) = router
        .connect_stream(&spec, "imap.overseas.test", echo_addr.port())
        .await
        .expect("socks5 connect");
    assert_eq!(route.effective_kind, EffectiveRouteKind::PrimaryProxy);
    assert!(!route.is_failover);

    stream.write_all(b"hello socks5h").await.unwrap();
    let mut reply = [0u8; 13];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"hello socks5h");
}

#[tokio::test]
async fn http_connect_proxy_dialer_with_basic_auth_roundtrip() {
    let echo_addr = spawn_echo_server().await;
    let proxy_addr =
        spawn_mock_http_connect_server(Some(("httpuser".into(), "httppass".into()))).await;

    let keyring = Arc::new(InMemoryKeyringStore::new());
    let secret_key = net_profile_secret_key("p-http");
    keyring
        .set_secret(&secret_key, &SecretString::new("httppass"))
        .unwrap();

    let mut profile = make_profile(
        "p-http",
        "本地 HTTP 代理",
        NetworkProfileKind::Http,
        "127.0.0.1",
        proxy_addr.port(),
    );
    profile.username = Some("httpuser".into());
    profile.secret_ref = Some(secret_key);

    let router = TransportRouter::new(keyring);
    let spec = AccountRouteSpec {
        account_id: Some("acc-http".into()),
        route_mode: RouteMode::Proxy,
        primary_profile: Some(profile),
        fallback_profile: None,
    };

    let (mut stream, route) = router
        .connect_stream(&spec, "127.0.0.1", echo_addr.port())
        .await
        .expect("http connect");
    assert_eq!(route.effective_kind, EffectiveRouteKind::PrimaryProxy);
    assert!(!route.is_failover);

    stream.write_all(b"hello http connect").await.unwrap();
    let mut reply = [0u8; 18];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"hello http connect");
}

#[tokio::test]
async fn auto_overseas_failover_cache_and_recovery() {
    let echo_addr = spawn_echo_server().await;
    let fallback_addr = spawn_mock_socks5_server(None).await;

    // Reserve an ephemeral port, then drop the listener so connecting fails fast (ConnectionRefused)
    let dead_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let primary_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let keyring = Arc::new(InMemoryKeyringStore::new());
    let router = TransportRouter::new(keyring);

    let events: Arc<Mutex<Vec<ActiveRouteInfo>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = events.clone();
    router.on_route_changed(Arc::new(move |info| {
        events_cb.lock().unwrap().push(info);
    }));

    let primary = make_profile(
        "clash-primary",
        "本地 Clash",
        NetworkProfileKind::Socks5,
        "127.0.0.1",
        primary_port,
    );
    let fallback = make_profile(
        "vps-fallback",
        "备用 VPS 代理",
        NetworkProfileKind::Socks5,
        "127.0.0.1",
        fallback_addr.port(),
    );

    let spec = AccountRouteSpec {
        account_id: Some("gmail-1".into()),
        route_mode: RouteMode::AutoOverseas,
        primary_profile: Some(primary),
        fallback_profile: Some(fallback),
    };

    // 1. Primary is down -> must automatically fail over to VPS fallback
    let (mut s1, route1) = router
        .connect_stream(&spec, "127.0.0.1", echo_addr.port())
        .await
        .expect("failover should succeed");
    assert_eq!(route1.effective_kind, EffectiveRouteKind::FallbackVpsProxy);
    assert!(route1.is_failover);
    assert!(route1.last_error.is_some());

    s1.write_all(b"via-vps").await.unwrap();
    let mut buf = [0u8; 7];
    s1.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"via-vps");

    // 2. Bring primary proxy back online on primary_port
    let live_primary_listener = TcpListener::bind(("127.0.0.1", primary_port)).await.unwrap();
    spawn_mock_socks5_on_listener(live_primary_listener, None).await;

    // Without resetting cache, 90s failover cache keeps using fallback (zero timeout penalty)
    let (_s2, route2) = router
        .connect_stream(&spec, "127.0.0.1", echo_addr.port())
        .await
        .expect("cached failover connect");
    assert!(route2.is_failover);
    assert_eq!(route2.effective_kind, EffectiveRouteKind::FallbackVpsProxy);

    // 3. Reset failover cache -> next connect re-probes primary and recovers!
    router.reset_route_cache(Some("gmail-1")).await;
    let (mut s3, route3) = router
        .connect_stream(&spec, "127.0.0.1", echo_addr.port())
        .await
        .expect("recovered primary connect");
    assert!(!route3.is_failover);
    assert_eq!(route3.effective_kind, EffectiveRouteKind::PrimaryProxy);

    s3.write_all(b"via-clash").await.unwrap();
    let mut buf3 = [0u8; 9];
    s3.read_exact(&mut buf3).await.unwrap();
    assert_eq!(&buf3, b"via-clash");

    // Verify RouteChanged callback fired for failover (true) and recovery (false)
    let recorded = events.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert!(recorded[0].is_failover);
    assert!(!recorded[1].is_failover);
}

#[tokio::test]
async fn auto_overseas_http_client_failover_and_reset() {
    let fallback_addr = spawn_mock_socks5_server(None).await;
    let dead_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let primary_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let keyring = Arc::new(InMemoryKeyringStore::new());
    let router = TransportRouter::new(keyring);

    let spec = AccountRouteSpec {
        account_id: Some("oauth-acc".into()),
        route_mode: RouteMode::AutoOverseas,
        primary_profile: Some(make_profile(
            "clash-1",
            "本地 Clash",
            NetworkProfileKind::Socks5,
            "127.0.0.1",
            primary_port,
        )),
        fallback_profile: Some(make_profile(
            "vps-1",
            "VPS 代理",
            NetworkProfileKind::Socks5,
            "127.0.0.1",
            fallback_addr.port(),
        )),
    };

    // Primary TCP probe fails -> builds reqwest::Client against fallback with is_failover = true
    let (_client1, route1) = router.build_http_client(&spec).await.expect("http failover");
    assert!(route1.is_failover);
    assert_eq!(route1.effective_kind, EffectiveRouteKind::FallbackVpsProxy);

    // Start primary again and reset cache -> recovers to PrimaryProxy
    let live_primary = TcpListener::bind(("127.0.0.1", primary_port)).await.unwrap();
    spawn_mock_socks5_on_listener(live_primary, None).await;
    router.reset_route_cache(Some("oauth-acc")).await;

    let (_client2, route2) = router.build_http_client(&spec).await.expect("http recover");
    assert!(!route2.is_failover);
    assert_eq!(route2.effective_kind, EffectiveRouteKind::PrimaryProxy);
}

#[test]
fn ssh_tofu_verifier_unit_cases() {
    let untrusted = verify_tofu_fingerprint("p1", "vps.test", 22, None, "SHA256:actualfp");
    assert!(matches!(
        untrusted,
        Err(CoreError::SshHostKeyUntrusted { ref fingerprint, .. }) if fingerprint == "SHA256:actualfp"
    ));

    let ok = verify_tofu_fingerprint("p1", "vps.test", 22, Some("SHA256:actualfp"), "SHA256:actualfp");
    assert!(ok.is_ok());

    let mismatch = verify_tofu_fingerprint(
        "p1",
        "vps.test",
        22,
        Some("SHA256:expectedfp"),
        "SHA256:actualfp",
    );
    assert!(matches!(
        mismatch,
        Err(CoreError::SshHostKeyMismatch { ref expected, ref actual, .. })
            if expected == "SHA256:expectedfp" && actual == "SHA256:actualfp"
    ));
}

// ============================================================================
// In-process mock russh server for end-to-end TOFU + SOCKS5h direct-tcpip test
// ============================================================================

#[derive(Clone)]
struct MockSshServer;

struct MockSshSession;

impl russh::server::Server for MockSshServer {
    type Handler = MockSshSession;

    fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
        MockSshSession
    }
}

impl russh::server::Handler for MockSshSession {
    type Error = russh::Error;

    fn auth_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> impl std::future::Future<Output = Result<Auth, Self::Error>> + Send {
        let ok = user == "tunneluser" && password == "tunnelpass";
        async move {
            if ok {
                Ok(Auth::Accept)
            } else {
                Ok(Auth::reject())
            }
        }
    }

    fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        _session: &mut Session,
    ) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        let resolved_host = if host_to_connect == "localhost" || host_to_connect.ends_with(".test") {
            "127.0.0.1".to_string()
        } else {
            host_to_connect.to_string()
        };
        let port = u16::try_from(port_to_connect).unwrap_or(0);
        async move {
            match TcpStream::connect((resolved_host.as_str(), port)).await {
                Ok(mut upstream) => {
                    tokio::spawn(async move {
                        let mut ch_stream = channel.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut ch_stream, &mut upstream).await;
                    });
                    Ok(true)
                }
                Err(_) => Ok(false),
            }
        }
    }
}

#[tokio::test]
async fn ssh_tunnel_tofu_untrusted_mismatch_and_socks5h_end_to_end() {
    let echo_addr = spawn_echo_server().await;

    // Generate ephemeral Ed25519 host key
    let host_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let expected_fp = host_key.public_key().fingerprint(HashAlg::Sha256).to_string();

    let server_config = Arc::new(russh::server::Config {
        keys: vec![host_key],
        auth_rejection_time: Duration::from_millis(10),
        ..Default::default()
    });

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let ssh_addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let mut server = MockSshServer;
        let _ = server.run_on_socket(server_config, &listener).await;
    });

    let keyring = Arc::new(InMemoryKeyringStore::new());
    let secret_key = net_profile_secret_key("ssh-prof");
    keyring
        .set_secret(&secret_key, &SecretString::new("tunnelpass"))
        .unwrap();

    let router = TransportRouter::new(keyring);

    let mut ssh_profile = make_profile(
        "ssh-prof",
        "测试 VPS SSH",
        NetworkProfileKind::SshTunnel,
        "127.0.0.1",
        ssh_addr.port(),
    );
    ssh_profile.username = Some("tunneluser".into());
    ssh_profile.secret_ref = Some(secret_key);
    ssh_profile.ssh_auth_kind = Some(SshAuthKind::Password);

    // 1. First-use without stored fingerprint -> MUST fail with SshHostKeyUntrusted
    let untrusted_spec = AccountRouteSpec {
        account_id: Some("ssh-acc".into()),
        route_mode: RouteMode::VpsSshTunnel,
        primary_profile: Some(ssh_profile.clone()),
        fallback_profile: None,
    };
    let err1 = router
        .connect_stream(&untrusted_spec, "127.0.0.1", echo_addr.port())
        .await
        .err()
        .expect("untrusted host key must be rejected");
    match err1 {
        CoreError::SshHostKeyUntrusted { fingerprint, .. } => {
            assert_eq!(fingerprint, expected_fp);
        }
        other => panic!("expected SshHostKeyUntrusted, got {other:?}"),
    }

    // 2. Stored fingerprint MISMATCH -> MUST FAIL CLOSED with SshHostKeyMismatch
    let mut mismatch_profile = ssh_profile.clone();
    mismatch_profile.ssh_host_key_fingerprint = Some("SHA256:TAMPERED_WRONG_KEY".into());
    let mismatch_spec = AccountRouteSpec {
        account_id: Some("ssh-acc".into()),
        route_mode: RouteMode::VpsSshTunnel,
        primary_profile: Some(mismatch_profile),
        fallback_profile: None,
    };
    let err2 = router
        .connect_stream(&mismatch_spec, "127.0.0.1", echo_addr.port())
        .await
        .err()
        .expect("mismatched host key must fail closed");
    match err2 {
        CoreError::SshHostKeyMismatch {
            expected, actual, ..
        } => {
            assert_eq!(expected, "SHA256:TAMPERED_WRONG_KEY");
            assert_eq!(actual, expected_fp);
        }
        other => panic!("expected SshHostKeyMismatch, got {other:?}"),
    }

    // 3. Matching TOFU fingerprint -> succeeds via direct-tcpip AND via local 127.0.0.1:0 SOCKS5h server
    let mut trusted_profile = ssh_profile;
    trusted_profile.ssh_host_key_fingerprint = Some(expected_fp);
    let trusted_spec = AccountRouteSpec {
        account_id: Some("ssh-acc".into()),
        route_mode: RouteMode::VpsSshTunnel,
        primary_profile: Some(trusted_profile.clone()),
        fallback_profile: None,
    };

    let (mut stream, route) = router
        .connect_stream(&trusted_spec, "127.0.0.1", echo_addr.port())
        .await
        .expect("trusted ssh direct-tcpip connect");
    assert_eq!(route.effective_kind, EffectiveRouteKind::ConfiguredVpsSsh);
    assert!(!route.is_failover);
    stream.write_all(b"ssh-direct-tcpip-ok").await.unwrap();
    let mut buf = [0u8; 19];
    stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ssh-direct-tcpip-ok");

    // Also verify the local loopback RFC 1928 SOCKS5h listener (used by OAuth2 reqwest)
    let local_socks_addr = router
        .ssh_manager()
        .ensure_tunnel(&trusted_profile)
        .await
        .expect("local socks5h addr");
    assert_eq!(local_socks_addr.ip(), Ipv4Addr::LOCALHOST);

    let local_proxy_cfg = ProxyConfig {
        kind: ProxyKind::Socks5,
        host: "127.0.0.1".into(),
        port: local_socks_addr.port(),
        username: None,
        password: None,
        connect_timeout: Duration::from_secs(5),
    };
    let mut socks_stream =
        connect_via_socks5(&local_proxy_cfg, "imap.overseas.test", echo_addr.port())
            .await
            .expect("connect through local SSH SOCKS5h server");
    socks_stream.write_all(b"ssh-socks5h-ok").await.unwrap();
    let mut sbuf = [0u8; 14];
    socks_stream.read_exact(&mut sbuf).await.unwrap();
    assert_eq!(&sbuf, b"ssh-socks5h-ok");

    router.shutdown().await;
}
