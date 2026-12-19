#!/usr/bin/env python3
"""AKRemote stub server — a zero-dependency (python3 stdlib only) stand-in
for the AKScrobble RemoteServer, so the Tauri client can be developed and
demoed without the real SP3000 build.

Usage:
    python3 stub_server.py [port] [--host ADDR]
    # default 127.0.0.1:8765; use --host 0.0.0.0 only for a trusted LAN

Pairing: POST /api/pair accepts the FIXED demo code 482916 (any other code is
403, so the wrong-code path can be tried too) and issues a new random token,
which stays valid until the stub exits. Unlike the real server the demo code
never expires or rotates. The static token "dev-token" also still works, for
the manual setup form. Status JSON and errors follow docs/api.md.

Endpoints mirror the real API:
    POST /api/pair     no auth; {"code", "clientName"} -> {"token"}
    GET  /api/status   canned but live-updating playback status JSON
    GET  /api/events   SSE stream, pushes /api/status JSON every 2 s
    GET  /api/art      generated PNG artwork (changes per track)
    POST /api/control  logs the body and mutates the stub playback state
"""

import argparse
import json
import secrets
import struct
import sys
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN = "dev-token"
PAIRING_CODE = "482916"
VOLUME_MAX = 150
ISSUED_TOKENS = {TOKEN}

TRACKS = [
    {
        "title": "翠いカナリア",
        "artist": "三船栞子 (CV.小泉萌香)",
        "album": "Just Believe!!!",
        "albumArtist": "虹ヶ咲学園スクールアイドル同好会",
        "durationMs": 258000,
        "format": {"codec": "FLAC", "sampleRate": 96000, "bitDepth": 24},
        "art_rgb": (28, 52, 110),
    },
    {
        "title": "Misty Frosty Love",
        "artist": "桜内梨子 (CV.逢田梨香子), 渡辺 曜 (CV.斉藤朱夏)",
        "album": "Aqours CHRONICLE (2018-2020)",
        "albumArtist": "Aqours",
        "durationMs": 272000,
        "format": {"codec": "FLAC", "sampleRate": 48000, "bitDepth": 16},
        "art_rgb": (64, 96, 168),
    },
]


class Playback:
    """Tiny playback model: position derives from a base + monotonic clock."""

    def __init__(self):
        self.lock = threading.Lock()
        self.track_idx = 0
        self.playing = True
        self.base_pos_ms = 102000
        self.base_at = time.monotonic()
        self.volume = 92
        self.dar = {"enabled": True, "option": 1}
        self.shuffle_mode = 0
        self.repeat_mode = 0

    def position_ms(self):
        if self.playing:
            pos = self.base_pos_ms + int((time.monotonic() - self.base_at) * 1000)
        else:
            pos = self.base_pos_ms
        dur = TRACKS[self.track_idx]["durationMs"]
        return min(pos, dur)

    def freeze(self):
        self.base_pos_ms = self.position_ms()
        self.base_at = time.monotonic()

    def status(self):
        with self.lock:
            t = TRACKS[self.track_idx]
            doc = {
                "state": 3 if self.playing else 2,  # Android PlaybackState
                "stateName": "playing" if self.playing else "paused",
                "title": t["title"],
                "artist": t["artist"],
                "album": t["album"],
                "albumArtist": t["albumArtist"],
                "durationMs": t["durationMs"],
                "positionMs": self.position_ms(),
                "speed": 1.0 if self.playing else 0.0,
                "trackNumber": 3,
                "numTracks": 12,
                "volume": self.volume,
                "volumeMax": VOLUME_MAX,
                "battery": {"level": 73, "charging": False},
                "dar": dict(self.dar),
                "shuffleMode": self.shuffle_mode,
                "repeatMode": self.repeat_mode,
                "format": dict(t["format"]),
            }
            return doc

    def control(self, body):
        action = body.get("action")
        with self.lock:
            if action == "play":
                self.freeze()
                self.playing = True
            elif action == "pause":
                self.freeze()
                self.playing = False
            elif action == "next":
                self.track_idx = (self.track_idx + 1) % len(TRACKS)
                self.base_pos_ms = 0
                self.base_at = time.monotonic()
            elif action == "prev":
                self.track_idx = (self.track_idx - 1) % len(TRACKS)
                self.base_pos_ms = 0
                self.base_at = time.monotonic()
            elif action == "seek":
                self.base_pos_ms = int(body.get("value", 0))
                self.base_at = time.monotonic()
            elif action == "setVolume":
                self.volume = max(0, min(VOLUME_MAX, int(body.get("value", self.volume))))
            elif action == "shuffle":
                if "value" in body:
                    val = body["value"]
                    if isinstance(val, bool) or not isinstance(val, int) or val not in (0, 1):
                        return {"error": "invalid_value"}
                    self.shuffle_mode = val
                else:
                    self.shuffle_mode = 1 - self.shuffle_mode
            elif action == "repeat":
                if "value" in body:
                    val = body["value"]
                    if isinstance(val, bool) or not isinstance(val, int) or val not in (0, 1, 2):
                        return {"error": "invalid_value"}
                    self.repeat_mode = val
                else:
                    self.repeat_mode = {0: 2, 2: 1, 1: 0}.get(self.repeat_mode, 0)
            elif action == "setDar":
                if "darEnabled" in body:
                    self.dar["enabled"] = bool(body["darEnabled"])
                if "darOption" in body:
                    self.dar["option"] = int(body["darOption"])
            elif action == "jumpToIndex":
                self.base_pos_ms = 0
                self.base_at = time.monotonic()
        return {"ok": True}


