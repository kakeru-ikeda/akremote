use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A device discovered via mDNS (`_akscrobble._tcp`) or entered manually.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    /// Stable identity: mDNS full name, or "manual" for hand-entered targets.
    pub id: String,
    /// Display name of the player.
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
}

pub const GENERIC_DEVICE_NAME: &str = "プレイヤー";

/// Resolve the player display name from `/api/status` and `DeviceInfo`:
/// `status["deviceName"]` > `status["deviceModel"]` > `device.name` > `GENERIC_DEVICE_NAME`.
/// Empty/whitespace-only and non-string JSON values are ignored; the returned string is trimmed.
pub fn resolve_display_name(status: &Value, device: &DeviceInfo) -> String {
    let from_status = ["deviceName", "deviceModel"]
        .into_iter()
        .filter_map(|k| status.get(k).and_then(Value::as_str))
        .map(str::trim)
        .find(|s| !s.is_empty());
    if let Some(s) = from_status {
        return s.to_string();
    }
    let from_device = device.name.trim();
    if !from_device.is_empty() {
        return from_device.to_string();
    }
    GENERIC_DEVICE_NAME.to_string()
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make_device(name: &str) -> DeviceInfo {
        DeviceInfo {
            id: "test".to_string(),
            name: name.to_string(),
            host: "127.0.0.1".to_string(),
            port: 8765,
            discovered: true,
        }
    }

    #[test]
    fn resolve_display_name_prefers_device_name() {
        let status = json!({ "deviceName": "  My PD10  ", "deviceModel": "PD10" });
        let dev = make_device("Player X");
        assert_eq!(resolve_display_name(&status, &dev), "My PD10");
    }

    #[test]
    fn resolve_display_name_falls_back_to_device_model() {
        let dev = make_device("Player X");
        assert_eq!(
            resolve_display_name(&json!({ "deviceModel": "PD10" }), &dev),
            "PD10"
        );
        assert_eq!(
            resolve_display_name(&json!({ "deviceName": "   ", "deviceModel": " PD10 " }), &dev),
            "PD10"
        );
        assert_eq!(
            resolve_display_name(&json!({ "deviceName": 123, "deviceModel": "PD10" }), &dev),
            "PD10"
        );
    }

    #[test]
    fn resolve_display_name_falls_back_to_device_info_name() {
        let dev = make_device("  Player X  ");
        assert_eq!(resolve_display_name(&json!({}), &dev), "Player X");
        assert_eq!(
            resolve_display_name(&json!({ "deviceName": "", "deviceModel": "  " }), &dev),
            "Player X"
        );
    }

    #[test]
    fn resolve_display_name_falls_back_to_generic() {
        let dev = make_device("   ");
        assert_eq!(resolve_display_name(&json!({}), &dev), GENERIC_DEVICE_NAME);
    }
}
