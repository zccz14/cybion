import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"
import { ANDROID_PLATFORM, normalizeCode, validCode, deviceStatus, checkReady, downloadUrl, installCommand, platformOptions, platformVersion, releaseNotes, exeDownloadUrl, exeCliInstallCommand, type Device, type Check, type Release, type ExeRelease } from "../src/lib/worker-onboarding.ts"
const release: Release = JSON.parse(readFileSync(new URL("../../worker-release.json", import.meta.url), "utf8"))
const origin = "https://cybion.ntnl.io"
test("release manifest drives all five platform downloads and checksum commands", () => {
  assert.equal(release.platforms.length, 5)
  for (const p of release.platforms) {
    assert.ok(downloadUrl(release, p.id, origin).startsWith(`${origin}/worker-release/${release.version}/`))
    assert.match(installCommand(release, p.id, origin), /sha256|SHA256/)
    if (p.id.startsWith("windows")) assert.ok(downloadUrl(release, p.id, origin).endsWith(".zip"))
    else assert.match(installCommand(release, p.id, origin), /&&\ntar/)
  }
  assert.throws(() => downloadUrl(release, "unknown", origin))
})
test("the android app joins the selector with its own proxied APK release", () => {
  const options = platformOptions(release)
  assert.equal(options.filter((p) => p.id === ANDROID_PLATFORM).length, 1)
  assert.equal(options.length, release.platforms.length + 1)
  const version = release.android!.version
  const apk = downloadUrl(release, ANDROID_PLATFORM, origin)
  assert.equal(apk, `${origin}/worker-release/${version}/cybion-worker-android-aarch64.apk`)
  assert.equal(downloadUrl(release, ANDROID_PLATFORM, `${origin}//`), apk)
  assert.equal(platformVersion(release, ANDROID_PLATFORM), version)
  assert.equal(platformVersion(release, "linux-aarch64"), release.version)
  assert.equal(releaseNotes(release, ANDROID_PLATFORM), release.android!.release_url)
  assert.equal(releaseNotes(release, "linux-aarch64"), release.release_url)
  // An APK is installed by the device UI, never by a shell pipeline.
  assert.throws(() => installCommand(release, ANDROID_PLATFORM, origin))
  const withoutAndroid: Release = { ...release, android: undefined }
  assert.ok(!platformOptions(withoutAndroid).some((p) => p.id === ANDROID_PLATFORM))
  assert.equal(platformVersion(withoutAndroid, ANDROID_PLATFORM), null)
  assert.throws(() => downloadUrl(withoutAndroid, ANDROID_PLATFORM, origin))
  assert.throws(() => downloadUrl({ ...release, android: { version: "0.1.10", release_url: "" } }, ANDROID_PLATFORM, origin))
})