PLAYBACK = Playback()


def make_png(rgb, size=300):
    """Generate a simple gradient PNG with a crimson disc, stdlib only."""
    rows = []
    for y in range(size):
        row = bytearray()
        row.append(0)  # filter: none
        for x in range(size):
            fx, fy = x / size, y / size
            r = int(rgb[0] + 40 * fx + 20 * fy)
            g = int(rgb[1] + 30 * fx)
            b = int(rgb[2] + 30 * (1 - fy))
            dx, dy = fx - 0.5, fy - 0.5
            if dx * dx + dy * dy < 0.045:
                r, g, b = 224, 36, 60
            row += bytes((min(r, 255), min(g, 255), min(b, 255)))
        rows.append(bytes(row))
    raw = b"".join(rows)

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw))
    png += chunk(b"IEND", b"")
    return png


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # keep stdout focused on API traffic
        pass

    def _authorized(self):
        if self.headers.get("X-AKRemote-Token") in ISSUED_TOKENS:
            return True
        self._send_json(401, {"error": "unauthorized"})
        return False

    def _send_json(self, code, obj):
        body = json.dumps(obj).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/api/status":
            if self._authorized():
                self._send_json(200, PLAYBACK.status())
        elif self.path == "/api/art":
            if not self._authorized():
                return
            with PLAYBACK.lock:
                rgb = TRACKS[PLAYBACK.track_idx]["art_rgb"]
            png = make_png(rgb)
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(png)))
            self.end_headers()
            self.wfile.write(png)
        elif self.path == "/api/events":
            if not self._authorized():
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "keep-alive")
            self.end_headers()
            peer = self.client_address[1]
            print(f"[stub] events open :{peer}", flush=True)
            try:
                while True:
                    payload = json.dumps(PLAYBACK.status())
                    self.wfile.write(f"data: {payload}\n\n".encode("utf-8"))
                    self.wfile.flush()
                    time.sleep(2)
            except (BrokenPipeError, ConnectionResetError):
                pass
            finally:
                print(f"[stub] events close :{peer}", flush=True)
        else:
            self._send_json(404, {"error": "not found"})

    def _read_json(self):
        """The request body as a dict, or None after answering 400."""
        length = int(self.headers.get("Content-Length", 0))
        raw = self.rfile.read(length) if length else b"{}"
        try:
            body = json.loads(raw.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            body = None
        if not isinstance(body, dict):
            self._send_json(400, {"error": "invalid_json"})
            return None
        return body

    def _pair(self):
        body = self._read_json()
        if body is None:
            return
        # Neither the code nor the token is ever printed.
        if body.get("code") != PAIRING_CODE:
            print("[stub] POST /api/pair rejected", flush=True)
            self._send_json(403, {"error": "invalid_code"})
            return
        token = secrets.token_hex(18)
        ISSUED_TOKENS.add(token)
        print(f"[stub] POST /api/pair paired {body.get('clientName')!r}", flush=True)
        self._send_json(200, {"token": token})

    def do_POST(self):
        if self.path == "/api/pair":
            self._pair()
            return
        if self.path != "/api/control":
            self._send_json(404, {"error": "not found"})
            return
        if not self._authorized():
            return
        body = self._read_json()
        if body is None:
            return
        print(f"[stub] POST /api/control {body}", flush=True)
        res = PLAYBACK.control(body)
        self._send_json(400 if "error" in res else 200, res)


def main():
    parser = argparse.ArgumentParser(description="AKRemote stub server (development only)")
    parser.add_argument("port", nargs="?", type=int, default=8765)
    parser.add_argument("--host", default="127.0.0.1")
    args = parser.parse_args()
    port = args.port
    server = ThreadingHTTPServer((args.host, port), Handler)
    print(f"[stub] AKRemote stub server on http://{args.host}:{port}")
    print(f"[stub] pairing code: {PAIRING_CODE}  (manual token: {TOKEN})")
    print("[stub] enter this host and port under manual setup, then pair.")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
