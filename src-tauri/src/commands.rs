use std::sync::Arc;

use serde_json::Value;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;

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

/// Save settings from the UI. `autostart` belongs to `set_autostart` and the
/// incoming value is ignored.
#[tauri::command]
pub async fn save_config(
    state: State<'_, Arc<Core>>,
    config: Config,
) -> Result<(), String> {
    let saved = {
        let mut store = state.config.write().await;
        let mut config = config;
        config.autostart = store.config.autostart;
        store.config = config;
        let saved = store.save();
        // A successful write replaces an unreadable file with a good one.
        store.persist_blocked &= saved.is_err();
        saved
    };
    state.notify_changed();
    saved.map_err(|e| e.to_string())
}

/// Exchange the 6-digit code for a token, then save it with the device and
/// connect. Errors are the fixed codes of `client::request_pairing`.
#[tauri::command]
pub async fn pair_device(
    state: State<'_, Arc<Core>>,
    device: DeviceInfo,
    code: String,
) -> Result<(), String> {
    let name = client_name();
    let token = crate::client::request_pairing(&state.http, &device, &code, &name).await?;
    let saved = {
        let mut store = state.config.write().await;
        store.config = Config {
            token,
            device_id: Some(device.id.clone()),
            device: Some(device),
            autostart: store.config.autostart,
        };
        let saved = store.save();
        store.persist_blocked &= saved.is_err();
        saved
    };
    state.notify_changed();
    saved.map_err(|e| {
        eprintln!("[akremote] saving the paired config failed: {e}");
        "save_failed".to_string()
    })
}

/// This machine's hostname, shown in the player's list of paired clients.
fn client_name() -> String {
    // COMPUTERNAME first: on Windows it avoids spawning a console process.
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| {
            let out = std::process::Command::new("hostname").output().ok()?;
            String::from_utf8(out.stdout).ok()
        })
        .map(|n| {
            let n = n.trim();
            n.strip_suffix(".local").unwrap_or(n).chars().take(64).collect::<String>()
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "AKRemote".to_string())
}

/// "Search again": retry immediately instead of waiting out the backoff.
#[tauri::command]
pub fn reconnect(state: State<'_, Arc<Core>>) {
    state.notify_changed();
}

/// action: play|pause|toggle|next|prev|seek|shuffle|repeat|setVolume|jumpToIndex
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
    crate::open_now_playing(&app);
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

#[tauri::command]
pub async fn get_update_state(
    state: State<'_, Arc<Core>>,
) -> Result<crate::updater::UpdateState, String> {
    Ok(state.update.snapshot().await)
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, Arc<Core>>,
) -> Result<(), String> {
    crate::updater::install_update(&app, &state).await
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_autostart(
    app: AppHandle,
    state: State<'_, Arc<Core>>,
    enabled: bool,
) -> Result<bool, String> {
    let autolaunch = app.autolaunch();
    let res = if enabled {
        autolaunch.enable()
    } else {
        autolaunch.disable()
    };
    if let Err(e) = res {
        eprintln!("[akremote] set_autostart: {e}");
        return Err(e.to_string());
    }

    let saved = {
        let mut store = state.config.write().await;
        if store.persist_blocked {
            eprintln!("[akremote] autostart: config.json unreadable, not saving preference");
            Ok(())
        } else {
            store.config.autostart = Some(enabled);
            store.save()
        }
    };
    if let Err(e) = saved {
        eprintln!("[akremote] autostart: saving preference failed: {e}");
        return Err("save_failed".to_string());
    }

    Ok(autolaunch.is_enabled().unwrap_or(enabled))
}
