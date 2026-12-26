pub mod pkce;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};
use url::Url;

use crate::db::DbHandle;
use crate::error::{CoreError, CoreResult};
use crate::models::{AccountRecord, AccountRouteSpec, ProviderKind, RouteMode};
use crate::net::TransportRouter;
use crate::oauth::pkce::{
    generate_pkce, LoopbackCallbackServer, DEFAULT_OAUTH_CALLBACK_TIMEOUT,
};
use crate::secret::{account_oauth_token_key, KeyringStore, SecretString};

/// Proactive refresh threshold: refresh access token when `< 120s` remain (§5.3).
pub const TOKEN_REFRESH_LEAD_SECS: i64 = 120;

/// OAuth2 provider endpoints and scopes (§5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthEndpoints {
    pub auth_url: String,
    pub token_url: String,
    pub scope: String,
    pub extra_auth_params: Vec<(&'static str, &'static str)>,
}

/// Returns OAuth2 endpoints & scopes for Gmail and Outlook.
pub fn oauth_endpoints_for_account(account: &AccountRecord) -> CoreResult<OAuthEndpoints> {
    match account.provider {
        ProviderKind::Gmail => Ok(OAuthEndpoints {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            scope: "https://mail.google.com/".into(),
            extra_auth_params: vec![("access_type", "offline"), ("prompt", "consent")],
        }),
        ProviderKind::Outlook => {
            let tenant = account
                .oauth_tenant
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("common");
            Ok(OAuthEndpoints {
                auth_url: format!(
                    "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"
                ),
                token_url: format!(
                    "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"
                ),
                scope: "offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send".into(),
                extra_auth_params: vec![("prompt", "select_account")],
            })
        }
        other => Err(CoreError::OAuth(format!(
            "邮箱服务商 {:?} 不支持内置 OAuth2 PKCE 授权，请使用授权码或密码认证",
            other
        ))),
    }
}

/// Serialized OAuth2 token bundle persisted ONLY in `KeyringStore` (NEVER in SQLite or logs).
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredOAuthToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: i64,
    pub token_type: Option<String>,
    pub scope: Option<String>,
}

impl fmt::Debug for StoredOAuthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredOAuthToken")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at", &self.expires_at)
            .field("token_type", &self.token_type)
            .field("scope", &self.scope)
            .finish()
    }
}

#[derive(Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default = "default_expires_in")]
    expires_in: i64,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

fn default_expires_in() -> i64 {
    3600
}

#[derive(Deserialize)]
struct OAuthErrorResponse {
    error: Option<String>,
    error_description: Option<String>,
}

/// Formats the raw XOAUTH2 SASL payload (`user={email}\x01auth=Bearer {token}\x01\x01`).
/// Wrapped in `SecretString` so it is never logged.
pub fn format_xoauth2_raw(email: &str, access_token: &SecretString) -> SecretString {
    SecretString::new(format!(
        "user={email}\x01auth=Bearer {}\x01\x01",
        access_token.expose_secret()
    ))
}

/// Formats the base64-encoded XOAUTH2 wire string for SMTP `AUTH XOAUTH2`.
pub fn format_xoauth2_base64(email: &str, access_token: &SecretString) -> SecretString {
    let raw = format_xoauth2_raw(email, access_token);
    SecretString::new(BASE64_STANDARD.encode(raw.expose_secret().as_bytes()))
}

/// Manages OAuth2 PKCE login, loopback callback handling, secure keyring persistence,
/// and per-account locked token refresh over `TransportRouter`.
pub struct OAuthManager {
    db: DbHandle,
    keyring: Arc<dyn KeyringStore>,
    router: Arc<TransportRouter>,
    refresh_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl fmt::Debug for OAuthManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthManager").finish()
    }
}

impl OAuthManager {
    pub fn new(
        db: DbHandle,
        keyring: Arc<dyn KeyringStore>,
        router: Arc<TransportRouter>,
    ) -> Self {
        Self {
            db,
            keyring,
            router,
            refresh_locks: Mutex::new(HashMap::new()),
        }
    }

