use std::fmt;
use std::str::FromStr;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use lettre::Address as LettreAddress;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::debug;

use crate::error::{CoreError, CoreResult};
use crate::models::{AccountRecord, AccountRouteSpec, ActiveRouteInfo, TlsMode};
use crate::net::tls::wrap_tls;
use crate::net::{BoxedStream, TransportRouter};
use crate::oauth::format_xoauth2_base64;
use crate::secret::SecretString;

const SMTP_OP_TIMEOUT: Duration = Duration::from_secs(45);
const SMTP_DATA_TIMEOUT: Duration = Duration::from_secs(120);
const EHLO_CLIENT_NAME: &str = "maildock.local";

/// SMTP authentication material with redacted `Debug`.
#[derive(Clone)]
pub enum SmtpAuth {
    Password {
        username: String,
        password: SecretString,
    },
    XOAuth2 {
        email: String,
        access_token: SecretString,
    },
}

impl fmt::Debug for SmtpAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { username, .. } => f
                .debug_struct("SmtpAuth::Password")
                .field("username", username)
                .field("password", &"[REDACTED]")
                .finish(),
            Self::XOAuth2 { email, .. } => f
                .debug_struct("SmtpAuth::XOAuth2")
                .field("email", email)
                .field("access_token", &"[REDACTED]")
                .finish(),
        }
    }
}

#[derive(Debug, Default)]
struct SmtpCapabilities {
    starttls: bool,
    eight_bit_mime: bool,
    smtp_utf8: bool,
    auth_mechanisms: Vec<String>,
}

impl SmtpCapabilities {
    fn from_ehlo_lines(lines: &[String]) -> Self {
        let mut caps = Self::default();
        for line in lines.iter().skip(1) {
            let upper = line.trim().to_ascii_uppercase();
            if upper == "STARTTLS" {
                caps.starttls = true;
            } else if upper == "8BITMIME" {
                caps.eight_bit_mime = true;
            } else if upper == "SMTPUTF8" {
                caps.smtp_utf8 = true;
            } else if let Some(rest) = upper
                .strip_prefix("AUTH ")
                .or_else(|| upper.strip_prefix("AUTH="))
            {
                for mech in rest.split_whitespace() {
                    if !caps.auth_mechanisms.iter().any(|m| m == mech) {
                        caps.auth_mechanisms.push(mech.to_string());
                    }
                }
            }
        }
        caps
    }

    fn supports_auth(&self, mech: &str) -> bool {
        self.auth_mechanisms
            .iter()
            .any(|m| m.eq_ignore_ascii_case(mech))
    }
}

#[derive(Debug)]
struct SmtpReply {
    code: u16,
    lines: Vec<String>,
}

impl SmtpReply {
    fn summary(&self) -> String {
        format!("{} {}", self.code, self.lines.join(" / "))
    }
}

/// Async SMTP client routed exclusively through `TransportRouter` + `net::tls::wrap_tls`.
pub struct SmtpSession {
    reader: BufReader<Box<dyn BoxedStream>>,
    caps: SmtpCapabilities,
}

impl SmtpSession {
    /// Connects to the account's SMTP server through `TransportRouter`, establishing
    /// `ImplicitTls` (port 465) or `StartTls` (port 587, Outlook) and authenticating.
    pub async fn connect(
        router: &TransportRouter,
        spec: &AccountRouteSpec,
        account: &AccountRecord,
        auth: &SmtpAuth,
    ) -> CoreResult<(Self, ActiveRouteInfo)> {
        let (stream, route_info) = router
            .connect_stream(spec, &account.smtp_host, account.smtp_port)
            .await?;

        let mut session = match account.smtp_tls {
            TlsMode::ImplicitTls => {
                let tls_stream = wrap_tls(stream, &account.smtp_host).await?;
                Self::handshake_encrypted(Box::new(tls_stream)).await?
            }
            TlsMode::StartTls => Self::handshake_starttls(stream, &account.smtp_host).await?,
        };

        session.authenticate(auth).await?;
        Ok((session, route_info))
    }

    /// Handshakes on an already-established stream (used by mock SMTP server tests).
    pub async fn connect_with_stream(
        stream: Box<dyn BoxedStream>,
        auth: &SmtpAuth,
    ) -> CoreResult<Self> {
        let mut session = Self::handshake_encrypted(stream).await?;
        session.authenticate(auth).await?;
        Ok(session)
    }

