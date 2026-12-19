# AKRemote ↔ AKScrobble RemoteServer API

Plain HTTP on the LAN. The server only accepts loopback / private-network peers.
Discovery is via mDNS service type `_akscrobble._tcp` (default port 8765).

All requests except `POST /api/pair` carry the client's token as the
`X-AKRemote-Token` header.

## Errors

Every error response is `{ "error": "<code>" }`.

| status | code | meaning |
|---|---|---|
| 400 | `bad_request`, `invalid_json` | malformed request |
| 400 | `missing_action`, `unknown_action`, `invalid_value`, `value_out_of_range`, `index_out_of_range`, `missing_fields`, `invalid_dar_enabled`, `invalid_dar_option` | rejected control body; nothing was executed |
| 400 | `missing_playlist_id` | `/api/library/tracks` without `playlistId` |
| 400 | `invalid_client_name` | `/api/pair` only |
| 401 | `unauthorized` | missing, wrong or revoked token |
| 403 | `invalid_code` | `/api/pair` only: wrong or expired code |
| 403 | `volume_not_permitted` | the system refused the volume change |
| 403 | `write_settings_not_granted` | DAR: WRITE_SETTINGS not granted to AKScrobble |
| 403 | `write_settings_rejected` | DAR: Android refused the write |
| 404 | `not_found`, `no_art` | |
| 409 | `unsupported_by_player`, `track_count_unknown` | action not possible right now |
| 413 | `body_too_large` | |
| 500 | `internal_error` | |
| 503 | `player_unavailable`, `audio_unavailable` | no connected player / audio service |

## POST /api/pair

Exchanges the 6-digit code shown in AKScrobble's Remote settings for a
long-term token. No token header.

```jsonc
// request
{ "code": "482916", "clientName": "MacBook Air" }
// 200
{ "token": "<long-term token>" }
```

- `code` is a string of exactly 6 digits. It is valid for 10 minutes and for one
  successful pairing. After 5 wrong attempts the server replaces it.
- `clientName` is 1–64 characters without control characters; the player lists
  paired clients under it. Pairing again with the same name replaces that
  client's token.
- "Disconnect" on the player revokes the client's token: later requests get 401
  and the client has to pair again.
- Errors: 403 `invalid_code`, 400 `invalid_client_name` / `invalid_json`.
- A server without pairing support answers 401 or 404.

## GET /api/status

```jsonc
{
  "player": "com.iriver.ak.music",      // package name, or null
  "connected": true,                    // player session linked
  "state": 3,                           // Android PlaybackState int
  "stateName": "playing",               // "paused", "stopped", "buffering", "none", …
  "title": "翠いカナリア",
  "artist": "三船栞子 (CV.小泉萌香)",
  "album": "Just Believe!!!",           // MediaStore-enriched server-side
  "albumArtist": "虹ヶ咲学園スクールアイドル同好会",
  "mediaId": 1234,                      // -1 when unknown
  "durationMs": 258000,
  "positionMs": 102000,                 // extrapolated by the server to "now"
  "positionAtWallMs": 1797662400000,    // server wall clock of positionMs
  "speed": 1.0,
  "trackNumber": 3,
  "numTracks": 12,
  "volume": 92,                         // STREAM_MUSIC index, or null
  "volumeMax": 150,                     // or null
  "battery": { "level": 73, "charging": false },     // or null
  "dar": { "enabled": true, "option": 1 },           // or null; 0 = PCM, 1 = DSD
  "shuffleMode": 1,                     // 0=off, 1=on, null=unknown
  "repeatMode": 2,                      // 0=off, 2=all, 1=one, null=unknown
  "format": { "codec": "FLAC", "sampleRate": 96000, "bitDepth": 24 },
                                        // null unless AKMusic; bitDepth may be null
  "serverTimeMs": 1797662400000
}
```

Text fields may be null. `shuffleMode` is `0`=off, `1`=on; `repeatMode` is
`0`=off, `2`=all, `1`=one; `null` means the server could not read it (and
both fields are absent on older servers, which clients must treat as unknown).
Clients interpolate the position from `positionMs` + `speed`, counting from
when they received it.

## GET /api/art
Current track artwork (image/jpeg), 404 `no_art` when none.

## GET /api/events
SSE stream. Each `data:` frame is a full /api/status JSON document. A `: hb`
comment is sent after 15 s without data.

## POST /api/control
Body: `{ "action": ..., ... }`

| action | extra fields | meaning |
|---|---|---|
| play / pause / next / prev | — | transport |
| seek | `value` (ms) | absolute seek |
| setVolume | `value` (0–`volumeMax`) | AudioManager STREAM_MUSIC |
| shuffle | optional `value` (`0` \| `1`) | SET shuffle mode; without `value`, cycles from the real current state |
| repeat | optional `value` (`0` \| `1` \| `2`) | SET repeat mode (`0`=off, `2`=all, `1`=one); without `value`, cycles from the real current state (`0` → `2` → `1` → `0`) |
| setDar | `darEnabled` (bool) and/or `darOption` (0=PCM, 1=DSD) | Settings.System dar_enable / dar_option. **Not used by the v1 client** (see below) |
| jumpToIndex | `value` (index) | playFromMediaId + CONTROLL_ACTION_OPTON extra |

Success: 200 `{ "ok": true }`. Errors: see the table above (an invalid `value` returns 400 `invalid_value`).

`setDar` (verified on-device 2026-12-19): writes to the non-public DAR keys in
Settings.System are rejected for non-privileged apps (403
`write_settings_rejected`) even with WRITE_SETTINGS granted, so DAR is
display-only in v1. The client reads `dar` from the status and never sends
`setDar`.

## GET /api/library/playlists
`{ "playlists": [{ "id", "name", "trackCount", "containsCurrentTrack" }], "currentPlaylistId"? }`.
`currentPlaylistId` is present only when exactly one playlist matches.

## GET /api/library/tracks?playlistId=N
`{ "playlistId": N, "tracks": [...] }`. Not used by the client yet; see the
server's `appendTrackJson` for the track fields.
