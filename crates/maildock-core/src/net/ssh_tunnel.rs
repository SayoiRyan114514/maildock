use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use chrono::Utc;
use russh::client::{self, AuthResult, Config, Handle};
use russh::keys::{load_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKey};
use russh::Disconnect;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Mutex};
use tracing::{debug, warn};

use crate::error::{CoreError, CoreResult};
use crate::models::{NetworkProfileKind, NetworkProfileRecord, SshAuthKind};
use crate::net::BoxedStream;
use crate::secret::{KeyringStore, SecretString};

const SSH_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const SSH_KEEPALIVE_MAX: usize = 3;

/// Pure TOFU (Trust On First Use) host-key fingerprint verifier.
///
/// - If no fingerprint is recorded (`expected = None`), rejects with `SshHostKeyUntrusted`
///   so the caller/UI can prompt the user to verify and persist it.
/// - If recorded fingerprint matches `actual`, succeeds.
/// - If recorded fingerprint differs from `actual`, **fails closed** with `SshHostKeyMismatch`.
pub fn verify_tofu_fingerprint(
    profile_id: &str,
    host: &str,
    port: u16,
    expected: Option<&str>,
    actual: &str,
) -> CoreResult<()> {
    match expected.map(str::trim).filter(|s| !s.is_empty()) {
        None => Err(CoreError::SshHostKeyUntrusted {
            profile_id: profile_id.to_string(),
            host: host.to_string(),
            port,
            fingerprint: actual.to_string(),
        }),
        Some(exp) if exp == actual => Ok(()),
        Some(exp) => Err(CoreError::SshHostKeyMismatch {
            profile_id: profile_id.to_string(),
            host: host.to_string(),
            port,
            expected: exp.to_string(),
            actual: actual.to_string(),
        }),
    }
}

/// `russh::client::Handler` enforcing strict TOFU SHA-256 host-key checking.
pub struct TofuClientHandler {
    profile_id: String,
    host: String,
    port: u16,
    expected_fingerprint: Option<String>,
    host_key_error: Arc<StdMutex<Option<CoreError>>>,
}

impl client::Handler for TofuClientHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        let actual = server_public_key.fingerprint(HashAlg::Sha256).to_string();
        let check = verify_tofu_fingerprint(
            &self.profile_id,
            &self.host,
            self.port,
            self.expected_fingerprint.as_deref(),
            &actual,
        );
        let accepted = match check {
            Ok(()) => true,
            Err(err) => {
                if let Ok(mut guard) = self.host_key_error.lock() {
                    *guard = Some(err);
                }
                false
            }
        };
        async move { Ok(accepted) }
    }
}

struct ActiveTunnel {
    local_addr: SocketAddr,
    handle: Arc<Handle<TofuClientHandler>>,
    shutdown_tx: watch::Sender<bool>,
    config_signature: String,
    last_used_at: Arc<AtomicI64>,
}

impl ActiveTunnel {
    fn touch(&self) {
        self.last_used_at.store(Utc::now().timestamp(), Ordering::Relaxed);
    }

    fn is_closed(&self) -> bool {
        self.handle.is_closed() || *self.shutdown_tx.borrow()
    }

    async fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "MailDock closing tunnel", "en")
            .await;
    }
}

/// Manages multiplexed in-process SSH tunnels (pure Rust `russh` + `ring`) and their
/// loopback-only (`127.0.0.1:0`) RFC 1928 SOCKS5h listeners.
pub struct SshTunnelManager {
    keyring: Arc<dyn KeyringStore>,
    tunnels: Mutex<HashMap<String, Arc<ActiveTunnel>>>,
}

impl std::fmt::Debug for SshTunnelManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshTunnelManager").finish()
    }
}

impl SshTunnelManager {
    pub fn new(keyring: Arc<dyn KeyringStore>) -> Self {
        Self {
            keyring,
            tunnels: Mutex::new(HashMap::new()),
        }
    }

    fn compute_config_signature(profile: &NetworkProfileRecord) -> String {
        format!(
            "{}:{}:{:?}:{:?}:{:?}:{:?}",
            profile.host,
            profile.port,
            profile.username,
            profile.ssh_auth_kind,
            profile.ssh_private_key_path,
            profile.ssh_host_key_fingerprint
        )
    }

