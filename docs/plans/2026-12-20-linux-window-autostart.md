# Linux window-only Now Playing + autostart at OS login

Common verify command (use with `--verify`):

```sh
cd src-tauri && cargo build && cargo test
```

## Open questions

1. Debug builds: the startup reconcile also runs for `cargo build` / `tauri dev`
   binaries, which would register `target/debug/akremote` at login on a developer
   machine. This plan follows the requirement as written (no gating). If you want
   gating, add `if cfg!(debug_assertions) { return; }` at the top of
   `autostart::apply_at_startup` (Task 3). Decide before Task 3 runs.

## Goal

- On Linux, every way of opening Now Playing opens the normal decorated window
  `now-playing`. The frameless `popover` window is never created on Linux.
- Autostart at OS login on all platforms, on by default. The setting is stored in
  config.json (`autostart`) and can be toggled from the settings window. The toggle
  shows the real OS registration state.

## Non-goals

- No change to Windows/macOS popover behaviour or to the `windows` array in
  `src-tauri/tauri.conf.json`.
- No change to the shared state store or events (`akr://status`, `akr://update`,
  `akr://devices`, `akr://settings-shown`).
- No change to `ConfigStore::save()` (atomic write, 0600) or to token handling.
- No version bumps. Do not touch `.release-please-manifest.json`,
  `release-please-config.json`, `package.json` version, or `tools/release/*`.
- No JS-side autostart plugin API and no capability changes.

## Design notes

- **Platform config:** `tauri-utils` (`config/parse.rs`, `Target::Linux =>
  "tauri.linux.conf.json"`) merges `src-tauri/tauri.linux.conf.json` into the base
  config using JSON merge patch, under plain `cargo build` through
  `generate_context!`. Merge patch replaces arrays, so the Linux file declares
  `app.windows` with only the `settings` window, copied exactly from the base file.
  `now-playing` is still built at runtime by the existing `show_now_playing`.
  Rejected: closing or destroying `popover` at runtime on Linux, because it is still
  created at startup and costs a webview.
- **Single dispatcher:** `pub fn open_now_playing(app: &AppHandle)` in `lib.rs`.
  On Linux it calls `show_now_playing`; elsewhere it calls `show_popover`. All four
  entry points call it: tray `"open_popover"`, the single-instance callback, the
  manual update check in `updater.rs`, and `commands::open_popover`. The Tauri
  command keeps its name (`open_popover`), so the frontend does not change.
- **Frontend needs no change:** all events use `app.emit` (broadcast), so
  `now-playing` receives them. `popover.js` adds `body.windowed` for every label
  except `popover`. The Escape-to-hide handler only applies to `popover`, which is
  correct because the window has decorations. `popover.js` fetches
  `get_snapshot`/`get_update_state` on load, so the update banner shows when
  `updater.rs` opens the window.
- **Dead code on Linux:** gate popover-only items with
  `#[cfg(not(target_os = "linux"))]` by wrapping the existing code, not rewriting
  it. Workers cannot compile the non-Linux branch, so keep it byte-identical apart
  from the attributes. Baseline `cargo build` has 0 warnings, and it must stay at 0.
- **Autostart:** `tauri-plugin-autostart` 2.x (2.5.1 is cached locally). It is
  registered with `tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None)`
  and called only from Rust through `tauri_plugin_autostart::ManagerExt::autolaunch()`
  (`is_enabled()`, `enable()`, `disable()`). On Linux the plugin already uses the
  `$APPIMAGE` path when it is set.
- **No capability change:** `build.rs` is a plain `tauri_build::build()` with no
  app manifest, so app-defined commands (`get_autostart`, `set_autostart`) need no
  capability entry. The plugin's JS permissions are not used.
- **Reconcile at startup:** runs inside `setup` on the plain `ConfigStore`
  **before** `Core::new`, which avoids blocking on the tokio `RwLock`. Plugins are
  initialized before `setup`. The decision is a pure function (see Task 3). If
  `is_enabled()` fails, log it and treat the app as not registered.
