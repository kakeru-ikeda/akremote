use tauri_plugin_autostart::ManagerExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Register,
    Unregister,
    None,
}

/// (saved pref, OS registered) -> (OS action, pref to write; None = do not write)
pub fn reconcile(pref: Option<bool>, registered: bool) -> (Action, Option<bool>) {
    match (pref, registered) {
        (None, false) => (Action::Register, Some(true)),
        (None, true) => (Action::None, Some(true)),
        (Some(true), false) => (Action::Register, None),
        (Some(true), true) => (Action::None, None),
        (Some(false), true) => (Action::Unregister, None),
        (Some(false), false) => (Action::None, None),
    }
}

pub fn apply_at_startup(app: &tauri::AppHandle, store: &mut crate::config::ConfigStore) {
    // An unreadable config hides the saved preference (it may be "off"), so
    // leave the OS registration alone rather than applying the default.
    if store.persist_blocked {
        eprintln!("[akremote] autostart: config.json unreadable, skipping");
        return;
    }
    let autolaunch = app.autolaunch();
    let registered = match autolaunch.is_enabled() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[akremote] autostart: is_enabled failed: {e}");
            false
        }
    };

    let (action, pref_to_write) = reconcile(store.config.autostart, registered);

    match action {
        Action::Register => match autolaunch.enable() {
            Ok(()) => eprintln!("[akremote] autostart: registered"),
            Err(e) => eprintln!("[akremote] autostart: register failed: {e}"),
        },
        Action::Unregister => match autolaunch.disable() {
            Ok(()) => eprintln!("[akremote] autostart: unregistered"),
            Err(e) => eprintln!("[akremote] autostart: unregister failed: {e}"),
        },
        Action::None => {}
    }

    if let Some(pref) = pref_to_write {
        store.config.autostart = Some(pref);
        if let Err(e) = store.save() {
            eprintln!("[akremote] autostart: saving preference failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconcile_none_unregistered() {
        assert_eq!(reconcile(None, false), (Action::Register, Some(true)));
    }

    #[test]
    fn reconcile_none_registered() {
        assert_eq!(reconcile(None, true), (Action::None, Some(true)));
    }

    #[test]
    fn reconcile_true_unregistered() {
        assert_eq!(reconcile(Some(true), false), (Action::Register, None));
    }

    #[test]
    fn reconcile_true_registered() {
        assert_eq!(reconcile(Some(true), true), (Action::None, None));
    }

    #[test]
    fn reconcile_false_registered() {
        assert_eq!(reconcile(Some(false), true), (Action::Unregister, None));
    }

    #[test]
    fn reconcile_false_unregistered() {
        assert_eq!(reconcile(Some(false), false), (Action::None, None));
    }
}
