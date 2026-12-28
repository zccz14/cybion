#!/usr/bin/env python3
"""Public production smoke: never grants a device access or logs credentials."""
import hashlib
import json
import secrets
import sys
from urllib.error import HTTPError
from urllib.request import Request, urlopen

base = sys.argv[1] if len(sys.argv) > 1 else "https://cybion.ntnl.io"
def request(path, *, data=None, token=None, expected=200):
    headers = {"Content-Type": "application/json", "User-Agent": "cybion-release-smoke/1.0"}
    if token:
        headers["Authorization"] = "Bearer " + token
    req = Request(base + path, data=None if data is None else json.dumps(data).encode(), headers=headers)
    try:
        response = urlopen(req, timeout=20)
    except HTTPError as error:
        assert error.code == expected, f"{path}: status {error.code}, expected {expected}"
        return None
    assert response.status == expected
    return json.load(response)
def download(path, expected=200):
    req = Request(base + path, headers={"User-Agent": "cybion-release-smoke/1.0"})
    try:
        response = urlopen(req, timeout=60)
    except HTTPError as error:
        assert error.code == expected, f"{path}: status {error.code}, expected {expected}"
        return None
    assert response.status == expected
    return response.read()
def verify_mirrored_asset(prefix, version, asset):
    archive = download(f"{prefix}/{version}/{asset}")
    checksum_text = download(f"{prefix}/{version}/{asset}.sha256").decode()
    fields = checksum_text.split()
    assert len(fields) == 2 and fields[1].lstrip("*") == asset, checksum_text
    assert hashlib.sha256(archive).hexdigest() == fields[0], f"mirrored {asset} checksum mismatch"

config = request("/api/config")
release = request("/api/worker-release")
assert len(release["platforms"]) == 5
verify_mirrored_asset("/worker-release", release["version"], "cybion-worker-linux-x86_64.tar.gz")
android = release.get("android")
assert android, "release manifest must declare the Android app"
verify_mirrored_asset("/worker-release", android["version"], "cybion-worker-android-aarch64.apk")
download(f"/worker-release/{release['version']}/cybion-worker-plan9-x86_64.tar.gz", expected=404)

exe_release = request("/api/exe-release")
assert len(exe_release["desktop"]) == 4
assert len(exe_release["mobile"]) == 2
assert len(exe_release["cli"]) == 5
verify_mirrored_asset("/exe-release", exe_release["version"], "exe-app-aarch64-apple-darwin.zip")
verify_mirrored_asset("/exe-release", exe_release["version"], "exe-app-android-aarch64.apk")
verify_mirrored_asset("/exe-release", exe_release["version"], "exe-app-ios-aarch64.ipa")
verify_mirrored_asset("/exe-release", exe_release["version"], "exe-x86_64-unknown-linux-gnu.tar.gz")
download(f"/exe-release/{exe_release['version']}/exe-plan9-x86_64.tar.gz", expected=404)

secret = secrets.token_hex(32)
started = request("/worker/v1/pairings", data={"device_secret": secret, "token_hash": hashlib.sha256(secrets.token_bytes(32)).hexdigest(), "hostname": "release-smoke-unapproved", "platform": "smoke-test", "version": "0.1.4"})
assert "access_token" not in started and "device_secret" not in started
poll = request("/worker/v1/pairings/" + started["id"], token=secret)
assert poll["status"] == "pending" and poll["user_id"] is None
request("/api/worker-pairings/" + started["user_code"], data={"label": "must-not-be-created"}, expected=401)
request("/worker/v1/pairings/" + started["id"], token=secrets.token_hex(32), expected=401)
print(json.dumps({"controller_version": config["version"], "worker_version": release["version"], "release_download": "verified", "platforms": 5, "android_version": android["version"], "android_download": "verified", "exe_version": exe_release["version"], "exe_desktop_download": "verified", "exe_mobile_download": "verified", "exe_cli_download": "verified", "pairing_status": "pending", "unauthorized_approval": "rejected", "wrong_device_proof": "rejected"}))
