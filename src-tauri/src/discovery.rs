use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use mdns_sd::{DaemonStatus, ScopedIp, ServiceDaemon, ServiceEvent};
use tauri::{AppHandle, Emitter};
use tokio::time::Instant;

use crate::model::DeviceInfo;
use crate::Core;

pub const SERVICE_TYPE: &str = "_akscrobble._tcp.local.";

const INITIAL_ERROR_BACKOFF: Duration = Duration::from_secs(1);
const INITIAL_ZERO_INTERVAL: Duration = Duration::from_secs(15);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const STATUS_AND_PRUNE_DELAY: Duration = Duration::from_secs(10);

enum LoopExit {
    Failure,
    Recreate,
}

fn addr_rank(ip: &IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) => {
            if !v4.is_link_local() && !v4.is_loopback() {
                0
            } else {
                1
            }
        }
        IpAddr::V6(v6) => {
            if !v6.is_loopback() && (v6.segments()[0] & 0xffc0 != 0xfe80) {
                2
            } else {
                3
            }
        }
    }
}

/// Choose the preferred IP address from a resolved service's addresses:
/// routable IPv4 > other IPv4 > non-link-local/non-loopback IPv6 > other IPv6,
/// breaking ties lexicographically by string representation for stability.
fn pick_host(addrs: &[IpAddr]) -> Option<IpAddr> {
    addrs
        .iter()
        .copied()
        .min_by_key(|ip| (addr_rank(ip), ip.to_string()))
}

fn double_capped(cur: Duration, max: Duration) -> Duration {
    cur.saturating_mul(2).min(max)
}

async fn log_status(daemon: &ServiceDaemon) {
    let rx = match daemon.status() {
        Ok(rx) => rx,
        Err(e) => {
            eprintln!("[akremote] mDNS status request failed: {e}");
            return;
        }
    };
    match tokio::time::timeout(Duration::from_secs(2), rx.recv_async()).await {
        Err(_) => {
            eprintln!("[akremote] mDNS status request timed out");
        }
        Ok(Err(e)) => {
            eprintln!("[akremote] mDNS status channel closed: {e}");
        }
        Ok(Ok(DaemonStatus::Running(st))) => {
            let v4 = st.ipv4_socket();
            let v6 = st.ipv6_socket();
            eprintln!(
                "[akremote] mDNS status: ipv4_bound={} ({:?}), ipv6_bound={} ({:?})",
                v4.is_bound(),
                v4.bind_error(),
                v6.is_bound(),
                v6.bind_error(),
            );
            for intf in st.enabled_intfs() {
                let v4_info = intf
                    .ipv4()
                    .map(|m| format!("addrs={:?} joined={}", m.addrs(), m.is_joined()));
                let v6_info = intf
                    .ipv6()
                    .map(|m| format!("addrs={:?} joined={}", m.addrs(), m.is_joined()));
                eprintln!(
                    "[akremote] mDNS intf {} (idx {}): v4=[{}] v6=[{}]",
                    intf.name(),
                    intf.index(),
                    v4_info.as_deref().unwrap_or("none"),
                    v6_info.as_deref().unwrap_or("none"),
                );
            }
        }
        Ok(Ok(other)) => {
            eprintln!("[akremote] mDNS status: {other:?}");
        }
    }
}

