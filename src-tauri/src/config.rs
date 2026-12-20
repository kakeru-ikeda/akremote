use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

use crate::model::DeviceInfo;

/// Persisted user configuration (app_config_dir/config.json).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Pairing token sent as `X-AKRemote-Token`.
    pub token: String,
    /// Selected device id (mDNS full name or "manual").
    pub device_id: Option<String>,
    /// Last selected / manually entered device (kept so a manual target
    /// survives restarts even before mDNS sees anything).
    pub device: Option<DeviceInfo>,
    /// Start at OS login. `None` = no saved preference yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autostart: Option<bool>,
}

pub struct ConfigStore {
    path: PathBuf,
    pub config: Config,
    pub persist_blocked: bool,
}

impl ConfigStore {
    pub fn load(config_dir: PathBuf) -> Self {
        let path = config_dir.join("config.json");
        let (mut config, persist_blocked) = parse_config(std::fs::read_to_string(&path));
        normalize_legacy(&mut config);
        Self {
            path,
            config,
            persist_blocked,
        }
    }

    /// Write atomically; the file holds the pairing token, so owner-only.
    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&self.config)?;
        let tmp = self.path.with_extension("json.tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &self.path)
    }
}

fn parse_config(read: std::io::Result<String>) -> (Config, bool) {
    match read {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(config) => (config, false),
            Err(e) => {
                eprintln!("[akremote] config.json unparsable: {e}");
                (Config::default(), true)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), false),
        Err(e) => {
            eprintln!("[akremote] config.json unreadable: {e}");
            (Config::default(), true)
        }
    }
}

fn normalize_legacy(config: &mut Config) {
    if let Some(device) = config.device.as_mut() {
        if device.id == "manual" {
            device.name = format!("{} (手動)", crate::model::GENERIC_DEVICE_NAME);
        } else if device.name.starts_with("AKScrobble") {
            device.name = crate::model::GENERIC_DEVICE_NAME.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, discovered: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.to_string(),
            name: name.to_string(),
            host: "192.168.1.10".to_string(),
            port: 8765,
            discovered,
        }
    }

    #[test]
    fn normalize_legacy_updates_manual_and_akscrobble_names() {
        let mut cfg_manual = Config {
            device: Some(dev("manual", "Foo (手動)", false)),
            ..Default::default()
        };
        normalize_legacy(&mut cfg_manual);
        assert_eq!(cfg_manual.device.unwrap().name, "プレイヤー (手動)");

        let mut cfg_ak = Config {
            device: Some(dev("AKScrobble._akscrobble._tcp.local.", "AKScrobble", true)),
            ..Default::default()
        };
        normalize_legacy(&mut cfg_ak);
        assert_eq!(cfg_ak.device.unwrap().name, crate::model::GENERIC_DEVICE_NAME);

        let mut cfg_real = Config {
            device: Some(dev("dev-1", "PD10", true)),
            ..Default::default()
        };
        normalize_legacy(&mut cfg_real);
        assert_eq!(cfg_real.device.unwrap().name, "PD10");

        let mut cfg_none = Config::default();
        normalize_legacy(&mut cfg_none);
        assert!(cfg_none.device.is_none());
    }

    #[test]
    fn legacy_json_without_autostart_is_none() {
        let cfg: Config = serde_json::from_str(r#"{"token":"t","deviceId":null}"#).unwrap();
        assert_eq!(cfg.autostart, None);
    }

    #[test]
    fn autostart_key_name() {
        let cfg = Config {
            autostart: Some(false),
            ..Default::default()
        };
        let val = serde_json::to_value(&cfg).unwrap();
        assert_eq!(val.get("autostart"), Some(&serde_json::json!(false)));

        let parsed: Config = serde_json::from_str(r#"{"autostart":true}"#).unwrap();
        assert_eq!(parsed.autostart, Some(true));
    }

    #[test]
    fn none_autostart_is_not_serialized() {
        let val = serde_json::to_value(&Config::default()).unwrap();
        assert!(val.get("autostart").is_none());
    }

    #[test]
    fn parse_config_flags() {
        let (cfg, blocked) = parse_config(Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "not found",
        )));
        assert_eq!(cfg.token, "");
        assert_eq!(cfg.autostart, None);
        assert!(!blocked);

        let (cfg, blocked) = parse_config(Ok("{".to_string()));
        assert_eq!(cfg.token, "");
        assert_eq!(cfg.autostart, None);
        assert!(blocked);

        let (cfg, blocked) = parse_config(Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        )));
        assert_eq!(cfg.token, "");
        assert_eq!(cfg.autostart, None);
        assert!(blocked);

        let (cfg, blocked) = parse_config(Ok(r#"{"token":"abc","autostart":true}"#.to_string()));
        assert_eq!(cfg.token, "abc");
        assert_eq!(cfg.autostart, Some(true));
        assert!(!blocked);
    }
}
