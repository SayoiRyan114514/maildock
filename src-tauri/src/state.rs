use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use maildock_core::{
    CoreResult, DbHandle, KeyringStore, SyncEngine, TransportRouter, WindowsKeyringStore,
};
use tauri::{AppHandle, Manager};
use tracing::info;

use crate::toast_popup::ToastPopupPayload;

/// Shared desktop application state managed by Tauri.
///
/// Remains resident in memory even when the main WebView2 window is destroyed to tray
/// so background IMAP IDLE / polling, SQLite WAL, SSH tunnels, and notifications keep working
/// at minimal RAM (~15–25 MB).
pub struct AppState {
    pub db: DbHandle,
    pub keyring: Arc<dyn KeyringStore>,
    pub router: Arc<TransportRouter>,
    pub sync_engine: Arc<SyncEngine>,
    pub cache_dir: PathBuf,
    pub exit_requested: AtomicBool,
    pub toast_seq: AtomicU64,
    pub pending_toast: Mutex<Option<ToastPopupPayload>>,
}

impl AppState {
    /// Initializes SQLite at `%APPDATA%\MailDock\maildock.db`, cache at `%APPDATA%\MailDock\cache`,
    /// `WindowsKeyringStore`, `TransportRouter`, and `SyncEngine`.
    pub fn initialize(app: &AppHandle) -> CoreResult<Self> {
        let data_dir = resolve_app_data_dir(app);
        std::fs::create_dir_all(&data_dir)?;

        let db_path = data_dir.join("maildock.db");
        let cache_dir = data_dir.join("cache");
        std::fs::create_dir_all(&cache_dir)?;

        info!(
            db_path = %db_path.display(),
            cache_dir = %cache_dir.display(),
            "正在初始化 MailDock 本地存储与核心引擎"
        );

        let db = DbHandle::open(&db_path)?;
        let keyring: Arc<dyn KeyringStore> = Arc::new(WindowsKeyringStore::new());
        let router = Arc::new(TransportRouter::new(keyring.clone()));
        let sync_engine = Arc::new(SyncEngine::new(
            db.clone(),
            keyring.clone(),
            router.clone(),
            cache_dir.clone(),
        ));

        Ok(Self {
            db,
            keyring,
            router,
            sync_engine,
            cache_dir,
            exit_requested: AtomicBool::new(false),
            toast_seq: AtomicU64::new(0),
            pending_toast: Mutex::new(None),
        })
    }
}

/// Resolves `%APPDATA%\MailDock` on Windows, falling back cleanly to Tauri's `app_data_dir`.
fn resolve_app_data_dir(app: &AppHandle) -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let p = PathBuf::from(appdata).join("MailDock");
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("MailDock"))
}
