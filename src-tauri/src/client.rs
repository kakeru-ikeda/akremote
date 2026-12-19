use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures_util::StreamExt;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::model::{now_ms, DeviceInfo, Snapshot};
use crate::Core;

/// Resolve which device to talk to right now:
/// explicit selection (refreshed from mDNS when possible) > manual entry >
/// the single discovered device, if any.
pub async fn resolve_target(core: &Core) -> Option<DeviceInfo> {
    let (device_id, saved) = {
        let store = core.config.read().await;
        (store.config.device_id.clone(), store.config.device.clone())
    };
    let devices = core.devices.read().await.clone();

    if let Some(id) = &device_id {
        if id != "manual" {
            if let Some(d) = devices.iter().find(|d| &d.id == id) {
                return Some(d.clone());
            }
            // Selected device not (yet) discovered: fall through to the saved
            // record so a restart still tries the last known address.
            if let Some(s) = &saved {
                if &s.id == id {
                    return Some(s.clone());
                }
            }
            return None;
        }
    }
    if let Some(s) = &saved {
        return Some(s.clone());
    }
    devices.into_iter().next()
}

async fn set_snapshot(app: &AppHandle, core: &Arc<Core>, snap: Snapshot) {
    *core.snapshot.write().await = snap.clone();
    let _ = app.emit("akr://status", &snap);
    crate::sync_tray(app, &snap);
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Connection manager: keeps one SSE subscription alive against the selected
/// device, re-fetching /api/status on (re)connect, with backoff. Runs for the
/// life of the app; all state flows into the snapshot + `akr://status` events.
pub async fn run_client(app: AppHandle, core: Arc<Core>) {
    let http = http_client();
    let mut backoff = Duration::from_secs(2);

    loop {
        let target = resolve_target(&core).await;
        let Some(device) = target else {
            let mut snap = Snapshot::default();
            snap.received_at_ms = now_ms();
            set_snapshot(&app, &core, snap).await;
            tokio::select! {
                _ = core.reconnect_notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
            continue;
        };

        match run_session(&app, &core, &http, &device).await {
            Ok(()) => {
                backoff = Duration::from_secs(2);
            }
            Err(e) => {
                eprintln!("[akremote] session with {} ended: {e}", device.name);
            }
        }

        let mut snap = Snapshot::default();
        snap.device_name = Some(device.name.clone());
        snap.received_at_ms = now_ms();
        set_snapshot(&app, &core, snap).await;

        tokio::select! {
            _ = core.reconnect_notify.notified() => { backoff = Duration::from_secs(2); }
            _ = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

async fn run_session(
    app: &AppHandle,
    core: &Arc<Core>,
    http: &reqwest::Client,
    device: &DeviceInfo,
) -> Result<(), String> {
    let token = core.config.read().await.config.token.clone();
    let base = device.base_url();
    let mut art_key = String::new();
    let mut art_url: Option<String> = None;

    // 1. Initial status fetch (also validates the token early).
    let status = fetch_status(http, &base, &token).await?;
    apply_status(app, core, http, device, &token, status, &mut art_key, &mut art_url).await;

    // 2. SSE subscription.
    let resp = http
        .get(format!("{base}/api/events"))
        .header("X-AKRemote-Token", &token)
        .send()
        .await
        .map_err(|e| format!("events connect: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("events HTTP {}", resp.status()));
    }

    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("events stream: {e}"))?;
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(idx) = buf.find("\n\n") {
            let frame: String = buf.drain(..=idx + 1).collect();
            for line in frame.lines() {
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data.is_empty() {
                    continue;
                }
                if let Ok(status) = serde_json::from_str::<Value>(data) {
                    apply_status(app, core, http, device, &token, status, &mut art_key, &mut art_url)
                        .await;
                }
            }
        }
    }
    Err("events stream closed".to_string())
}

async fn fetch_status(
    http: &reqwest::Client,
    base: &str,
    token: &str,
) -> Result<Value, String> {
    let resp = http
        .get(format!("{base}/api/status"))
        .header("X-AKRemote-Token", token)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|e| format!("status fetch: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("status HTTP {}", resp.status()));
    }
    resp.json::<Value>()
        .await
        .map_err(|e| format!("status json: {e}"))
}

#[allow(clippy::too_many_arguments)]
async fn apply_status(
    app: &AppHandle,
    core: &Arc<Core>,
    http: &reqwest::Client,
    device: &DeviceInfo,
    token: &str,
    status: Value,
    art_key: &mut String,
    art_url: &mut Option<String>,
) {
    // Refresh artwork when the track identity changes.
    let key = format!(
        "{}|{}|{}",
        status.get("title").and_then(Value::as_str).unwrap_or(""),
        status.get("artist").and_then(Value::as_str).unwrap_or(""),
        status.get("album").and_then(Value::as_str).unwrap_or(""),
    );
    if key != *art_key {
        *art_key = key;
        *art_url = fetch_art(http, &device.base_url(), token).await;
    }

    let snap = Snapshot {
        connected: true,
        device_name: Some(device.name.clone()),
        status: Some(status),
        art_data_url: art_url.clone(),
        received_at_ms: now_ms(),
    };
    set_snapshot(app, core, snap).await;
}

async fn fetch_art(http: &reqwest::Client, base: &str, token: &str) -> Option<String> {
    let resp = http
        .get(format!("{base}/api/art"))
        .header("X-AKRemote-Token", token)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    let bytes = resp.bytes().await.ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

/// Fire one control command at the currently targeted device.
/// `extra` fields are merged into the JSON body next to `action`.
pub async fn send_control(
    core: &Core,
    action: &str,
    extra: Option<Value>,
) -> Result<(), String> {
    // "toggle" resolves against the last known state.
    let action_owned;
    let mut action = action;
    if action == "toggle" {
        let snap = core.snapshot.read().await;
        let playing = snap
            .status
            .as_ref()
            .map(crate::model::status_is_playing)
            .unwrap_or(false);
        action_owned = if playing { "pause" } else { "play" }.to_string();
        action = &action_owned;
    }

    let device = resolve_target(core)
        .await
        .ok_or_else(|| "接続先がありません".to_string())?;
    let token = core.config.read().await.config.token.clone();

    let mut body = json!({ "action": action });
    if let (Some(obj), Some(extra_obj)) = (body.as_object_mut(), extra.and_then(|v| match v {
        Value::Object(m) => Some(m),
        _ => None,
    })) {
        for (k, v) in extra_obj {
            obj.insert(k, v);
        }
    }

    let http = http_client();
    let resp = http
        .post(format!("{}/api/control", device.base_url()))
        .header("X-AKRemote-Token", &token)
        .json(&body)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|e| format!("control send: {e}"))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("control HTTP {}", resp.status()))
    }
}
