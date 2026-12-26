use std::sync::{Arc, Once, OnceLock};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use crate::error::{CoreError, CoreResult};

static RING_PROVIDER_INIT: Once = Once::new();
static SHARED_TLS_CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();

/// Ensures the pure-Rust `ring` crypto provider is installed as the process-wide
/// `rustls` default (idempotent). We intentionally use `ring` instead of `aws-lc-rs`
/// to avoid NASM/CMake build requirements on Windows MSVC.
#[allow(deprecated)]
pub fn ensure_crypto_provider() {
    RING_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Returns the shared strict `rustls::ClientConfig` backed by `ring` + `webpki-roots`.
///
/// SECURITY: Certificate verification is ALWAYS strictly enabled.
#[allow(deprecated)]
pub fn shared_tls_config() -> Arc<ClientConfig> {
    ensure_crypto_provider();
    SHARED_TLS_CONFIG
        .get_or_init(|| {
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("rustls safe default TLS versions should be valid with ring")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// Returns a `tokio_rustls::TlsConnector` backed by the shared strict `ClientConfig`.
pub fn tls_connector() -> TlsConnector {
    TlsConnector::from(shared_tls_config())
}

/// Wraps an async TCP/proxy/tunnel stream with strict TLS verification for `server_name`.
pub async fn wrap_tls<S>(stream: S, server_name: &str) -> CoreResult<TlsStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let domain = ServerName::try_from(server_name.to_string())
        .map_err(|e| CoreError::Tls(format!("无效的 TLS 主机名 '{server_name}': {e}")))?;

    tls_connector()
        .connect(domain, stream)
        .await
        .map_err(|e| CoreError::Tls(format!("TLS 握手失败 ({server_name}): {e}")))
}
