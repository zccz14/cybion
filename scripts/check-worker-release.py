#!/usr/bin/env python3
"""Fail a controller release before publishing broken Worker or eXe download links."""
import json
import os
from pathlib import Path
from urllib.request import Request, urlopen

root = Path(__file__).resolve().parents[1]
manifest = json.loads((root / "worker-release.json").read_text())
exe_manifest = json.loads((root / "exe-release.json").read_text())
headers = {"User-Agent": "cybion-release-check", "Accept": "application/vnd.github+json"}
if token := os.environ.get("GH_TOKEN"):
    headers["Authorization"] = "Bearer " + token


def released_assets(repository, tag):
    request = Request(f"https://api.github.com/repos/{repository}/releases/tags/{tag}", headers=headers)
    with urlopen(request, timeout=30) as response:
        release = json.load(response)
    assert not release["draft"] and not release["prerelease"], f"{repository} release must be stable and published"
    return {asset["name"] for asset in release["assets"]}


assets = released_assets("zccz14/cybion-worker", manifest["version"])
for platform in manifest["platforms"]:
    suffix = "zip" if platform["id"].startswith("windows") else "tar.gz"
    name = f"cybion-worker-{platform['id']}.{suffix}"
    assert name in assets and name + ".sha256" in assets, f"Missing release asset: {name}"

android = manifest.get("android")
if android:
    assets = released_assets("zccz14/cybion-worker-for-android", android["version"])
    for name in ("cybion-worker-android-aarch64.apk", "cybion-worker-android-aarch64.apk.sha256"):
        assert name in assets, f"Missing release asset: {name}"

exe_assets = released_assets("zccz14/eXe", exe_manifest["version"])
for entry in exe_manifest["desktop"] + exe_manifest.get("mobile", []) + exe_manifest["cli"]:
    name = entry["asset"]
    assert name in exe_assets and name + ".sha256" in exe_assets, f"Missing eXe release asset: {name}"
for name in ("install.sh", "install.ps1", "manifest.json", "manifest.json.sig"):
    assert name in exe_assets, f"Missing eXe release asset: {name}"

print(
    f"Verified Worker {manifest['version']}"
    + (f" + Android {android['version']}" if android else "")
    + f" + eXe {exe_manifest['version']} ({len(exe_manifest['desktop'])} desktop, {len(exe_manifest.get('mobile', []))} mobile, {len(exe_manifest['cli'])} CLI): all assets and checksums are published"
)
