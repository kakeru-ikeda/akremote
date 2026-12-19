use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A device discovered via mDNS (`_akscrobble._tcp`) or entered manually.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    /// Stable identity: mDNS full name, or "manual" for hand-entered targets.
    pub id: String,
    /// Display name, e.g. "SP3000".
    pub name: String,
    pub host: String,
    pub port: u16,
    /// True when this came from mDNS discovery rather than manual entry.
    pub discovered: bool,
}

impl DeviceInfo {
    pub fn base_url(&self) -> String {
        if self.host.contains(':') && !self.host.starts_with('[') {
            format!("http://[{}]:{}", self.host, self.port)
        } else {
            format!("http://{}:{}", self.host, self.port)
        }
    }

    /// True when both records lead to the same server.
    pub fn same_endpoint(&self, other: &DeviceInfo) -> bool {
        self.host == other.host && self.port == other.port
    }

    /// The mDNS instance name is the app ("AKScrobble"), not the player.
    pub fn display_name(&self) -> String {
        if self.name.starts_with("AKScrobble") {
            "SP3000".to_string()
        } else {
            self.name.clone()
        }
    }
}

/// Everything the UI needs in one push. `status` is the raw /api/status JSON
/// (kept untyped so the client tolerates server-side field additions);
/// the typed accessors below cover what the tray logic needs.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub connected: bool,
    pub device_name: Option<String>,
    pub status: Option<Value>,
    /// data: URL for /api/art, refreshed when the track changes.
    pub art_data_url: Option<String>,
    /// Client clock (unix ms) at which `status.positionMs` was first seen.
    pub received_at_ms: i64,
    /// Why the last session ended, while disconnected.
    pub error: Option<String>,
}

/// Interpret the server `state` field defensively: the AKScrobble side may
/// send a string ("playing") or an Android PlaybackState int (3 = PLAYING).
pub fn status_is_playing(status: &Value) -> bool {
    match status.get("state") {
        Some(Value::String(s)) => s.eq_ignore_ascii_case("playing"),
        Some(Value::Number(n)) => n.as_i64() == Some(3),
        _ => false,
    }
}

pub fn status_str<'a>(status: &'a Value, key: &str) -> Option<&'a str> {
    status.get(key).and_then(Value::as_str)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