    /// Ensures a healthy SSH tunnel + local `127.0.0.1:0` SOCKS5h server exists for `profile`
    /// and returns its loopback SOCKS5h socket address.
    pub async fn ensure_tunnel(&self, profile: &NetworkProfileRecord) -> CoreResult<SocketAddr> {
        let tunnel = self.get_or_create_tunnel(profile).await?;
        tunnel.touch();
        Ok(tunnel.local_addr)
    }

    /// Opens a remote TCP stream directly through the SSH tunnel (`direct-tcpip`),
    /// passing `target_host` as a domain string so DNS resolves remotely on the VPS.
    pub async fn connect_direct_tcpip(
        &self,
        profile: &NetworkProfileRecord,
        target_host: &str,
        target_port: u16,
    ) -> CoreResult<Box<dyn BoxedStream>> {
        let tunnel = self.get_or_create_tunnel(profile).await?;
        tunnel.touch();

        let timeout = Duration::from_millis(u64::from(profile.connect_timeout_ms.clamp(1000, 30_000)));
        let open_attempt = tokio::time::timeout(
            timeout,
            tunnel
                .handle
                .channel_open_direct_tcpip(target_host, u32::from(target_port), "127.0.0.1", 0),
        )
        .await;

        match open_attempt {
            Ok(Ok(channel)) => Ok(Box::new(channel.into_stream())),
            Ok(Err(first_err)) => {
                // Retry once after dropping stale SSH session
                warn!(
                    profile_id = %profile.id,
                    error = %first_err,
                    "SSH direct-tcpip 通道打开失败，尝试重建隧道"
                );
                self.invalidate_profile(&profile.id).await;
                let fresh = self.get_or_create_tunnel(profile).await?;
                fresh.touch();
                let channel = tokio::time::timeout(
                    timeout,
                    fresh.handle.channel_open_direct_tcpip(
                        target_host,
                        u32::from(target_port),
                        "127.0.0.1",
                        0,
                    ),
                )
                .await
                .map_err(|_| {
                    CoreError::Timeout(format!(
                        "通过 SSH 隧道连接 {target_host}:{target_port} 超时"
                    ))
                })?
                .map_err(|e| {
                    CoreError::Ssh(format!(
                        "SSH 隧道转发至 {target_host}:{target_port} 失败: {e}"
                    ))
                })?;
                Ok(Box::new(channel.into_stream()))
            }
            Err(_) => Err(CoreError::Timeout(format!(
                "通过 SSH 隧道连接 {target_host}:{target_port} 超时"
            ))),
        }
    }

    async fn get_or_create_tunnel(
        &self,
        profile: &NetworkProfileRecord,
    ) -> CoreResult<Arc<ActiveTunnel>> {
        if profile.kind != NetworkProfileKind::SshTunnel {
            return Err(CoreError::InvalidInput(
                "仅 ssh_tunnel 类型的网络配置可用于 SSH 隧道".into(),
            ));
        }

        let sig = Self::compute_config_signature(profile);
        let mut guard = self.tunnels.lock().await;
        if let Some(existing) = guard.get(&profile.id) {
            if !existing.is_closed() && existing.config_signature == sig {
                existing.touch();
                return Ok(existing.clone());
            }
            if let Some(old) = guard.remove(&profile.id) {
                old.close().await;
            }
        }

        let created = self.establish_tunnel(profile, sig).await?;
        guard.insert(profile.id.clone(), created.clone());
        Ok(created)
    }

    async fn establish_tunnel(
        &self,
        profile: &NetworkProfileRecord,
        config_signature: String,
    ) -> CoreResult<Arc<ActiveTunnel>> {
        let username = profile
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidInput("SSH 隧道必须填写用户名".into()))?
            .to_string();

        let timeout = Duration::from_millis(u64::from(profile.connect_timeout_ms.clamp(1000, 30_000)));
        let host_key_error = Arc::new(StdMutex::new(None));