- **Protecting an unreadable config file:** `ConfigStore` gets
  `pub persist_blocked: bool`. It is true when config.json exists but cannot be read
  or parsed (any read error other than `NotFound`, or a serde error). The startup
  reconcile and `set_autostart` do not save while it is true, so the token-bearing
  file is never overwritten by these new paths. Existing `save_config` and
  `pair_device` behaviour stays unchanged.
- **Keeping the pref:** `settings.js` sends `{token, deviceId, device}` with no
  `autostart`. `save_config` therefore always keeps the stored `autostart`. The
  backend owns the field, and any incoming value is ignored. `pair_device` copies
  it from the existing config.
- **Key name:** the field is `autostart: Option<bool>` and serializes as
  `"autostart"` (camelCase leaves it unchanged). It uses
  `#[serde(skip_serializing_if = "Option::is_none")]`. A missing key means no saved
  preference.

### Task 1: Make Now Playing window-only on Linux

- Files to touch: `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/updater.rs`, `src-tauri/tauri.linux.conf.json` (new)
- Files NOT to touch: `src-tauri/tauri.conf.json`, `src-tauri/capabilities/**`, `src/**`, `src-tauri/src/config.rs`, `src-tauri/Cargo.toml`, `tools/**`, release-please files
- New dependencies: none
- Steps:
  1. Create `src-tauri/tauri.linux.conf.json` with the content
     `{"app":{"windows":[<settings object>]}}`. `<settings object>` is the
     `"label":"settings"` object copied exactly from `src-tauri/tauri.conf.json`
     (height 580, label, resizable false, title "AKRemote 設定", url settings.html,
     visible false, width 430). Add nothing else.
  2. In `lib.rs`, add
     `pub fn open_now_playing(app: &AppHandle)`. Its body is
     `#[cfg(target_os = "linux")] show_now_playing(app);` and
     `#[cfg(not(target_os = "linux"))] show_popover(app);`.
  3. In `build_tray`, delete the `#[cfg(target_os = "linux")]` block that inserts
     `open_window` ("ウィンドウで開く"), and delete its `"open_window"` match arm.
     Change the `"open_popover"` arm to call `open_now_playing(app)`. Keep the menu
     item id `open_popover` and the label "Now Playing を開く".
  4. Change the single-instance callback in `run()` to call `open_now_playing(app)`.
     In `updater.rs`, replace `crate::show_popover(app)` (inside `if manual`) with
     `crate::open_now_playing(app)`. In `commands.rs`, `open_popover` calls
     `crate::open_now_playing(&app)`.
  5. Change `hide_popover` in `lib.rs` to keep the current body under
     `#[cfg(not(target_os = "linux"))]`, plus `#[cfg(target_os = "linux")] let _ = app;`
     so it is a no-op on Linux. The signature stays `pub fn hide_popover(app: &AppHandle)`.
  6. Gate these with `#[cfg(not(target_os = "linux"))]`:
     - `position_popover`, `show_popover` and `toggle_popover`. Remove the existing
       `#[cfg_attr(target_os = "linux", allow(dead_code))]` from `toggle_popover`.
     - The `Core.blur_hidden_at` field and its initializer in `Core::new`.
     - The `WindowEvent::Focused(false) if window.label() == "popover"` match arm in
       `on_window_event`. Put the attribute on the arm.
     - Imports that become unused on Linux: `Instant`, `Duration`,
       `PhysicalPosition`, `PhysicalSize` and `WebviewWindow`. Split them into a
       separate cfg-gated `use`.
  7. In `lib.rs`, add `#[cfg(test)] mod tests` with a test
     `linux_conf_only_overrides_windows_with_identical_settings`. It parses
     `include_str!("../tauri.conf.json")` and `include_str!("../tauri.linux.conf.json")`
     with `serde_json`, and asserts that:
     - the Linux file's only top-level key is `app`, and `app`'s only key is
       `windows`;
     - the Linux window labels are exactly `["settings"]`;
     - that object equals the base `settings` window (`serde_json::Value` equality);
     - the base window labels still contain `"popover"`.
