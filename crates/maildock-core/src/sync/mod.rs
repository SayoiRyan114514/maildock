pub mod events;
pub mod window;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use tokio::sync::{broadcast, watch, Mutex};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use crate::db::DbHandle;
use crate::error::{CoreError, CoreResult};
use crate::mime::builder::build_outgoing_message;
use crate::mime::cid::{build_inline_image_dtos, is_allowed_inline_image_mime};
use crate::mime::{parse_raw_message, sanitize_filename, ParsedEmail};
use crate::models::{
    AccountDto, AccountRecord, AttachmentDisposition, AuthExpiredEventPayload, AuthKind,
    ConnectionTestResult, EmailAddress, FolderDto, FolderRole, MailNewEventPayload,
    MailUpdatedEventPayload, MessageDetailDto, NewAttachmentRecord, NewMessageRecord,
    SendMailInput, SshHostKeyPromptPayload, SyncStateRecord, SyncStatusEventPayload,
    SyncWorkerState,
};
use crate::net::TransportRouter;
use crate::oauth::OAuthManager;
use crate::protocol::imap::{
    test_imap_connection, FetchedMessage, IdleOutcome, ImapAuth, ImapSession,
    IMAP_IDLE_REFRESH_INTERVAL,
};
use crate::protocol::smtp::{send_message as smtp_send_message, test_smtp_connection, SmtpAuth};
use crate::secret::{account_imap_secret_key, KeyringStore};
use crate::sync::events::CoreEvent;
use crate::sync::window::{
    backoff_duration, compute_incremental_plan, compute_initial_window_with_since,
    compute_load_older_window, format_imap_since_criteria, should_reset_for_uid_validity,
    DEFAULT_LOAD_OLDER_BATCH,
};

/// Idle SSH tunnel reap threshold (5 minutes per §4.4).
const SSH_REAP_INTERVAL: Duration = Duration::from_secs(300);

/// Event broadcast channel capacity.
const EVENT_CHANNEL_CAPACITY: usize = 256;

struct WorkerControl {
    wake_tx: watch::Sender<u64>,
    stop_tx: watch::Sender<bool>,
    handle: JoinHandle<()>,
}

/// Core background synchronization & mail operations engine.
///
/// Manages per-account background IMAP IDLE + fallback polling workers, sliding-window
/// incremental sync, on-demand message/CID/attachment fetching, outgoing SMTP sending,
/// and broadcasts `CoreEvent` notifications to the Tauri desktop shell.
pub struct SyncEngine {
    db: DbHandle,
    keyring: Arc<dyn KeyringStore>,
    router: Arc<TransportRouter>,
    oauth: Arc<OAuthManager>,
    cache_dir: PathBuf,
    event_tx: broadcast::Sender<CoreEvent>,
    workers: Mutex<HashMap<String, WorkerControl>>,
    reaper_handle: Mutex<Option<JoinHandle<()>>>,
    shutdown_tx: watch::Sender<bool>,
}

impl fmt::Debug for SyncEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncEngine")
            .field("cache_dir", &self.cache_dir)
            .finish()
    }
}