/// Browse `_akscrobble._tcp` forever, mirroring the found set into the core
/// state and pushing `akr://devices` events to the UI.
///
/// Stale-device policy: `found` is kept across daemon recreations, but each
/// carried-over entry must be re-resolved within 10s of the new daemon starting
/// or it is removed.
pub async fn run_discovery(app: AppHandle, core: Arc<Core>) {
    let mut found: HashMap<String, DeviceInfo> = HashMap::new();
    let mut backoff = INITIAL_ERROR_BACKOFF;
    let mut zero_interval = INITIAL_ZERO_INTERVAL;

    loop {
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("[akremote] mDNS daemon failed: {e}");
                tokio::time::sleep(backoff).await;
                backoff = double_capped(backoff, MAX_BACKOFF);
                continue;
            }
        };
        let receiver = match daemon.browse(SERVICE_TYPE) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[akremote] mDNS browse failed: {e}");
                let _ = daemon.shutdown();
                tokio::time::sleep(backoff).await;
                backoff = double_capped(backoff, MAX_BACKOFF);
                continue;
            }
        };

        let started = Instant::now();
        let mut status_logged = false;
        let mut resolved_any = false;
        let mut unconfirmed: HashSet<String> = found.keys().cloned().collect();
        let mut tick = tokio::time::interval(Duration::from_secs(1));

        let exit = loop {
            tokio::select! {
                ev = receiver.recv_async() => match ev {
                    Err(e) => {
                        eprintln!("[akremote] mDNS event channel closed: {e}");
                        break LoopExit::Failure;
                    }
                    Ok(ServiceEvent::SearchStopped(ty)) => {
                        eprintln!("[akremote] mDNS search stopped for {ty}");
                        break LoopExit::Failure;
                    }
                    Ok(ServiceEvent::ServiceFound(_, fullname)) => {
                        eprintln!("[akremote] mDNS found {fullname}");
                    }
                    Ok(ServiceEvent::ServiceResolved(info)) => {
                        let addrs: Vec<IpAddr> = info
                            .get_addresses()
                            .iter()
                            .map(ScopedIp::to_ip_addr)
                            .collect();
                        let host = pick_host(&addrs)
                            .map(|ip| ip.to_string())
                            .unwrap_or_else(|| info.get_hostname().trim_end_matches('.').to_string());
                        // The mDNS instance name is always the app name ("AKScrobble") and must not be used.
                        let fullname = info.get_fullname().to_string();
                        let port = info.get_port();
                        let name = txt_name(
                            info.get_property_val_str("name"),
                            info.get_property_val_str("model"),
                        );
                        let device = DeviceInfo {
                            id: fullname,
                            name,
                            host,
                            port,
                            discovered: true,
                        };
                        unconfirmed.remove(&device.id);
                        resolved_any = true;
                        backoff = INITIAL_ERROR_BACKOFF;
                        zero_interval = INITIAL_ZERO_INTERVAL;
                        if found.get(&device.id) != Some(&device) {
                            // Re-announcements are frequent; log changes only.
                            let v4: Vec<&IpAddr> = addrs.iter().filter(|a| a.is_ipv4()).collect();
                            eprintln!(
                                "[akremote] mDNS resolved {} -> {}:{} (ipv4: {v4:?})",
                                device.id, device.host, device.port
                            );
                            found.insert(device.id.clone(), device);
                            publish(&app, &core, &found).await;
                        }
                    }
                    Ok(ServiceEvent::ServiceRemoved(_, fullname)) => {
                        eprintln!("[akremote] mDNS removed {fullname}");
                        unconfirmed.remove(&fullname);
                        if found.remove(&fullname).is_some() {
                            publish(&app, &core, &found).await;
                        }
                    }
                    Ok(_) => {}
                },
                _ = tick.tick() => {
                    let elapsed = started.elapsed();
                    if !status_logged && !resolved_any && elapsed >= STATUS_AND_PRUNE_DELAY {
                        log_status(&daemon).await;
                        status_logged = true;
                    }
                    if elapsed >= STATUS_AND_PRUNE_DELAY && !unconfirmed.is_empty() {
                        let mut changed = false;
                        for id in unconfirmed.drain() {
                            if found.remove(&id).is_some() {
                                changed = true;
                            }
                        }
                        if changed {
                            publish(&app, &core, &found).await;
                        }
                    }
                    if found.is_empty() && elapsed >= zero_interval {
                        eprintln!(
                            "[akremote] mDNS no devices after {}s; recreating daemon",
                            zero_interval.as_secs()
                        );
                        zero_interval = double_capped(zero_interval, MAX_BACKOFF);
                        break LoopExit::Recreate;
                    }
                }
            }
        };

        let _ = daemon.shutdown();
        if matches!(exit, LoopExit::Failure) {
            tokio::time::sleep(backoff).await;
            backoff = double_capped(backoff, MAX_BACKOFF);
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
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn txt_name_prefers_name_then_model_then_generic() {
        assert_eq!(txt_name(Some(" My Player "), Some("PD10")), "My Player");
        assert_eq!(txt_name(Some("  "), Some(" PD10 ")), "PD10");
        assert_eq!(txt_name(None, Some("PD10")), "PD10");
        assert_eq!(txt_name(None, None), crate::model::GENERIC_DEVICE_NAME);
        assert_eq!(txt_name(Some(""), Some("  ")), crate::model::GENERIC_DEVICE_NAME);
    }

    #[test]
    fn pick_host_ranks_ipv4_before_ipv6_and_handles_empty() {
        assert_eq!(pick_host(&[]), None);

        let routable_v4 = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));
        let link_local_v4 = IpAddr::V4(Ipv4Addr::new(169, 254, 1, 10));
        let global_v6 = IpAddr::V6("2001:db8::1".parse::<Ipv6Addr>().unwrap());
        let link_local_v6 = IpAddr::V6("fe80::1".parse::<Ipv6Addr>().unwrap());

        assert_eq!(
            pick_host(&[link_local_v6, global_v6, link_local_v4, routable_v4]),
            Some(routable_v4)
        );
        assert_eq!(
            pick_host(&[link_local_v6, global_v6, link_local_v4]),
            Some(link_local_v4)
        );
        assert_eq!(
            pick_host(&[link_local_v6, global_v6]),
            Some(global_v6)
        );
        assert_eq!(pick_host(&[link_local_v6]), Some(link_local_v6));
    }

    #[test]
    fn pick_host_is_stable_across_routable_v4s() {
        let a = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
        let b = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10));
        assert_eq!(pick_host(&[a, b]), Some(b));
        assert_eq!(pick_host(&[b, a]), Some(b));
    }

    #[test]
    fn double_capped_doubles_up_to_max() {
        let max = Duration::from_secs(60);
        let d1 = Duration::from_secs(15);
        let d2 = double_capped(d1, max);
        let d3 = double_capped(d2, max);
        let d4 = double_capped(d3, max);
        assert_eq!(d2, Duration::from_secs(30));
        assert_eq!(d3, Duration::from_secs(60));
        assert_eq!(d4, Duration::from_secs(60));
    }
}