    async fn handshake_encrypted(stream: Box<dyn BoxedStream>) -> CoreResult<Self> {
        let mut session = Self {
            reader: BufReader::new(stream),
            caps: SmtpCapabilities::default(),
        };
        let greeting = session.read_reply().await?;
        if greeting.code != 220 {
            return Err(CoreError::Protocol(format!(
                "SMTP 欢迎响应异常: {}",
                greeting.summary()
            )));
        }
        session.ehlo().await?;
        Ok(session)
    }

    async fn handshake_starttls(
        stream: Box<dyn BoxedStream>,
        server_name: &str,
    ) -> CoreResult<Self> {
        let mut plain = Self {
            reader: BufReader::new(stream),
            caps: SmtpCapabilities::default(),
        };
        let greeting = plain.read_reply().await?;
        if greeting.code != 220 {
            return Err(CoreError::Protocol(format!(
                "SMTP 欢迎响应异常: {}",
                greeting.summary()
            )));
        }
        plain.ehlo().await?;
        if !plain.caps.starttls {
            return Err(CoreError::Tls(
                "SMTP 服务器未声明支持 STARTTLS，已拒绝明文发送凭证".into(),
            ));
        }

        let starttls_reply = plain.send_command("STARTTLS").await?;
        if starttls_reply.code != 220 {
            return Err(CoreError::Tls(format!(
                "SMTP STARTTLS 被服务器拒绝: {}",
                starttls_reply.summary()
            )));
        }

        // Guard against STARTTLS plaintext response injection: buffer MUST be empty before upgrade.
        if !plain.reader.buffer().is_empty() {
            return Err(CoreError::Tls(
                "STARTTLS 响应后检测到异常明文数据，已中止连接".into(),
            ));
        }

        let raw_stream = plain.reader.into_inner();
        let tls_stream = wrap_tls(raw_stream, server_name).await?;
        let mut upgraded = Self {
            reader: BufReader::new(Box::new(tls_stream)),
            caps: SmtpCapabilities::default(),
        };
        // Per RFC 3207, client MUST re-issue EHLO after TLS negotiation (no server greeting).
        upgraded.ehlo().await?;
        Ok(upgraded)
    }

    async fn ehlo(&mut self) -> CoreResult<()> {
        let reply = self
            .send_command(&format!("EHLO {EHLO_CLIENT_NAME}"))
            .await?;
        if reply.code != 250 {
            return Err(CoreError::Protocol(format!(
                "SMTP EHLO 失败: {}",
                reply.summary()
            )));
        }
        self.caps = SmtpCapabilities::from_ehlo_lines(&reply.lines);
        debug!(
            starttls = self.caps.starttls,
            auth_mechs = ?self.caps.auth_mechanisms,
            "SMTP EHLO 完成"
        );
        Ok(())
    }