    fn account_refresh_lock(&self, account_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .refresh_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .entry(account_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Resolves the keyring key for an account's OAuth2 token bundle.
    pub fn token_keyring_key(account: &AccountRecord) -> String {
        account
            .secret_ref
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| account_oauth_token_key(&account.id))
    }

    /// Reads the stored OAuth2 token bundle from `KeyringStore`.
    pub fn load_token(&self, account: &AccountRecord) -> CoreResult<Option<StoredOAuthToken>> {
        let key = Self::token_keyring_key(account);
        let Some(raw) = self.keyring.get_secret(&key)? else {
            return Ok(None);
        };
        let parsed: StoredOAuthToken = serde_json::from_str(raw.expose_secret()).map_err(|_| {
            CoreError::OAuth("已保存的 OAuth2 凭证格式无效，请重新进行授权登录".into())
        })?;
        Ok(Some(parsed))
    }

    /// Persists the OAuth2 token bundle securely in `KeyringStore` and ensures
    /// `accounts.secret_ref` points to that keyring key (never stores tokens in SQLite).
    pub fn save_token(&self, account: &AccountRecord, token: &StoredOAuthToken) -> CoreResult<()> {
        let key = Self::token_keyring_key(account);
        let serialized = serde_json::to_string(token)?;
        self.keyring
            .set_secret(&key, &SecretString::new(serialized))?;
        if account.secret_ref.as_deref() != Some(key.as_str()) {
            self.db.update_account_secret_ref(&account.id, Some(&key))?;
        }
        Ok(())
    }

    /// Runs the full RFC 7636 PKCE loopback OAuth2 authorization flow:
    /// 1. Binds `127.0.0.1:0` loopback listener.
    /// 2. Builds authorize URL with S256 challenge and 32-byte CSRF `state`.
    /// 3. Invokes `open_browser(&authorize_url)` so Tauri shell opens the system browser.
    /// 4. Awaits callback (3-minute timeout), strictly verifies `state`.
    /// 5. Exchanges `code` for access/refresh tokens via `TransportRouter::build_http_client`.
    /// 6. Persists tokens securely in `KeyringStore`.
    pub async fn start_oauth_login<F>(
        &self,
        account: &AccountRecord,
        open_browser: F,
    ) -> CoreResult<StoredOAuthToken>
    where
        F: FnOnce(&str) -> CoreResult<()>,
    {
        let client_id = account
            .oauth_client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::InvalidInput(
                    "请先在账号设置中填写 OAuth2 Client ID（桌面应用公共客户端）".into(),
                )
            })?;

        let endpoints = oauth_endpoints_for_account(account)?;
        let pkce = generate_pkce();
        let server = LoopbackCallbackServer::bind().await?;
        let redirect_uri = server.redirect_uri();

        let mut auth_url = Url::parse(&endpoints.auth_url)
            .map_err(|e| CoreError::OAuth(format!("OAuth2 授权端点 URL 无效: {e}")))?;
        {
            let mut pairs = auth_url.query_pairs_mut();
            pairs.append_pair("client_id", client_id);
            pairs.append_pair("redirect_uri", &redirect_uri);
            pairs.append_pair("response_type", "code");
            pairs.append_pair("scope", &endpoints.scope);
            pairs.append_pair("code_challenge", &pkce.code_challenge);
            pairs.append_pair("code_challenge_method", "S256");
            pairs.append_pair("state", &pkce.state);
            if !account.email.trim().is_empty() {
                pairs.append_pair("login_hint", account.email.trim());
            }
            for (k, v) in &endpoints.extra_auth_params {
                pairs.append_pair(k, v);
            }
        }

        info!(
            account_id = %account.id,
            provider = %account.provider.as_str(),
            redirect_port = server.port(),
            "启动 OAuth2 PKCE 授权流程"
        );

        open_browser(auth_url.as_str())?;

        let code = server
            .wait_for_code(&pkce.state, DEFAULT_OAUTH_CALLBACK_TIMEOUT)
            .await?;

        let route_spec = self.db.resolve_account_route_spec(account)?;
        let form = vec![
            ("grant_type".to_string(), "authorization_code".to_string()),
            ("client_id".to_string(), client_id.to_string()),
            ("code".to_string(), code),
            ("redirect_uri".to_string(), redirect_uri),
            (
                "code_verifier".to_string(),
                pkce.code_verifier.expose_secret().to_string(),
            ),
        ];

        let token_resp = self
            .post_token_form(&route_spec, &endpoints.token_url, &form, &account.id)
            .await?;

        let now = Utc::now().timestamp();
        let stored = StoredOAuthToken {
            access_token: token_resp.access_token,
            refresh_token: token_resp.refresh_token,
            expires_at: now + token_resp.expires_in.max(60),
            token_type: token_resp.token_type,
            scope: token_resp.scope,
        };

