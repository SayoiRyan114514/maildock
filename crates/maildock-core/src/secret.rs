use std::collections::HashMap;
use std::fmt;
use std::sync::RwLock;

use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{CoreError, CoreResult};

/// Default service identifier stored in Windows Credential Manager.
pub const KEYRING_SERVICE_NAME: &str = "MailDock";

/// Wrapper around sensitive strings (passwords, auth codes, OAuth2 tokens,
/// proxy passwords, SSH passphrases) that zeroizes memory on drop and NEVER
/// exposes secret material via `Debug` or `Display`.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Keyring key formatters matching ARCHITECTURE.md §3.2.
pub fn account_imap_secret_key(account_id: &str) -> String {
    format!("account:{account_id}:imap_secret")
}

pub fn account_oauth_token_key(account_id: &str) -> String {
    format!("account:{account_id}:oauth_refresh")
}

pub fn net_profile_secret_key(profile_id: &str) -> String {
    format!("net_profile:{profile_id}:secret")
}

pub fn net_profile_ssh_passphrase_key(profile_id: &str) -> String {
    format!("net_profile:{profile_id}:ssh_key_passphrase")
}

/// Abstraction over OS credential storage so core logic can use Windows Credential
/// Manager in production and an isolated in-memory store in unit tests.
pub trait KeyringStore: Send + Sync {
    fn set_secret(&self, key: &str, value: &SecretString) -> CoreResult<()>;
    fn get_secret(&self, key: &str) -> CoreResult<Option<SecretString>>;
    fn delete_secret(&self, key: &str) -> CoreResult<()>;

    fn has_secret(&self, key: &str) -> CoreResult<bool> {
        Ok(self.get_secret(key)?.is_some())
    }
}

/// Production Windows Credential Manager implementation backed by `keyring` (`windows-native`).
#[derive(Debug, Clone)]
pub struct WindowsKeyringStore {
    service: String,
}

impl Default for WindowsKeyringStore {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsKeyringStore {
    pub fn new() -> Self {
        Self {
            service: KEYRING_SERVICE_NAME.to_string(),
        }
    }

    pub fn with_service(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> CoreResult<keyring::Entry> {
        keyring::Entry::new(&self.service, key).map_err(|e| {
            CoreError::SecretStore(format!("无法初始化系统凭证条目 ({key}): {e}"))
        })
    }
}

impl KeyringStore for WindowsKeyringStore {
    fn set_secret(&self, key: &str, value: &SecretString) -> CoreResult<()> {
        let entry = self.entry(key)?;
        entry.set_password(value.expose_secret()).map_err(|e| {
            CoreError::SecretStore(format!("写入系统凭证失败 ({key}): {e}"))
        })
    }

    fn get_secret(&self, key: &str) -> CoreResult<Option<SecretString>> {
        let entry = self.entry(key)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(SecretString::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::SecretStore(format!(
                "读取系统凭证失败 ({key}): {e}"
            ))),
        }
    }

    fn delete_secret(&self, key: &str) -> CoreResult<()> {
        let entry = self.entry(key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CoreError::SecretStore(format!(
                "删除系统凭证失败 ({key}): {e}"
            ))),
        }
    }
}

/// Thread-safe in-memory credential store for unit and integration tests.
#[derive(Default)]
pub struct InMemoryKeyringStore {
    entries: RwLock<HashMap<String, SecretString>>,
}

impl InMemoryKeyringStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl fmt::Debug for InMemoryKeyringStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.read().map(|m| m.len()).unwrap_or(0);
        f.debug_struct("InMemoryKeyringStore")
            .field("entry_count", &count)
            .finish()
    }
}

impl KeyringStore for InMemoryKeyringStore {
    fn set_secret(&self, key: &str, value: &SecretString) -> CoreResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CoreError::SecretStore("内存凭证锁已损坏".into()))?;
        guard.insert(key.to_string(), value.clone());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> CoreResult<Option<SecretString>> {
        let guard = self
            .entries
            .read()
            .map_err(|_| CoreError::SecretStore("内存凭证锁已损坏".into()))?;
        Ok(guard.get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> CoreResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CoreError::SecretStore("内存凭证锁已损坏".into()))?;
        guard.remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_redacts_debug_and_display() {
        let secret = SecretString::new("super-secret-auth-code-12345");
        let dbg = format!("{secret:?}");
        let disp = format!("{secret}");
        assert_eq!(dbg, "[REDACTED]");
        assert_eq!(disp, "[REDACTED]");
        assert!(!dbg.contains("super-secret"));
        assert!(!disp.contains("12345"));
        assert_eq!(secret.expose_secret(), "super-secret-auth-code-12345");
    }

    #[test]
    fn in_memory_keyring_roundtrip() {
        let store = InMemoryKeyringStore::new();
        let key = account_imap_secret_key("acc-1");
        assert_eq!(key, "account:acc-1:imap_secret");
        assert!(!store.has_secret(&key).expect("has_secret"));
        assert_eq!(store.get_secret(&key).expect("get_secret"), None);

        store
            .set_secret(&key, &SecretString::new("my-token"))
            .expect("set_secret");
        assert!(store.has_secret(&key).expect("has_secret"));
        let loaded = store.get_secret(&key).expect("get_secret").expect("some");
        assert_eq!(loaded.expose_secret(), "my-token");

        store.delete_secret(&key).expect("delete_secret");
        assert_eq!(store.get_secret(&key).expect("get_secret"), None);
    }
}