    async fn authenticate(&mut self, auth: &SmtpAuth) -> CoreResult<()> {
        match auth {
            SmtpAuth::XOAuth2 {
                email,
                access_token,
            } => {
                // Never log the XOAUTH2 token payload!
                let b64 = format_xoauth2_base64(email.trim(), access_token);
                let cmd = format!("AUTH XOAUTH2 {}", b64.expose_secret());
                let reply = self.send_sensitive_command(&cmd).await?;
                if reply.code == 235 {
                    return Ok(());
                }
                if reply.code == 334 {
                    // Server returned an error challenge; send empty line to terminate per SASL XOAUTH2 spec
                    let final_reply = self.send_sensitive_command("").await?;
                    return Err(CoreError::Auth(format!(
                        "SMTP XOAUTH2 认证被拒绝: {}",
                        final_reply.summary()
                    )));
                }
                Err(CoreError::Auth(format!(
                    "SMTP XOAUTH2 认证失败: {}",
                    reply.summary()
                )))
            }

            SmtpAuth::Password { username, password } => {
                let user = username.trim();
                let pass = password.expose_secret();

                // Prefer PLAIN when advertised (or when server didn't list mechanisms),
                // otherwise use LOGIN (popular with 163/QQ/Exchange).
                let prefer_plain = self.caps.supports_auth("PLAIN")
                    || (!self.caps.supports_auth("LOGIN") && self.caps.auth_mechanisms.is_empty());

                if prefer_plain {
                    let mut raw_plain = Vec::with_capacity(user.len() + pass.len() + 2);
                    raw_plain.push(0);
                    raw_plain.extend_from_slice(user.as_bytes());
                    raw_plain.push(0);
                    raw_plain.extend_from_slice(pass.as_bytes());
                    let b64 = BASE64_STANDARD.encode(&raw_plain);
                    let reply = self
                        .send_sensitive_command(&format!("AUTH PLAIN {b64}"))
                        .await?;
                    if reply.code == 235 {
                        return Ok(());
                    }
                    // If server rejected PLAIN and also supports LOGIN, fall back to LOGIN
                    if !self.caps.supports_auth("LOGIN") {
                        return Err(CoreError::Auth(format!(
                            "SMTP PLAIN 认证失败: {}",
                            reply.summary()
                        )));
                    }
                }

                // AUTH LOGIN two-step base64 exchange
                let r1 = self.send_command("AUTH LOGIN").await?;
                if r1.code != 334 {
                    return Err(CoreError::Auth(format!(
                        "SMTP AUTH LOGIN 初始化失败: {}",
                        r1.summary()
                    )));
                }
                let user_b64 = BASE64_STANDARD.encode(user.as_bytes());
                let r2 = self.send_sensitive_command(&user_b64).await?;
                if r2.code != 334 {
                    return Err(CoreError::Auth(format!(
                        "SMTP 用户名校验失败: {}",
                        r2.summary()
                    )));
                }
                let pass_b64 = BASE64_STANDARD.encode(pass.as_bytes());
                let r3 = self.send_sensitive_command(&pass_b64).await?;
                if r3.code != 235 {
                    return Err(CoreError::Auth(format!(
                        "SMTP 密码/授权码认证失败: {}",
                        r3.summary()
                    )));
                }
                Ok(())
            }
        }
    }

    /// Sends a pre-built RFC 5322 message to the given envelope sender and recipients.
    pub async fn send_message(
        &mut self,
        from: &str,
        recipients: &[String],
        raw_message: &[u8],
    ) -> CoreResult<()> {
        let validated_from = LettreAddress::from_str(from.trim()).map_err(|e| {
            CoreError::InvalidInput(format!("无效的发件人地址 '{from}': {e}"))
        })?;
        if recipients.is_empty() {
            return Err(CoreError::InvalidInput("收件人列表不能为空".into()));
        }

        let mut validated_rcpts = Vec::with_capacity(recipients.len());
        for rcpt in recipients {
            let addr = LettreAddress::from_str(rcpt.trim()).map_err(|e| {
                CoreError::InvalidInput(format!("无效的收件人地址 '{rcpt}': {e}"))
            })?;
            validated_rcpts.push(addr);
        }

        let mut mail_cmd = format!("MAIL FROM:<{validated_from}>");
        if !raw_message.is_ascii() && self.caps.eight_bit_mime {
            mail_cmd.push_str(" BODY=8BITMIME");
        }
        let has_non_ascii_addr = !validated_from.to_string().is_ascii()
            || validated_rcpts.iter().any(|r| !r.to_string().is_ascii());
        if has_non_ascii_addr && self.caps.smtp_utf8 {
            mail_cmd.push_str(" SMTPUTF8");
        }

        let mail_reply = self.send_command(&mail_cmd).await?;
        if mail_reply.code != 250 {
            return Err(CoreError::Protocol(format!(
                "SMTP MAIL FROM 被拒绝: {}",
                mail_reply.summary()
            )));
        }

        for rcpt in &validated_rcpts {
            let rcpt_reply = self.send_command(&format!("RCPT TO:<{rcpt}>")).await?;
            if rcpt_reply.code != 250 && rcpt_reply.code != 251 {
                return Err(CoreError::Protocol(format!(
                    "SMTP RCPT TO <{rcpt}> 被拒绝: {}",
                    rcpt_reply.summary()
                )));
            }
        }

        let data_reply = self.send_command("DATA").await?;
        if data_reply.code != 354 {
            return Err(CoreError::Protocol(format!(
                "SMTP DATA 命令被拒绝: {}",
                data_reply.summary()
            )));
        }

        let stuffed = dot_stuff_crlf(raw_message);
        tokio::time::timeout(SMTP_DATA_TIMEOUT, async {
            self.reader.get_mut().write_all(&stuffed).await?;
            self.reader.get_mut().write_all(b"\r\n.\r\n").await?;
            self.reader.get_mut().flush().await
        })
        .await
        .map_err(|_| CoreError::Timeout("发送 SMTP 邮件正文超时".into()))?
        .map_err(|e| CoreError::Network(format!("写入 SMTP 邮件正文失败: {e}")))?;

        let end_reply = self.read_reply().await?;
        if end_reply.code != 250 {
            return Err(CoreError::Protocol(format!(
                "SMTP 服务器拒收邮件: {}",
                end_reply.summary()
            )));
        }

        Ok(())
    }

