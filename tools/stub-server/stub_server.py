#!/usr/bin/env python3
"""AKRemote stub server — a zero-dependency (python3 stdlib only) stand-in
for the AKScrobble RemoteServer, so the Tauri client can be developed and
demoed without the real SP3000 build.

Usage:
    python3 stub_server.py [port] [--host ADDR] [--server-shape]
    # default 127.0.0.1:8765; use --host 0.0.0.0 only for a trusted LAN
    # --server-shape mimics RemoteServer (int state, {current,max} volume,
    # positionMs/enabled/option/index control fields)

Pairing token: dev-token  (sent as the X-AKRemote-Token header)

Endpoints mirror the real API:
    GET  /api/status   canned but live-updating playback status JSON
    GET  /api/events   SSE stream, pushes /api/status JSON every 2 s
    GET  /api/art      generated PNG artwork (changes per track)
    POST /api/control  logs the body and mutates the stub playback state
"""

import argparse
import json
import struct
import sys
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN = "dev-token"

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
        self.shuffle = False
        self.repeat = False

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
                "state": "playing" if self.playing else "paused",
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
                "battery": {"level": 73, "charging": False},
                "dar": dict(self.dar),
                "format": dict(t["format"]),
                "shuffle": self.shuffle,
                "repeat": self.repeat,
            }
            if SERVER_SHAPE:
                doc["state"] = 3 if self.playing else 2
                doc["volume"] = {"current": self.volume, "max": 150}
                del doc["shuffle"], doc["repeat"]
            return doc

    def control(self, body):
        action = body.get("action")
        if SERVER_SHAPE:
            names = {"positionMs": "value", "enabled": "darEnabled", "option": "darOption"}
            body = {names[k]: v for k, v in body.items() if k in names} | {
                k: v for k, v in body.items() if k in ("action", "value" if action == "setVolume" else "index")
            }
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
                self.volume = max(0, min(150, int(body.get("value", self.volume))))
            elif action == "shuffle":
                self.shuffle = not self.shuffle
            elif action == "repeat":
                self.repeat = not self.repeat
            elif action == "setDar":
                if "darEnabled" in body:
                    self.dar["enabled"] = bool(body["darEnabled"])
                if "darOption" in body:
                    self.dar["option"] = int(body["darOption"])
            elif action == "jumpToIndex":
                self.base_pos_ms = 0
                self.base_at = time.monotonic()
        return {"ok": True, "action": action}


SERVER_SHAPE = False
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
        if self.headers.get("X-AKRemote-Token") == TOKEN:
            return True
        self._send_json(401, {"error": "bad or missing X-AKRemote-Token"})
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

    def do_POST(self):
        if self.path != "/api/control":
            self._send_json(404, {"error": "not found"})
            return
        if not self._authorized():
            return
        length = int(self.headers.get("Content-Length", 0))
        raw = self.rfile.read(length) if length else b"{}"
        try:
            body = json.loads(raw.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            self._send_json(400, {"error": "invalid json"})
            return
        print(f"[stub] POST /api/control {body}", flush=True)
        self._send_json(200, PLAYBACK.control(body))


def main():
    global SERVER_SHAPE
    parser = argparse.ArgumentParser(description="AKRemote stub server (development only)")
    parser.add_argument("port", nargs="?", type=int, default=8765)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--server-shape", action="store_true")
    args = parser.parse_args()
    SERVER_SHAPE = args.server_shape
    port = args.port
    server = ThreadingHTTPServer((args.host, port), Handler)
    print(f"[stub] AKRemote stub server on http://{args.host}:{port}")
    print(f"[stub] pairing token: {TOKEN}  (header: X-AKRemote-Token)")
    print("[stub] point AKRemote's manual address at this host and port.")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
