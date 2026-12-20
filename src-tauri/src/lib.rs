mod autostart;
mod client;
mod commands;
mod config;
mod discovery;
mod model;
mod sse;
mod updater;

use std::sync::Arc;
#[cfg(not(target_os = "linux"))]
use std::time::{Duration, Instant};

use config::ConfigStore;
use model::{status_is_playing, status_str, DeviceInfo, Snapshot};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, WindowEvent,
};
#[cfg(not(target_os = "linux"))]
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};
use tokio::sync::{watch, Notify, RwLock};

#[cfg(not(target_os = "linux"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};

const TRAY_ID: &str = "main";

static ICON_PLAYING: &[u8] = include_bytes!("../icons/tray-playing.png");
static ICON_PAUSED: &[u8] = include_bytes!("../icons/tray-paused.png");
static ICON_OFFLINE: &[u8] = include_bytes!("../icons/tray-offline.png");

pub struct TrayItems {
    status_item: MenuItem<tauri::Wry>,
    toggle_item: MenuItem<tauri::Wry>,
    pub check_update_item: MenuItem<tauri::Wry>,
}

pub struct Core {
    pub config: RwLock<ConfigStore>,
    pub snapshot: RwLock<Snapshot>,
    pub devices: RwLock<Vec<DeviceInfo>>,
    /// Bumped whenever config or discovery may change the connection target.
    pub changed: watch::Sender<u64>,
    /// Ask the live session to re-read /api/status.
    pub refresh: Notify,
    /// Device of the live session; `None` while disconnected.
    pub target: RwLock<Option<client::Target>>,
    pub http: reqwest::Client,
    /// Last values pushed to the tray, to avoid redundant icon rewrites.
    tray_state: std::sync::Mutex<Option<(bool, bool, String, String)>>,
    /// When the popover was last dismissed by losing focus.
    #[cfg(not(target_os = "linux"))]
    blur_hidden_at: std::sync::Mutex<Option<Instant>>,
    pub tray_items: std::sync::Mutex<Option<TrayItems>>,
    pub update: updater::UpdateStore,
}

impl Core {
    fn new(config: ConfigStore) -> Self {
        Self {
            config: RwLock::new(config),
            snapshot: RwLock::new(Snapshot::default()),
            devices: RwLock::new(Vec::new()),
            changed: watch::Sender::new(0),
            refresh: Notify::new(),
            target: RwLock::new(None),
            http: client::http_client(),
            tray_state: std::sync::Mutex::new(None),
            #[cfg(not(target_os = "linux"))]
            blur_hidden_at: std::sync::Mutex::new(None),
            tray_items: std::sync::Mutex::new(None),
            update: updater::UpdateStore::new(),
        }
    }

    pub fn notify_changed(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }
}

/* ---------------------------------- tray ---------------------------------- */