    pub async fn noop(&mut self) -> CoreResult<()> {
        let reply = self.send_command("NOOP").await?;
        if reply.code != 250 {
            return Err(CoreError::Protocol(format!(
                "SMTP NOOP 失败: {}",
                reply.summary()
            )));
        }
        Ok(())
    }

    pub async fn quit(mut self) {
        let _ = self.send_command("QUIT").await;
    }

    async fn send_command(&mut self, cmd: &str) -> CoreResult<SmtpReply> {
        debug!(smtp_cmd = %cmd, "发送 SMTP 命令");
        self.write_line(cmd).await?;
        self.read_reply().await
    }

    /// Sends a command containing secret credentials WITHOUT logging the command line.
    async fn send_sensitive_command(&mut self, cmd: &str) -> CoreResult<SmtpReply> {
        self.write_line(cmd).await?;
        self.read_reply().await
    }

    async fn write_line(&mut self, line: &str) -> CoreResult<()> {
        let wire = format!("{line}\r\n");
        tokio::time::timeout(SMTP_OP_TIMEOUT, async {
            self.reader.get_mut().write_all(wire.as_bytes()).await?;
            self.reader.get_mut().flush().await
        })
        .await
        .map_err(|_| CoreError::Timeout("写入 SMTP 命令超时".into()))?
        .map_err(|e| CoreError::Network(format!("写入 SMTP 命令失败: {e}")))
    }

    async fn read_reply(&mut self) -> CoreResult<SmtpReply> {
        let mut lines = Vec::new();

        for _ in 0..100 {
            let mut raw_line = String::new();
            let n = tokio::time::timeout(SMTP_OP_TIMEOUT, self.reader.read_line(&mut raw_line))
                .await
                .map_err(|_| CoreError::Timeout("等待 SMTP 服务器响应超时".into()))?
                .map_err(|e| CoreError::Network(format!("读取 SMTP 响应失败: {e}")))?;

            if n == 0 {
                return Err(CoreError::Network("SMTP 服务器意外关闭连接".into()));
            }

            let trimmed = raw_line.trim_end_matches(['\r', '\n']);
            if trimmed.len() < 3 {
                return Err(CoreError::Protocol(format!("无效的 SMTP 响应行: {trimmed}")));
            }
            let code: u16 = trimmed[..3]
                .parse()
                .map_err(|_| CoreError::Protocol(format!("无法解析 SMTP 状态码: {trimmed}")))?;

            let sep = trimmed.as_bytes().get(3).copied().unwrap_or(b' ');
            let text = if trimmed.len() > 4 {
                trimmed[4..].to_string()
            } else {
                String::new()
            };
            lines.push(text);

            if sep != b'-' {
                return Ok(SmtpReply { code, lines });
            }
        }

        Err(CoreError::Protocol("SMTP 多行响应超过最大行数限制".into()))
    }
}

/// Normalizes line endings to CRLF and applies RFC 5321 §4.5.2 dot-stuffing
/// (any line starting with `.` is prefixed with an extra `.`).
fn dot_stuff_crlf(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 64);
    let mut at_line_start = true;
    let mut i = 0usize;

    while i < input.len() {
        let b = input[i];
        if at_line_start && b == b'.' {
            out.push(b'.');
        }
        if b == b'\r' {
            if i + 1 < input.len() && input[i + 1] == b'\n' {
                out.extend_from_slice(b"\r\n");
                i += 2;
            } else {
                out.extend_from_slice(b"\r\n");
                i += 1;
            }
            at_line_start = true;
        } else if b == b'\n' {
            out.extend_from_slice(b"\r\n");
            i += 1;
            at_line_start = true;
        } else {
            out.push(b);
            i += 1;
            at_line_start = false;
        }
    }

    out
}

