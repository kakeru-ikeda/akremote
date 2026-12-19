use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures_util::StreamExt;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter};
use tokio::sync::watch;
use tokio::time::{sleep, Instant};

use crate::model::{now_ms, DeviceInfo, Snapshot};
use crate::sse::SseDecoder;
use crate::Core;

const TOKEN_HEADER: &str = "X-AKRemote-Token";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
/// The server sends a heartbeat every 15 s; silence beyond this means the
/// link is dead (Wi-Fi drop without FIN/RST).
const SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(40);
/// Volume / DAR / battery changes made on the device are not pushed over SSE.
const POLL_INTERVAL: Duration = Duration::from_secs(10);
/// Give the player a moment to apply a command before re-reading status.
const CONTROL_SETTLE: Duration = Duration::from_millis(500);
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;

/// The device and token of the currently live session. Controls only ever go here.
#[derive(Clone)]
pub struct Target {
    pub device: DeviceInfo,
    pub token: String,
}

/// Resolve which device to talk to right now:
/// explicit selection (refreshed from mDNS when possible) > manual entry >
/// the single discovered device, if exactly one.
pub async fn resolve_target(core: &Core) -> Option<DeviceInfo> {
    let (device_id, saved) = {
        let store = core.config.read().await;
        (store.config.device_id.clone(), store.config.device.clone())
    };
    let devices = core.devices.read().await;

    if let Some(id) = device_id.as_deref().filter(|id| *id != "manual") {
        // Selected device not (yet) discovered: fall back to the saved record
        // so a restart still tries the last known address.
        return devices
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .or_else(|| saved.filter(|s| s.id == id));
    }
    if saved.is_some() {
        return saved;
    }
    match devices.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

async fn set_snapshot(app: &AppHandle, core: &Arc<Core>, snap: Snapshot) {
    *core.snapshot.write().await = snap.clone();
    let _ = app.emit("akr://status", &snap);
    crate::sync_tray(app, &snap);
}

async fn set_disconnected(
    app: &AppHandle,
    core: &Arc<Core>,
    device: Option<&DeviceInfo>,
    error: Option<String>,
) {
    *core.target.write().await = None;
    let snap = Snapshot {
        device_name: device.map(|d| d.name.clone()),
        error,
        received_at_ms: now_ms(),
        ..Snapshot::default()
    };
    set_snapshot(app, core, snap).await;
}

/// LAN only: never go through a system proxy, and never follow a redirect
/// (that would replay the pairing token to another host).
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("HTTP client")
}

/// Completes once the configuration / discovery state points somewhere else
/// than the running session.
async fn target_changed(core: &Core, changed: &mut watch::Receiver<u64>, current: &Target) {
    loop {
        if changed.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
        let (token, auto) = {
            let store = core.config.read().await;
            let c = &store.config;
            (c.token.clone(), c.device.is_none() && c.device_id.is_none())
        };
        if token != current.token {
            return;
        }
        match resolve_target(core).await {
            Some(d) if d.same_endpoint(&current.device) => {}
            // Auto mode: a second device appearing must not drop a live session.
            None if auto && core.devices.read().await.contains(&current.device) => {}
            _ => return,
        }
    }
}

/// Connection manager: keeps exactly one SSE subscription alive against the
/// selected device, re-fetching /api/status on (re)connect, with backoff. Runs
/// for the life of the app; all state flows into the snapshot + `akr://status`.
pub async fn run_client(app: AppHandle, core: Arc<Core>) {
    const MIN_BACKOFF: Duration = Duration::from_secs(2);
    let mut backoff = MIN_BACKOFF;
    let mut changed = core.changed.subscribe();

    loop {
        // Mark as seen *before* reading, so a later change is never lost.
        changed.borrow_and_update();
        let Some(device) = resolve_target(&core).await else {
            set_disconnected(&app, &core, None, None).await;
            let _ = changed.changed().await;
            continue;
        };
        let target = Target {
            device,
            token: core.config.read().await.config.token.clone(),
        };

        let mut connected = false;
        let error = tokio::select! {
            e = run_session(&app, &core, &target, &mut connected) => e,
            _ = target_changed(&core, &mut changed, &target) => {
                backoff = MIN_BACKOFF;
                set_disconnected(&app, &core, None, None).await;
                continue;
            }
        };
        eprintln!("[akremote] session with {} ended: {error}", target.device.name);
        if connected {
            backoff = MIN_BACKOFF;
        }
        set_disconnected(&app, &core, Some(&target.device), Some(error)).await;

        tokio::select! {
            _ = changed.changed() => backoff = MIN_BACKOFF,
            _ = sleep(backoff) => backoff = (backoff * 2).min(Duration::from_secs(30)),
        }
    }
}

