import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { CheckIcon, CopyIcon, DownloadIcon, KeyRoundIcon, MonitorIcon, RadioIcon, ShieldCheckIcon, SmartphoneIcon, TerminalIcon } from "lucide-react"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"
import { ConnectionCheck, CopyBlock } from "@/components/worker-connections"
import { exeCliInstallCommand, exeDownloadUrl, type Device, type ExeRelease } from "@/lib/worker-onboarding"
import { formattedTime } from "@zccz14/cybion-components/internal"

type Language = "zh" | "en"
type Request = <T>(path: string, init?: RequestInit) => Promise<T>

export type ExeDevice = { worker_id: string; label: string; address: string; status: "online" | "offline"; last_seen_at: number | null; platform?: string | null; version?: string | null; created_at: number }
export type ExeIdentity = { address: string; created_at: number; devices: ExeDevice[] }

const copy = {
  zh: {
    title: "eXe 设备", description: "推荐使用 eXe 连接你的电脑、手机或服务器：互相填写一次地址即完成端到端加密信任，命令与结果在 Cybion 云端签名、加解密，中继只搬运密封的信封。",
    installButton: "下载 / 安装 eXe", closeGuide: "收起安装引导",
    stepInstall: "1. 安装并启动 eXe", stepTrust: "2. 互相填写地址", stepCheck: "3. 检查并开始使用",
    installHint: "个人电脑推荐原生桌面客户端（系统托盘 + 控制面板），手机端提供 Android APK 与 iOS 未签名 IPA，无头服务器或容器使用 CLI。安装包均由 Cybion 站点代理，无需直连 GitHub。",
    desktopTab: "桌面客户端（推荐）", mobileTab: "移动端（Android / iOS）", cliTab: "无头服务器 / CLI",
    recommended: "推荐版本", notes: "发布说明", downloadDesktop: "下载桌面版", downloadMobile: "下载移动端", downloadCli: "下载 CLI", checksum: "SHA-256",
    desktopTipsMac: "macOS：解压 ZIP 后打开 eXe.app（首次运行若提示拦截，可在「系统设置 → 隐私与安全性」允许），常驻顶部状态栏。",
    desktopTipsWin: "Windows：解压 ZIP 后运行 eXe.exe，应用将常驻系统托盘。",
    desktopTipsLinux: "Linux：解压 tar.gz 后运行 exe-app，应用将常驻系统托盘（需 GTK4 / libadwaita）。",
    mobileTipsAndroid: "Android：直接下载安装 APK（arm64，Android 8.0+）；前台服务常驻保活，打开后在信任列表粘贴下方账号地址并复制本机地址。",
    mobileTipsIos: "iOS：提供未签名 IPA（可用 AltStore / SideStore / Sideloadly 或个人证书重签安装）；内置应用内 POSIX shell 引擎，工作目录通过「文件」App 共享，私钥独立隔离。",
    cliPlatform: "服务器平台", cliCommand: "下载、校验并启动（通过 Cybion 代理下载，在目标设备终端运行）",
    address: "本账号地址 (公钥)", addressHint: "私钥保存在 Cybion 云端，不会显示，也无法导出。在 eXe 桌面 / 手机客户端的「授权 / 信任列表」中添加下方地址，或在终端执行信任命令：",
    trust: "或在设备上执行", security: "完成双向信任并接入后，Cybion 可在目标设备的运行账户权限范围内执行命令并读取截图，并非每条命令都会再次弹窗确认。",
    add: "接入设备", addressLabel: "设备地址", addressPlaceholder: "eXe 桌面 / 手机客户端首页或 exe status 显示的地址", name: "设备名称 (可选)",
    connect: "接入", empty: "还没有接入 eXe 设备。", online: "在线", offline: "离线", lastSeen: "最后在线", never: "从未上线",
    waitingOnline: "设备当前未显示在线。请确认已在 eXe 客户端添加上方账号地址，并保持 eXe 在目标设备运行。",
    checkButton: "运行连接检查", version: "版本",
    editName: "设备名称", rename: "重命名", save: "保存", cancel: "取消",
    remove: "移除", removeConfirm: "移除后这台设备仍会信任本账号地址,但 Cybion 不再向它派发任务。确认移除?", copied: "已复制", copyFailed: "复制失败,请手动选择复制。", copy: "复制",
    capabilities: "eXe 设备支持命令执行、浏览器控制、桌面操作与看图（需 v0.8.0 及以上），并可在此运行连接检查。",
    invalid: "设备地址应为 32 字节公钥的 base58 形式 (43–44 个字符)。", retry: "重试",
  },
  en: {
    title: "eXe devices", description: "Recommended way to connect your computer, phone, or server: exchange addresses once for end-to-end encrypted trust. Commands and results are signed and sealed in the Cybion cloud; the relay only moves sealed envelopes.",
    installButton: "Download / install eXe", closeGuide: "Hide install guide",
    stepInstall: "1. Install and start eXe", stepTrust: "2. Exchange addresses", stepCheck: "3. Check and start using",
    installHint: "Use the native desktop app on personal computers, Android APK or unsigned iOS IPA on mobile devices, and the headless CLI on servers or containers. Downloads are mirrored through Cybion so no direct GitHub access is required.",
    desktopTab: "Desktop app (Recommended)", mobileTab: "Mobile app (Android / iOS)", cliTab: "Headless server / CLI",
    recommended: "Recommended", notes: "Release notes", downloadDesktop: "Download app", downloadMobile: "Download mobile", downloadCli: "Download CLI", checksum: "SHA-256",
    desktopTipsMac: "macOS: unzip and open eXe.app (allow it in System Settings → Privacy & Security on first launch); it stays in the menu bar.",
    desktopTipsWin: "Windows: unzip and run eXe.exe; it stays in the system tray.",
    desktopTipsLinux: "Linux: extract tar.gz and run exe-app; it stays in the system tray (requires GTK4 / libadwaita).",
    mobileTipsAndroid: "Android: install the arm64 APK directly (Android 8.0+); runs via a foreground service. Paste this account's address into the trust list and copy the device address.",
    mobileTipsIos: "iOS: unsigned IPA (re-sign with AltStore, SideStore, Sideloadly, or Xcode). Runs an in-process POSIX shell engine with Files app workspace sharing and isolated key storage.",
    cliPlatform: "Target platform", cliCommand: "Download, verify and start (mirrored via Cybion; run on the target device)",
    address: "This account's address (public key)", addressHint: "The private key stays in the Cybion cloud. It is never shown and cannot be exported. Add this address in the eXe desktop or mobile app's trust list, or run the command below on the device:",
    trust: "Or run on the device", security: "Once both sides trust each other, Cybion can run commands with the device's OS account permissions and read images without a per-command approval prompt.",
    add: "Connect a device", addressLabel: "Device address", addressPlaceholder: "address shown in eXe desktop/mobile app or `exe status`", name: "Device name (optional)",
    connect: "Connect", empty: "No eXe device connected yet.", online: "Online", offline: "Offline", lastSeen: "Last seen", never: "Never seen",
    waitingOnline: "Device is not online yet. Make sure you added this account's address in eXe and keep eXe running on the target device.",
    checkButton: "Run connection check", version: "Version",
    editName: "Device name", rename: "Rename", save: "Save", cancel: "Cancel",
    remove: "Remove", removeConfirm: "The device keeps trusting this account's address, but Cybion stops dispatching to it. Remove it?", copied: "Copied", copyFailed: "Copy failed; select the text and copy it manually.", copy: "Copy",
    capabilities: "An eXe device supports shell commands, browser control, desktop control, image reading, and connection checks (v0.8.0+).",
    invalid: "A device address is the base58 form of a 32-byte public key (43–44 characters).", retry: "Retry",
  },
} satisfies Record<Language, Record<string, string>>

