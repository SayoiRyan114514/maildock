use tauri::State;

use crate::state::AppState;

#[tauri::command]
pub async fn trigger_sync(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<(), String> {
    state.sync_engine.trigger_sync(account_id).await;
    Ok(())
}
