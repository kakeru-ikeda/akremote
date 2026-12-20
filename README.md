# AKRemote

A tray app (Windows / macOS / Ubuntu) that remote-controls music playing in
AK Music on an Astell&Kern SP3000 over the home LAN.

AKRemote talks to the **RemoteServer** feature built into
[AKScrobble](https://github.com/kakeru-ikeda/akscrobble) running on the player
itself. AKScrobble proxies the on-device MediaSession (via MediaBrowser), so no
notification-access permission is needed.

## What it can do (verified scope)

- Now Playing: title / artist / album (MediaStore-enriched), artwork, position
- Transport: play / pause / next / previous / seek
- Jump to any track inside the current playback context
- Library & playlist browsing (MediaStore), volume (0–150)
- DAR state display, including the PCM (352.8/384kHz) / DSD mode (read-only:
  Android rejects DAR writes from non-privileged apps)
- Shuffle / repeat toggles (show the state reported by the player; repeat-one
  shown with a "1" badge, unknown shown dimmed)

Out of scope (no entry point exists on the firmware): switching the playback
context (playlist) remotely, starting an out-of-context track, queue display.

## Desktop behaviour

- Windows/macOS: a left click on the tray icon toggles the Now Playing popover,
  which hides when it loses focus.
- Linux (Ubuntu/AppIndicator): tray clicks are not delivered, so Now Playing is
  window-only. "Now Playing を開く" in the tray menu, or launching the app a
  second time, opens a normal window.
- Autostart: on by default (registered at first launch). Turn it off with
  「OS起動時に起動」 in Settings. The method is LaunchAgent on macOS, the Run
  registry key on Windows, and `~/.config/autostart` on Linux (the AppImage path
  when run as an AppImage).

## Stack

- Client: Tauri v2, identifier `club.sukisuki.akremote`
- API: REST + SSE on the LAN, 6-digit code pairing, mDNS discovery (`_akscrobble._tcp`)
- Distribution & updates: Nyanstall (`https://nyanstall.sukisuki.club`),
  Tauri platform with minisign signatures (silent startup check and manual check from the tray menu)

## Status

Design and on-device feasibility verification are complete (2026-12-19).
Implementation in progress.
