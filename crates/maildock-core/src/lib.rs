//! MailDock core email, storage, keyring, and network/VPS failover engine.

pub mod db;
pub mod error;
pub mod mime;
pub mod models;
pub mod net;
pub mod oauth;
pub mod protocol;
pub mod providers;
pub mod secret;
pub mod sync;
pub mod translate;

pub use db::DbHandle;
pub use error::{CoreError, CoreResult};
pub use net::{BoxedStream, RouteEventCallback, TransportRouter};
pub use oauth::OAuthManager;
pub use providers::{detect_provider_by_email, get_provider_preset, list_provider_presets};
pub use secret::{InMemoryKeyringStore, KeyringStore, SecretString, WindowsKeyringStore};
pub use sync::events::CoreEvent;
pub use sync::SyncEngine;
