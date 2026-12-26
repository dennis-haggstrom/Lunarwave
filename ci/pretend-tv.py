#!/usr/bin/env python3
"""A pretend TV provider for tests: a playlist and channels that never end.

Usage: pretend-tv.py <port> <folder with *.ts>

Every .ts file is a channel. Like a real one it is joined in the middle and
arrives no faster than it plays.
"""
import http.server
import pathlib
import re
import socketserver
import subprocess
import sys
import time

PORT, FOLDER = int(sys.argv[1]), pathlib.Path(sys.argv[2])
FILES = sorted(FOLDER.glob("*.ts"))
PACKET = 188


def seconds(f):
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(f)],
        capture_output=True, text=True, check=True)
    return float(out.stdout)


LENGTH = {f: seconds(f) for f in FILES}


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/list.m3u"):
            lines = ["#EXTM3U"]
            for i, f in enumerate(FILES):
                lines.append(f'#EXTINF:-1 tvg-id="c{i}" tvg-chno="{i + 1}" group-title="SE: TEST",SE: {f.stem}')
                lines.append(f"http://127.0.0.1:{PORT}/{i}")
            body = "\n".join(lines).encode()
            self.send_response(200)
            self.send_header("Content-Type", "audio/x-mpegurl")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        m = re.fullmatch(r"/(\d+)", self.path)
        if not m or int(m[1]) >= len(FILES):
            self.send_error(404)
            return
        f = FILES[int(m[1])]
        data = f.read_bytes()
        rate = len(data) / LENGTH[f]
        self.send_response(200)
        self.send_header("Content-Type", "video/mp2t")
        self.end_headers()
        # Not at a key picture: about a third of the way in.
        at = len(data) // 3 // PACKET * PACKET
        start, sent = time.monotonic(), 0
        try:
            while True:
                # Two seconds at once, then as fast as it plays.
                due = int((time.monotonic() - start + 2) * rate) - sent
                n = min(due // PACKET * PACKET, len(data) - at)
                if n > 0:
                    self.wfile.write(data[at:at + n])
                    sent += n
                    at += n
                    if at >= len(data):
                        at = 0
                time.sleep(0.04)
        except OSError:
            pass

    def log_message(self, fmt, *args):
        print(f"{time.strftime('%H:%M:%S')} {fmt % args}", flush=True)


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True


Server(("127.0.0.1", PORT), Handler).serve_forever()
