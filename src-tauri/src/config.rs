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
}

pub struct ConfigStore {
    path: PathBuf,
    pub config: Config,
}

impl ConfigStore {
    pub fn load(config_dir: PathBuf) -> Self {
        let path = config_dir.join("config.json");
        let config = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { path, config }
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
