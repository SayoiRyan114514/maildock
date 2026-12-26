use serde::{Deserialize, Serialize};

use crate::models::{
    ActiveRouteInfo, AuthExpiredEventPayload, MailNewEventPayload, MailUpdatedEventPayload,
    SshHostKeyPromptPayload, SyncStatusEventPayload,
};

/// Core broadcast events emitted by `SyncEngine` and bridged to Tauri IPC / Windows
/// desktop notifications in WP3 (§6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload", rename_all = "camelCase")]
pub enum CoreEvent {
    NewMail(MailNewEventPayload),
    MailUpdated(MailUpdatedEventPayload),
    SyncStatus(SyncStatusEventPayload),
    RouteChanged(ActiveRouteInfo),
    AuthExpired(AuthExpiredEventPayload),
    SshHostKeyPrompt(SshHostKeyPromptPayload),
}