        self.save_token(account, &stored)?;
        info!(account_id = %account.id, "OAuth2 授权成功并已安全写入系统凭证管理器");
        Ok(stored)
    }

    /// Returns a valid OAuth2 access token for `account`, proactively refreshing under a
    /// per-account async mutex when `expires_at - now < 120s` (§5.3).
    pub async fn get_valid_access_token(
        &self,
        account: &AccountRecord,
    ) -> CoreResult<SecretString> {
        let lock = self.account_refresh_lock(&account.id);
        let _guard = lock.lock().await;

        let existing = self.load_token(account)?.ok_or_else(|| CoreError::AuthExpired {
            account_id: account.id.clone(),
            reason: "尚未完成 OAuth2 授权登录".into(),
        })?;

        let now = Utc::now().timestamp();
        if existing.expires_at - now >= TOKEN_REFRESH_LEAD_SECS {
            return Ok(SecretString::new(existing.access_token));
        }

        debug!(
            account_id = %account.id,
            remaining_secs = existing.expires_at - now,
            "OAuth2 访问令牌即将过期，正在自动刷新"
        );

        let refresh_token = existing.refresh_token.clone().ok_or_else(|| {
            CoreError::AuthExpired {
                account_id: account.id.clone(),
                reason: "缺少 Refresh Token，请重新进行 OAuth2 授权登录".into(),
            }
        })?;

        let client_id = account
            .oauth_client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::AuthExpired {
                account_id: account.id.clone(),
                reason: "账号缺少 OAuth2 Client ID".into(),
            })?;

        let endpoints = oauth_endpoints_for_account(account)?;
        let route_spec = self.db.resolve_account_route_spec(account)?;
        let form = vec![
            ("grant_type".to_string(), "refresh_token".to_string()),
            ("client_id".to_string(), client_id.to_string()),
            ("refresh_token".to_string(), refresh_token.clone()),
        ];

        let token_resp = self
            .post_token_form(&route_spec, &endpoints.token_url, &form, &account.id)
            .await?;

        let refreshed = StoredOAuthToken {
            access_token: token_resp.access_token.clone(),
            refresh_token: token_resp.refresh_token.or(Some(refresh_token)),
            expires_at: Utc::now().timestamp() + token_resp.expires_in.max(60),
            token_type: token_resp.token_type.or(existing.token_type),
            scope: token_resp.scope.or(existing.scope),
        };

        self.save_token(account, &refreshed)?;
        debug!(account_id = %account.id, "OAuth2 访问令牌刷新成功");
        Ok(SecretString::new(refreshed.access_token))
    }

    /// Sends a form-encoded POST to the OAuth2 token endpoint through `TransportRouter`.
    /// In `AutoOverseas` mode, if the primary proxy accepts TCP but fails during HTTP send,
    /// retries once directly via the fallback VPS profile (§4.4).
    async fn post_token_form(
        &self,
        route_spec: &AccountRouteSpec,
        token_url: &str,
        form: &[(String, String)],
        account_id: &str,
    ) -> CoreResult<OAuthTokenResponse> {
        let (client, route_info) = self.router.build_http_client(route_spec).await?;
        match Self::execute_token_post(&client, token_url, form, account_id).await {
            Ok(resp) => Ok(resp),
            Err(err)
                if err.is_failover_eligible()
                    && route_spec.route_mode == RouteMode::AutoOverseas
                    && !route_info.is_failover
                    && route_spec.fallback_profile.is_some() =>
            {
                warn!(
                    account_id = %account_id,
                    error = %err,
                    "OAuth2 HTTP 请求经主代理失败，重试切换至备用 VPS"
                );
                let fallback_spec = AccountRouteSpec {
                    account_id: route_spec.account_id.clone(),
                    route_mode: RouteMode::AutoOverseas,
                    primary_profile: None,
                    fallback_profile: route_spec.fallback_profile.clone(),
                };
                let (fallback_client, _) = self.router.build_http_client(&fallback_spec).await?;
                Self::execute_token_post(&fallback_client, token_url, form, account_id).await
            }
            Err(err) => Err(err),
        }
    }

    async fn execute_token_post(
        client: &reqwest::Client,
        token_url: &str,
        form: &[(String, String)],
        account_id: &str,
    ) -> CoreResult<OAuthTokenResponse> {
        let resp = client
            .post(token_url)
            .form(form)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    CoreError::Timeout(format!("OAuth2 令牌请求超时: {e}"))
                } else if e.is_connect() {
                    CoreError::Proxy(format!("OAuth2 令牌请求连接失败: {e}"))
                } else {
                    CoreError::Network(format!("OAuth2 令牌请求网络错误: {e}"))
                }
            })?;

        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| CoreError::Network(format!("读取 OAuth2 令牌响应失败: {e}")))?;

        if !status.is_success() {
            let parsed_err = serde_json::from_str::<OAuthErrorResponse>(&body).ok();
            let err_code = parsed_err
                .as_ref()
                .and_then(|e| e.error.as_deref())
                .unwrap_or("unknown_error");
            let err_desc = parsed_err
                .as_ref()
                .and_then(|e| e.error_description.as_deref())
                .unwrap_or("授权服务器拒绝了请求");

            if matches!(err_code, "invalid_grant" | "unauthorized_client" | "invalid_token")
                || status.as_u16() == 401
            {
                return Err(CoreError::AuthExpired {
                    account_id: account_id.to_string(),
                    reason: format!("{err_code}: {err_desc}"),
                });
            }

            return Err(CoreError::OAuth(format!(
                "OAuth2 令牌交换失败 (HTTP {}): {} - {}",
                status.as_u16(),
                err_code,
                err_desc
            )));
        }

        serde_json::from_str::<OAuthTokenResponse>(&body)
            .map_err(|e| CoreError::OAuth(format!("解析 OAuth2 令牌响应失败: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AccountInput, AuthKind, TlsMode};
    use crate::secret::InMemoryKeyringStore;

    #[test]
    fn stored_oauth_token_redacts_secrets_in_debug() {
        let token = StoredOAuthToken {
            access_token: "ya29.super-secret-access-token".into(),
            refresh_token: Some("1//0g-super-secret-refresh-token".into()),
            expires_at: 1_900_000_000,
            token_type: Some("Bearer".into()),
            scope: Some("https://mail.google.com/".into()),
        };
        let dbg = format!("{token:?}");
        assert!(!dbg.contains("ya29."));
        assert!(!dbg.contains("refresh-token"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn xoauth2_format_matches_google_microsoft_spec() {
        let token = SecretString::new("vF9dft4qmTc2Nvb3RlckBhdHRhY2hlZC5jb20");
        let raw = format_xoauth2_raw("user@example.com", &token);
        assert_eq!(
            raw.expose_secret(),
            "user=user@example.com\x01auth=Bearer vF9dft4qmTc2Nvb3RlckBhdHRhY2hlZC5jb20\x01\x01"
        );
        assert_eq!(format!("{raw:?}"), "[REDACTED]");
    }

    #[tokio::test]
    async fn oauth_manager_returns_cached_unexpired_token_without_network() {
        let db = DbHandle::open_in_memory().expect("db");
        let keyring = Arc::new(InMemoryKeyringStore::new());
        let router = Arc::new(TransportRouter::new(keyring.clone()));
        let mgr = OAuthManager::new(db.clone(), keyring.clone(), router);

        let account = db
            .upsert_account(
                &AccountInput {
                    id: Some("acc-gmail-1".into()),
                    provider: ProviderKind::Gmail,
                    display_name: "Gmail".into(),
                    email: "alice@gmail.com".into(),
                    imap_host: "imap.gmail.com".into(),
                    imap_port: 993,
                    imap_tls: TlsMode::ImplicitTls,
                    smtp_host: "smtp.gmail.com".into(),
                    smtp_port: 465,
                    smtp_tls: TlsMode::ImplicitTls,
                    auth_kind: AuthKind::OAuth2,
                    requires_imap_id: Some(false),
                    oauth_client_id: Some("client-id-123".into()),
                    oauth_tenant: None,
                    password: None,
                    route_mode: RouteMode::AutoOverseas,
                    primary_profile_id: None,
                    fallback_profile_id: None,
                    sync_window_count: None,
                    sync_window_days: None,
                    poll_interval_secs: None,
                    enabled: Some(true),
                    sort_order: None,
                },
                None,
            )
            .expect("upsert");

        let token = StoredOAuthToken {
            access_token: "fresh-access-token".into(),
            refresh_token: Some("stored-refresh".into()),
            expires_at: Utc::now().timestamp() + 3600,
            token_type: Some("Bearer".into()),
            scope: Some("https://mail.google.com/".into()),
        };
        mgr.save_token(&account, &token).expect("save token");

        let reloaded = db.get_account(&account.id).expect("get").expect("some");
        assert_eq!(
            reloaded.secret_ref.as_deref(),
            Some("account:acc-gmail-1:oauth_refresh")
        );

        let access = mgr
            .get_valid_access_token(&reloaded)
            .await
            .expect("valid token");
        assert_eq!(access.expose_secret(), "fresh-access-token");
    }
}