impl SyncEngine {
    /// Creates a new `SyncEngine` and wires `TransportRouter`'s `RouteEventCallback`
    /// into the `CoreEvent::RouteChanged` broadcast channel.
    pub fn new(
        db: DbHandle,
        keyring: Arc<dyn KeyringStore>,
        router: Arc<TransportRouter>,
        cache_dir: PathBuf,
    ) -> Self {
        let (event_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (shutdown_tx, _) = watch::channel(false);

        // Wire TransportRouter route change events -> CoreEvent::RouteChanged
        let tx_for_route = event_tx.clone();
        router.on_route_changed(Arc::new(move |route_info| {
            let _ = tx_for_route.send(CoreEvent::RouteChanged(route_info));
        }));

        let oauth = Arc::new(OAuthManager::new(
            db.clone(),
            keyring.clone(),
            router.clone(),
        ));

        Self {
            db,
            keyring,
            router,
            oauth,
            cache_dir,
            event_tx,
            workers: Mutex::new(HashMap::new()),
            reaper_handle: Mutex::new(None),
            shutdown_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.event_tx.subscribe()
    }

    pub fn db(&self) -> &DbHandle {
        &self.db
    }

    pub fn keyring(&self) -> &Arc<dyn KeyringStore> {
        &self.keyring
    }

    pub fn router(&self) -> &Arc<TransportRouter> {
        &self.router
    }

    pub fn oauth(&self) -> &Arc<OAuthManager> {
        &self.oauth
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    fn emit(&self, event: CoreEvent) {
        let _ = self.event_tx.send(event);
    }

    // ========================================================================
    // Lifecycle & Background Workers
    // ========================================================================

    /// Starts background sync workers for all enabled accounts and the periodic
    /// idle SSH tunnel reaper.
    pub async fn start(self: &Arc<Self>) -> CoreResult<()> {
        let _ = self.shutdown_tx.send(false);

        let accounts = self.db.list_enabled_accounts()?;
        for account in accounts {
            self.spawn_worker_for_account(&account.id).await;
        }

        let mut reaper_guard = self.reaper_handle.lock().await;
        if reaper_guard.is_none() {
            let router = self.router.clone();
            let mut stop_rx = self.shutdown_tx.subscribe();
            let handle = tokio::spawn(async move {
                let mut ticker = tokio::time::interval(SSH_REAP_INTERVAL);
                ticker.tick().await; // skip immediate tick
                loop {
                    tokio::select! {
                        _ = ticker.tick() => {
                            router.reap_idle_ssh_tunnels(SSH_REAP_INTERVAL).await;
                        }
                        _ = stop_rx.changed() => {
                            if *stop_rx.borrow() {
                                break;
                            }
                        }
                    }
                }
            });
            *reaper_guard = Some(handle);
        }

        Ok(())
    }

    /// Cleanly stops all background account workers, idle reaper, and active SSH tunnels.
    pub async fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);

        let controls: Vec<WorkerControl> = {
            let mut guard = self.workers.lock().await;
            guard.drain().map(|(_, v)| v).collect()
        };

        for ctrl in controls {
            let _ = ctrl.stop_tx.send(true);
            ctrl.wake_tx.send_modify(|v| *v = v.wrapping_add(1));
            ctrl.handle.abort();
        }

        if let Some(reaper) = self.reaper_handle.lock().await.take() {
            reaper.abort();
        }

        self.router.shutdown().await;
        info!("SyncEngine 已完成优雅关闭");
    }

    /// Stops any existing worker for `account_id` and spawns a fresh one if the account
    /// exists and is enabled.
    pub async fn reload_account(self: &Arc<Self>, account_id: &str) {
        self.stop_worker_for_account(account_id).await;
        if let Ok(Some(acc)) = self.db.get_account(account_id) {
            if acc.enabled {
                self.spawn_worker_for_account(&acc.id).await;
            }
        }
    }

    /// Immediately wakes one account worker (or all workers if `account_id` is `None`),
    /// cancelling any active IDLE wait or backoff sleep.
    pub async fn trigger_sync(&self, account_id: Option<String>) {
        let guard = self.workers.lock().await;
        match account_id {
            Some(id) => {
                if let Some(ctrl) = guard.get(&id) {
                    let next = ctrl.wake_tx.borrow().wrapping_add(1);
                    let _ = ctrl.wake_tx.send(next);
                }
            }
            None => {
                for ctrl in guard.values() {
                    let next = ctrl.wake_tx.borrow().wrapping_add(1);
                    let _ = ctrl.wake_tx.send(next);
                }
            }
        }
    }

    async fn stop_worker_for_account(&self, account_id: &str) {
        let existing = {
            let mut guard = self.workers.lock().await;
            guard.remove(account_id)
        };
        if let Some(ctrl) = existing {
            let _ = ctrl.stop_tx.send(true);
            ctrl.wake_tx.send_modify(|v| *v = v.wrapping_add(1));
            ctrl.handle.abort();
        }
    }

    async fn spawn_worker_for_account(self: &Arc<Self>, account_id: &str) {
        self.stop_worker_for_account(account_id).await;

        let (wake_tx, wake_rx) = watch::channel(0u64);
        let (stop_tx, stop_rx) = watch::channel(false);
        let engine = self.clone();
        let acc_id = account_id.to_string();

        let handle = tokio::spawn(async move {
            engine.account_worker_loop(acc_id, wake_rx, stop_rx).await;
        });

        let mut guard = self.workers.lock().await;
        guard.insert(
            account_id.to_string(),
            WorkerControl {
                wake_tx,
                stop_tx,
                handle,
            },
        );
    }

    async fn account_worker_loop(
        self: Arc<Self>,
        account_id: String,
        mut wake_rx: watch::Receiver<u64>,
        mut stop_rx: watch::Receiver<bool>,
    ) {
        const FULL_SYNC_INTERVAL: Duration = Duration::from_secs(10 * 60);
        const IDLE_RECONNECT_PAUSE: Duration = Duration::from_secs(3);

        let mut consecutive_failures: u32 = 0;
        let mut last_full_sync: Option<std::time::Instant> = None;
        let mut force_full_sync = true;
        let mut session_opt: Option<ImapSession> = None;

        loop {
            if *stop_rx.borrow() {
                break;
            }

            let account = match self.db.get_account(&account_id) {
                Ok(Some(acc)) if acc.enabled => acc,
                _ => break,
            };

            let due_full_sync = force_full_sync
                || last_full_sync
                    .map(|t| t.elapsed() >= FULL_SYNC_INTERVAL)
                    .unwrap_or(true);

            self.emit(CoreEvent::SyncStatus(SyncStatusEventPayload {
                account_id: account_id.clone(),
                state: SyncWorkerState::Syncing,
                message: Some(if due_full_sync {
                    "正在同步邮件...".into()
                } else {
                    "正在检查新邮件...".into()
                }),
            }));

            let sync_res = if due_full_sync {
                // Close any stale session before a full folder discovery pass
                if let Some(old) = session_opt.take() {
                    old.logout().await;
                }
                match self.sync_account_returning_session(&account_id).await {
                    Ok(sess) => {
                        session_opt = Some(sess);
                        last_full_sync = Some(std::time::Instant::now());
                        force_full_sync = false;
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            } else {
                // Fast INBOX-only sync reusing the live IMAP session (<300ms!)
                match self.sync_inbox_fast(&account, &mut session_opt).await {
                    Ok(()) => Ok(()),
                    Err(first_err) => {
                        // Drop stale session and retry once with a fresh connection
                        if let Some(old) = session_opt.take() {
                            old.logout().await;
                        }
                        debug!(
                            account_id = %account_id,
                            error = %first_err,
                            "复用会话快速同步失败，重建连接重试"
                        );
                        self.sync_inbox_fast(&account, &mut session_opt).await
                    }
                }
            };

            match sync_res {
                Ok(()) => {
                    consecutive_failures = 0;
                    let _ = self.db.update_account_sync_status(
                        &account_id,
                        Some(Utc::now().timestamp()),
                        None,
                    );
                    self.emit(CoreEvent::SyncStatus(SyncStatusEventPayload {
                        account_id: account_id.clone(),
                        state: SyncWorkerState::Idle,
                        message: None,
                    }));

                    let supports_idle = session_opt
                        .as_ref()
                        .map(ImapSession::supports_idle)
                        .unwrap_or(false);

                    if supports_idle {
                        if let Some(sess) = session_opt.take() {
                            match self
                                .wait_via_idle_on_session(&account, sess, &mut wake_rx, &mut stop_rx)
                                .await
                            {
                                Ok((returned_sess, outcome)) => {
                                    session_opt = Some(returned_sess);
                                    if outcome == IdleOutcome::Interrupted && !*stop_rx.borrow() {
                                        force_full_sync = true;
                                    }
                                    continue;
                                }
                                Err(()) => {
                                    // IDLE dropped (NAT/proxy timeout); reconnect quickly instead of sleeping full poll interval
                                    tokio::select! {
                                        _ = tokio::time::sleep(IDLE_RECONNECT_PAUSE) => {}
                                        _ = wake_rx.changed() => { force_full_sync = true; }
                                        _ = stop_rx.changed() => {
                                            if *stop_rx.borrow() { break; }
                                        }
                                    }
                                    continue;
                                }
                            }
                        }
                    }

                    // Non-IDLE server (e.g. 163 Mail): keep session alive across fast INBOX polls
                    let poll_dur = Duration::from_secs(u64::from(account.poll_interval_secs.max(10)));
                    tokio::select! {
                        _ = tokio::time::sleep(poll_dur) => {}
                        _ = wake_rx.changed() => {
                            force_full_sync = true;
                        }
                        _ = stop_rx.changed() => {
                            if *stop_rx.borrow() { break; }
                        }
                    }
                }
                Err(err) => {
                    if let Some(old) = session_opt.take() {
                        old.logout().await;
                    }
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    let err_msg = err.to_user_message();
                    let _ = self
                        .db
                        .update_account_sync_status(&account_id, None, Some(&err_msg));

                    self.emit_error_side_effects(&account, &err);

                    let wait_dur = backoff_duration(consecutive_failures);
                    let state = if matches!(err, CoreError::Auth(_) | CoreError::AuthExpired { .. })
                    {
                        SyncWorkerState::Error
                    } else {
                        SyncWorkerState::Backoff
                    };
                    self.emit(CoreEvent::SyncStatus(SyncStatusEventPayload {
                        account_id: account_id.clone(),
                        state,
                        message: Some(err_msg),
                    }));

                    warn!(
                        account_id = %account_id,
                        attempt = consecutive_failures,
                        backoff_secs = wait_dur.as_secs(),
                        error = %err,
                        "账号同步失败，进入退避等待"
                    );

                    tokio::select! {
                        _ = tokio::time::sleep(wait_dur) => {}
                        _ = wake_rx.changed() => {
                            consecutive_failures = 0;
                            force_full_sync = true;
                        }
                        _ = stop_rx.changed() => {
                            if *stop_rx.borrow() { break; }
                        }
                    }
                }
            }
        }

        if let Some(sess) = session_opt.take() {
            sess.logout().await;
        }
    }

    /// Runs an INBOX-only sync reusing an existing IMAP session (or connecting if absent)
    /// so new mail arrives and pops up in <300ms without re-scanning all secondary folders.
    async fn sync_inbox_fast(
        &self,
        account: &AccountRecord,
        session_opt: &mut Option<ImapSession>,
    ) -> CoreResult<()> {
        let Some(inbox) = self.db.get_folder_by_role(&account.id, FolderRole::Inbox)? else {
            let sess = self.sync_account_returning_session(&account.id).await?;
            *session_opt = Some(sess);
            return Ok(());
        };

        if session_opt.is_none() {
            let auth = self.resolve_imap_auth(account).await?;
            let spec = self.db.resolve_account_route_spec(account)?;
            let (sess, _) = ImapSession::connect(&self.router, &spec, account, &auth).await?;
            *session_opt = Some(sess);
        }

        let sess = session_opt.as_mut().expect("session populated");
        let _ = self
            .sync_folder_with_session(account, &inbox, sess)
            .await?;
        Ok(())
    }

    /// Runs a single NAT-safe IMAP IDLE cycle (4 min) on an already-connected session,
    /// returning the live session so the worker can immediately fetch new mail on the same socket.
    async fn wait_via_idle_on_session(
        &self,
        account: &AccountRecord,
        mut session: ImapSession,
        wake_rx: &mut watch::Receiver<u64>,
        stop_rx: &mut watch::Receiver<bool>,
    ) -> Result<(ImapSession, IdleOutcome), ()> {
        let inbox_remote = self
            .db
            .get_folder_by_role(&account.id, FolderRole::Inbox)
            .ok()
            .flatten()
            .map(|f| f.remote_name)
            .unwrap_or_else(|| "INBOX".into());

        if session.select_folder(&inbox_remote).await.is_err() {
            session.logout().await;
            return Err(());
        }

        let (int_tx, int_rx) = watch::channel(0u64);
        let mut wake_clone = wake_rx.clone();
        let mut stop_clone = stop_rx.clone();
        let relay = tokio::spawn(async move {
            tokio::select! {
                _ = wake_clone.changed() => {
                    let _ = int_tx.send(1);
                }
                _ = stop_clone.changed() => {
                    let _ = int_tx.send(2);
                }
            }
        });

        let res = session.idle_inbox(IMAP_IDLE_REFRESH_INTERVAL, int_rx).await;
        relay.abort();
        let _ = wake_rx.borrow_and_update();

        match res {
            Ok((sess, outcome)) => {
                debug!(account_id = %account.id, ?outcome, "IMAP IDLE 周期结束（复用连接）");
                if let Some(inbox) = self
                    .db
                    .get_folder_by_role(&account.id, FolderRole::Inbox)
                    .ok()
                    .flatten()
                {
                    if let Ok(Some(mut st)) = self.db.get_sync_state(&inbox.id) {
                        st.last_idle_at = Some(Utc::now().timestamp());
                        let _ = self.db.upsert_sync_state(&st);
                    }
                }
                Ok((sess, outcome))
            }
            Err(e) => {
                debug!(account_id = %account.id, error = %e, "IMAP IDLE 断开，准备快速重连");
                Err(())
            }
        }
    }

    fn emit_error_side_effects(&self, account: &AccountRecord, err: &CoreError) {
        match err {
            CoreError::AuthExpired { account_id, reason } => {
                self.emit(CoreEvent::AuthExpired(AuthExpiredEventPayload {
                    account_id: account_id.clone(),
                    email: account.email.clone(),
                    reason: reason.clone(),
                }));
            }
            CoreError::SshHostKeyUntrusted {
                profile_id,
                host,
                port,
                fingerprint,
            } => {
                self.emit(CoreEvent::SshHostKeyPrompt(SshHostKeyPromptPayload {
                    profile_id: profile_id.clone(),
                    host: host.clone(),
                    port: *port,
                    fingerprint: fingerprint.clone(),
                    expected_fingerprint: None,
                }));
            }
            CoreError::SshHostKeyMismatch {
                profile_id,
                host,
                port,
                expected,
                actual,
            } => {
                self.emit(CoreEvent::SshHostKeyPrompt(SshHostKeyPromptPayload {
                    profile_id: profile_id.clone(),
                    host: host.clone(),
                    port: *port,
                    fingerprint: actual.clone(),
                    expected_fingerprint: Some(expected.clone()),
                }));
            }
            _ => {}
        }
    }

    // ========================================================================
    // High-Level Sync Operations
    // ========================================================================

    /// Discovers folders and synchronizes priority folders (Inbox first, then Sent,
    /// Drafts, Starred, Archive, Trash, Spam, and other selectable folders) for an account.
    pub async fn sync_account(&self, account_id: &str) -> CoreResult<()> {
        let sess = self.sync_account_returning_session(account_id).await?;
        sess.logout().await;
        Ok(())
    }

    async fn sync_account_returning_session(&self, account_id: &str) -> CoreResult<ImapSession> {
        let account = self
            .db
            .get_account(account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;

        let auth = self.resolve_imap_auth(&account).await?;
        let spec = self.db.resolve_account_route_spec(&account)?;
        let (mut session, _route) = ImapSession::connect(&self.router, &spec, &account, &auth).await?;

        // 1. Discover & upsert remote folders
        let remote_folders = session.list_folders().await?;
        let mut persisted_folders: Vec<FolderDto> = Vec::with_capacity(remote_folders.len());
        for rf in remote_folders {
            let dto = FolderDto {
                id: String::new(),
                account_id: account.id.clone(),
                remote_name: rf.remote_name,
                display_name: rf.display_name,
                role: rf.role,
                delimiter: rf.delimiter,
                selectable: rf.selectable,
                unread_count: 0,
                total_count: 0,
                sort_order: rf.sort_order,
            };
            let saved = self.db.upsert_folder(&dto)?;
            persisted_folders.push(saved);
        }

        // 2. Sync Inbox first, then other standard/selectable folders
        persisted_folders.sort_by_key(|f| f.sort_order);
        for folder in &persisted_folders {
            if !folder.selectable {
                continue;
            }
            if let Err(err) = self
                .sync_folder_with_session(&account, folder, &mut session)
                .await
            {
                warn!(
                    account_id = %account.id,
                    folder = %folder.remote_name,
                    error = %err,
                    "同步单个文件夹失败"
                );
                if let Ok(Some(mut st)) = self.db.get_sync_state(&folder.id) {
                    st.last_error = Some(err.to_user_message());
                    let _ = self.db.upsert_sync_state(&st);
                }
                // Propagate fatal auth / network / SSH errors immediately
                if matches!(
                    err,
                    CoreError::Auth(_)
                        | CoreError::AuthExpired { .. }
                        | CoreError::Network(_)
                        | CoreError::Proxy(_)
                        | CoreError::Timeout(_)
                        | CoreError::Ssh(_)
                        | CoreError::SshHostKeyUntrusted { .. }
                        | CoreError::SshHostKeyMismatch { .. }
                ) {
                    session.logout().await;
                    return Err(err);
                }
            }
        }

        Ok(session)
    }

    /// Synchronizes a single folder for `account_id`, returning the number of newly synced messages.
    pub async fn sync_folder(&self, account_id: &str, folder_id: &str) -> CoreResult<u32> {
        let account = self
            .db
            .get_account(account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;
        let folder = self
            .db
            .get_folder(folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;

        let auth = self.resolve_imap_auth(&account).await?;
        let spec = self.db.resolve_account_route_spec(&account)?;
        let (mut session, _) = ImapSession::connect(&self.router, &spec, &account, &auth).await?;
        let res = self
            .sync_folder_with_session(&account, &folder, &mut session)
            .await;
        session.logout().await;
        res
    }

    async fn sync_folder_with_session(
        &self,
        account: &AccountRecord,
        folder: &FolderDto,
        session: &mut ImapSession,
    ) -> CoreResult<u32> {
        let selected = session.select_folder(&folder.remote_name).await?;
        let mut state = self.db.get_sync_state(&folder.id)?;

        // Check UIDVALIDITY change -> reset local folder cache cleanly inside a transaction
        if let Some(ref st) = state {
            if should_reset_for_uid_validity(st.uid_validity, selected.uid_validity) {
                info!(
                    folder_id = %folder.id,
                    old = ?st.uid_validity,
                    new = ?selected.uid_validity,
                    "检测到 UIDVALIDITY 变更，清空本地文件夹缓存并重新同步"
                );
                self.db
                    .reset_folder_sync_cache(&folder.id, selected.uid_validity)?;
                state = self.db.get_sync_state(&folder.id)?;
            }
        }

        let all_server_uids = session.search_uids("ALL").await?;
        let prev_highest = state.as_ref().map(|s| s.highest_uid).unwrap_or(0);
        let prev_lowest = state.as_ref().and_then(|s| s.lowest_uid);
        let is_initial = prev_highest == 0;

        let mut new_unseen_count: u32 = 0;
        let mut latest_new_subject = String::new();
        let mut latest_new_from = String::new();
        let mut fetched_count: u32 = 0;
        let mut changed = false;

        let new_sync_state = if is_initial {
            let since_uids = if account.sync_window_days > 0 && !all_server_uids.is_empty() {
                let cutoff = (Utc::now()
                    - chrono::Duration::days(i64::from(account.sync_window_days)))
                .date_naive();
                let criteria = format_imap_since_criteria(cutoff);
                match session.search_uids(&criteria).await {
                    Ok(uids) => Some(uids),
                    Err(err) => {
                        warn!(
                            account_id = %account.id,
                            folder = %folder.remote_name,
                            criteria = %criteria,
                            error = %err,
                            "IMAP UID SEARCH SINCE 失败，回退至 ALL 窗口同步"
                        );
                        None
                    }
                }
            } else {
                None
            };

            let plan = compute_initial_window_with_since(
                &all_server_uids,
                since_uids.as_deref(),
                account.sync_window_count,
            );
            if !plan.uids_to_fetch.is_empty() {
                let fetched = session.fetch_messages(&plan.uids_to_fetch, true).await?;
                for item in &fetched {
                    self.persist_fetched_message(account, folder, item)?;
                    fetched_count = fetched_count.saturating_add(1);
                }
                changed = true;
            }

            SyncStateRecord {
                folder_id: folder.id.clone(),
                uid_validity: selected.uid_validity,
                highest_uid: plan.highest_uid,
                lowest_uid: plan.lowest_uid,
                highest_modseq: selected.highest_modseq,
                server_exists: selected.exists,
                has_more_older: plan.has_more_older,
                last_full_sync_at: Some(Utc::now().timestamp()),
                last_idle_at: state.as_ref().and_then(|s| s.last_idle_at),
                last_error: None,
            }
        } else {
            let local_uids = self.db.list_folder_uids(&folder.id)?;
            let plan = compute_incremental_plan(
                &all_server_uids,
                &local_uids,
                prev_highest,
                prev_lowest,
            );

            // 1. Purge messages deleted on server
            if !plan.deleted_local_uids.is_empty() {
                self.db
                    .delete_messages_by_uids(&folder.id, &plan.deleted_local_uids)?;
                changed = true;
            }

            // 2. Fetch newly arrived messages (> highest_uid) using BODY.PEEK[]
            if !plan.new_uids.is_empty() {
                let fetched = session.fetch_messages(&plan.new_uids, true).await?;
                for item in &fetched {
                    let parsed = self.persist_fetched_message(account, folder, item)?;
                    fetched_count = fetched_count.saturating_add(1);
                    if !item.is_seen {
                        new_unseen_count = new_unseen_count.saturating_add(1);
                        latest_new_subject = parsed.subject.clone();
                        latest_new_from = parsed
                            .from_name
                            .clone()
                            .unwrap_or_else(|| parsed.from_addr.clone());
                    }
                }
                changed = true;
            }

            // 3. Reconcile \Seen / \Flagged / \Answered flags for cached window
            if !plan.existing_window_uids.is_empty() {
                let flags = session.fetch_flags(&plan.existing_window_uids).await?;
                for fl in flags {
                    let _ = self.db.update_flags_by_uid(
                        &folder.id,
                        fl.uid,
                        fl.is_seen,
                        fl.is_flagged,
                        fl.is_answered,
                    );
                }
                changed = true;
            }

            SyncStateRecord {
                folder_id: folder.id.clone(),
                uid_validity: selected.uid_validity,
                highest_uid: plan.new_highest_uid,
                lowest_uid: plan.new_lowest_uid,
                highest_modseq: selected.highest_modseq,
                server_exists: selected.exists,
                has_more_older: plan.has_more_older,
                last_full_sync_at: Some(Utc::now().timestamp()),
                last_idle_at: state.as_ref().and_then(|s| s.last_idle_at),
                last_error: None,
            }
        };

        self.db.upsert_sync_state(&new_sync_state)?;
        let _ = self.db.recompute_folder_counts(&folder.id);

        if changed {
            self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                account_id: account.id.clone(),
                folder_id: folder.id.clone(),
            }));
        }

        // Emit NewMail notification on incremental arrivals in Inbox
        if !is_initial && new_unseen_count > 0 && folder.role == FolderRole::Inbox {
            self.emit(CoreEvent::NewMail(MailNewEventPayload {
                account_id: account.id.clone(),
                folder_id: folder.id.clone(),
                count: new_unseen_count,
                latest_subject: latest_new_subject,
                latest_from: latest_new_from,
            }));
        }

        Ok(fetched_count)
    }

    /// Loads an older batch of messages strictly `< lowest_uid` for `folder_id`
    /// and updates `lowest_uid` and `has_more_older`.
    pub async fn load_older_messages(
        &self,
        folder_id: &str,
        batch_size: Option<u32>,
    ) -> CoreResult<u32> {
        let folder = self
            .db
            .get_folder(folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;
        let account = self
            .db
            .get_account(&folder.account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {}", folder.account_id)))?;

        let auth = self.resolve_imap_auth(&account).await?;
        let spec = self.db.resolve_account_route_spec(&account)?;
        let (mut session, _) = ImapSession::connect(&self.router, &spec, &account, &auth).await?;

        let selected = session.select_folder(&folder.remote_name).await?;
        let state = self.db.get_sync_state(&folder.id)?;

        if let Some(ref st) = state {
            if should_reset_for_uid_validity(st.uid_validity, selected.uid_validity) {
                self.db
                    .reset_folder_sync_cache(&folder.id, selected.uid_validity)?;
                session.logout().await;
                return self.sync_folder(&account.id, &folder.id).await;
            }
        }

        let all_server_uids = session.search_uids("ALL").await?;
        let current_lowest = state.as_ref().and_then(|s| s.lowest_uid);
        let plan = compute_load_older_window(
            &all_server_uids,
            current_lowest,
            batch_size.unwrap_or(DEFAULT_LOAD_OLDER_BATCH),
        );

        let mut loaded: u32 = 0;
        if !plan.uids_to_fetch.is_empty() {
            let fetched = session.fetch_messages(&plan.uids_to_fetch, true).await?;
            for item in &fetched {
                self.persist_fetched_message(&account, &folder, item)?;
                loaded = loaded.saturating_add(1);
            }
        }

        let mut updated_state = state.unwrap_or(SyncStateRecord {
            folder_id: folder.id.clone(),
            uid_validity: selected.uid_validity,
            highest_uid: *all_server_uids.last().unwrap_or(&0),
            lowest_uid: plan.new_lowest_uid,
            highest_modseq: selected.highest_modseq,
            server_exists: selected.exists,
            has_more_older: plan.has_more_older,
            last_full_sync_at: Some(Utc::now().timestamp()),
            last_idle_at: None,
            last_error: None,
        });
        updated_state.lowest_uid = plan.new_lowest_uid;
        updated_state.has_more_older = plan.has_more_older;
        updated_state.server_exists = selected.exists;
        updated_state.uid_validity = selected.uid_validity;
        self.db.upsert_sync_state(&updated_state)?;
        let _ = self.db.recompute_folder_counts(&folder.id);

        session.logout().await;

        if loaded > 0 {
            self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                account_id: account.id,
                folder_id: folder.id,
            }));
        }

        Ok(loaded)
    }

    // ========================================================================
    // Message Detail, Inline CID Resolution & On-Demand Attachment Download
    // ========================================================================

    /// Loads complete message detail including bounded inline CID `data:` URLs.
    /// Fetches full body from IMAP on demand if `body_fetched == false` or `force_refetch == true`.
    pub async fn get_message_detail(
        &self,
        message_id: &str,
        force_refetch: bool,
    ) -> CoreResult<MessageDetailDto> {
        let mut detail = self
            .db
            .get_message_detail(message_id)?
            .ok_or_else(|| CoreError::NotFound(format!("邮件不存在: {message_id}")))?;

        let needs_fetch = !detail.summary.body_fetched
            || force_refetch
            || (detail.summary.has_inline_images
                && !self.all_inline_cached(&detail));

        if needs_fetch {
            if let (Some(account), Some(folder)) = (
                self.db.get_account(&detail.summary.account_id)?,
                self.db.get_folder(&detail.summary.folder_id)?,
            ) {
                let auth = self.resolve_imap_auth(&account).await?;
                let spec = self.db.resolve_account_route_spec(&account)?;
                let (mut session, _) =
                    ImapSession::connect(&self.router, &spec, &account, &auth).await?;
                session.select_folder(&folder.remote_name).await?;
                let raw_opt = session.fetch_raw_body_by_uid(detail.summary.uid).await?;
                session.logout().await;

                if let Some(raw) = raw_opt {
                    let parsed = parse_raw_message(&raw)?;
                    self.db.update_message_body(
                        message_id,
                        &parsed.snippet,
                        parsed.body_text.as_deref(),
                        parsed.body_html.as_deref(),
                        parsed.has_attachments,
                        parsed.has_inline_images,
                        parsed.has_remote_images,
                        parsed.raw_charset.as_deref(),
                    )?;
                    self.persist_parsed_attachments(&account.id, message_id, &parsed)?;
                    detail = self
                        .db
                        .get_message_detail(message_id)?
                        .ok_or_else(|| CoreError::NotFound(format!("邮件不存在: {message_id}")))?;
                }
            }
        }

        // Load cached inline CID images into bounded data: URLs (strict allowlist, no SVG)
        let mut raw_inlines: Vec<(String, String, Vec<u8>)> = Vec::new();
        for att in &detail.attachments {
            if att.disposition == AttachmentDisposition::Inline {
                if let (Some(cid), Some(path)) = (&att.content_id, &att.local_path) {
                    if is_allowed_inline_image_mime(&att.content_type) {
                        if let Ok(bytes) = std::fs::read(path) {
                            raw_inlines.push((cid.clone(), att.content_type.clone(), bytes));
                        }
                    }
                }
            }
        }
        detail.inline_images = build_inline_image_dtos(
            raw_inlines
                .iter()
                .map(|(cid, ct, bytes)| (cid.as_str(), ct.as_str(), bytes.as_slice())),
        );

        Ok(detail)
    }

    fn all_inline_cached(&self, detail: &MessageDetailDto) -> bool {
        detail
            .attachments
            .iter()
            .filter(|a| a.disposition == AttachmentDisposition::Inline && a.content_id.is_some())
            .all(|a| {
                a.local_path
                    .as_deref()
                    .is_some_and(|p| Path::new(p).exists())
            })
    }

    /// Downloads an attachment on demand over IMAP, caches it under
    /// `{cache_dir}/att/{account_id}/{attachment_id}_{sanitized_filename}`, updates SQLite,
    /// and returns the verified local file path.
    pub async fn download_attachment(
        &self,
        attachment_id: &str,
        cache_dir_override: Option<&Path>,
    ) -> CoreResult<String> {
        let att = self
            .db
            .get_attachment(attachment_id)?
            .ok_or_else(|| CoreError::NotFound(format!("附件不存在: {attachment_id}")))?;

        if let Some(existing) = att.local_path.as_deref() {
            if Path::new(existing).exists() {
                return Ok(existing.to_string());
            }
        }

        let msg = self
            .db
            .get_message_summary(&att.message_id)?
            .ok_or_else(|| CoreError::NotFound(format!("附件所属邮件不存在: {}", att.message_id)))?;
        let account = self
            .db
            .get_account(&msg.account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {}", msg.account_id)))?;
        let folder = self
            .db
            .get_folder(&msg.folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {}", msg.folder_id)))?;

        let auth = self.resolve_imap_auth(&account).await?;
        let spec = self.db.resolve_account_route_spec(&account)?;
        let (mut session, _) = ImapSession::connect(&self.router, &spec, &account, &auth).await?;
        session.select_folder(&folder.remote_name).await?;
        let raw_opt = session
            .download_attachment_part(msg.uid, &att.part_id)
            .await?;
        session.logout().await;

        let raw = raw_opt.ok_or_else(|| CoreError::NotFound("服务器上未找到该邮件内容".into()))?;
        let parsed = parse_raw_message(&raw)?;

        let matched = parsed
            .attachments
            .iter()
            .find(|p| p.part_id == att.part_id)
            .or_else(|| {
                parsed
                    .attachments
                    .iter()
                    .find(|p| p.filename == att.filename)
            })
            .ok_or_else(|| CoreError::NotFound("邮件中未找到对应的附件部分".into()))?;

        let base_dir = cache_dir_override.unwrap_or(&self.cache_dir);
        let safe_name = sanitize_filename(&att.filename);
        let safe_att_id = sanitize_filename(&att.id);
        let safe_acc_id = sanitize_filename(&account.id);
        let target_dir = base_dir.join("att").join(safe_acc_id);
        std::fs::create_dir_all(&target_dir)?;

        let target_path = target_dir.join(format!("{safe_att_id}_{safe_name}"));
        std::fs::write(&target_path, &matched.data)?;

        let path_str = target_path.to_string_lossy().into_owned();
        self.db.update_attachment_local_path(&att.id, &path_str)?;
        Ok(path_str)
    }

    // ========================================================================
    // Message Mutations (Flags, Move, Delete)
    // ========================================================================

    /// Updates `\Seen` and/or `\Flagged` on both the remote IMAP server and local SQLite,
    /// then emits `CoreEvent::MailUpdated`.
    pub async fn set_message_flags(
        &self,
        message_ids: &[String],
        seen: Option<bool>,
        flagged: Option<bool>,
    ) -> CoreResult<()> {
        if message_ids.is_empty() || (seen.is_none() && flagged.is_none()) {
            return Ok(());
        }

        let messages = self.db.get_messages_by_ids(message_ids)?;
        if messages.is_empty() {
            return Ok(());
        }

        // Group by (account_id, folder_id)
        let mut grouped: HashMap<(String, String), Vec<u32>> = HashMap::new();
        for m in &messages {
            grouped
                .entry((m.account_id.clone(), m.folder_id.clone()))
                .or_default()
                .push(m.uid);
        }

        for ((account_id, folder_id), uids) in &grouped {
            if let (Some(account), Some(folder)) = (
                self.db.get_account(account_id)?,
                self.db.get_folder(folder_id)?,
            ) {
                let auth = self.resolve_imap_auth(&account).await?;
                let spec = self.db.resolve_account_route_spec(&account)?;
                let (mut session, _) =
                    ImapSession::connect(&self.router, &spec, &account, &auth).await?;
                session.select_folder(&folder.remote_name).await?;
                let res = session.set_flags(uids, seen, flagged).await;
                session.logout().await;
                res?;
            }
        }

        self.db.set_message_flags(message_ids, seen, flagged, None)?;

        for (account_id, folder_id) in grouped.keys() {
            self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                account_id: account_id.clone(),
                folder_id: folder_id.clone(),
            }));
        }

        Ok(())
    }

    /// Marks all unread messages in the requested view (`folder_id`, `unified_inbox`, or `account_id`)
    /// as `\Seen` on both remote IMAP servers (in 200-UID chunks) and local SQLite, returning the
    /// number of messages marked as read.
    pub async fn mark_all_read(
        &self,
        account_id: Option<&str>,
        folder_id: Option<&str>,
        unified_inbox: bool,
    ) -> CoreResult<u32> {
        let unread_ids = self
            .db
            .list_unread_message_ids(account_id, folder_id, unified_inbox)?;
        if unread_ids.is_empty() {
            return Ok(0);
        }

        let messages = self.db.get_messages_by_ids(&unread_ids)?;
        if messages.is_empty() {
            return Ok(0);
        }

        let mut grouped: HashMap<(String, String), Vec<(String, u32)>> = HashMap::new();
        for m in &messages {
            grouped
                .entry((m.account_id.clone(), m.folder_id.clone()))
                .or_default()
                .push((m.id.clone(), m.uid));
        }

        let mut total_marked: u32 = 0;
        for ((acc_id, fid), items) in &grouped {
            if let (Some(account), Some(folder)) =
                (self.db.get_account(acc_id)?, self.db.get_folder(fid)?)
            {
                let uids: Vec<u32> = items.iter().map(|(_, u)| *u).collect();
                let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();

                let auth = self.resolve_imap_auth(&account).await?;
                let spec = self.db.resolve_account_route_spec(&account)?;
                let (mut session, _) =
                    ImapSession::connect(&self.router, &spec, &account, &auth).await?;
                session.select_folder(&folder.remote_name).await?;

                let mut imap_err = None;
                for chunk in uids.chunks(200) {
                    if let Err(err) = session.set_flags(chunk, Some(true), None).await {
                        imap_err = Some(err);
                        break;
                    }
                }
                session.logout().await;
                if let Some(err) = imap_err {
                    return Err(err);
                }

                self.db.set_message_flags(&ids, Some(true), None, None)?;
                total_marked = total_marked.saturating_add(u32::try_from(ids.len()).unwrap_or(0));

                self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                    account_id: acc_id.clone(),
                    folder_id: fid.clone(),
                }));
            }
        }

        Ok(total_marked)
    }

    /// Moves messages to `target_folder_id` on IMAP and removes them from the source
    /// folder in SQLite (triggering target folder refresh), then emits `MailUpdated`.
    pub async fn move_messages(
        &self,
        message_ids: &[String],
        target_folder_id: &str,
    ) -> CoreResult<()> {
        if message_ids.is_empty() {
            return Ok(());
        }
        let target_folder = self
            .db
            .get_folder(target_folder_id)?
            .ok_or_else(|| CoreError::NotFound(format!("目标文件夹不存在: {target_folder_id}")))?;

        let messages = self.db.get_messages_by_ids(message_ids)?;
        if messages.is_empty() {
            return Ok(());
        }

        let mut grouped: HashMap<(String, String), Vec<(String, u32)>> = HashMap::new();
        for m in &messages {
            if m.account_id != target_folder.account_id {
                return Err(CoreError::InvalidInput("不能跨账号移动邮件".into()));
            }
            if m.folder_id == target_folder.id {
                continue;
            }
            grouped
                .entry((m.account_id.clone(), m.folder_id.clone()))
                .or_default()
                .push((m.id.clone(), m.uid));
        }

        let mut moved_ids = Vec::new();
        for ((account_id, folder_id), items) in &grouped {
            let account = self
                .db
                .get_account(account_id)?
                .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;
            let src_folder = self
                .db
                .get_folder(folder_id)?
                .ok_or_else(|| CoreError::NotFound(format!("源文件夹不存在: {folder_id}")))?;
            let uids: Vec<u32> = items.iter().map(|(_, u)| *u).collect();

            let auth = self.resolve_imap_auth(&account).await?;
            let spec = self.db.resolve_account_route_spec(&account)?;
            let (mut session, _) =
                ImapSession::connect(&self.router, &spec, &account, &auth).await?;
            session.select_folder(&src_folder.remote_name).await?;
            let res = session
                .move_messages(&uids, &target_folder.remote_name)
                .await;
            session.logout().await;
            res?;

            for (id, _) in items {
                moved_ids.push(id.clone());
            }
        }

        if !moved_ids.is_empty() {
            self.db.delete_messages_by_ids(&moved_ids)?;
            for (account_id, folder_id) in grouped.keys() {
                self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                    account_id: account_id.clone(),
                    folder_id: folder_id.clone(),
                }));
            }
            self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                account_id: target_folder.account_id,
                folder_id: target_folder.id,
            }));
        }

        Ok(())
    }

    /// Deletes messages: if `permanent == false` and the account has a Trash folder
    /// (and the messages are not already in Trash), moves them to Trash; otherwise
    /// permanently deletes them (`\Deleted` + `EXPUNGE`) and purges them from SQLite.
    pub async fn delete_messages(
        &self,
        message_ids: &[String],
        permanent: bool,
    ) -> CoreResult<()> {
        if message_ids.is_empty() {
            return Ok(());
        }
        let messages = self.db.get_messages_by_ids(message_ids)?;
        if messages.is_empty() {
            return Ok(());
        }

        let mut grouped: HashMap<(String, String), Vec<(String, u32)>> = HashMap::new();
        for m in &messages {
            grouped
                .entry((m.account_id.clone(), m.folder_id.clone()))
                .or_default()
                .push((m.id.clone(), m.uid));
        }

        for ((account_id, folder_id), items) in &grouped {
            let account = self
                .db
                .get_account(account_id)?
                .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;
            let folder = self
                .db
                .get_folder(folder_id)?
                .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {folder_id}")))?;

            if !permanent && folder.role != FolderRole::Trash {
                if let Some(trash) = self.db.get_folder_by_role(account_id, FolderRole::Trash)? {
                    let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
                    self.move_messages(&ids, &trash.id).await?;
                    continue;
                }
            }

            let uids: Vec<u32> = items.iter().map(|(_, u)| *u).collect();
            let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();

            let auth = self.resolve_imap_auth(&account).await?;
            let spec = self.db.resolve_account_route_spec(&account)?;
            let (mut session, _) =
                ImapSession::connect(&self.router, &spec, &account, &auth).await?;
            session.select_folder(&folder.remote_name).await?;
            let res = session.delete_messages(&uids).await;
            session.logout().await;
            res?;

            self.db.delete_messages_by_ids(&ids)?;
            self.emit(CoreEvent::MailUpdated(MailUpdatedEventPayload {
                account_id: account_id.clone(),
                folder_id: folder_id.clone(),
            }));
        }

        Ok(())
    }

    // ========================================================================
    // Send Mail, OAuth Login & Account Connection Testing
    // ========================================================================

    /// Builds an RFC 5322 email, sends it via SMTP through `TransportRouter`,
    /// deletes the linked local draft if present, and best-effort appends a copy
    /// to the remote Sent folder (skipped for Gmail/Outlook which auto-save Sent).
    pub async fn send_mail(&self, input: &SendMailInput) -> CoreResult<()> {
        let account = self
            .db
            .get_account(&input.account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("发件账号不存在: {}", input.account_id)))?;

        let from = EmailAddress {
            name: Some(account.display_name.clone()),
            addr: account.email.clone(),
        };
        let built = build_outgoing_message(&from, input)?;

        let smtp_auth = self.resolve_smtp_auth(&account).await?;
        let spec = self.db.resolve_account_route_spec(&account)?;

        smtp_send_message(
            &self.router,
            &spec,
            &account,
            &smtp_auth,
            &built.from,
            &built.recipients,
            &built.raw,
        )
        .await?;

        if let Some(draft_id) = input.draft_id.as_deref().filter(|s| !s.trim().is_empty()) {
            let _ = self.db.delete_draft(draft_id);
        }

        // Best-effort APPEND to Sent folder for providers that don't auto-save SMTP sends
        if !matches!(
            account.provider,
            crate::models::ProviderKind::Gmail | crate::models::ProviderKind::Outlook
        ) {
            if let Ok(Some(sent_folder)) = self.db.get_folder_by_role(&account.id, FolderRole::Sent)
            {
                if let Ok(imap_auth) = self.resolve_imap_auth(&account).await {
                    if let Ok((mut sess, _)) =
                        ImapSession::connect(&self.router, &spec, &account, &imap_auth).await
                    {
                        if let Err(e) = sess.append_sent(&sent_folder.remote_name, &built.raw).await
                        {
                            warn!(account_id = %account.id, error = %e, "自动保存到已发送文件夹失败（不影响发件）");
                        }
                        sess.logout().await;
                    }
                }
            }
        }

        Ok(())
    }

    /// Runs OAuth2 PKCE login for `account_id`, saves tokens to `KeyringStore`,
    /// reloads its worker, and returns the updated `AccountDto`.
    pub async fn start_oauth_login<F>(
        self: &Arc<Self>,
        account_id: &str,
        open_browser: F,
    ) -> CoreResult<AccountDto>
    where
        F: FnOnce(&str) -> CoreResult<()>,
    {
        let account = self
            .db
            .get_account(account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;
        self.oauth.start_oauth_login(&account, open_browser).await?;
        let updated = self
            .db
            .get_account(account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;
        self.reload_account(account_id).await;
        Ok(updated.to_dto())
    }

    /// Tests both IMAP and SMTP connectivity + authentication through `TransportRouter`
    /// and returns a structured `ConnectionTestResult` with route info & latency.
    pub async fn test_account_connection(&self, account_id: &str) -> CoreResult<ConnectionTestResult> {
        let account = self
            .db
            .get_account(account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("账号不存在: {account_id}")))?;
        let spec = self.db.resolve_account_route_spec(&account)?;

        let imap_auth = match self.resolve_imap_auth(&account).await {
            Ok(a) => a,
            Err(e) => {
                return Ok(error_to_connection_test_result(e, Some(false), None));
            }
        };
        let smtp_auth = match self.resolve_smtp_auth(&account).await {
            Ok(a) => a,
            Err(e) => {
                return Ok(error_to_connection_test_result(e, None, Some(false)));
            }
        };

        let start = Instant::now();
        let imap_res = test_imap_connection(&self.router, &spec, &account, &imap_auth).await;
        let smtp_res = test_smtp_connection(&self.router, &spec, &account, &smtp_auth).await;
        let total_latency = u64::try_from(start.elapsed().as_millis()).unwrap_or(0);

        match (imap_res, smtp_res) {
            (Ok((imap_ms, route)), Ok((smtp_ms, _))) => Ok(ConnectionTestResult {
                ok: true,
                latency_ms: Some(total_latency),
                route: Some(route),
                message: format!(
                    "IMAP ({imap_ms} ms) 与 SMTP ({smtp_ms} ms) 连接与认证测试均通过"
                ),
                imap_ok: Some(true),
                smtp_ok: Some(true),
                untrusted_ssh_host_key: None,
            }),
            (Err(imap_err), Ok((_, route))) => {
                let mut res = error_to_connection_test_result(imap_err, Some(false), Some(true));
                res.route = Some(route);
                res.latency_ms = Some(total_latency);
                res.message = format!("SMTP 正常，但 IMAP 测试失败：{}", res.message);
                Ok(res)
            }
            (Ok((_, route)), Err(smtp_err)) => {
                let mut res = error_to_connection_test_result(smtp_err, Some(true), Some(false));
                res.route = Some(route);
                res.latency_ms = Some(total_latency);
                res.message = format!("IMAP 正常，但 SMTP 测试失败：{}", res.message);
                Ok(res)
            }
            (Err(imap_err), Err(smtp_err)) => {
                // Preserve SSH TOFU prompt if either returned untrusted/mismatch
                if matches!(
                    imap_err,
                    CoreError::SshHostKeyUntrusted { .. } | CoreError::SshHostKeyMismatch { .. }
                ) {
                    return Ok(error_to_connection_test_result(
                        imap_err,
                        Some(false),
                        Some(false),
                    ));
                }
                if matches!(
                    smtp_err,
                    CoreError::SshHostKeyUntrusted { .. } | CoreError::SshHostKeyMismatch { .. }
                ) {
                    return Ok(error_to_connection_test_result(
                        smtp_err,
                        Some(false),
                        Some(false),
                    ));
                }
                Ok(ConnectionTestResult {
                    ok: false,
                    latency_ms: Some(total_latency),
                    route: self.router.get_account_route_status(&account.id),
                    message: format!(
                        "IMAP 失败：{}；SMTP 失败：{}",
                        imap_err.to_user_message(),
                        smtp_err.to_user_message()
                    ),
                    imap_ok: Some(false),
                    smtp_ok: Some(false),
                    untrusted_ssh_host_key: None,
                })
            }
        }
    }

    // ========================================================================
    // Internal Persistence & Credential Resolution Helpers
    // ========================================================================

    async fn resolve_imap_auth(&self, account: &AccountRecord) -> CoreResult<ImapAuth> {
        match account.auth_kind {
            AuthKind::Password => {
                let key = account
                    .secret_ref
                    .clone()
                    .unwrap_or_else(|| account_imap_secret_key(&account.id));
                let secret = self.keyring.get_secret(&key)?.ok_or_else(|| {
                    CoreError::Auth("未找到保存的邮箱密码或授权码，请在账号设置中重新输入".into())
                })?;
                Ok(ImapAuth::Password {
                    username: account.email.clone(),
                    password: secret,
                })
            }
            AuthKind::OAuth2 => {
                let access_token = self.oauth.get_valid_access_token(account).await?;
                Ok(ImapAuth::XOAuth2 {
                    email: account.email.clone(),
                    access_token,
                })
            }
        }
    }

    async fn resolve_smtp_auth(&self, account: &AccountRecord) -> CoreResult<SmtpAuth> {
        match account.auth_kind {
            AuthKind::Password => {
                let key = account
                    .secret_ref
                    .clone()
                    .unwrap_or_else(|| account_imap_secret_key(&account.id));
                let secret = self.keyring.get_secret(&key)?.ok_or_else(|| {
                    CoreError::Auth("未找到保存的邮箱密码或授权码，请在账号设置中重新输入".into())
                })?;
                Ok(SmtpAuth::Password {
                    username: account.email.clone(),
                    password: secret,
                })
            }
            AuthKind::OAuth2 => {
                let access_token = self.oauth.get_valid_access_token(account).await?;
                Ok(SmtpAuth::XOAuth2 {
                    email: account.email.clone(),
                    access_token,
                })
            }
        }
    }

    fn persist_fetched_message(
        &self,
        account: &AccountRecord,
        folder: &FolderDto,
        fetched: &FetchedMessage,
    ) -> CoreResult<ParsedEmail> {
        let parsed = parse_raw_message(&fetched.raw_bytes)?;

        let record = NewMessageRecord {
            id: None,
            account_id: account.id.clone(),
            folder_id: folder.id.clone(),
            uid: fetched.uid,
            message_id_header: parsed.message_id_header.clone(),
            in_reply_to: parsed.in_reply_to.clone(),
            references_header: parsed.references_header.clone(),
            thread_key: parsed.thread_key.clone(),
            subject: parsed.subject.clone(),
            from_name: parsed.from_name.clone(),
            from_addr: parsed.from_addr.clone(),
            to: parsed.to.clone(),
            cc: parsed.cc.clone(),
            bcc: parsed.bcc.clone(),
            reply_to: parsed.reply_to.clone(),
            date_ts: parsed.date_ts,
            snippet: parsed.snippet.clone(),
            body_text: if fetched.is_full_body {
                parsed.body_text.clone()
            } else {
                None
            },
            body_html: if fetched.is_full_body {
                parsed.body_html.clone()
            } else {
                None
            },
            body_fetched: fetched.is_full_body,
            has_attachments: parsed.has_attachments,
            has_inline_images: parsed.has_inline_images,
            has_remote_images: parsed.has_remote_images,
            is_seen: fetched.is_seen,
            is_flagged: fetched.is_flagged,
            is_answered: fetched.is_answered,
            is_draft: fetched.is_draft,
            size_bytes: fetched.size_bytes,
            raw_charset: parsed.raw_charset.clone(),
        };

        let msg_id = self.db.upsert_message(&record)?;
        if fetched.is_full_body && !parsed.attachments.is_empty() {
            self.persist_parsed_attachments(&account.id, &msg_id, &parsed)?;
        }

        Ok(parsed)
    }

    fn persist_parsed_attachments(
        &self,
        account_id: &str,
        message_id: &str,
        parsed: &ParsedEmail,
    ) -> CoreResult<()> {
        let now = Utc::now().timestamp();
        let safe_acc = sanitize_filename(account_id);
        let safe_msg = sanitize_filename(message_id);
        let inline_dir = self.cache_dir.join("inline").join(&safe_acc).join(&safe_msg);

        // Preserve previously downloaded attachment local_path/downloaded_at/id on force_refetch
        let mut existing_by_key: HashMap<(String, String), (String, Option<String>, Option<i64>)> =
            self.db
                .list_attachments_for_message(message_id)
                .unwrap_or_default()
                .into_iter()
                .map(|a| ((a.part_id, a.filename), (a.id, a.local_path, a.downloaded_at)))
                .collect();

        let mut records = Vec::with_capacity(parsed.attachments.len());
        for (idx, att) in parsed.attachments.iter().enumerate() {
            let prev = existing_by_key.remove(&(att.part_id.clone(), att.filename.clone()));
            let preserved_id = prev.as_ref().map(|(id, _, _)| id.clone());
            let mut local_path: Option<String> = None;
            let mut downloaded_at: Option<i64> = None;

            // Cache allowlisted inline CID images on disk so message reading is instant & offline-ready;
            // non-inline attachments are fetched strictly on demand via `download_attachment`.
            if att.disposition == AttachmentDisposition::Inline
                && att.content_id.is_some()
                && is_allowed_inline_image_mime(&att.content_type)
                && !att.data.is_empty()
            {
                if std::fs::create_dir_all(&inline_dir).is_ok() {
                    let safe_name = sanitize_filename(&att.filename);
                    let path = inline_dir.join(format!("{idx}_{safe_name}"));
                    if std::fs::write(&path, &att.data).is_ok() {
                        local_path = Some(path.to_string_lossy().into_owned());
                        downloaded_at = Some(now);
                    }
                }
            } else if let Some((_, Some(prev_path), prev_dl)) = prev {
                if Path::new(&prev_path).is_file() {
                    local_path = Some(prev_path);
                    downloaded_at = prev_dl;
                }
            }

            records.push(NewAttachmentRecord {
                id: preserved_id,
                message_id: message_id.to_string(),
                part_id: att.part_id.clone(),
                filename: att.filename.clone(),
                content_type: att.content_type.clone(),
                content_id: att.content_id.clone(),
                disposition: att.disposition,
                size_bytes: att.size_bytes,
                local_path,
                downloaded_at,
            });
        }

        self.db.replace_message_attachments(message_id, &records)?;
        Ok(())
    }
}