        let handler = TofuClientHandler {
            profile_id: profile.id.clone(),
            host: profile.host.clone(),
            port: profile.port,
            expected_fingerprint: profile.ssh_host_key_fingerprint.clone(),
            host_key_error: host_key_error.clone(),
        };

        let config = Arc::new(Config {
            inactivity_timeout: Some(Duration::from_secs(300)),
            keepalive_interval: Some(SSH_KEEPALIVE_INTERVAL),
            keepalive_max: SSH_KEEPALIVE_MAX,
            nodelay: true,
            ..Default::default()
        });

        let connect_result = tokio::time::timeout(
            timeout,
            client::connect(config, (profile.host.as_str(), profile.port), handler),
        )
        .await;

        let mut session = match connect_result {
            Ok(Ok(handle)) => handle,
            Ok(Err(err)) => {
                if let Ok(mut hk_err) = host_key_error.lock() {
                    if let Some(specific) = hk_err.take() {
                        return Err(specific);
                    }
                }
                return Err(CoreError::Ssh(format!(
                    "连接 SSH 服务器 {}:{} 失败: {err}",
                    profile.host, profile.port
                )));
            }
            Err(_) => {
                return Err(CoreError::Timeout(format!(
                    "连接 SSH 服务器 {}:{} 超时 ({}ms)",
                    profile.host,
                    profile.port,
                    timeout.as_millis()
                )));
            }
        };

        let auth_kind = profile.ssh_auth_kind.unwrap_or(SshAuthKind::PrivateKey);
        let auth_res = match auth_kind {
            SshAuthKind::Password => {
                let secret = match profile.secret_ref.as_deref() {
                    Some(k) => self.keyring.get_secret(k)?,
                    None => None,
                }
                .ok_or_else(|| CoreError::Auth("未找到 SSH 登录密码，请重新配置".into()))?;

                tokio::time::timeout(
                    timeout,
                    session.authenticate_password(username, secret.expose_secret()),
                )
                .await
                .map_err(|_| CoreError::Timeout("SSH 密码认证超时".into()))?
                .map_err(|e| CoreError::Ssh(format!("SSH 密码认证失败: {e}")))?
            }
            SshAuthKind::PrivateKey => {
                let key_path = profile
                    .ssh_private_key_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| CoreError::InvalidInput("SSH 私钥认证需要指定私钥文件路径".into()))?;

                let passphrase: Option<SecretString> = match profile.ssh_key_passphrase_ref.as_deref() {
                    Some(k) => self.keyring.get_secret(k)?,
                    None => None,
                };

                let key_path_owned = key_path.to_string();
                let passphrase_owned = passphrase;
                let private_key = tokio::task::spawn_blocking(move || {
                    load_secret_key(
                        &key_path_owned,
                        passphrase_owned.as_ref().map(SecretString::expose_secret),
                    )
                })
                .await
                .map_err(|e| CoreError::Ssh(format!("加载 SSH 私钥任务异常终止: {e}")))?
                .map_err(|e| CoreError::Auth(format!("加载 SSH 私钥文件失败: {e}")))?;

                let best_hash = session
                    .best_supported_rsa_hash()
                    .await
                    .ok()
                    .flatten()
                    .flatten();
                let key_with_hash = PrivateKeyWithHashAlg::new(Arc::new(private_key), best_hash);

                tokio::time::timeout(
                    timeout,
                    session.authenticate_publickey(username, key_with_hash),
                )
                .await
                .map_err(|_| CoreError::Timeout("SSH 私钥认证超时".into()))?
                .map_err(|e| CoreError::Ssh(format!("SSH 私钥认证失败: {e}")))?
            }
        };

        if !matches!(auth_res, AuthResult::Success) {
            let _ = session
                .disconnect(Disconnect::AuthCancelledByUser, "auth failed", "en")
                .await;
            return Err(CoreError::Auth(format!(
                "SSH 服务器 {}:{} 拒绝了认证凭证",
                profile.host, profile.port
            )));
        }

        // Bind strictly to loopback ephemeral port (127.0.0.1:0)
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| CoreError::Ssh(format!("绑定本地 SOCKS5h 监听端口失败: {e}")))?;
        let local_addr = listener.local_addr()?;

        let handle = Arc::new(session);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let last_used_at = Arc::new(AtomicI64::new(Utc::now().timestamp()));

        spawn_local_socks5h_server(
            listener,
            handle.clone(),
            shutdown_rx,
            last_used_at.clone(),
        );

        debug!(
            profile_id = %profile.id,
            local_addr = %local_addr,
            "已建立 VPS SSH 隧道及本地 SOCKS5h 服务"
        );

        Ok(Arc::new(ActiveTunnel {
            local_addr,
            handle,
            shutdown_tx,
            config_signature,
            last_used_at,
        }))
    }

    /// Closes and removes a cached SSH tunnel (e.g. when its profile is edited or deleted).
    pub async fn invalidate_profile(&self, profile_id: &str) {
        let mut guard = self.tunnels.lock().await;
        if let Some(tunnel) = guard.remove(profile_id) {
            tunnel.close().await;
        }
    }

    /// Closes tunnels that have been idle longer than `max_idle` to save memory & server sockets.
    pub async fn reap_idle_tunnels(&self, max_idle: Duration) {
        let now = Utc::now().timestamp();
        let max_idle_secs = i64::try_from(max_idle.as_secs()).unwrap_or(300);
        let mut guard = self.tunnels.lock().await;
        let stale_ids: Vec<String> = guard
            .iter()
            .filter(|(_, t)| {
                t.is_closed() || now.saturating_sub(t.last_used_at.load(Ordering::Relaxed)) >= max_idle_secs
            })
            .map(|(k, _)| k.clone())
            .collect();

        for id in stale_ids {
            if let Some(tunnel) = guard.remove(&id) {
                debug!(profile_id = %id, "回收空闲 SSH 隧道");
                tunnel.close().await;
            }
        }
    }

    /// Shuts down all active SSH tunnels and local SOCKS5h listeners cleanly on app exit.
    pub async fn shutdown_all(&self) {
        let mut guard = self.tunnels.lock().await;
        let all: Vec<Arc<ActiveTunnel>> = guard.drain().map(|(_, v)| v).collect();
        drop(guard);
        for tunnel in all {
            tunnel.close().await;
        }
    }
}