- Acceptance: the tray menu on Linux has no "ウィンドウで開く" item. All four entry
  points open `now-playing` on Linux. `cargo build` has 0 warnings. The new test
  passes. `tauri.conf.json` is unchanged.
- Verify: `cd src-tauri && cargo build 2>&1 | tee /dev/stderr | grep -c '^warning' | grep -qx 0 && cargo test && ! grep -n 'open_window' src/lib.rs && git diff --quiet -- tauri.conf.json`

### Task 2: Add the `autostart` field to Config and keep it on every write

- Files to touch: `src-tauri/src/config.rs`, `src-tauri/src/commands.rs`
- Files NOT to touch: `src-tauri/src/lib.rs`, `src/**`, `src-tauri/Cargo.toml`, the body of `ConfigStore::save()` (no change to the 0600 or atomic-write logic)
- New dependencies: none
- Steps:
  1. In `config.rs`, add this to `Config` (it keeps the struct's existing
     `#[serde(rename_all = "camelCase", default)]`):
     ```rust
     /// Start at OS login. `None` = no saved preference yet.
     #[serde(skip_serializing_if = "Option::is_none")]
     pub autostart: Option<bool>,
     ```
  2. Add `pub persist_blocked: bool` to `ConfigStore`. In `load()`, set it like this:
     - `read_to_string` returns `NotFound`: `false`, and use defaults.
     - Any other read error: `true`, use defaults, and log
       `eprintln!("[akremote] config.json unreadable: {e}")`.
     - Read succeeds but `serde_json::from_str` fails: `true`, use defaults, and log
       `eprintln!("[akremote] config.json unparsable: {e}")`.
     - Otherwise: `false`.
     
     Keep the `normalize_legacy` call. Factor the decision into a testable
     `fn parse_config(read: std::io::Result<String>) -> (Config, bool)`, which
     `load()` uses.
  3. In `commands::save_config`, before assigning, preserve the stored pref:
     `let mut config = config; config.autostart = store.config.autostart;` then
     `store.config = config;`. Add a doc comment saying that `autostart` belongs to
     `set_autostart` and the incoming value is ignored.
  4. In `commands::pair_device`, add `autostart: store.config.autostart,` to the
     `Config { .. }` literal.
  5. Add tests in `config.rs`:
     - `legacy_json_without_autostart_is_none`: parsing
       `{"token":"t","deviceId":null}` gives `autostart == None`.
     - `autostart_key_name`: serializing a `Config` with `Some(false)` gives a JSON
       object with key `"autostart"` = `false`, and parsing
       `{"autostart":true}` gives `Some(true)`.
     - `none_autostart_is_not_serialized`: the default config has no `autostart` key.
     - `parse_config_flags`: `NotFound` gives `(default, false)`; invalid JSON
       `"{"` gives `(default, true)`; another io error kind (e.g.
       `PermissionDenied`) gives `true`; valid JSON gives `false`.
- Acceptance: the existing tests and the new tests pass. A settings save or a pairing
  no longer drops `autostart`. A corrupt config.json sets `persist_blocked`.
- Verify: `cd src-tauri && cargo build && cargo test config::`

### Task 3: Register the autostart plugin, reconcile at startup, add commands