/// Convenience helper: connects SMTP via `TransportRouter`, authenticates, sends one RFC 5322
/// message, quits cleanly, and returns the active `ActiveRouteInfo`.
pub async fn send_message(
    router: &TransportRouter,
    spec: &AccountRouteSpec,
    account: &AccountRecord,
    auth: &SmtpAuth,
    from: &str,
    recipients: &[String],
    raw_message: &[u8],
) -> CoreResult<ActiveRouteInfo> {
    let (mut session, route) = SmtpSession::connect(router, spec, account, auth).await?;
    session.send_message(from, recipients, raw_message).await?;
    session.quit().await;
    Ok(route)
}

/// Tests full SMTP connectivity, TLS/STARTTLS, authentication, and `NOOP` through `TransportRouter`.
pub async fn test_smtp_connection(
    router: &TransportRouter,
    spec: &AccountRouteSpec,
    account: &AccountRecord,
    auth: &SmtpAuth,
) -> CoreResult<(u64, ActiveRouteInfo)> {
    let start = Instant::now();
    let (mut session, route) = SmtpSession::connect(router, spec, account, auth).await?;
    session.noop().await?;
    session.quit().await;
    let latency = u64::try_from(start.elapsed().as_millis()).unwrap_or(0);
    Ok((latency, route))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::net::{TcpListener, TcpStream};

    #[test]
    fn dot_stuffing_and_crlf_normalization() {
        let input = b"Line 1\n.Hidden dot\r\n..Two dots\nNormal";
        let stuffed = dot_stuff_crlf(input);
        assert_eq!(
            String::from_utf8(stuffed).unwrap(),
            "Line 1\r\n..Hidden dot\r\n...Two dots\r\nNormal"
        );
    }

    #[tokio::test]
    async fn mock_smtp_server_xoauth2_and_send_message_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let captured_data = Arc::new(Mutex::new(String::new()));
        let captured_srv = captured_data.clone();

        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            let (read_half, mut write_half) = socket.into_split();
            write_half
                .write_all(b"220 mock.smtp.local ESMTP ready\r\n")
                .await
                .unwrap();
            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            let mut in_data = false;

            loop {
                line.clear();
                let n = reader.read_line(&mut line).await.unwrap();
                if n == 0 {
                    break;
                }
                if in_data {
                    if line == ".\r\n" {
                        in_data = false;
                        write_half.write_all(b"250 2.0.0 OK queued\r\n").await.unwrap();
                    } else {
                        captured_srv.lock().unwrap().push_str(&line);
                    }
                    continue;
                }

                let trimmed = line.trim();
                let upper = trimmed.to_ascii_uppercase();
                if upper.starts_with("EHLO ") {
                    write_half
                        .write_all(b"250-mock.smtp.local\r\n250-8BITMIME\r\n250 AUTH XOAUTH2 PLAIN LOGIN\r\n")
                        .await
                        .unwrap();
                } else if upper.starts_with("AUTH XOAUTH2 ") {
                    write_half
                        .write_all(b"235 2.7.0 Authentication successful\r\n")
                        .await
                        .unwrap();
                } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") {
                    write_half.write_all(b"250 2.1.0 OK\r\n").await.unwrap();
                } else if upper == "DATA" {
                    in_data = true;
                    write_half
                        .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                        .await
                        .unwrap();
                } else if upper == "QUIT" {
                    write_half.write_all(b"221 Bye\r\n").await.unwrap();
                    break;
                } else {
                    write_half.write_all(b"250 OK\r\n").await.unwrap();
                }
            }
        });

        let stream = TcpStream::connect(addr).await.expect("connect");
        let auth = SmtpAuth::XOAuth2 {
            email: "alice@outlook.com".into(),
            access_token: SecretString::new("tok-xyz-123"),
        };
        let mut session = SmtpSession::connect_with_stream(Box::new(stream), &auth)
            .await
            .expect("smtp connect");
        session
            .send_message(
                "alice@outlook.com",
                &["bob@gmail.com".into()],
                b"Subject: Hello\r\n\r\n.Dot line\r\nBody",
            )
            .await
            .expect("send");
        session.quit().await;
        server.await.expect("server");

        let received = captured_data.lock().unwrap().clone();
        assert!(received.contains("..Dot line\r\n"));
        assert!(received.contains("Subject: Hello\r\n"));
    }
}
