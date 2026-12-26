use thiserror::Error;

/// Unified error type for `maildock-core`.
///
/// SECURITY: Error messages must NEVER include plaintext passwords, authorization codes,
/// OAuth tokens, proxy credentials, or SSH private keys/passphrases.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("数据库错误: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("数据库迁移失败: {0}")]
    Migration(String),

    #[error("未找到记录: {0}")]
    NotFound(String),

    #[error("参数无效: {0}")]
    InvalidInput(String),

    #[error("凭证存储错误: {0}")]
    SecretStore(String),

    #[error("网络连接错误: {0}")]
    Network(String),

    #[error("代理连接错误: {0}")]
    Proxy(String),

    #[error("TLS 握手或证书校验失败: {0}")]
    Tls(String),

    #[error("SSH 隧道错误: {0}")]
    Ssh(String),

    #[error("首次连接 SSH 主机 {host}:{port}，需要确认主机密钥指纹: {fingerprint}")]
    SshHostKeyUntrusted {
        profile_id: String,
        host: String,
        port: u16,
        fingerprint: String,
    },

    #[error("SSH 主机 {host}:{port} 密钥指纹不匹配！预期 {expected}，实际 {actual}（已拒绝连接）")]
    SshHostKeyMismatch {
        profile_id: String,
        host: String,
        port: u16,
        expected: String,
        actual: String,
    },

    #[error("连接超时: {0}")]
    Timeout(String),

    #[error("身份验证失败: {0}")]
    Auth(String),

    #[error("账号 {account_id} 授权已过期: {reason}")]
    AuthExpired { account_id: String, reason: String },

    #[error("OAuth2 授权错误: {0}")]
    OAuth(String),

    #[error("邮件协议错误: {0}")]
    Protocol(String),

    #[error("邮件解析错误: {0}")]
    Mime(String),

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("序列化错误: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("内部错误: {0}")]
    Other(String),
}

pub type CoreResult<T> = Result<T, CoreError>;

impl CoreError {
    /// Returns a sanitized user-facing error message suitable for IPC responses.
    pub fn to_user_message(&self) -> String {
        self.to_string()
    }

    /// Indicates whether a connection error is a transient transport failure eligible
    /// for `AutoOverseas` failover.
    pub fn is_failover_eligible(&self) -> bool {
        matches!(
            self,
            CoreError::Network(_)
                | CoreError::Proxy(_)
                | CoreError::Timeout(_)
                | CoreError::Io(_)
        )
    }
}
