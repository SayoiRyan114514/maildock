use std::fmt;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_socks::tcp::Socks5Stream;

use crate::error::{CoreError, CoreResult};
use crate::models::{NetworkProfileKind, NetworkProfileRecord};
use crate::net::tls::shared_tls_config;
use crate::net::BoxedStream;
use crate::secret::{KeyringStore, SecretString};

const MAX_HTTP_CONNECT_HEADER_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    Socks5,
    Http,
}

/// Runtime proxy configuration resolved from a `NetworkProfileRecord` + `KeyringStore`.
/// Implements redacted `Debug` so proxy credentials never leak.
#[derive(Clone)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<SecretString>,
    pub connect_timeout: Duration,
}

impl fmt::Debug for ProxyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxyConfig")
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("connect_timeout", &self.connect_timeout)
            .finish()
    }
}

impl ProxyConfig {
    pub fn from_profile(
        profile: &NetworkProfileRecord,
        keyring: &dyn KeyringStore,
        timeout_override: Option<Duration>,
    ) -> CoreResult<Self> {
        let kind = match profile.kind {
            NetworkProfileKind::Socks5 => ProxyKind::Socks5,
            NetworkProfileKind::Http => ProxyKind::Http,
            NetworkProfileKind::SshTunnel => {
                return Err(CoreError::InvalidInput(
                    "SSH 隧道配置不能直接作为普通代理使用".into(),
                ))
            }
        };

        let password = match profile.secret_ref.as_deref() {
            Some(key) => keyring.get_secret(key)?,
            None => None,
        };

        let connect_timeout = timeout_override
            .unwrap_or_else(|| Duration::from_millis(u64::from(profile.connect_timeout_ms.clamp(500, 60_000))));

        Ok(Self {
            kind,
            host: profile.host.clone(),
            port: profile.port,
            username: profile.username.clone(),
            password,
            connect_timeout,
        })
    }
}

/// Stream adapter that replays any bytes already buffered right after HTTP CONNECT `\r\n\r\n`.
struct PrefixedStream<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: AsyncRead + Unpin> AsyncRead for PrefixedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.pos < self.prefix.len() {
            let remaining = &self.prefix[self.pos..];
            let to_copy = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..to_copy]);
            self.pos += to_copy;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PrefixedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

fn format_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Connects directly to `(host, port)` with a bounded timeout.
pub async fn connect_direct(host: &str, port: u16, timeout: Duration) -> CoreResult<TcpStream> {
    let stream = tokio::time::timeout(timeout, TcpStream::connect((host, port)))
        .await
        .map_err(|_| CoreError::Timeout(format!("直连 {host}:{port} 超时 ({}ms)", timeout.as_millis())))?
        .map_err(|e| CoreError::Network(format!("直连 {host}:{port} 失败: {e}")))?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Connects to `(target_host, target_port)` through a SOCKS5h or HTTP CONNECT proxy.
pub async fn connect_via_proxy(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> CoreResult<Box<dyn BoxedStream>> {
    match proxy.kind {
        ProxyKind::Socks5 => connect_via_socks5(proxy, target_host, target_port).await,
        ProxyKind::Http => connect_via_http_connect(proxy, target_host, target_port).await,
    }
}

/// Dials a SOCKS5h proxy (passes domain name to proxy for remote DNS resolution).
pub async fn connect_via_socks5(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> CoreResult<Box<dyn BoxedStream>> {
    let proxy_addr = (proxy.host.as_str(), proxy.port);
    let tcp = tokio::time::timeout(proxy.connect_timeout, TcpStream::connect(proxy_addr))
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "连接 SOCKS5 代理 {}:{} 超时 ({}ms)",
                proxy.host,
                proxy.port,
                proxy.connect_timeout.as_millis()
            ))
        })?
        .map_err(|e| {
            CoreError::Proxy(format!(
                "无法连接到 SOCKS5 代理 {}:{}: {e}",
                proxy.host, proxy.port
            ))
        })?;
    let _ = tcp.set_nodelay(true);

    let target = (target_host, target_port);
    let socks_fut = async {
        match (
            proxy.username.as_deref().filter(|u| !u.is_empty()),
            proxy.password.as_ref(),
        ) {
            (Some(user), pass) => {
                let pass_str = pass.map(SecretString::expose_secret).unwrap_or("");
                Socks5Stream::connect_with_password_and_socket(tcp, target, user, pass_str).await
            }
            _ => Socks5Stream::connect_with_socket(tcp, target).await,
        }
    };

    let socks = tokio::time::timeout(proxy.connect_timeout, socks_fut)
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "SOCKS5 代理握手至 {target_host}:{target_port} 超时"
            ))
        })?
        .map_err(|e| {
            CoreError::Proxy(format!(
                "SOCKS5 代理握手至 {target_host}:{target_port} 失败: {e}"
            ))
        })?;

    Ok(Box::new(socks))
}

