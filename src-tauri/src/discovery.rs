use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

use mdns_sd::{ServiceDaemon, ServiceEvent};
use tauri::{AppHandle, Emitter};

use crate::model::DeviceInfo;
use crate::Core;

pub const SERVICE_TYPE: &str = "_akscrobble._tcp.local.";

/// Browse `_akscrobble._tcp` forever, mirroring the found set into the core
/// state and pushing `akr://devices` events to the UI.
pub async fn run_discovery(app: AppHandle, core: Arc<Core>) {
    let daemon = match ServiceDaemon::new() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[akremote] mDNS daemon failed: {e}");
            return;
        }
    };
    let receiver = match daemon.browse(SERVICE_TYPE) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[akremote] mDNS browse failed: {e}");
            return;
        }
    };

    let mut found: HashMap<String, DeviceInfo> = HashMap::new();
    while let Ok(event) = receiver.recv_async().await {
        match event {
            ServiceEvent::ServiceResolved(info) => {
                // Prefer a routable IPv4 address; the set is unordered, so
                // sort to keep the choice stable across announcements.
                let mut addresses: Vec<_> = info.get_addresses().iter().collect();
                addresses.sort_by_key(|ip| {
                    let link_local = match ip {
                        IpAddr::V4(v4) => v4.is_link_local(),
                        IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
                    };
                    (link_local, !ip.is_ipv4(), ip.to_string())
                });
                let host = addresses
                    .first()
                    .map(|ip| ip.to_string())
                    .unwrap_or_else(|| info.get_hostname().trim_end_matches('.').to_string());
                // The mDNS instance name is always the app name ("AKScrobble") and must not be used.
                let fullname = info.get_fullname().to_string();
                let name = txt_name(
                    info.get_property_val_str("name"),
                    info.get_property_val_str("model"),
                );
                let device = DeviceInfo {
                    id: fullname,
                    name,
                    host,
                    port: info.get_port(),
                    discovered: true,
                };
                if found.get(&device.id) != Some(&device) {
                    found.insert(device.id.clone(), device);
                    publish(&app, &core, &found).await;
                }
            }
            ServiceEvent::ServiceRemoved(_, fullname) => {
                if found.remove(&fullname).is_some() {
                    publish(&app, &core, &found).await;
                }
            }
            _ => {}
        }
    }
}

async fn publish(app: &AppHandle, core: &Arc<Core>, found: &HashMap<String, DeviceInfo>) {
    let mut list: Vec<DeviceInfo> = found.values().cloned().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    *core.devices.write().await = list.clone();
    let _ = app.emit("akr://devices", &list);
    // A newly resolved device may be the one the config is waiting for.
    core.notify_changed();
}

fn txt_name(name: Option<&str>, model: Option<&str>) -> String {
    [name, model]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::model::GENERIC_DEVICE_NAME.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_name_prefers_name_then_model_then_generic() {
        assert_eq!(txt_name(Some(" My Player "), Some("PD10")), "My Player");
        assert_eq!(txt_name(Some("  "), Some(" PD10 ")), "PD10");
        assert_eq!(txt_name(None, Some("PD10")), "PD10");
        assert_eq!(txt_name(None, None), crate::model::GENERIC_DEVICE_NAME);
        assert_eq!(txt_name(Some(""), Some("  ")), crate::model::GENERIC_DEVICE_NAME);
    }
}