- Files to touch: `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/src/autostart.rs` (new), `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/gen/schemas/*.json` (regenerated by the build only, do not hand-edit)
- Files NOT to touch: `src-tauri/capabilities/**`, `src-tauri/tauri.conf.json`, `src-tauri/tauri.linux.conf.json`, `src-tauri/src/config.rs`, `src/**`, version fields
- New dependencies: `tauri-plugin-autostart = "2"` (resolves to 2.5.1, already in the local cargo registry; the orchestrator ensures it is fetched)
- Steps:
  1. In `Cargo.toml` `[dependencies]`, add `tauri-plugin-autostart = "2"` after
     `tauri-plugin-process`. Let `cargo build` update `Cargo.lock` and
     `gen/schemas`.
  2. Create `src-tauri/src/autostart.rs` with the following.
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq, Eq)]
     pub enum Action { Register, Unregister, None }
     /// (saved pref, OS registered) -> (OS action, pref to write; None = do not write)
     pub fn reconcile(pref: Option<bool>, registered: bool) -> (Action, Option<bool>)
     ```
     The full table:

     | pref | registered | result |
     |---|---|---|
     | None | false | (Register, Some(true)) |
     | None | true | (None, Some(true)) |
     | Some(true) | false | (Register, None) |
     | Some(true) | true | (None, None) |
     | Some(false) | true | (Unregister, None) |
     | Some(false) | false | (None, None) |

     Add `pub fn apply_at_startup(app: &tauri::AppHandle, store: &mut crate::config::ConfigStore)`.
     1. Get `registered` from `app.autolaunch().is_enabled()`. On `Err`, log
        `[akremote] autostart: is_enabled failed: {e}` and use `false`.
     2. Call `reconcile`.
     3. Run the action with `enable()` or `disable()`. On success, log
        `[akremote] autostart: registered` or `[akremote] autostart: unregistered`.
        On failure, log `[akremote] autostart: register failed: {e}` (or
        `unregister failed`). Do not return the error.
     4. If there is a pref to write, write it whether or not the OS call succeeded.
        A failed first-run registration is retried on the next start because the pref
        is then `Some(true)`. Writing means: if `store.persist_blocked`, log
        `[akremote] autostart: config.json unreadable, not saving preference`;
        otherwise set `store.config.autostart = pref` and call `store.save()`, logging
        `[akremote] autostart: saving preference failed: {e}` on error.

     The function must never panic. Add `#[cfg(test)]` tests, one per table row
     (6 tests, or one table-driven test with 6 asserted cases).
  3. In `lib.rs`, add `mod autostart;`. Register the plugin with
     `.plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))`
     after the process plugin. In `setup`, change the code to
     `let mut store = ConfigStore::load(config_dir); autostart::apply_at_startup(app.handle(), &mut store); let core = Arc::new(Core::new(store));`.
  4. In `commands.rs`, add these commands and register both in `generate_handler!`.
     ```rust
     #[tauri::command]
     pub fn get_autostart(app: AppHandle) -> Result<bool, String>
     // = app.autolaunch().is_enabled().map_err(|e| e.to_string())  (the real OS state)

     #[tauri::command]
     pub async fn set_autostart(app: AppHandle, state: State<'_, Arc<Core>>, enabled: bool) -> Result<bool, String>
     ```
     `set_autostart`:
     1. Call `enable()` or `disable()` first. On error, log
        `[akremote] set_autostart: {e}` and return `Err(e.to_string())` without
        saving.
     2. On success, take `state.config.write().await`. If `persist_blocked`, skip the
        save and log it. Otherwise set `config.autostart = Some(enabled)` and
        `save()`. A save error returns `Err("save_failed")`, but the OS state has
        already changed, and the UI re-reads it.
     3. Return `Ok(app.autolaunch().is_enabled().unwrap_or(enabled))`.
     
     Import with `use tauri_plugin_autostart::ManagerExt;`.
- Acceptance: the six reconcile cases are tested and pass. `cargo build` has 0
  warnings. No file under `capabilities/` changes. Setup cannot fail because of
  autostart.
- Verify: `cd src-tauri && cargo build 2>&1 | tee /dev/stderr | grep -c '^warning' | grep -qx 0 && cargo test autostart:: && git diff --quiet -- capabilities`

