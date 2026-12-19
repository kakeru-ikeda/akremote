mod client;
mod commands;
mod config;
mod discovery;
mod model;

use std::sync::Arc;

use config::ConfigStore;
use model::{status_is_playing, status_str, DeviceInfo, Snapshot};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, PhysicalPosition, WebviewWindow, WindowEvent,
};
use tokio::sync::{Notify, RwLock};

#[cfg(not(target_os = "linux"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};

const TRAY_ID: &str = "main";

static ICON_PLAYING: &[u8] = include_bytes!("../icons/tray-playing.png");
static ICON_PAUSED: &[u8] = include_bytes!("../icons/tray-paused.png");
static ICON_OFFLINE: &[u8] = include_bytes!("../icons/tray-offline.png");

pub struct TrayItems {
    status_item: MenuItem<tauri::Wry>,
    toggle_item: MenuItem<tauri::Wry>,
}

pub struct Core {
    pub config: RwLock<ConfigStore>,
    pub snapshot: RwLock<Snapshot>,
    pub devices: RwLock<Vec<DeviceInfo>>,
    pub reconnect_notify: Notify,
    tray_items: std::sync::Mutex<Option<TrayItems>>,
}

impl Core {
    fn new(config: ConfigStore) -> Self {
        Self {
            config: RwLock::new(config),
            snapshot: RwLock::new(Snapshot::default()),
            devices: RwLock::new(Vec::new()),
            reconnect_notify: Notify::new(),
            tray_items: std::sync::Mutex::new(None),
        }
    }
}

/* ---------------------------------- tray ---------------------------------- */

/// Reflect the latest snapshot in the tray icon, tooltip and menu labels.
pub fn sync_tray(app: &AppHandle, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    let (icon, tooltip, status_text, toggle_text) = if snap.connected {
        match snap.status.as_ref() {
            Some(st) => {
                let playing = status_is_playing(st);
                let title = status_str(st, "title").unwrap_or("—");
                let artist = status_str(st, "artist").unwrap_or("");
                let device = snap.device_name.as_deref().unwrap_or("SP3000");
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
                "SP3000: 接続中".to_string(),
                "再生・一時停止".to_string(),
            ),
        }
    } else {
        (
            ICON_OFFLINE,
            "AKRemote — 未接続".to_string(),
            "SP3000: 未接続".to_string(),
            "再生・一時停止".to_string(),
        )
    };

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
    let status_item = MenuItem::with_id(app, "status", "SP3000: 未接続", false, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "設定", true, None::<&str>)?;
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
            &sep4,
            &quit_item,
        ],
    )?;

    if let Some(core) = app.try_state::<Arc<Core>>() {
        if let Ok(mut guard) = core.tray_items.lock() {
            *guard = Some(TrayItems {
                status_item: status_item.clone(),
                toggle_item: toggle_item.clone(),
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
            "open_popover" => show_popover(app),
            "toggle" => spawn_control(app, "toggle"),
            "next" => spawn_control(app, "next"),
            "prev" => spawn_control(app, "prev"),
            "settings" => show_settings(app),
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

fn position_popover(win: &WebviewWindow) {
    // Anchor near the tray: bottom-right of the primary monitor's work area
    // (top-right would suit macOS menu bar; bottom-right is the safe common
    // fallback and the only option on Linux, where no tray anchor exists).
    if let Ok(Some(monitor)) = win.primary_monitor() {
        if let Ok(size) = win.outer_size() {
            let mp = monitor.position();
            let ms = monitor.size();
            let x = mp.x + ms.width as i32 - size.width as i32 - 12;
            let y = mp.y + ms.height as i32 - size.height as i32 - 48;
            let _ = win.set_position(PhysicalPosition::new(
                x.max(mp.x),
                y.max(mp.y),
            ));
        }
    }
}

pub fn show_popover(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        position_popover(&win);
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn hide_popover(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        let _ = win.hide();
    }
}

// Only reachable from the tray click handler, which Linux never delivers.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn toggle_popover(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            show_popover(app);
        }
    }
}

pub fn show_settings(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/* ----------------------------------- run ----------------------------------- */

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_popover(app);
        }))
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let core = Arc::new(Core::new(ConfigStore::load(config_dir)));
            app.manage(core.clone());

            build_tray(app.handle())?;

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(discovery::run_discovery(handle.clone(), core.clone()));
            tauri::async_runtime::spawn(client::run_client(handle, core));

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
                WindowEvent::Focused(false) if window.label() == "popover" => {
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
            commands::control,
            commands::open_popover,
            commands::hide_popover,
            commands::open_settings,
            commands::hide_current_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AKRemote");
}