/// Per-session memory used to build snapshots from raw status documents.
#[derive(Default)]
struct SessionState {
    art_key: Option<String>,
    art_url: Option<String>,
    position_key: String,
    position_at_ms: i64,
}

/// One connection lifetime. Always ends with the reason it ended.
async fn run_session(
    app: &AppHandle,
    core: &Arc<Core>,
    target: &Target,
    connected: &mut bool,
) -> String {
    match session(app, core, target, connected).await {
        Ok(never) => match never {},
        Err(e) => e,
    }
}

async fn session(
    app: &AppHandle,
    core: &Arc<Core>,
    target: &Target,
    connected: &mut bool,
) -> Result<std::convert::Infallible, String> {
    let http = &core.http;
    let base = target.device.base_url();
    let mut state = SessionState::default();

    // 1. Initial status fetch (also validates the token early).
    let status = fetch_status(http, &base, &target.token).await?;

    // 2. SSE subscription. No overall timeout: the stream is long-lived.
    let request = http
        .get(format!("{base}/api/events"))
        .header(TOKEN_HEADER, &target.token)
        .send();
    let resp = tokio::time::timeout(REQUEST_TIMEOUT, request)
        .await
        .map_err(|_| "events connect: timeout".to_string())?
        .map_err(|e| format!("events connect: {e}"))?;
    if !resp.status().is_success() {
        return Err(http_error("events", resp.status()));
    }

    *core.target.write().await = Some(target.clone());
    *connected = true;
    apply_status(app, core, target, status, &mut state).await;

    let mut stream = resp.bytes_stream();
    let mut decoder = SseDecoder::default();
    let idle = sleep(SSE_IDLE_TIMEOUT);
    tokio::pin!(idle);
    let mut poll = tokio::time::interval_at(Instant::now() + POLL_INTERVAL, POLL_INTERVAL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            chunk = stream.next() => {
                let chunk = chunk
                    .ok_or_else(|| "events stream closed".to_string())?
                    .map_err(|e| format!("events stream: {e}"))?;
                idle.as_mut().reset(Instant::now() + SSE_IDLE_TIMEOUT);
                for data in decoder.push(&chunk)? {
                    if let Ok(status @ Value::Object(_)) = serde_json::from_str(&data) {
                        apply_status(app, core, target, status, &mut state).await;
                    }
                }
            }
            _ = &mut idle => return Err("events stream idle timeout".to_string()),
            _ = poll.tick() => {
                let status = fetch_status(http, &base, &target.token).await?;
                apply_status(app, core, target, status, &mut state).await;
            }
            _ = core.refresh.notified() => {
                sleep(CONTROL_SETTLE).await;
                let status = fetch_status(http, &base, &target.token).await?;
                apply_status(app, core, target, status, &mut state).await;
            }
        }
    }
}

fn http_error(what: &str, code: reqwest::StatusCode) -> String {
    if code == reqwest::StatusCode::UNAUTHORIZED {
        "unauthorized".to_string()
    } else {
        format!("{what} HTTP {code}")
    }
}

