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

## Stack

- Client: Tauri v2, identifier `club.sukisuki.akremote`
- API: REST + SSE on the LAN, 6-digit code pairing, mDNS discovery (`_akscrobble._tcp`)
- Distribution & updates: Nyanstall (`https://nyanstall.sukisuki.club`),
  Tauri platform with minisign signatures (silent startup check and manual check from the tray menu)

## Status

Design and on-device feasibility verification are complete (2026-12-19).
Implementation in progress.