fn spawn_local_socks5h_server(
    listener: TcpListener,
    ssh_handle: Arc<Handle<TofuClientHandler>>,
    mut shutdown_rx: watch::Receiver<bool>,
    last_used_at: Arc<AtomicI64>,
) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer_addr)) => {
                            if ssh_handle.is_closed() {
                                break;
                            }
                            last_used_at.store(Utc::now().timestamp(), Ordering::Relaxed);
                            let handle_clone = ssh_handle.clone();
                            let last_used_clone = last_used_at.clone();
                            tokio::spawn(async move {
                                if let Err(err) = handle_socks5h_client(stream, peer_addr, handle_clone, last_used_clone).await {
                                    debug!(error = %err, "本地 SSH SOCKS5h 客户端连接结束");
                                }
                            });
                        }
                        Err(e) => {
                            warn!(error = %e, "本地 SOCKS5h accept 失败");
                            break;
                        }
                    }
                }
            }
        }
    });
}

/// Bounded timeout for local SOCKS5h handshake and SSH `direct-tcpip` channel open.
const SOCKS5_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

/// Reads the RFC 1928 SOCKS5h greeting and CONNECT request, returning `(target_host, target_port)`.
async fn socks5h_handshake_request(stream: &mut TcpStream) -> CoreResult<(String, u16)> {
    // 1. Greeting: [VER=0x05, NMETHODS, METHODS...]
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await?;
    if header[0] != 0x05 {
        return Err(CoreError::Proxy("无效的 SOCKS 版本".into()));
    }
    let nmethods = usize::from(header[1]);
    let mut methods = vec![0u8; nmethods];
    stream.read_exact(&mut methods).await?;

    if !methods.contains(&0x00) {
        let _ = stream.write_all(&[0x05, 0xFF]).await;
        let _ = stream.flush().await;
        return Err(CoreError::Proxy("本地 SOCKS5h 仅支持无认证方式".into()));
    }
    stream.write_all(&[0x05, 0x00]).await?;
    stream.flush().await?;

    // 2. Request: [VER=0x05, CMD, RSV, ATYP, DST.ADDR, DST.PORT]
    let mut req_head = [0u8; 4];
    stream.read_exact(&mut req_head).await?;
    if req_head[0] != 0x05 {
        return Err(CoreError::Proxy("无效的 SOCKS5 请求头".into()));
    }
    if req_head[1] != 0x01 {
        // Command not supported
        let _ = stream
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        let _ = stream.flush().await;
        return Err(CoreError::Proxy("SOCKS5h 仅支持 CONNECT 命令".into()));
    }

    let target_host = match req_head[3] {
        0x01 => {
            let mut octets = [0u8; 4];
            stream.read_exact(&mut octets).await?;
            Ipv4Addr::from(octets).to_string()
        }
        0x03 => {
            let mut len_buf = [0u8; 1];
            stream.read_exact(&mut len_buf).await?;
            let len = usize::from(len_buf[0]);
            let mut domain = vec![0u8; len];
            stream.read_exact(&mut domain).await?;
            String::from_utf8(domain)
                .map_err(|_| CoreError::Proxy("SOCKS5h 域名不是有效的 UTF-8".into()))?
        }
        0x04 => {
            let mut octets = [0u8; 16];
            stream.read_exact(&mut octets).await?;
            Ipv6Addr::from(octets).to_string()
        }
        _ => {
            let _ = stream
                .write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            let _ = stream.flush().await;
            return Err(CoreError::Proxy("不支持的 SOCKS5 地址类型".into()));
        }
    };

    let mut port_buf = [0u8; 2];
    stream.read_exact(&mut port_buf).await?;
    let target_port = u16::from_be_bytes(port_buf);

    Ok((target_host, target_port))
}

