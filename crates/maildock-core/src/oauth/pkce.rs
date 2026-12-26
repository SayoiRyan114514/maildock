use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::secret::SecretString;

/// Default OAuth2 loopback authorization timeout (3 minutes per §5.3).
pub const DEFAULT_OAUTH_CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);

/// Maximum HTTP request head size accepted by the local OAuth2 loopback server.
const MAX_CALLBACK_REQUEST_BYTES: usize = 16 * 1024;

/// Generated RFC 7636 PKCE pair + 32-byte CSRF `state`.
/// `code_verifier` is stored as `SecretString` so it is redacted in logs/Debug.
#[derive(Debug, Clone)]
pub struct PkceChallenge {
    pub code_verifier: SecretString,
    pub code_challenge: String,
    pub state: String,
}

/// Computes the RFC 7636 S256 `code_challenge` for a given `code_verifier`:
/// `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))` without padding.
pub fn compute_s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Generates a CSPRNG RFC 7636 PKCE verifier (64 random bytes -> 86-char base64url),
/// its S256 challenge, and a 32-byte CSPRNG CSRF `state` parameter.
pub fn generate_pkce() -> PkceChallenge {
    let mut verifier_bytes = [0u8; 64];
    let mut state_bytes = [0u8; 32];
    let mut rng = rand::rngs::OsRng;
    rng.fill_bytes(&mut verifier_bytes);
    rng.fill_bytes(&mut state_bytes);

    let verifier_str = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let code_challenge = compute_s256_challenge(&verifier_str);
    let state = URL_SAFE_NO_PAD.encode(state_bytes);

    PkceChallenge {
        code_verifier: SecretString::new(verifier_str),
        code_challenge,
        state,
    }
}