fn error_to_connection_test_result(
    err: CoreError,
    imap_ok: Option<bool>,
    smtp_ok: Option<bool>,
) -> ConnectionTestResult {
    match err {
        CoreError::SshHostKeyUntrusted {
            profile_id,
            host,
            port,
            fingerprint,
        } => ConnectionTestResult {
            ok: false,
            latency_ms: None,
            route: None,
            message: format!("首次连接 SSH 主机 {host}:{port}，请核对并确认主机密钥指纹"),
            imap_ok,
            smtp_ok,
            untrusted_ssh_host_key: Some(SshHostKeyPromptPayload {
                profile_id,
                host,
                port,
                fingerprint,
                expected_fingerprint: None,
            }),
        },
        CoreError::SshHostKeyMismatch {
            profile_id,
            host,
            port,
            expected,
            actual,
        } => ConnectionTestResult {
            ok: false,
            latency_ms: None,
            route: None,
            message: format!("警告：SSH 主机 {host}:{port} 密钥指纹不匹配，已阻止连接"),
            imap_ok,
            smtp_ok,
            untrusted_ssh_host_key: Some(SshHostKeyPromptPayload {
                profile_id,
                host,
                port,
                fingerprint: actual,
                expected_fingerprint: Some(expected),
            }),
        },
        other => ConnectionTestResult {
            ok: false,
            latency_ms: None,
            route: None,
            message: other.to_user_message(),
            imap_ok,
            smtp_ok,
            untrusted_ssh_host_key: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        AccountInput, AccountRouteSpec, EffectiveRouteKind, ProviderKind, RouteMode, TlsMode,
    };
    use crate::secret::InMemoryKeyringStore;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn sync_engine_wires_transport_router_route_changed_events() {
        let db = DbHandle::open_in_memory().expect("db");
        let keyring = Arc::new(InMemoryKeyringStore::new());
        let router = Arc::new(TransportRouter::new(keyring.clone()));
        let dir = tempfile::tempdir().expect("tempdir");

        let engine = SyncEngine::new(db, keyring, router.clone(), dir.path().to_path_buf());
        let mut rx = engine.subscribe();

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().unwrap().port();
        let _accept = tokio::spawn(async move {
            let _ = listener.accept().await;
        });

        let spec = AccountRouteSpec::direct(Some("acc-route-test".into()));
        let (_stream, _info) = router
            .connect_stream(&spec, "127.0.0.1", port)
            .await
            .expect("direct connect");

        let evt = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("event timeout")
            .expect("event recv");
        match evt {
            CoreEvent::RouteChanged(info) => {
                assert_eq!(info.account_id.as_deref(), Some("acc-route-test"));
                assert_eq!(info.effective_kind, EffectiveRouteKind::Direct);
            }
            other => panic!("expected RouteChanged, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn get_message_detail_resolves_cached_cid_png_and_skips_svg() {
        use crate::models::{AccountInput, ProviderKind, RouteMode, TlsMode};

        let db = DbHandle::open_in_memory().expect("db");
        let keyring = Arc::new(InMemoryKeyringStore::new());
        let router = Arc::new(TransportRouter::new(keyring.clone()));
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = SyncEngine::new(db.clone(), keyring, router, dir.path().to_path_buf());

        let acc = db
            .upsert_account(
                &AccountInput {
                    id: Some("acc-cid".into()),
                    provider: ProviderKind::Netease163,
                    display_name: "163".into(),
                    email: "u@163.com".into(),
                    imap_host: "imap.163.com".into(),
                    imap_port: 993,
                    imap_tls: TlsMode::ImplicitTls,
                    smtp_host: "smtp.163.com".into(),
                    smtp_port: 465,
                    smtp_tls: TlsMode::ImplicitTls,
                    auth_kind: AuthKind::Password,
                    requires_imap_id: Some(true),
                    oauth_client_id: None,
                    oauth_tenant: None,
                    password: None,
                    route_mode: RouteMode::Direct,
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
            .expect("acc");

        let folder = db
            .upsert_folder(&FolderDto {
                id: "fld-1".into(),
                account_id: acc.id.clone(),
                remote_name: "INBOX".into(),
                display_name: "收件箱".into(),
                role: FolderRole::Inbox,
                delimiter: "/".into(),
                selectable: true,
                unread_count: 1,
                total_count: 1,
                sort_order: 0,
            })
            .expect("folder");

        let msg_id = db
            .upsert_message(&NewMessageRecord {
                id: Some("msg-1".into()),
                account_id: acc.id.clone(),
                folder_id: folder.id.clone(),
                uid: 42,
                message_id_header: Some("<m42@163.com>".into()),
                in_reply_to: None,
                references_header: None,
                thread_key: Some("<m42@163.com>".into()),
                subject: "Inline CID Test".into(),
                from_name: Some("测试".into()),
                from_addr: "sender@163.com".into(),
                to: vec![],
                cc: vec![],
                bcc: vec![],
                reply_to: vec![],
                date_ts: 1_700_000_000,
                snippet: "hello".into(),
                body_text: Some("hello".into()),
                body_html: Some("<img src=\"cid:okpng\"/><img src=\"cid:badsvg\"/>".into()),
                body_fetched: true,
                has_attachments: false,
                has_inline_images: true,
                has_remote_images: false,
                is_seen: false,
                is_flagged: false,
                is_answered: false,
                is_draft: false,
                size_bytes: 512,
                raw_charset: Some("utf-8".into()),
            })
            .expect("msg");

        let png_path = dir.path().join("ok.png");
        let svg_path = dir.path().join("bad.svg");
        std::fs::write(&png_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
        std::fs::write(&svg_path, b"<svg><script>alert(1)</script></svg>").unwrap();

        db.replace_message_attachments(
            &msg_id,
            &[
                NewAttachmentRecord {
                    id: None,
                    message_id: msg_id.clone(),
                    part_id: "2".into(),
                    filename: "ok.png".into(),
                    content_type: "image/png".into(),
                    content_id: Some("okpng".into()),
                    disposition: AttachmentDisposition::Inline,
                    size_bytes: 8,
                    local_path: Some(png_path.to_string_lossy().into_owned()),
                    downloaded_at: Some(1_700_000_000),
                },
                NewAttachmentRecord {
                    id: None,
                    message_id: msg_id.clone(),
                    part_id: "3".into(),
                    filename: "bad.svg".into(),
                    content_type: "image/svg+xml".into(),
                    content_id: Some("badsvg".into()),
                    disposition: AttachmentDisposition::Inline,
                    size_bytes: 36,
                    local_path: Some(svg_path.to_string_lossy().into_owned()),
                    downloaded_at: Some(1_700_000_000),
                },
            ],
        )
        .expect("atts");

        let detail = engine
            .get_message_detail(&msg_id, false)
            .await
            .expect("detail");
        assert_eq!(detail.inline_images.len(), 1);
        assert_eq!(detail.inline_images[0].cid, "okpng");
        assert!(detail.inline_images[0]
            .data_url
            .starts_with("data:image/png;base64,"));
    }

    #[tokio::test]
    async fn persist_parsed_attachments_preserves_downloaded_local_path_on_refetch() {
        use crate::mime::ParsedAttachment;
        use crate::models::{AccountInput, ProviderKind, RouteMode, TlsMode};

        let db = DbHandle::open_in_memory().expect("db");
        let keyring = Arc::new(InMemoryKeyringStore::new());
        let router = Arc::new(TransportRouter::new(keyring.clone()));
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = SyncEngine::new(db.clone(), keyring, router, dir.path().to_path_buf());

        let acc = db
            .upsert_account(
                &AccountInput {
                    id: Some("acc-att".into()),
                    provider: ProviderKind::Netease163,
                    display_name: "163".into(),
                    email: "att@163.com".into(),
                    imap_host: "imap.163.com".into(),
                    imap_port: 993,
                    imap_tls: TlsMode::ImplicitTls,
                    smtp_host: "smtp.163.com".into(),
                    smtp_port: 465,
                    smtp_tls: TlsMode::ImplicitTls,
                    auth_kind: AuthKind::Password,
                    requires_imap_id: Some(true),
                    oauth_client_id: None,
                    oauth_tenant: None,
                    password: None,
                    route_mode: RouteMode::Direct,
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
            .expect("acc");

        let folder = db
            .upsert_folder(&FolderDto {
                id: "fld-att".into(),
                account_id: acc.id.clone(),
                remote_name: "INBOX".into(),
                display_name: "收件箱".into(),
                role: FolderRole::Inbox,
                delimiter: "/".into(),
                selectable: true,
                unread_count: 1,
                total_count: 1,
                sort_order: 0,
            })
            .expect("folder");

        let msg_id = db
            .upsert_message(&NewMessageRecord {
                id: Some("msg-att".into()),
                account_id: acc.id.clone(),
                folder_id: folder.id.clone(),
                uid: 99,
                message_id_header: Some("<m99@163.com>".into()),
                in_reply_to: None,
                references_header: None,
                thread_key: Some("<m99@163.com>".into()),
                subject: "Attachment Preserve Test".into(),
                from_name: None,
                from_addr: "sender@163.com".into(),
                to: vec![],
                cc: vec![],
                bcc: vec![],
                reply_to: vec![],
                date_ts: 1_700_000_000,
                snippet: "hi".into(),
                body_text: Some("hi".into()),
                body_html: None,
                body_fetched: true,
                has_attachments: true,
                has_inline_images: false,
                has_remote_images: false,
                is_seen: false,
                is_flagged: false,
                is_answered: false,
                is_draft: false,
                size_bytes: 1024,
                raw_charset: Some("utf-8".into()),
            })
            .expect("msg");

        let cached_pdf = dir.path().join("report.pdf");
        std::fs::write(&cached_pdf, b"%PDF-1.7 test").unwrap();
        let cached_pdf_str = cached_pdf.to_string_lossy().into_owned();

        let initial = db
            .replace_message_attachments(
                &msg_id,
                &[NewAttachmentRecord {
                    id: Some("att-uuid-1".into()),
                    message_id: msg_id.clone(),
                    part_id: "2".into(),
                    filename: "report.pdf".into(),
                    content_type: "application/pdf".into(),
                    content_id: None,
                    disposition: AttachmentDisposition::Attachment,
                    size_bytes: 13,
                    local_path: Some(cached_pdf_str.clone()),
                    downloaded_at: Some(1_700_000_555),
                }],
            )
            .expect("initial");
        assert_eq!(initial.len(), 1);

        let parsed = ParsedEmail {
            message_id_header: Some("<m99@163.com>".into()),
            in_reply_to: None,
            references_header: None,
            thread_key: Some("<m99@163.com>".into()),
            subject: "Attachment Preserve Test".into(),
            from_name: None,
            from_addr: "sender@163.com".into(),
            to: vec![],
            cc: vec![],
            bcc: vec![],
            reply_to: vec![],
            date_ts: 1_700_000_000,
            snippet: "hi".into(),
            body_text: Some("hi".into()),
            body_html: None,
            raw_charset: Some("utf-8".into()),
            has_attachments: true,
            has_inline_images: false,
            has_remote_images: false,
            inline_images: vec![],
            attachments: vec![ParsedAttachment {
                part_id: "2".into(),
                filename: "report.pdf".into(),
                content_type: "application/pdf".into(),
                content_id: None,
                disposition: AttachmentDisposition::Attachment,
                size_bytes: 13,
                data: b"%PDF-1.7 test".to_vec(),
            }],
        };

        engine
            .persist_parsed_attachments(&acc.id, &msg_id, &parsed)
            .expect("re-persist");

        let after = db.list_attachments_for_message(&msg_id).expect("list");
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, "att-uuid-1");
        assert_eq!(after[0].local_path.as_deref(), Some(cached_pdf_str.as_str()));
        assert_eq!(after[0].downloaded_at, Some(1_700_000_555));
    }

    #[tokio::test]
    async fn reload_account_and_shutdown_do_not_deadlock_on_running_worker() {
        let db = DbHandle::open_in_memory().expect("db");
        let keyring: Arc<dyn KeyringStore> = Arc::new(InMemoryKeyringStore::new());
        let router = Arc::new(TransportRouter::new(keyring.clone()));
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = Arc::new(SyncEngine::new(
            db.clone(),
            keyring,
            router,
            dir.path().to_path_buf(),
        ));

        let acc = db
            .upsert_account(
                &AccountInput {
                    id: None,
                    provider: ProviderKind::Netease163,
                    display_name: "Reload Test".into(),
                    email: "reload@163.com".into(),
                    imap_host: "127.0.0.1".into(),
                    imap_port: 1,
                    imap_tls: TlsMode::ImplicitTls,
                    smtp_host: "127.0.0.1".into(),
                    smtp_port: 1,
                    smtp_tls: TlsMode::ImplicitTls,
                    auth_kind: AuthKind::Password,
                    password: None,
                    requires_imap_id: Some(true),
                    oauth_client_id: None,
                    oauth_tenant: None,
                    route_mode: RouteMode::Direct,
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

        engine.start().await.expect("start");
        tokio::time::timeout(Duration::from_secs(3), engine.reload_account(&acc.id))
            .await
            .expect("reload_account must not deadlock");
        tokio::time::timeout(Duration::from_secs(3), engine.shutdown())
            .await
            .expect("shutdown must not deadlock");
    }
}