### Task 4: Add the 「OS起動時に起動」 toggle to the settings window

- Files to touch: `src/settings.html`, `src/settings.js`, `src/settings.css`
- Files NOT to touch: `src-tauri/**`, `src/popover.js`, `src/index.html`, `src/styles.css`
- New dependencies: none
- Steps:
  1. In `settings.html`, add a `<section>` between the pairing `<form>` and
     `<details class="advanced">` with `<h2>起動</h2>` and the following inside:
     ```html
     <label class="toggle-row">
       <span>OS起動時に起動</span>
       <input id="in-autostart" type="checkbox" role="switch">
     </label>
     <p class="toggle-note" id="autostart-note" role="status" aria-live="polite"></p>
     ```
  2. In `settings.css`, style `.toggle-row` and `.toggle-note` to match the existing
     style. Use a flex row with space-between; text 12–13px, colour `#c9ccd2`, weight
     600. Draw the checkbox as a switch with `appearance: none`, about 36x20px,
     rounded, and `var(--ak-red)` when checked. Copy the disabled opacity of 0.45 from
     `.btn:disabled`. Base `.toggle-note` on `.pair-note`, with an `.is-error` colour of
     `#ff7a8a`. Do not change existing rules.
  3. In `settings.js`:
     - Add `const autostartEl = $('in-autostart'); const autostartNoteEl = $('autostart-note');`.
     - Add `async function loadAutostart()`. It disables the checkbox, sets
       `autostartEl.checked = await invoke('get_autostart')`, and re-enables it. On
       error it sets the note to `自動起動の状態を取得できませんでした。` with
       `is-error` and leaves the checkbox disabled.
     - Call `loadAutostart()` from `load()`. `load()` already runs at startup and on
       `akr://settings-shown`. Call it separately so a failure does not block the rest
       of `load()`.
     - In the `change` listener: read `const want = autostartEl.checked`, disable the
       checkbox, and clear the note. Then call
       `invoke('set_autostart', { enabled: want })` and set `checked` from the
       returned bool. On error, show `自動起動の設定を変更できませんでした。` with
       `is-error`, then re-read the real state through `get_autostart`, falling back
       to `!want`. Re-enable the checkbox in `finally`.
  4. Do not change the `save_config` payload. It must not include `autostart`.
- Acceptance: the settings window shows the toggle with the real OS state. A failed
  change reverts the toggle and shows an error. The window remains usable at its
  fixed 580px height. The body is not `overflow: hidden`, so scrolling is acceptable.
- Verify: `node --check src/settings.js && grep -q 'id="in-autostart"' src/settings.html && grep -q "OS起動時に起動" src/settings.html && cd src-tauri && cargo build && cargo test`

### Task 5: Document the Linux window mode and autostart in the README

- Files to touch: `README.md`
- Files NOT to touch: everything else, including `docs/api.md` (it documents the HTTP API and is not affected)
- New dependencies: none
- Steps:
  1. Add a "Desktop behaviour" section after "What it can do" in `README.md` with
     these bullets:
     - Windows/macOS: a left click on the tray icon toggles the Now Playing popover,
       which hides when it loses focus.
     - Linux (Ubuntu/AppIndicator): tray clicks are not delivered, so Now Playing is
       window-only. "Now Playing を開く" in the tray menu, or launching the app a
       second time, opens a normal window.
     - Autostart: on by default (registered at first launch). Turn it off with
       「OS起動時に起動」 in Settings. The method is LaunchAgent on macOS, the Run
       registry key on Windows, and `~/.config/autostart` on Linux (the AppImage path
       when run as an AppImage).
  2. Keep the English prose style of the existing README. Do not edit the version or
     Status lines.
- Acceptance: the README describes both behaviours accurately.
- Verify: `grep -q 'OS起動時に起動' README.md && cd src-tauri && cargo build && cargo test`
