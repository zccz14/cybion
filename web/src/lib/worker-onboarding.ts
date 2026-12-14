export type Platform = { id: string; label: string }
export type Release = { version: string; release_url: string; platforms: Platform[]; android?: { version: string; release_url: string } }
export type ExeDesktopPlatform = { id: string; label: string; stack: string; asset: string }
export type ExeCliPlatform = { id: string; label: string; asset: string }
export type ExeRelease = { version: string; release_url: string; desktop: ExeDesktopPlatform[]; cli: ExeCliPlatform[] }
export type Device = { id: string; label: string; created_at: number; last_seen_at?: number | null; status: "online" | "offline" | "unknown"; owner_user_id?: string; access?: "owner" | "shared"; kind?: "worker" | "exe"; address?: string | null; version?: string | null; can_upgrade?: boolean; upgrade_target?: string | null; upgrade?: { version: string; status: "queued" | "installing" | "completed" | "failed"; error: string | null } | null }
export type Pairing = { id: string; user_code: string; hostname: string; platform: string; version: string; expires_at: number; status: "pending" | "approving" | "approved" | "expired" | "cancelled"; worker_id: string }
export type Capability = { status: "ready" | "failed" | "not_checked" | "missing_dependency" | "unsupported"; detail: string }
export type Check = { id: string; worker_id: string; status: "queued" | "delivered" | "completed" | "timed_out"; created_at: number; completed_at: number | null; result: { shell?: Capability; browser?: Capability; desktop?: Capability; version?: string; platform?: string; arch?: string } | null }

export function normalizeCode(value: string) { return value.trim().replace(/[-\s]/g, "").toUpperCase().match(/.{1,4}/g)?.join("-") ?? "" }
export function validCode(value: string) { return /^[A-F0-9]{4}-[A-F0-9]{4}-[A-F0-9]{4}$/.test(normalizeCode(value)) }
// COMPATIBILITY: frontend fixtures predating sharing omit access. Remove this
// fallback once all typed fixtures declare access; production rows always include it.
export function ownedDevice(device: Device) { return device.access === "owner" || device.access === undefined }
export function deviceStatus(device: Device) { return !ownedDevice(device) || device.status === "unknown" ? device.status : device.last_seen_at == null ? "waiting" : device.status }
export function checkReady(check: Check | null | undefined, device: Device | undefined) {
  return Boolean(device && ownedDevice(device) && device.status === "online" && check?.worker_id === device.id && check.status === "completed" && check.result?.shell?.status === "ready")
}
// The Android app ships from cybion-worker-for-android on its own version line,
// so it joins the selector as one more platform backed by release.android.
export const ANDROID_PLATFORM = "android-aarch64"
export function platformOptions(release: Release) {
  return release.android ? [...release.platforms, { id: ANDROID_PLATFORM, label: "Android · arm64 (APK)" }] : release.platforms
}
export function platformVersion(release: Release, platform: string) {
  return platform === ANDROID_PLATFORM ? release.android?.version ?? null : release.version
}
export function releaseNotes(release: Release, platform: string) {
  return platform === ANDROID_PLATFORM ? release.android?.release_url ?? release.release_url : release.release_url
}
export function assetName(platform: string) { return `cybion-worker-${platform}.${platform === ANDROID_PLATFORM ? "apk" : platform.startsWith("windows") ? "zip" : "tar.gz"}` }
export function downloadUrl(release: Release, platform: string, origin: string) {
  const version = platformVersion(release, platform)
  const known = platform === ANDROID_PLATFORM ? Boolean(release.android) : release.platforms.some((item) => item.id === platform)
  if (!known || !version || !/^v\d+\.\d+\.\d+$/.test(version)) throw new Error("Invalid Worker release")
  return `${origin.replace(/\/+$/, "")}/worker-release/${version}/${assetName(platform)}`
}
export function runCommand(platform: string) { return platform.startsWith("windows") ? ".\\cybion-worker.exe run --background" : "./cybion-worker run --background" }
export function installCommand(release: Release, platform: string, origin: string) {
  if (platform === ANDROID_PLATFORM) throw new Error("Android installs from the APK, not a shell command")
  const url = downloadUrl(release, platform, origin)
  const asset = assetName(platform)
  const folder = `cybion-worker-${platform}`
  if (platform.startsWith("windows")) return `$ErrorActionPreference = 'Stop'\nInvoke-WebRequest '${url}' -OutFile '${asset}'\nInvoke-WebRequest '${url}.sha256' -OutFile '${asset}.sha256'\n$expected = ((Get-Content '${asset}.sha256') -split '\\s+')[0]\nif ((Get-FileHash '${asset}' -Algorithm SHA256).Hash -ne $expected) { throw 'Checksum mismatch' }\nExpand-Archive '${asset}' -DestinationPath '.'\n& '.\\${folder}\\cybion-worker.exe' run --background`
  const checksum = platform.startsWith("macos") ? "shasum -a 256 -c" : "sha256sum -c"
  return `curl -fL --retry 2 '${url}' -o '${asset}' &&\ncurl -fL --retry 2 '${url}.sha256' -o '${asset}.sha256' &&\n${checksum} '${asset}.sha256' &&\ntar -xzf '${asset}' &&\n'./${folder}/cybion-worker' run --background`
}