/// Dials an HTTP CONNECT tunnel proxy (supports optional Basic auth, safe buffered tail).
pub async fn connect_via_http_connect(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
) -> CoreResult<Box<dyn BoxedStream>> {
    let proxy_addr = (proxy.host.as_str(), proxy.port);
    let mut tcp = tokio::time::timeout(proxy.connect_timeout, TcpStream::connect(proxy_addr))
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "连接 HTTP 代理 {}:{} 超时 ({}ms)",
                proxy.host,
                proxy.port,
                proxy.connect_timeout.as_millis()
            ))
        })?
        .map_err(|e| {
            CoreError::Proxy(format!(
                "无法连接到 HTTP 代理 {}:{}: {e}",
                proxy.host, proxy.port
            ))
        })?;
    let _ = tcp.set_nodelay(true);

    let authority = format_host_port(target_host, target_port);
    let mut request = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );

    if let Some(user) = proxy.username.as_deref().filter(|u| !u.is_empty()) {
        let pass = proxy
            .password
            .as_ref()
            .map(SecretString::expose_secret)
            .unwrap_or("");
        let encoded = BASE64_STANDARD.encode(format!("{user}:{pass}"));
        request.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
    }
    request.push_str("\r\n");

    let handshake = async {
        tcp.write_all(request.as_bytes()).await.map_err(|e| {
            CoreError::Proxy(format!("发送 HTTP CONNECT 请求失败: {e}"))
        })?;
        tcp.flush().await.map_err(|e| {
            CoreError::Proxy(format!("刷新 HTTP CONNECT 请求失败: {e}"))
        })?;

        let mut response_buf = Vec::with_capacity(512);
        let mut chunk = [0u8; 512];
        let header_end = loop {
            let n = tcp.read(&mut chunk).await.map_err(|e| {
                CoreError::Proxy(format!("读取 HTTP 代理响应失败: {e}"))
            })?;
            if n == 0 {
                return Err(CoreError::Proxy("HTTP 代理在握手完成前关闭了连接".into()));
            }
            response_buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = find_header_end(&response_buf) {
                break pos;
            }
            if response_buf.len() > MAX_HTTP_CONNECT_HEADER_BYTES {
                return Err(CoreError::Proxy("HTTP 代理响应头过大".into()));
            }
        };

        let header_text = String::from_utf8_lossy(&response_buf[..header_end]);
        let status_line = header_text.lines().next().unwrap_or("");
        let status_code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok());

        if status_code != Some(200) {
            return Err(CoreError::Proxy(format!(
                "HTTP CONNECT 代理拒绝隧道建立 ({status_line})"
            )));
        }

        let leftover = response_buf[header_end + 4..].to_vec();
        if leftover.is_empty() {
            Ok::<Box<dyn BoxedStream>, CoreError>(Box::new(tcp))
        } else {
            Ok::<Box<dyn BoxedStream>, CoreError>(Box::new(PrefixedStream {
                prefix: leftover,
                pos: 0,
                inner: tcp,
            }))
        }
    };

    tokio::time::timeout(proxy.connect_timeout, handshake)
        .await
        .map_err(|_| {
            CoreError::Timeout(format!(
                "HTTP CONNECT 代理握手至 {target_host}:{target_port} 超时"
            ))
        })?
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Builds a pure-Rust TLS `reqwest::Client` that bypasses system proxies (`Direct`).
pub fn build_reqwest_client_direct(timeout: Duration) -> CoreResult<reqwest::Client> {
    let tls_config = (*shared_tls_config()).clone();
    reqwest::Client::builder()
        .no_proxy()
        .use_preconfigured_tls(tls_config)
        .connect_timeout(timeout)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| CoreError::Network(format!("构建直连 HTTP 客户端失败: {e}")))
}

/// Builds a pure-Rust TLS `reqwest::Client` routed through a SOCKS5h or HTTP proxy.
pub fn build_reqwest_client_with_proxy(
    proxy: &ProxyConfig,
    timeout: Duration,
) -> CoreResult<reqwest::Client> {
    let scheme = match proxy.kind {
        ProxyKind::Socks5 => "socks5h",
        ProxyKind::Http => "http",
    };
    let authority = format_host_port(&proxy.host, proxy.port);
    let proxy_url = format!("{scheme}://{authority}");

    let mut req_proxy = reqwest::Proxy::all(&proxy_url)
        .map_err(|e| CoreError::Proxy(format!("无效的代理地址 ({proxy_url}): {e}")))?;

    if let Some(user) = proxy.username.as_deref().filter(|u| !u.is_empty()) {
        let pass = proxy
            .password
            .as_ref()
            .map(SecretString::expose_secret)
            .unwrap_or("");
        req_proxy = req_proxy.basic_auth(user, pass);
    }

    let tls_config = (*shared_tls_config()).clone();
    reqwest::Client::builder()
        .no_proxy()
        .proxy(req_proxy)
        .use_preconfigured_tls(tls_config)
        .connect_timeout(timeout)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| CoreError::Proxy(format!("构建代理 HTTP 客户端失败: {e}")))
}
