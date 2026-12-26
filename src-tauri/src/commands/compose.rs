use maildock_core::models::{DraftDto, SendMailInput};
use tauri::State;

use crate::commands::map_core_err;
use crate::ipc::{IpcDraftDto, IpcSendMailInput};
use crate::state::AppState;

#[tauri::command]
pub async fn send_mail(
    state: State<'_, AppState>,
    input: IpcSendMailInput,
) -> Result<(), String> {
    let core_input: SendMailInput = input.into();
    state
        .sync_engine
        .send_mail(&core_input)
        .await
        .map_err(map_core_err)
}

#[tauri::command]
pub async fn list_drafts(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<IpcDraftDto>, String> {
    let drafts = state
        .db
        .list_drafts(account_id.as_deref())
        .map_err(map_core_err)?;
    Ok(drafts.into_iter().map(IpcDraftDto::from).collect())
}

#[tauri::command]
pub async fn save_draft(
    state: State<'_, AppState>,
    draft: IpcDraftDto,
) -> Result<IpcDraftDto, String> {
    let core_draft: DraftDto = draft.into();
    let saved = state.db.save_draft(&core_draft).map_err(map_core_err)?;
    Ok(IpcDraftDto::from(saved))
}

#[tauri::command]
pub async fn delete_draft(
    state: State<'_, AppState>,
    draft_id: String,
) -> Result<(), String> {
    state.db.delete_draft(&draft_id).map_err(map_core_err)?;
    Ok(())
}