function AddressBlock({ address, language }: { address: string; language: Language }) {
  const t = copy[language]
  const [status, setStatus] = useState<"idle" | "copied" | "failed">("idle")
  useEffect(() => setStatus("idle"), [address])
  return <div className="space-y-2">
    <div className="flex items-start gap-2 rounded-lg border bg-muted/40 p-3">
      <code className="min-w-0 flex-1 break-all text-xs leading-6">{address}</code>
      <Button size="icon-sm" variant="outline" aria-label={t.copy} onClick={async () => { try { await navigator.clipboard.writeText(address); setStatus("copied") } catch { setStatus("failed") } }}>{status === "copied" ? <CheckIcon /> : <CopyIcon />}</Button>
    </div>
    <p role="status" className="text-xs text-muted-foreground">{status === "copied" ? t.copied : status === "failed" ? t.copyFailed : ""}</p>
  </div>
}

function validAddress(value: string) { return /^[1-9A-HJ-NP-Za-km-z]{43,44}$/.test(value.trim()) }

function asCheckDevice(device: ExeDevice): Device {
  return {
    id: device.worker_id,
    label: device.label,
    created_at: device.created_at,
    last_seen_at: device.last_seen_at,
    status: device.status,
    kind: "exe",
    address: device.address,
    version: device.version,
  }
}

