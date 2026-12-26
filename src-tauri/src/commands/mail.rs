use maildock_core::models::{
    AccountRouteSpec, MessageDetailDto, PagedMessages, RouteMode, SearchQuery,
};
use maildock_core::translate::{translate_email, TranslateEmailResult};
use tauri::{AppHandle, State};

use crate::commands::map_core_err;
use crate::ipc::{IpcFolderDto, IpcSearchQuery, IpcUnreadSummaryDto};
use crate::state::AppState;
use crate::tray;

#[tauri::command]
pub async fn list_folders(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<Vec<IpcFolderDto>, String> {
    let folders = state.db.list_folders(&account_id).map_err(map_core_err)?;
    let mut out = Vec::with_capacity(folders.len());
    for folder in folders {
        let has_more_older = state
            .db
            .get_sync_state(&folder.id)
            .ok()
            .flatten()
            .map(|s| s.has_more_older)
            .unwrap_or(false);
        out.push(IpcFolderDto::from_core(folder, has_more_older));
    }
    Ok(out)
}

#[tauri::command]
pub async fn list_messages(
    state: State<'_, AppState>,
    query: IpcSearchQuery,
) -> Result<PagedMessages, String> {
    let core_query: SearchQuery = query.into();
    state
        .db
        .search_messages(&core_query)
        .map_err(map_core_err)
}

#[tauri::command]
pub async fn get_message_detail(
    state: State<'_, AppState>,
    message_id: String,
    force_refetch: bool,
) -> Result<MessageDetailDto, String> {
    state
        .sync_engine
        .get_message_detail(&message_id, force_refetch)
        .await
        .map_err(map_core_err)
}

#[tauri::command]
pub async fn translate_message(
    state: State<'_, AppState>,
    message_id: String,
    target_lang: String,
) -> Result<TranslateEmailResult, String> {
    let detail = state
        .sync_engine
        .get_message_detail(&message_id, false)
        .await
        .map_err(map_core_err)?;

    let primary = state
        .db
        .get_default_primary_profile()
        .map_err(map_core_err)?;
    let fallback = state
        .db
        .get_default_fallback_profile()
        .map_err(map_core_err)?;

    let route_spec = if primary.is_some() || fallback.is_some() {
        AccountRouteSpec {
            account_id: None,
            route_mode: RouteMode::AutoOverseas,
            primary_profile: primary,
            fallback_profile: fallback,
        }
    } else {
        AccountRouteSpec::direct(None)
    };

    translate_email(&state.router, &route_spec, &detail, &target_lang)
        .await
        .map_err(map_core_err)
}

#[tauri::command]
pub async fn load_older_messages(
    state: State<'_, AppState>,
    folder_id: String,
    batch_size: Option<u32>,
) -> Result<u32, String> {
    state
        .sync_engine
        .load_older_messages(&folder_id, batch_size)
        .await
        .map_err(map_core_err)
}

#[tauri::command]
pub async fn set_message_flags(
    app: AppHandle,
    state: State<'_, AppState>,
    message_ids: Vec<String>,
    seen: Option<bool>,
    flagged: Option<bool>,
) -> Result<(), String> {
    state
        .sync_engine
        .set_message_flags(&message_ids, seen, flagged)
        .await
        .map_err(map_core_err)?;
    tray::refresh_tray_tooltip_from_db(&app);
    Ok(())
}

#[tauri::command]
pub async fn mark_all_read(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: Option<String>,
    folder_id: Option<String>,
    unified_inbox: bool,
) -> Result<u32, String> {
    let marked = state
        .sync_engine
        .mark_all_read(
            account_id.as_deref(),
            folder_id.as_deref(),
            unified_inbox,
        )
        .await
        .map_err(map_core_err)?;
    tray::refresh_tray_tooltip_from_db(&app);
    Ok(marked)
}

#[tauri::command]
pub async fn move_messages(
    app: AppHandle,
    state: State<'_, AppState>,
    message_ids: Vec<String>,
    target_folder_id: String,
) -> Result<(), String> {
    state
        .sync_engine
        .move_messages(&message_ids, &target_folder_id)
        .await
        .map_err(map_core_err)?;
    tray::refresh_tray_tooltip_from_db(&app);
    Ok(())
}

#[tauri::command]
pub async fn delete_messages(
    app: AppHandle,
    state: State<'_, AppState>,
    message_ids: Vec<String>,
    permanent: bool,
) -> Result<(), String> {
    state
        .sync_engine
        .delete_messages(&message_ids, permanent)
        .await
        .map_err(map_core_err)?;
    tray::refresh_tray_tooltip_from_db(&app);
    Ok(())
}

#[tauri::command]
pub async fn download_attachment(
    state: State<'_, AppState>,
    attachment_id: String,
) -> Result<String, String> {
    state
        .sync_engine
        .download_attachment(&attachment_id, Some(&state.cache_dir))
        .await
        .map_err(map_core_err)
}

#[tauri::command]
pub async fn get_unread_summary(
    state: State<'_, AppState>,
) -> Result<IpcUnreadSummaryDto, String> {
    let summary = state.db.get_unread_summary().map_err(map_core_err)?;
    Ok(IpcUnreadSummaryDto::from(summary))
}