export function exeDownloadUrl(release: ExeRelease, asset: string, origin: string) {
  const known = release.desktop.some((item) => item.asset === asset || `${item.asset}.sha256` === asset) || release.cli.some((item) => item.asset === asset || `${item.asset}.sha256` === asset)
  if (!known || !/^v\d+\.\d+\.\d+$/.test(release.version)) throw new Error("Invalid eXe release")
  return `${origin.replace(/\/+$/, "")}/exe-release/${release.version}/${asset}`
}
export function exeCliInstallCommand(release: ExeRelease, platform: ExeCliPlatform, origin: string, trustAddress?: string) {
  const url = exeDownloadUrl(release, platform.asset, origin)
  const asset = platform.asset
  const trustArg = trustAddress ? ` --trust '${trustAddress}'` : ""
  if (platform.id.includes("windows")) {
    return `$ErrorActionPreference = 'Stop'\nInvoke-WebRequest '${url}' -OutFile '${asset}'\nInvoke-WebRequest '${url}.sha256' -OutFile '${asset}.sha256'\n$expected = ((Get-Content '${asset}.sha256') -split '\\s+')[0]\nif ((Get-FileHash '${asset}' -Algorithm SHA256).Hash -ne $expected) { throw 'Checksum mismatch' }\nExpand-Archive '${asset}' -DestinationPath '.' -Force\n& '.\\exe.exe'${trustArg}`
  }
  const checksum = platform.id.includes("apple-darwin") ? "shasum -a 256 -c" : "sha256sum -c"
  return `curl -fL --retry 2 '${url}' -o '${asset}' &&\ncurl -fL --retry 2 '${url}.sha256' -o '${asset}.sha256' &&\n${checksum} '${asset}.sha256' &&\ntar -xzf '${asset}' exe &&\n./exe${trustArg}`
}

export function upgradeTargetVersion(device: Device, release: Release | undefined) {
  return device.upgrade_target ?? release?.version ?? null
}
export function upgradeAvailable(device: Device, release: Release | undefined) {
  const recommendation = upgradeTargetVersion(device, release)
  if (!ownedDevice(device) || !recommendation || !device.can_upgrade || device.status !== "online" || ["queued", "installing"].includes(device.upgrade?.status ?? "")) return false
  const parse = (v: string) => /^v?\d+\.\d+\.\d+$/.test(v) ? v.replace(/^v/, "").split(".").map(Number) : null
  const current = parse(device.version ?? "")
  const target = parse(recommendation)
  if (!current || !target) return false
  for (let i = 0; i < 3; i++) {
    if (current[i] !== target[i]) return current[i] < target[i]
  }
  return false
}