/// Constant-time string comparison for CSRF `state` verification.
fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Escapes untrusted strings before embedding in the localhost HTML status page.
fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_callback_html(success: bool, title: &str, detail: &str) -> String {
    let accent = if success { "#16a34a" } else { "#dc2626" };
    let icon = if success { "✓" } else { "✕" };
    let title_esc = html_escape(title);
    let detail_esc = html_escape(detail);

    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>MailDock - {title_esc}</title>
<style>
  body {{
    font-family: "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif;
    background: #f8fafc;
    color: #0f172a;
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 100vh;
    margin: 0;
  }}
  .card {{
    background: #ffffff;
    border: 1px solid #e2e8f0;
    border-radius: 12px;
    padding: 32px 36px;
    max-width: 440px;
    text-align: center;
    box-shadow: 0 10px 25px rgba(15, 23, 42, 0.08);
  }}
  .badge {{
    width: 56px;
    height: 56px;
    border-radius: 9999px;
    background: {accent};
    color: #ffffff;
    font-size: 28px;
    line-height: 56px;
    margin: 0 auto 16px;
    font-weight: 700;
  }}
  h1 {{ font-size: 20px; margin: 0 0 10px; }}
  p {{ font-size: 14px; color: #475569; margin: 0; line-height: 1.6; }}
</style>
</head>
<body>
  <div class="card">
    <div class="badge">{icon}</div>
    <h1>{title_esc}</h1>
    <p>{detail_esc}</p>
  </div>
</body>
</html>"#
    )
}

async fn write_http_response<W: AsyncWriteExt + Unpin>(
    stream: &mut W,
    status_line: &str,
    content_type: &str,
    body: &str,
) {
    let resp = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Ephemeral localhost loopback HTTP server bound to `127.0.0.1:0`
/// for receiving the OAuth2 PKCE redirect at `/oauth/callback`.
pub struct LoopbackCallbackServer {
    listener: TcpListener,
    local_addr: SocketAddr,
}

impl LoopbackCallbackServer {
    /// Binds to `127.0.0.1:0` (ephemeral loopback port, zero LAN exposure).
    pub async fn bind() -> CoreResult<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| CoreError::OAuth(format!("无法启动本地 OAuth2 回调监听端口: {e}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| CoreError::OAuth(format!("无法获取本地回调端口: {e}")))?;
        Ok(Self {
            listener,
            local_addr,
        })
    }

    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/oauth/callback", self.port())
    }

    /// Waits for a single OAuth2 callback request matching `/oauth/callback` within `timeout`.
    ///
    /// Strictly verifies the `state` CSRF parameter and returns the authorization `code`.
    pub async fn wait_for_code(
        self,
        expected_state: &str,
        timeout: Duration,
    ) -> CoreResult<String> {
        let deadline = tokio::time::Instant::now() + timeout;

        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(CoreError::Timeout(
                    "等待浏览器 OAuth2 授权回调超时（3 分钟），请重试".into(),
                ));
            }

            let accept_res = tokio::time::timeout(remaining, self.listener.accept()).await;
            let (mut stream, _peer) = match accept_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => {
                    return Err(CoreError::OAuth(format!("接收本地回调连接失败: {e}")));
                }
                Err(_) => {
                    return Err(CoreError::Timeout(
                        "等待浏览器 OAuth2 授权回调超时（3 分钟），请重试".into(),
                    ));
                }
            };

            // Read HTTP request head with short per-connection read timeout
            let mut buf = Vec::with_capacity(2048);
            let mut chunk = [0u8; 1024];
            let read_res = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let n = stream.read(&mut chunk).await?;
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n")
                        || buf.len() >= MAX_CALLBACK_REQUEST_BYTES
                    {
                        break;
                    }
                }
                Ok::<(), std::io::Error>(())
            })
            .await;

            if read_res.is_err() || buf.is_empty() {
                continue;
            }

            let req_text = String::from_utf8_lossy(&buf);
            let first_line = req_text.lines().next().unwrap_or_default();
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or_default();
            let target = parts.next().unwrap_or_default();

            if method != "GET" {
                write_http_response(
                    &mut stream,
                    "405 Method Not Allowed",
                    "text/plain; charset=utf-8",
                    "Method Not Allowed",
                )
                .await;
                continue;
            }

            let parsed_url = match Url::parse(&format!("http://127.0.0.1{target}")) {
                Ok(u) => u,
                Err(_) => {
                    write_http_response(
                        &mut stream,
                        "400 Bad Request",
                        "text/plain; charset=utf-8",
                        "Bad Request",
                    )
                    .await;
                    continue;
                }
            };

            // Ignore unrelated browser requests such as /favicon.ico
            if parsed_url.path() != "/oauth/callback" {
                write_http_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain; charset=utf-8",
                    "Not Found",
                )
                .await;
                continue;
            }

            let params: HashMap<String, String> = parsed_url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();

            if let Some(err_code) = params.get("error") {
                let desc = params
                    .get("error_description")
                    .map(String::as_str)
                    .unwrap_or(err_code.as_str());
                let html = render_callback_html(
                    false,
                    "授权未完成",
                    &format!("服务商返回授权错误：{desc}。您可以关闭此页面并在 MailDock 中重试。"),
                );
                write_http_response(&mut stream, "400 Bad Request", "text/html; charset=utf-8", &html)
                    .await;
                return Err(CoreError::OAuth(format!(
                    "OAuth2 授权被拒绝或失败 ({err_code}): {desc}"
                )));
            }

            let state_opt = params.get("state").map(String::as_str);
            if !state_opt.is_some_and(|s| constant_time_eq(s, expected_state)) {
                let html = render_callback_html(
                    false,
                    "安全校验失败",
                    "OAuth2 state 参数缺失或不匹配，已拒绝此次回调以防范 CSRF 攻击。请返回 MailDock 重新发起授权。",
                );
                write_http_response(&mut stream, "400 Bad Request", "text/html; charset=utf-8", &html)
                    .await;
                return Err(CoreError::OAuth(
                    "OAuth2 回调 state 安全校验失败（已拒绝）".into(),
                ));
            }

            let Some(code) = params.get("code").filter(|c| !c.trim().is_empty()) else {
                let html = render_callback_html(
                    false,
                    "缺少授权码",
                    "回调参数中未包含有效的授权码 (code)，请返回 MailDock 重试。",
                );
                write_http_response(&mut stream, "400 Bad Request", "text/html; charset=utf-8", &html)
                    .await;
                return Err(CoreError::OAuth("OAuth2 回调缺少授权码 (code)".into()));
            };

            let html = render_callback_html(
                true,
                "授权成功",
                "授权成功，您可以关闭此页面返回 MailDock。",
            );
            write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", &html).await;
            return Ok(code.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    #[test]
    fn pkce_s256_matches_rfc7636_appendix_b_vector() {
        // RFC 7636 Appendix B official test vector:
        // verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
        // challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected_challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(compute_s256_challenge(verifier), expected_challenge);

        let generated = generate_pkce();
        assert!(generated.code_verifier.len() >= 43);
        assert_eq!(
            compute_s256_challenge(generated.code_verifier.expose_secret()),
            generated.code_challenge
        );
        assert!(generated.state.len() >= 32);
        // Secret verifier must be redacted in Debug
        let dbg = format!("{generated:?}");
        assert!(!dbg.contains(generated.code_verifier.expose_secret()));
    }

    #[tokio::test]
    async fn loopback_callback_rejects_mismatched_state() {
        let server = LoopbackCallbackServer::bind().await.expect("bind");
        let port = server.port();

        let wait_task =
            tokio::spawn(async move { server.wait_for_code("expected-csrf-state", Duration::from_secs(5)).await });

        let mut client = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        client
            .write_all(b"GET /oauth/callback?code=abc123&state=wrong-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .expect("write");
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.expect("read");
        assert!(resp.starts_with("HTTP/1.1 400"));
        assert!(resp.contains("安全校验失败"));

        let res = wait_task.await.expect("join");
        assert!(matches!(res, Err(CoreError::OAuth(_))));
    }

    #[tokio::test]
    async fn loopback_callback_ignores_favicon_and_accepts_valid_code_and_state() {
        let server = LoopbackCallbackServer::bind().await.expect("bind");
        let port = server.port();
        assert_eq!(
            server.redirect_uri(),
            format!("http://127.0.0.1:{port}/oauth/callback")
        );

        let wait_task =
            tokio::spawn(async move { server.wait_for_code("valid-state-xyz", Duration::from_secs(5)).await });

        // First hit /favicon.ico -> should return 404 and keep waiting
        {
            let mut c1 = TcpStream::connect(("127.0.0.1", port))
                .await
                .expect("connect1");
            c1.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .await
                .expect("write1");
            let mut r1 = String::new();
            c1.read_to_string(&mut r1).await.expect("read1");
            assert!(r1.starts_with("HTTP/1.1 404"));
        }

        // Now send valid callback
        {
            let mut c2 = TcpStream::connect(("127.0.0.1", port))
                .await
                .expect("connect2");
            c2.write_all(
                b"GET /oauth/callback?code=my_auth_code_999&state=valid-state-xyz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .await
            .expect("write2");
            let mut r2 = String::new();
            c2.read_to_string(&mut r2).await.expect("read2");
            assert!(r2.starts_with("HTTP/1.1 200"));
            assert!(r2.contains("授权成功"));
        }

        let code = wait_task.await.expect("join").expect("valid code");
        assert_eq!(code, "my_auth_code_999");
    }
}