async fn fetch_status(http: &reqwest::Client, base: &str, token: &str) -> Result<Value, String> {
    let resp = http
        .get(format!("{base}/api/status"))
        .header(TOKEN_HEADER, token)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("status fetch: {e}"))?;
    if !resp.status().is_success() {
        return Err(http_error("status", resp.status()));
    }
    match resp.json::<Value>().await {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err("status json: not an object".to_string()),
        Err(e) => Err(format!("status json: {e}")),
    }
}

/// Fields that, while unchanged, mean `positionMs` still refers to the same
/// instant (the server may report PlaybackState's last-update position).
fn position_key(status: &Value) -> String {
    [
        "mediaId",
        "title",
        "positionMs",
        "positionUpdateElapsedMs",
        "state",
        "speed",
    ]
    .iter()
    .map(|k| status.get(k).map(Value::to_string).unwrap_or_default())
    .collect::<Vec<_>>()
    .join("|")
}

async fn apply_status(
    app: &AppHandle,
    core: &Arc<Core>,
    target: &Target,
    status: Value,
    state: &mut SessionState,
) {
    // Refresh artwork when the track identity changes.
    let art_key = ["mediaId", "title", "artist", "album"]
        .iter()
        .map(|k| status.get(k).map(Value::to_string).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("|");
    if state.art_key.as_ref() != Some(&art_key) {
        match fetch_art(&core.http, &target.device.base_url(), &target.token).await {
            Ok(url) => {
                state.art_url = url;
                state.art_key = Some(art_key);
            }
            // Transient failure: show no artwork and retry on the next status.
            Err(()) => state.art_url = None,
        }
    }

    let key = position_key(&status);
    if key != state.position_key {
        state.position_key = key;
        state.position_at_ms = now_ms();
    }

    let snap = Snapshot {
        connected: true,
        device_name: Some(crate::model::resolve_display_name(&status, &target.device)),
        status: Some(status),
        art_data_url: state.art_url.clone(),
        received_at_ms: state.position_at_ms,
        error: None,
    };
    set_snapshot(app, core, snap).await;
}

/// `Ok(None)` = the server has no artwork (404); `Err` = try again later.
async fn fetch_art(
    http: &reqwest::Client,
    base: &str,
    token: &str,
) -> Result<Option<String>, ()> {
    let mut resp = http
        .get(format!("{base}/api/art"))
        .header(TOKEN_HEADER, token)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|_| ())?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(());
    }
    let mime = match resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        Some("image/png") => "image/png",
        _ => "image/jpeg",
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| ())? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_ART_BYTES {
            return Ok(None);
        }
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Some(format!("data:{mime};base64,{b64}")))
}

/// Build the POST /api/control body (field names per docs/api.md).
fn control_body(action: &str, extra: Option<Value>) -> Result<Value, String> {
    if !matches!(
        action,
        "play" | "pause" | "next" | "prev" | "shuffle" | "repeat" | "setVolume" | "seek"
            | "jumpToIndex"
    ) {
        return Err(format!("unknown action: {action}"));
    }
    let mut body = match extra {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    body.insert("action".to_string(), json!(action));
    Ok(Value::Object(body))
}

/// Accept the code as shown on the player ("482 916"): exactly 6 digits.
fn normalize_code(input: &str) -> Option<String> {
    let code: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then_some(code)
}

/// Map a POST /api/pair response to the token or a fixed error code. A server
/// without pairing support answers 401 (auth runs before routing) or 404.
fn pair_outcome(status: u16, body: Option<&Value>) -> Result<String, &'static str> {
    match status {
        200 => body
            .and_then(|v| v.get("token"))
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()))
            .map(str::to_string)
            .ok_or("bad_response"),
        403 => Err("invalid_code"),
        401 | 404 => Err("unsupported"),
        _ => Err("bad_response"),
    }
}