/// Reflect the latest snapshot in the tray icon, tooltip and menu labels.
pub fn sync_tray(app: &AppHandle, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    let device = snap
        .device_name
        .as_deref()
        .unwrap_or(crate::model::GENERIC_DEVICE_NAME);
    let (icon, tooltip, status_text, toggle_text) = if snap.connected {
        match snap.status.as_ref() {
            Some(st) => {
                let playing = status_is_playing(st);
                let title = status_str(st, "title").unwrap_or("—");
                let artist = status_str(st, "artist").unwrap_or("");
                (
                    if playing { ICON_PLAYING } else { ICON_PAUSED },
                    format!("AKRemote — {title} / {artist}"),
                    format!("{device}: {}", if playing { "再生中" } else { "一時停止中" }),
                    if playing { "一時停止" } else { "再生" }.to_string(),
                )
            }
            None => (
                ICON_PAUSED,
                "AKRemote".to_string(),
                format!("{device}: 接続中"),
                "再生・一時停止".to_string(),
            ),
        }
    } else {
        (
            ICON_OFFLINE,
            "AKRemote — 未接続".to_string(),
            format!("{device}: 未接続"),
            "再生・一時停止".to_string(),
        )
    };

    if let Some(core) = app.try_state::<Arc<Core>>() {
        let next = (
            snap.connected,
            snap.status.as_ref().is_some_and(status_is_playing),
            tooltip.clone(),
            status_text.clone(),
        );
        if let Ok(mut last) = core.tray_state.lock() {
            if last.as_ref() == Some(&next) {
                return;
            }
            *last = Some(next);
        }
    }

    if let Ok(img) = Image::from_bytes(icon) {
        let _ = tray.set_icon(Some(img));
    }
    let _ = tray.set_tooltip(Some(&tooltip));

    if let Some(core) = app.try_state::<Arc<Core>>() {
        if let Ok(guard) = core.tray_items.lock() {
            if let Some(items) = guard.as_ref() {
                let _ = items.status_item.set_text(status_text);
                let _ = items.toggle_item.set_text(toggle_text);
            }
        }
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open_popover", "Now Playing を開く", true, None::<&str>)?;
    let toggle_item = MenuItem::with_id(app, "toggle", "再生・一時停止", true, None::<&str>)?;
    let next_item = MenuItem::with_id(app, "next", "次へ", true, None::<&str>)?;
    let prev_item = MenuItem::with_id(app, "prev", "前へ", true, None::<&str>)?;
    let status_item = MenuItem::with_id(app, "status", "プレイヤー: 未接続", false, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "設定", true, None::<&str>)?;
    let check_update_item =
        MenuItem::with_id(app, "check_update", "アップデートを確認", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "終了", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let sep4 = PredefinedMenuItem::separator(app)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &sep1,
            &toggle_item,
            &next_item,
            &prev_item,
            &sep2,
            &status_item,
            &sep3,
            &settings_item,
            &check_update_item,
            &sep4,
            &quit_item,
        ],
    )?;

    if let Some(core) = app.try_state::<Arc<Core>>() {
        if let Ok(mut guard) = core.tray_items.lock() {
            *guard = Some(TrayItems {
                status_item: status_item.clone(),
                toggle_item: toggle_item.clone(),
                check_update_item: check_update_item.clone(),
            });
        }
    }

    let icon = Image::from_bytes(ICON_OFFLINE)?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("AKRemote — 未接続")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open_popover" => open_now_playing(app),
            "toggle" => spawn_control(app, "toggle"),
            "next" => spawn_control(app, "next"),
            "prev" => spawn_control(app, "prev"),
            "settings" => show_settings(app),
            "check_update" => {
                if let Some(core) = app.try_state::<Arc<Core>>() {
                    updater::handle_tray_click(app.clone(), core.inner().clone());
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // Linux (AppIndicator) never delivers tray click events; the menu
            // is the entry point there. Win/macOS toggle the popover on click.
            #[cfg(not(target_os = "linux"))]
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_popover(tray.app_handle());
            }
            #[cfg(target_os = "linux")]
            let _ = (tray, event);
        })
        .build(app)?;
    Ok(())
}

fn spawn_control(app: &AppHandle, action: &'static str) {
    if let Some(core) = app.try_state::<Arc<Core>>() {
        let core = core.inner().clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = client::send_control(&core, action, None).await {
                eprintln!("[akremote] tray control {action}: {e}");
            }
        });
    }
}

/* --------------------------------- windows -------------------------------- */

#[cfg(not(target_os = "linux"))]
fn position_popover(win: &WebviewWindow) {
    // Fixed anchor near the tray: bottom-right for the Windows taskbar,
    // top-right for the macOS menu bar and the GNOME top bar (DESIGN §8).
    if let Ok(Some(monitor)) = win.primary_monitor() {
        if let Ok(size) = win.outer_size() {
            // A window that was never shown can report a zero / stub size on
            // GTK, which would put it off-screen: clamp to the configured one.
            let scale = win.scale_factor().unwrap_or(1.0);
            let size = PhysicalSize::new(
                size.width.max((360.0 * scale) as u32),
                size.height.max((692.0 * scale) as u32),
            );
            let mp = monitor.position();
            let ms = monitor.size();
            let x = mp.x + ms.width as i32 - size.width as i32 - 12;
            let y = if cfg!(windows) {
                mp.y + ms.height as i32 - size.height as i32 - 48
            } else {
                mp.y + 40
            };
            let _ = win.set_position(PhysicalPosition::new(
                x.max(mp.x),
                y.max(mp.y),
            ));
        }
    }
}

pub fn open_now_playing(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    show_now_playing(app);
    #[cfg(not(target_os = "linux"))]
    show_popover(app);
}