test("normalize pairing codes without accepting partial or non-hex values", () => {
  assert.equal(normalizeCode("abcd 1234-ef56"), "ABCD-1234-EF56")
  assert.ok(validCode("abcd1234ef56")); assert.ok(!validCode("1234")); assert.ok(!validCode("ZZZZ-1234-EF56"))
})
test("first connection and completed round trip are distinct from heartbeat online", () => {
  const device: Device = { id: "target", label: "Mac", created_at: 1, status: "offline" }
  assert.equal(deviceStatus(device), "waiting")
  device.last_seen_at = 2; assert.equal(deviceStatus(device), "offline")
  device.status = "online"; assert.equal(checkReady(null, device), false)
  const check: Check = { id: "test", worker_id: "other", status: "completed", created_at: 1, completed_at: 2, result: { shell: { status: "ready", detail: "shell_ok" } } }
  assert.equal(checkReady(check, device), false)
  check.worker_id = device.id; assert.equal(checkReady(check, device), true)
  check.status = "timed_out"; assert.equal(checkReady(check, device), false)
})
test("the guide is bilingual, requires explicit consent, and does not persist credentials", () => {
  const source = readFileSync(new URL("../src/components/worker-connections.tsx", import.meta.url), "utf8")
  assert.match(source, /checked=\{confirmed\}/)
  assert.match(source, /disabled=\{!confirmed/)
  assert.match(source, /await navigator.clipboard.writeText/)
  assert.doesNotMatch(source, /(?:localStorage|sessionStorage)\.setItem/)
  assert.match(source, /automatic && device.status === "online"/)
  const exeSource = readFileSync(new URL("../src/components/exe-devices.tsx", import.meta.url), "utf8")
  assert.match(exeSource, /mode === "desktop"/)
  assert.match(exeSource, /mode === "cli"/)
  assert.doesNotMatch(exeSource, /(?:localStorage|sessionStorage)\.setItem/)
})
test("late approval updates only the code actually approved, not the currently open guide", () => {
  const source = readFileSync(new URL("../src/components/worker-connections.tsx", import.meta.url), "utf8")
  assert.match(source, /client\.setQueryData\(\["worker-pairing", sessionId, value\.user_code\], value\)/)
})

test("remote upgrade requires capability, a newer recommendation, an online device and no pending upgrade", async () => {
  const { upgradeAvailable } = await import("../src/lib/worker-onboarding.ts")
  const device = { id: "device", label: "Device", created_at: 0, status: "online" as const, version: "0.2.0", can_upgrade: true }
  const release = { version: "v0.2.1", release_url: "", platforms: [] }
  assert.equal(upgradeAvailable(device, release), true)
  assert.equal(upgradeAvailable({ ...device, can_upgrade: false }, release), false)
  assert.equal(upgradeAvailable({ ...device, status: "offline" }, release), false)
  assert.equal(upgradeAvailable(device, { ...release, version: "v0.2.0" }), false)
  assert.equal(upgradeAvailable(device, { ...release, version: "v0.1.99" }), false)
  assert.equal(upgradeAvailable({ ...device, upgrade: { version: "v0.2.1", status: "installing", error: null } }, release), false)
})

test("device-specific upgrade targets follow the android app release", async () => {
  const { upgradeAvailable, upgradeTargetVersion } = await import("../src/lib/worker-onboarding.ts")
  const android = release.android
  assert.ok(android, "worker-release.json declares the android app release")
  assert.match(android.version, /^v\d+\.\d+\.\d+$/)
  assert.ok(android.release_url.includes("zccz14/cybion-worker-for-android"))
  assert.ok(android.release_url.endsWith(`/releases/tag/${android.version}`))
  const device: Device = { id: "android", label: "Phone", created_at: 0, status: "online", version: "0.1.6", can_upgrade: true, upgrade_target: android.version }
  assert.equal(upgradeTargetVersion(device, release), android.version)
  assert.equal(upgradeAvailable(device, release), true)
  assert.equal(upgradeAvailable({ ...device, version: android.version.replace(/^v/, "") }, release), false)
  assert.equal(upgradeTargetVersion({ ...device, upgrade_target: null }, release), release.version)
  assert.equal(upgradeAvailable({ ...device, upgrade_target: null, version: "0.1.0" }, release), true)
  assert.equal(upgradeAvailable({ ...device, upgrade_target: null, version: "0.1.0" }, undefined), false)
})

test("the upgrade button shows the device-specific target version", () => {
  const source = readFileSync(new URL("../src/components/worker-connections.tsx", import.meta.url), "utf8")
  assert.match(source, /upgradeTargetVersion\(device, release\.data\)/)
})

test("eXe release manifest drives proxied desktop and CLI downloads and trust install commands", () => {
  const exeRelease: ExeRelease = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
  assert.equal(exeRelease.desktop.length, 4)
  assert.equal(exeRelease.mobile?.length, 2)
  assert.equal(exeRelease.cli.length, 5)
  for (const app of [...exeRelease.desktop, ...(exeRelease.mobile ?? [])]) {
    const url = exeDownloadUrl(exeRelease, app.asset, origin)
    assert.equal(url, `${origin}/exe-release/${exeRelease.version}/${app.asset}`)
    assert.equal(exeDownloadUrl(exeRelease, `${app.asset}.sha256`, `${origin}//`), `${url}.sha256`)
  }
  const addr = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
  for (const cli of exeRelease.cli) {
    const url = exeDownloadUrl(exeRelease, cli.asset, origin)
    assert.ok(url.startsWith(`${origin}/exe-release/${exeRelease.version}/exe-`))
    const cmd = exeCliInstallCommand(exeRelease, cli, origin, addr)
    assert.match(cmd, /sha256|SHA256/)
    assert.ok(cmd.includes(`--trust '${addr}'`))
    assert.ok(cmd.includes(url))
  }
  assert.throws(() => exeDownloadUrl(exeRelease, "exe-plan9-x86_64.tar.gz", origin))
  assert.throws(() => exeDownloadUrl({ ...exeRelease, version: "0.12.1" }, exeRelease.desktop[0].asset, origin))
})

test("eXe devices support bilingual inline renaming via PATCH /api/workers/{id}", () => {
  const exeSource = readFileSync(new URL("../src/components/exe-devices.tsx", import.meta.url), "utf8")
  assert.match(exeSource, /method: "PATCH"/)
  assert.match(exeSource, /`\/api\/workers\/\$\{id\}`/)
  assert.match(exeSource, /rename: "重命名"/)
  assert.match(exeSource, /rename: "Rename"/)
  assert.match(exeSource, /save: "保存"/)
  assert.match(exeSource, /save: "Save"/)
  assert.match(exeSource, /cancel: "取消"/)
  assert.match(exeSource, /cancel: "Cancel"/)
})
