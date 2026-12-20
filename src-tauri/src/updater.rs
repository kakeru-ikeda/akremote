use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::{Mutex, RwLock};

use crate::Core;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdatePhase {
    Idle,
    Checking,
    Latest,
    Available,
    Installing,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub phase: UpdatePhase,
    pub version: Option<String>,
    pub message: Option<String>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            version: None,
            message: None,
        }
    }
}

pub struct UpdateStore {
    state: RwLock<UpdateState>,
    pending: Mutex<Option<Update>>,
    busy: Mutex<()>,
}

impl UpdateStore {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(UpdateState::default()),
            pending: Mutex::new(None),
            busy: Mutex::new(()),
        }
    }

    pub async fn snapshot(&self) -> UpdateState {
        self.state.read().await.clone()
    }
}

fn tray_text_for(state: &UpdateState) -> String {
    match state.phase {
        UpdatePhase::Idle => "アップデートを確認".to_string(),
        UpdatePhase::Checking => "確認中…".to_string(),
        UpdatePhase::Latest => "アップデートを確認（最新版です）".to_string(),
        UpdatePhase::Available => match state.version.as_deref() {
            Some(v) => format!("v{v} をインストール"),
            None => "アップデートをインストール".to_string(),
        },
        UpdatePhase::Installing => "インストール中…".to_string(),
        UpdatePhase::Error => "アップデートを確認（失敗）".to_string(),
    }
}

async fn set_state(app: &AppHandle, core: &Core, next: UpdateState) {
    {
        let mut guard = core.update.state.write().await;
        *guard = next.clone();
    }
    let _ = app.emit("akr://update", &next);
    let text = tray_text_for(&next);
    if let Ok(guard) = core.tray_items.lock() {
        if let Some(items) = guard.as_ref() {
            let _ = items.check_update_item.set_text(text);
        }
    }
}

pub fn spawn_silent_check(app: AppHandle, core: Arc<Core>) {
    tauri::async_runtime::spawn(async move {
        check_inner(&app, &core, false).await;
    });
}

pub fn handle_tray_click(app: AppHandle, core: Arc<Core>) {
    tauri::async_runtime::spawn(async move {
        let phase = core.update.state.read().await.phase;
        if phase == UpdatePhase::Available {
            if let Err(e) = install_inner(&app, &core).await {
                eprintln!("[akremote] tray update install: {e}");
            }
        } else {
            check_inner(&app, &core, true).await;
        }
    });
}

pub async fn install_update(app: &AppHandle, core: &Core) -> Result<(), String> {
    install_inner(app, core).await
}

async fn check_inner(app: &AppHandle, core: &Core, manual: bool) {
    let Ok(_busy) = core.update.busy.try_lock() else {
        return;
    };

    if manual {
        set_state(
            app,
            core,
            UpdateState {
                phase: UpdatePhase::Checking,
                version: None,
                message: None,
            },
        )
        .await;
    }

    let result = async {
        let updater = app.updater().map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;

    match result {
        Ok(Some(update)) => {
            let version = update.version.clone();
            *core.update.pending.lock().await = Some(update);
            set_state(
                app,
                core,
                UpdateState {
                    phase: UpdatePhase::Available,
                    version: Some(version),
                    message: None,
                },
            )
            .await;
            if manual {
                crate::open_now_playing(app);
            }
        }
        Ok(None) => {
            *core.update.pending.lock().await = None;
            set_state(
                app,
                core,
                UpdateState {
                    phase: if manual {
                        UpdatePhase::Latest
                    } else {
                        UpdatePhase::Idle
                    },
                    version: None,
                    message: None,
                },
            )
            .await;
        }
        Err(e) => {
            eprintln!("[akremote] update check failed: {e}");
            if manual {
                set_state(
                    app,
                    core,
                    UpdateState {
                        phase: UpdatePhase::Error,
                        version: None,
                        message: Some(e),
                    },
                )
                .await;
            } else {
                set_state(app, core, UpdateState::default()).await;
            }
        }
    }
}

async fn install_inner(app: &AppHandle, core: &Core) -> Result<(), String> {
    let Ok(_busy) = core.update.busy.try_lock() else {
        return Ok(());
    };

    let Some(update) = core.update.pending.lock().await.take() else {
        return Err("no_pending_update".to_string());
    };

    let version = update.version.clone();
    set_state(
        app,
        core,
        UpdateState {
            phase: UpdatePhase::Installing,
            version: Some(version.clone()),
            message: None,
        },
    )
    .await;

    match update.download_and_install(|_, _| {}, || {}).await {
        Ok(()) => {
            app.restart();
        }
        Err(e) => {
            let msg = e.to_string();
            eprintln!("[akremote] update install failed: {msg}");
            *core.update.pending.lock().await = Some(update);
            set_state(
                app,
                core,
                UpdateState {
                    phase: UpdatePhase::Error,
                    version: Some(version),
                    message: Some(msg.clone()),
                },
            )
            .await;
            Err(msg)
        }
    }
}