/// Minimal RFC 1928 SOCKS5h server handler (NO AUTH, CMD CONNECT, IPv4 / Domain / IPv6)
/// forwarding streams over SSH `direct-tcpip`.
async fn handle_socks5h_client(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    ssh_handle: Arc<Handle<TofuClientHandler>>,
    last_used_at: Arc<AtomicI64>,
) -> CoreResult<()> {
    let _ = stream.set_nodelay(true);

    // 1-2. Bounded SOCKS5h greeting + CONNECT request handshake
    let (target_host, target_port) =
        tokio::time::timeout(SOCKS5_HANDSHAKE_TIMEOUT, socks5h_handshake_request(&mut stream))
            .await
            .map_err(|_| CoreError::Timeout("本地 SOCKS5h 握手超时".into()))??;

    // 3. Open SSH direct-tcpip channel (remote DNS when target_host is a domain!)
    let channel = match tokio::time::timeout(
        SOCKS5_HANDSHAKE_TIMEOUT,
        ssh_handle.channel_open_direct_tcpip(
            target_host.clone(),
            u32::from(target_port),
            peer_addr.ip().to_string(),
            u32::from(peer_addr.port()),
        ),
    )
    .await
    {
        Ok(Ok(ch)) => ch,
        Ok(Err(err)) => {
            let _ = stream
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            let _ = stream.flush().await;
            return Err(CoreError::Ssh(format!(
                "SSH direct-tcpip 连接 {target_host}:{target_port} 失败: {err}"
            )));
        }
        Err(_) => {
            let _ = stream
                .write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            let _ = stream.flush().await;
            return Err(CoreError::Timeout(format!(
                "SSH direct-tcpip 连接 {target_host}:{target_port} 超时"
            )));
        }
    };

    // 4. Reply success & flush before streaming
    tokio::time::timeout(SOCKS5_HANDSHAKE_TIMEOUT, async {
        stream
            .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
            .await?;
        stream.flush().await
    })
    .await
    .map_err(|_| CoreError::Timeout("发送本地 SOCKS5h 响应超时".into()))??;

    let mut channel_stream = channel.into_stream();
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel_stream).await;
    last_used_at.store(Utc::now().timestamp(), Ordering::Relaxed);
    Ok(())
}
