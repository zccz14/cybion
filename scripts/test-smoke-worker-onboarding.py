#!/usr/bin/env python3
"""Exercise public smoke with an HTTP fixture that rejects unidentified clients."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread

class Handler(BaseHTTPRequestHandler):
    device_secret = None
    def log_message(self, *_args):
        pass
    def reply(self, status, value):
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(value).encode())
    def serve_asset(self, content_type, data):
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.end_headers()
        self.wfile.write(data)
    def handle_request(self):
        if self.headers.get("User-Agent") != "cybion-release-smoke/1.0":
            return self.reply(403, {"error": "explicit monitor identity required"})
        if self.path == "/api/config":
            return self.reply(200, {"version": "fixture"})
        if self.path == "/api/worker-release":
            return self.reply(200, {"version": "v0.1.4", "platforms": [1, 2, 3, 4, 5], "android": {"version": "v0.3.1", "release_url": "https://github.com/zccz14/cybion-worker-for-android/releases/tag/v0.3.1"}})
        if self.path == "/api/exe-release":
            return self.reply(200, {"version": "v0.13.0", "release_url": "https://github.com/zccz14/eXe/releases/tag/v0.13.0", "desktop": [1, 2, 3, 4], "mobile": [1, 2], "cli": [1, 2, 3, 4, 5]})
        if self.path.startswith("/worker-release/"):
            assets = {
                "/worker-release/v0.1.4/cybion-worker-linux-x86_64.tar.gz": ("application/octet-stream", "cybion-worker-linux-x86_64.tar.gz", b"fixture-release-archive"),
                "/worker-release/v0.3.1/cybion-worker-android-aarch64.apk": ("application/vnd.android.package-archive", "cybion-worker-android-aarch64.apk", b"fixture-android-apk"),
            }
            for route, (ctype, name, payload) in assets.items():
                if self.path == route:
                    return self.serve_asset(ctype, payload)
                if self.path == route + ".sha256":
                    return self.serve_asset("text/plain", f"{hashlib.sha256(payload).hexdigest()}  {name}\n".encode())
            return self.reply(404, {"error": "unknown release asset"})
        if self.path.startswith("/exe-release/"):
            assets = {
                "/exe-release/v0.13.0/exe-app-aarch64-apple-darwin.zip": ("application/zip", "exe-app-aarch64-apple-darwin.zip", b"fixture-exe-desktop"),
                "/exe-release/v0.13.0/exe-app-android-aarch64.apk": ("application/vnd.android.package-archive", "exe-app-android-aarch64.apk", b"fixture-exe-android"),
                "/exe-release/v0.13.0/exe-app-ios-aarch64.ipa": ("application/octet-stream", "exe-app-ios-aarch64.ipa", b"fixture-exe-ios"),
                "/exe-release/v0.13.0/exe-x86_64-unknown-linux-gnu.tar.gz": ("application/gzip", "exe-x86_64-unknown-linux-gnu.tar.gz", b"fixture-exe-cli"),
            }
            for route, (ctype, name, payload) in assets.items():
                if self.path == route:
                    return self.serve_asset(ctype, payload)
                if self.path == route + ".sha256":
                    return self.serve_asset("text/plain", f"{hashlib.sha256(payload).hexdigest()}  {name}\n".encode())
            return self.reply(404, {"error": "unknown eXe release asset"})
        if self.path == "/worker/v1/pairings" and self.command == "POST":
            value = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            Handler.device_secret = value["device_secret"]
            return self.reply(200, {"id": "fixture", "user_code": "ABCD-1234-EF56"})
        if self.path == "/worker/v1/pairings/fixture" and self.headers.get("Authorization") == "Bearer " + Handler.device_secret:
            return self.reply(200, {"status": "pending", "user_id": None})
        return self.reply(401, {"error": "unauthorized"})
    do_GET = handle_request
    do_POST = handle_request

server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
thread = Thread(target=server.serve_forever, daemon=True)
thread.start()
try:
    result = subprocess.run([sys.executable, str(Path(__file__).with_name("smoke-worker-onboarding.py")), f"http://127.0.0.1:{server.server_port}"], check=True, text=True, capture_output=True, timeout=15, env=dict(os.environ, NO_PROXY="localhost,127.0.0.1"))
    summary = json.loads(result.stdout)
    assert summary["controller_version"] == "fixture"
    assert summary["release_download"] == "verified"
    assert summary["android_download"] == "verified"
    assert summary["android_version"] == "v0.3.1"
    assert summary["exe_version"] == "v0.13.0"
    assert summary["exe_desktop_download"] == "verified"
    assert summary["exe_mobile_download"] == "verified"
    assert summary["exe_cli_download"] == "verified"
    assert summary["unauthorized_approval"] == "rejected"
    assert summary["wrong_device_proof"] == "rejected"
    print("Public smoke regression passed: explicit user agent on every request")
finally:
    server.shutdown()
    server.server_close()
    thread.join(timeout=5)
