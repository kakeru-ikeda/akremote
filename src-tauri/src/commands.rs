use std::sync::Arc;

use serde_json::Value;
use tauri::{AppHandle, State};

use crate::config::Config;
use crate::model::{DeviceInfo, Snapshot};
use crate::Core;

#[tauri::command]
pub async fn get_snapshot(state: State<'_, Arc<Core>>) -> Result<Snapshot, String> {
    Ok(state.snapshot.read().await.clone())
}

#[tauri::command]
pub async fn get_devices(state: State<'_, Arc<Core>>) -> Result<Vec<DeviceInfo>, String> {
    Ok(state.devices.read().await.clone())
}

#[tauri::command]
pub async fn get_config(state: State<'_, Arc<Core>>) -> Result<Config, String> {
    Ok(state.config.read().await.config.clone())
}

#[tauri::command]
pub async fn save_config(
    state: State<'_, Arc<Core>>,
    config: Config,
) -> Result<(), String> {
    let saved = {
        let mut store = state.config.write().await;
        store.config = config;
        store.save()
    };
    state.notify_changed();
    saved.map_err(|e| e.to_string())
}

/// "Search again": retry immediately instead of waiting out the backoff.
#[tauri::command]
pub fn reconnect(state: State<'_, Arc<Core>>) {
    state.notify_changed();
}

/// action: play|pause|toggle|next|prev|seek|shuffle|repeat|setVolume|setDar|jumpToIndex
/// extra: JSON object merged into the request body (e.g. {"value": 120}).
#[tauri::command]
pub async fn control(
    state: State<'_, Arc<Core>>,
    action: String,
    extra: Option<Value>,
) -> Result<(), String> {
    crate::client::send_control(&state, &action, extra).await
}

#[tauri::command]
pub fn open_popover(app: AppHandle) -> Result<(), String> {
    crate::show_popover(&app);
    Ok(())
}

#[tauri::command]
pub fn hide_popover(app: AppHandle) -> Result<(), String> {
    crate::hide_popover(&app);
    Ok(())
}

#[tauri::command]
pub fn open_settings(app: AppHandle) -> Result<(), String> {
    crate::show_settings(&app);
    Ok(())
}

#[tauri::command]
pub fn hide_current_window(window: tauri::WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}