/// Exchange a pairing code for a long-term token. Errors are fixed codes so
/// that neither the code nor a token can leak into messages or logs.
pub async fn request_pairing(
    http: &reqwest::Client,
    device: &DeviceInfo,
    code: &str,
    client_name: &str,
) -> Result<String, &'static str> {
    let code = normalize_code(code).ok_or("bad_code_format")?;
    let resp = http
        .post(format!("{}/api/pair", device.base_url()))
        .json(&json!({ "code": code, "clientName": client_name }))
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            if e.is_builder() {
                "bad_address"
            } else {
                "unreachable"
            }
        })?;
    let status = resp.status().as_u16();
    let body = resp.json::<Value>().await.ok();
    pair_outcome(status, body.as_ref())
}

/// Fire one control command at the connected device.
/// `extra` fields are merged into the JSON body next to `action`.
pub async fn send_control(core: &Core, action: &str, extra: Option<Value>) -> Result<(), String> {
    // "toggle" resolves against the last known state.
    let action = if action == "toggle" {
        let snap = core.snapshot.read().await;
        let playing = snap
            .status
            .as_ref()
            .map(crate::model::status_is_playing)
            .unwrap_or(false);
        if playing {
            "pause"
        } else {
            "play"
        }
    } else {
        action
    };
    let body = control_body(action, extra)?;
    let target = core
        .target
        .read()
        .await
        .clone()
        .ok_or_else(|| "not_connected".to_string())?;

    let result = core
        .http
        .post(format!("{}/api/control", target.device.base_url()))
        .header(TOKEN_HEADER, &target.token)
        .json(&body)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await;
    // Re-read status either way, so the UI never keeps an unconfirmed value.
    core.refresh.notify_one();

    let resp = result.map_err(|e| format!("control send: {e}"))?;
    let code = resp.status();
    if code.is_success() {
        return Ok(());
    }
    let server_error = resp
        .json::<Value>()
        .await
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string));
    Err(server_error.unwrap_or_else(|| http_error("control", code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_bodies_use_contract_names_only() {
        let seek = control_body("seek", Some(json!({ "value": 5 }))).unwrap();
        assert_eq!(seek, json!({ "action": "seek", "value": 5 }));
        // DAR is display-only in v1: the client must not be able to send it.
        assert!(control_body("setDar", Some(json!({ "darEnabled": true }))).is_err());
        assert!(control_body("volumeUp", None).is_err());
    }

    #[test]
    fn control_bodies_pass_value_for_shuffle_and_repeat() {
        assert_eq!(
            control_body("shuffle", Some(json!({ "value": 1 }))).unwrap(),
            json!({ "action": "shuffle", "value": 1 })
        );
        assert_eq!(
            control_body("repeat", Some(json!({ "value": 2 }))).unwrap(),
            json!({ "action": "repeat", "value": 2 })
        );
        assert_eq!(
            control_body("repeat", None).unwrap(),
            json!({ "action": "repeat" })
        );
    }

    #[test]
    fn pairing_code_accepts_grouped_digits_only() {
        assert_eq!(normalize_code(" 482 916 ").as_deref(), Some("482916"));
        for bad in ["", "48291", "4829160", "48291a", "４８２９１６"] {
            assert_eq!(normalize_code(bad), None, "{bad}");
        }
    }

    #[test]
    fn pairing_responses_map_to_fixed_codes() {
        let ok = json!({ "token": "abc123" });
        assert_eq!(pair_outcome(200, Some(&ok)), Ok("abc123".to_string()));
        assert_eq!(pair_outcome(200, Some(&json!({ "token": "" }))), Err("bad_response"));
        assert_eq!(pair_outcome(200, None), Err("bad_response"));
        assert_eq!(pair_outcome(403, None), Err("invalid_code"));
        assert_eq!(pair_outcome(401, None), Err("unsupported"));
        assert_eq!(pair_outcome(404, None), Err("unsupported"));
        assert_eq!(pair_outcome(500, None), Err("bad_response"));
    }

    #[test]
    fn position_anchor_ignores_server_clock_fields() {
        let a = json!({ "positionMs": 1, "positionAtWallMs": 10, "state": 3 });
        let b = json!({ "positionMs": 1, "positionAtWallMs": 99, "state": 3 });
        assert_eq!(position_key(&a), position_key(&b));
    }
}