export function ExeDevices({ language, request, sessionId, showGuide = false, onShowGuideChange }: { language: Language; request: Request; sessionId: string | null | undefined; showGuide?: boolean; onShowGuideChange?: (open: boolean) => void }) {
  const t = copy[language]
  const client = useQueryClient()
  const [mode, setMode] = useState<"desktop" | "mobile" | "cli">("desktop")
  const [cliId, setCliId] = useState("x86_64-unknown-linux-gnu")
  const [address, setAddress] = useState("")
  const [label, setLabel] = useState("")
  const [expanded, setExpanded] = useState<string | null>(null)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editLabel, setEditLabel] = useState("")
  const [justConnectedId, setJustConnectedId] = useState<string | null>(null)
  const key = ["exe", sessionId]
  const identity = useQuery({ queryKey: key, queryFn: ({ signal }) => request<ExeIdentity>("/api/exe", { signal }), refetchInterval: 15000 })
  const exeRelease = useQuery({ queryKey: ["exe-release"], queryFn: ({ signal }) => request<ExeRelease>("/api/exe-release", { signal }), staleTime: 60000 })
  const connect = useMutation({
    mutationFn: () => request<ExeDevice>("/api/exe/devices", { method: "POST", body: JSON.stringify({ address: address.trim(), label: label.trim() || undefined }) }),
    onSuccess: (device) => {
      setAddress("")
      setLabel("")
      setJustConnectedId(device.worker_id)
      void client.invalidateQueries({ queryKey: key })
      void client.invalidateQueries({ queryKey: ["workers", sessionId] })
    },
  })
  const rename = useMutation({
    mutationFn: ({ id, label }: { id: string; label: string }) => request(`/api/workers/${id}`, { method: "PATCH", body: JSON.stringify({ label }) }),
    onSuccess: () => {
      setEditingId(null)
      void client.invalidateQueries({ queryKey: key })
      void client.invalidateQueries({ queryKey: ["workers", sessionId] })
    },
  })
  const remove = useMutation({
    mutationFn: (id: string) => request(`/api/workers/${id}`, { method: "DELETE" }),
    onSuccess: (_value, id) => {
      if (justConnectedId === id) setJustConnectedId(null)
      if (editingId === id) { setEditingId(null); rename.reset() }
      void client.invalidateQueries({ queryKey: key })
      void client.invalidateQueries({ queryKey: ["workers", sessionId] })
    },
  })
  const startRename = (device: ExeDevice) => {
    setEditingId(device.worker_id)
    setEditLabel(device.label)
    rename.reset()
  }
  const cancelRename = () => {
    setEditingId(null)
    rename.reset()
  }
  const error = connect.error || remove.error
  // A payload missing `devices` is a Controller that does not serve the list
  // yet: show the address and nothing else rather than failing the page.
  const devices = identity.data?.devices ?? []
  const command = identity.data?.address ? `exe trust ${identity.data.address}` : ""
  const origin = typeof window !== "undefined" ? window.location.origin : ""
  const selectedCli = exeRelease.data?.cli.find((item) => item.id === cliId) ?? exeRelease.data?.cli[0]
  const justConnected = justConnectedId ? devices.find((device) => device.worker_id === justConnectedId) : undefined
  const currentStep = justConnected ? 3 : address.trim().length > 0 ? 2 : 1

  const trustAndConnectBlock = <>
    <div className="space-y-2">
      <p className="text-sm font-medium">{t.address}</p>
      <p className="text-xs leading-5 text-muted-foreground">{t.addressHint}</p>
      {identity.data ? <AddressBlock address={identity.data.address} language={language} /> : identity.isLoading ? <Spinner /> : null}
      {command && <><p className="text-xs text-muted-foreground">{t.trust}</p><AddressBlock address={command} language={language} /></>}
    </div>
    {showGuide && <Alert><ShieldCheckIcon /><AlertDescription>{t.security}</AlertDescription></Alert>}
    <p className="text-xs leading-5 text-muted-foreground">{t.capabilities}</p>
    <form className="flex flex-col gap-3 sm:flex-row sm:flex-wrap sm:items-end" onSubmit={(event) => { event.preventDefault(); if (validAddress(address)) connect.mutate() }}>
      <div className="w-full space-y-1 sm:w-96"><label className="block text-xs text-muted-foreground" htmlFor="exe-address">{t.addressLabel}</label><Input id="exe-address" className="w-full font-mono" maxLength={64} placeholder={t.addressPlaceholder} value={address} onChange={(event) => setAddress(event.target.value)} /></div>
      <div className="w-full space-y-1 sm:w-44"><label className="block text-xs text-muted-foreground" htmlFor="exe-label">{t.name}</label><Input id="exe-label" className="w-full" maxLength={80} value={label} onChange={(event) => setLabel(event.target.value)} /></div>
      <Button className="self-start sm:self-auto" disabled={!validAddress(address) || connect.isPending}>{connect.isPending && <Spinner />}{t.connect}</Button>
    </form>
    {address.trim().length > 0 && !validAddress(address) && <p className="text-xs text-muted-foreground">{t.invalid}</p>}
    {error && <Alert variant="destructive"><AlertDescription>{error instanceof Error ? error.message : String(error)}</AlertDescription></Alert>}
    {identity.error && <div className="space-y-2"><Alert variant="destructive"><AlertDescription>{identity.error instanceof Error ? identity.error.message : String(identity.error)}</AlertDescription></Alert><Button variant="outline" onClick={() => void identity.refetch()}>{t.retry}</Button></div>}
  </>

  const deviceList = devices.length > 0 ? <ul className="divide-y rounded-lg border">
    {devices.map((device) => {
      const isEditing = editingId === device.worker_id
      return <li key={device.worker_id} className="flex flex-col gap-1 px-3 py-2">
        <div className="flex flex-wrap items-center gap-2">
          <KeyRoundIcon className="size-3.5 shrink-0 text-muted-foreground" />
          {isEditing ? <form className="flex min-w-56 flex-1 items-center gap-2" onSubmit={(event) => { event.preventDefault(); const trimmed = editLabel.trim(); if (trimmed) rename.mutate({ id: device.worker_id, label: trimmed }) }}>
            <Input aria-label={t.editName} autoFocus className="h-8 min-w-0 flex-1" maxLength={80} value={editLabel} onChange={(event) => setEditLabel(event.target.value)} onKeyDown={(event) => { if (event.key === "Escape") cancelRename() }} />
            <Button type="submit" size="sm" className="shrink-0" disabled={rename.isPending || !editLabel.trim()}>{rename.isPending && <Spinner />}{t.save}</Button>
            <Button type="button" size="sm" variant="ghost" className="shrink-0" disabled={rename.isPending} onClick={cancelRename}>{t.cancel}</Button>
          </form> : <p className="min-w-0 flex-1 truncate font-medium">{device.label}</p>}
          {device.version && <Badge variant="outline">{t.version}: {device.version}</Badge>}
          <span className="flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground"><span aria-hidden className={`size-1.5 rounded-full ${device.status === "online" ? "bg-emerald-500" : "bg-muted-foreground/40"}`} />{device.status === "online" ? t.online : t.offline}</span>
          <Button size="sm" variant="ghost" onClick={() => setExpanded(expanded === device.worker_id ? null : device.worker_id)}>{t.checkButton}</Button>
          {!isEditing && <Button size="sm" variant="ghost" onClick={() => startRename(device)}>{t.rename}</Button>}
          <Button size="sm" variant="ghost" className="text-muted-foreground" disabled={remove.isPending} onClick={() => { if (window.confirm(t.removeConfirm)) remove.mutate(device.worker_id) }}>{t.remove}</Button>
        </div>
        {isEditing && rename.error && <Alert variant="destructive" className="mt-1"><AlertDescription>{rename.error instanceof Error ? rename.error.message : String(rename.error)}</AlertDescription></Alert>}
        <code className="break-all pl-5 text-xs text-muted-foreground">{device.address}</code>
        <p className="pl-5 text-xs text-muted-foreground">{t.lastSeen}: {device.last_seen_at ? formattedTime(language, device.last_seen_at) : t.never}</p>
        {expanded === device.worker_id && <div className="mt-2 border-t pt-3 pl-5"><ConnectionCheck device={asCheckDevice(device)} language={language} request={request} sessionId={sessionId} /></div>}
      </li>
    })}
  </ul> : null

  return <section role="region" aria-label={t.title} className="space-y-4">
    {showGuide && <>
      <ol className="grid grid-cols-3 gap-2 text-xs sm:text-sm" aria-label={t.title}>{[t.stepInstall, t.stepTrust, t.stepCheck].map((step, i) => <li key={step} aria-current={i + 1 === currentStep ? "step" : undefined} className={`rounded-lg border p-3 ${i + 1 === currentStep ? "border-primary bg-primary/5 font-medium" : "text-muted-foreground"}`}>{step}</li>)}</ol>
      <Card>
        <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div className="space-y-1.5"><CardTitle className="flex flex-wrap items-center gap-2"><span>{t.stepInstall}</span>{exeRelease.data && <Badge variant="outline">{t.recommended} {exeRelease.data.version}</Badge>}</CardTitle><CardDescription>{t.installHint}</CardDescription></div>
          {exeRelease.data && <a className="shrink-0 text-xs underline underline-offset-4" href={exeRelease.data.release_url} target="_blank" rel="noreferrer">{t.notes}</a>}
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="flex flex-wrap gap-2" role="tablist" aria-label={t.stepInstall}>
            <Button type="button" size="sm" variant={mode === "desktop" ? "default" : "outline"} role="tab" aria-selected={mode === "desktop"} onClick={() => setMode("desktop")}><MonitorIcon />{t.desktopTab}</Button>
            {(exeRelease.data?.mobile?.length ?? 0) > 0 && <Button type="button" size="sm" variant={mode === "mobile" ? "default" : "outline"} role="tab" aria-selected={mode === "mobile"} onClick={() => setMode("mobile")}><SmartphoneIcon />{t.mobileTab}</Button>}
            <Button type="button" size="sm" variant={mode === "cli" ? "default" : "outline"} role="tab" aria-selected={mode === "cli"} onClick={() => setMode("cli")}><TerminalIcon />{t.cliTab}</Button>
          </div>
          {exeRelease.error && <Alert variant="destructive"><AlertDescription>{exeRelease.error instanceof Error ? exeRelease.error.message : String(exeRelease.error)}</AlertDescription></Alert>}
          {exeRelease.isLoading && <Spinner />}
          {exeRelease.data && mode === "desktop" && <div className="space-y-3">
            <div className="grid gap-3 sm:grid-cols-2">
              {exeRelease.data.desktop.map((item) => <div key={item.id} className="flex flex-col justify-between gap-3 rounded-lg border bg-muted/20 p-3">
                <div><p className="text-sm font-medium">{item.label}</p><p className="mt-0.5 text-xs text-muted-foreground">{item.stack}</p></div>
                <div className="flex flex-wrap items-center gap-3">
                  <Button asChild size="sm" variant="outline"><a href={exeDownloadUrl(exeRelease.data, item.asset, origin)} download={item.asset}><DownloadIcon />{t.downloadDesktop}</a></Button>
                  <a className="text-xs text-muted-foreground underline underline-offset-4" href={exeDownloadUrl(exeRelease.data, `${item.asset}.sha256`, origin)} download={`${item.asset}.sha256`}>{t.checksum}</a>
                </div>
              </div>)}
            </div>
            <div className="space-y-1 rounded-lg border bg-muted/20 p-3 text-xs leading-5 text-muted-foreground">
              <p>{t.desktopTipsMac}</p>
              <p>{t.desktopTipsWin}</p>
              <p>{t.desktopTipsLinux}</p>
            </div>
          </div>}
          {exeRelease.data && mode === "mobile" && (exeRelease.data.mobile?.length ?? 0) > 0 && <div className="space-y-3">
            <div className="grid gap-3 sm:grid-cols-2">
              {(exeRelease.data.mobile ?? []).map((item) => <div key={item.id} className="flex flex-col justify-between gap-3 rounded-lg border bg-muted/20 p-3">
                <div><p className="text-sm font-medium">{item.label}</p><p className="mt-0.5 text-xs text-muted-foreground">{item.stack}</p></div>
                <div className="flex flex-wrap items-center gap-3">
                  <Button asChild size="sm" variant="outline"><a href={exeDownloadUrl(exeRelease.data, item.asset, origin)} download={item.asset}><DownloadIcon />{t.downloadMobile}</a></Button>
                  <a className="text-xs text-muted-foreground underline underline-offset-4" href={exeDownloadUrl(exeRelease.data, `${item.asset}.sha256`, origin)} download={`${item.asset}.sha256`}>{t.checksum}</a>
                </div>
              </div>)}
            </div>
            <div className="space-y-1 rounded-lg border bg-muted/20 p-3 text-xs leading-5 text-muted-foreground">
              <p>{t.mobileTipsAndroid}</p>
              <p>{t.mobileTipsIos}</p>
            </div>
          </div>}
          {exeRelease.data && mode === "cli" && selectedCli && <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-3">
              <Select value={selectedCli.id} onValueChange={setCliId}>
                <SelectTrigger className="w-full sm:w-72" aria-label={t.cliPlatform}><SelectValue /></SelectTrigger>
                <SelectContent>{exeRelease.data.cli.map((item) => <SelectItem key={item.id} value={item.id}>{item.label}</SelectItem>)}</SelectContent>
              </Select>
              <Button asChild size="sm" variant="outline"><a href={exeDownloadUrl(exeRelease.data, selectedCli.asset, origin)} download={selectedCli.asset}><DownloadIcon />{t.downloadCli}</a></Button>
              <a className="text-xs text-muted-foreground underline underline-offset-4" href={exeDownloadUrl(exeRelease.data, `${selectedCli.asset}.sha256`, origin)} download={`${selectedCli.asset}.sha256`}>{t.checksum}</a>
            </div>
            <p className="text-xs text-muted-foreground">{t.cliCommand}</p>
            <CopyBlock language={language} text={exeCliInstallCommand(exeRelease.data, selectedCli, origin, identity.data?.address)} />
          </div>}
        </CardContent>
      </Card>
      <Card>
        <CardHeader><CardTitle>{t.stepTrust}</CardTitle><CardDescription>{t.description}</CardDescription></CardHeader>
        <CardContent className="space-y-4">{trustAndConnectBlock}</CardContent>
      </Card>
      {justConnected && <Card>
        <CardHeader><CardTitle>{t.stepCheck}</CardTitle></CardHeader>
        <CardContent className="space-y-3">
          <ConnectionCheck automatic device={asCheckDevice(justConnected)} language={language} request={request} sessionId={sessionId} />
          {justConnected.status !== "online" && <p className="text-xs text-muted-foreground">{t.waitingOnline}</p>}
        </CardContent>
      </Card>}
      {devices.length > 0 && onShowGuideChange && <Button className="self-start" variant="ghost" onClick={() => onShowGuideChange(false)}>{t.closeGuide}</Button>}
    </>}
    {(!showGuide || devices.length > 0) && <Card>
      <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="space-y-1.5"><CardTitle className="flex items-center gap-2"><RadioIcon className="size-4" />{t.title}</CardTitle><CardDescription>{t.description}</CardDescription></div>
        {!showGuide && onShowGuideChange && <Button size="sm" variant="outline" onClick={() => onShowGuideChange(true)}><DownloadIcon />{t.installButton}</Button>}
      </CardHeader>
      <CardContent className="space-y-4">
        {deviceList}
        {identity.data && devices.length === 0 && <p className="text-sm text-muted-foreground">{t.empty}</p>}
        {!showGuide && trustAndConnectBlock}
      </CardContent>
    </Card>}
  </section>
}