#[cfg(not(target_os = "linux"))]
pub fn show_popover(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        position_popover(&win);
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn hide_popover(app: &AppHandle) {
    #[cfg(not(target_os = "linux"))]
    if let Some(win) = app.get_webview_window("popover") {
        let _ = win.hide();
    }
    #[cfg(target_os = "linux")]
    let _ = app;
}

#[cfg(target_os = "linux")]
fn show_now_playing(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("now-playing") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    match tauri::WebviewWindowBuilder::new(
        app,
        "now-playing",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("AKRemote")
    .inner_size(360.0, 692.0)
    .resizable(false)
    .decorations(true)
    .skip_taskbar(false)
    .transparent(false)
    .always_on_top(false)
    .visible(true)
    .build()
    {
        Ok(win) => {
            let _ = win.set_focus();
        }
        Err(e) => eprintln!("[akremote] now-playing window: {e}"),
    }
}

// Only reachable from the tray click handler, which Linux never delivers.
#[cfg(not(target_os = "linux"))]
fn toggle_popover(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        // Clicking the tray icon first blurs (and hides) the popover; without
        // this check the same click would immediately reopen it.
        let just_blurred = app
            .try_state::<Arc<Core>>()
            .and_then(|core| core.blur_hidden_at.lock().ok().and_then(|t| *t))
            .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        if win.is_visible().unwrap_or(false) || just_blurred {
            let _ = win.hide();
        } else {
            show_popover(app);
        }
    }
}

pub fn show_settings(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        // Reload the form from the saved config each time it is reopened.
        if !win.is_visible().unwrap_or(false) {
            let _ = app.emit("akr://settings-shown", ());
        }
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/* ----------------------------------- run ----------------------------------- */

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            open_now_playing(app);
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let mut store = ConfigStore::load(config_dir);
            autostart::apply_at_startup(app.handle(), &mut store);
            let core = Arc::new(Core::new(store));
            app.manage(core.clone());

            build_tray(app.handle())?;

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(discovery::run_discovery(handle.clone(), core.clone()));
            tauri::async_runtime::spawn(client::run_client(handle.clone(), core.clone()));
            updater::spawn_silent_check(handle, core);

            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                // Tray-resident: closing a window hides it instead.
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                // Popover dismisses when it loses focus.
                #[cfg(not(target_os = "linux"))]
                WindowEvent::Focused(false) if window.label() == "popover" => {
                    if let Some(core) = window.try_state::<Arc<Core>>() {
                        if let Ok(mut at) = core.blur_hidden_at.lock() {
                            *at = Some(Instant::now());
                        }
                    }
                    let _ = window.hide();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_devices,
            commands::get_config,
            commands::save_config,
            commands::pair_device,
            commands::reconnect,
            commands::control,
            commands::open_popover,
            commands::hide_popover,
            commands::open_settings,
            commands::hide_current_window,
            commands::get_update_state,
            commands::install_update,
            commands::get_autostart,
            commands::set_autostart,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AKRemote");
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    #[test]
    fn linux_conf_only_overrides_windows_with_identical_settings() {
        let base: Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("parse tauri.conf.json");
        let linux: Value = serde_json::from_str(include_str!("../tauri.linux.conf.json"))
            .expect("parse tauri.linux.conf.json");

        let linux_obj = linux.as_object().expect("linux conf top-level object");
        let linux_keys: Vec<&str> = linux_obj.keys().map(String::as_str).collect();
        assert_eq!(linux_keys, vec!["app"]);

        let linux_app = linux_obj["app"].as_object().expect("linux app object");
        let linux_app_keys: Vec<&str> = linux_app.keys().map(String::as_str).collect();
        assert_eq!(linux_app_keys, vec!["windows"]);

        let linux_windows = linux_app["windows"]
            .as_array()
            .expect("linux app.windows array");
        let linux_labels: Vec<&str> = linux_windows
            .iter()
            .map(|w| w["label"].as_str().expect("linux window label"))
            .collect();
        assert_eq!(linux_labels, vec!["settings"]);

        let base_windows = base["app"]["windows"]
            .as_array()
            .expect("base app.windows array");
        let base_labels: Vec<&str> = base_windows
            .iter()
            .map(|w| w["label"].as_str().expect("base window label"))
            .collect();
        assert!(base_labels.contains(&"popover"));

        let base_settings = base_windows
            .iter()
            .find(|w| w["label"].as_str() == Some("settings"))
            .expect("base settings window");
        assert_eq!(&linux_windows[0], base_settings);
    }
}
