# AKRemote ↔ AKScrobble RemoteServer API

All requests carry the pairing token as the `X-AKRemote-Token` header.
Discovery is via mDNS service type `_akscrobble._tcp`.

## GET /api/status

```jsonc
{
  "state": "playing" | "paused",        // or Android PlaybackState int
  "title": "翠いカナリア",
  "artist": "三船栞子 (CV.小泉萌香)",
  "album": "Just Believe!!!",           // MediaStore-enriched server-side
  "albumArtist": "虹ヶ咲学園スクールアイドル同好会",
  "durationMs": 258000,
  "positionMs": 102000,                 // + "speed" → client interpolates
  "speed": 1.0,
  "trackNumber": 3,
  "numTracks": 12,
  "volume": 92,                         // 0–150 (SP3000 STREAM_MUSIC scale)
  "battery": { "level": 73, "charging": false },
  "dar": { "enabled": true, "option": 1 },  // option: 0 = PCM, 1 = DSD
  "format": { "codec": "FLAC", "sampleRate": 96000, "bitDepth": 24 },
  "shuffle": false, "repeat": false     // not observable on AKMusic; may be omitted
}
```

## GET /api/art
Current track artwork (image/png or image/jpeg), 404 when none.

## GET /api/events
SSE stream. Each `data:` frame is a full /api/status JSON document.

## POST /api/control
Body: `{ "action": ..., ... }`

| action | extra fields | meaning |
|---|---|---|
| play / pause / next / prev | — | transport |
| seek | `value` (ms) | absolute seek |
| setVolume | `value` (0–150) | AudioManager STREAM_MUSIC |
| shuffle / repeat | — | AKMusic custom actions (state not observable) |
| setDar | `darEnabled` (bool), `darOption` (0=PCM, 1=DSD) | Settings.System dar_enable / dar_option |
| jumpToIndex | `value` (index) | playFromMediaId + CONTROLL_ACTION_OPTON extra |

Responses: 200 `{ "ok": true }`, 401 for a missing/wrong token.
