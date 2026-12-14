import { useEffect, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Link, useSearchParams } from "react-router-dom"
import { CheckIcon, CopyIcon, MonitorIcon, PlusIcon, RefreshCwIcon, ShieldCheckIcon } from "lucide-react"
import { LinkitUserInfo } from "linkit-react-components"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Spinner } from "@/components/ui/spinner"
import { ConceptHelp } from "@/components/onboarding"
import { onboardingCopy } from "@/lib/onboarding"
import { WorkerSharing } from "@/components/worker-sharing"
import { ExeDevices } from "@/components/exe-devices"
import { formattedTime } from "@zccz14/cybion-components/internal"
import { checkReady, ownedDevice, upgradeAvailable, upgradeTargetVersion, deviceStatus, normalizeCode, validCode, type Check, type Device, type Pairing, type Release } from "@/lib/worker-onboarding"

type Language = "zh" | "en"
type Request = <T>(path: string, init?: RequestInit) => Promise<T>
const copy = {
  zh: {
    shared: "与我共享", sharedBadge: "共享设备", sharedEmpty: "尚无与我共享的设备。", owner: "所有者", unknown: "状态未知 · 尚未实时查询", sharedHint: "共享设备列表来自本地缓存，在线状态和执行能力尚未验证。可在新 Thread 中按 Worker ID 查询并使用。设备所有者可以审计命令和结果。", share: "共享访问",
    workerVersion: "运行版本", versionUnknown: "等待版本上报", upgrade: "升级 Worker", upgradeConfirm: "升级将等待正在执行的任务与结果回传结束，校验官方发布包后重启 Worker，保留现有配置。确认升级此设备？", upgradePending: "正在等待任务结束或安装升级…", upgradeCompleted: "已确认目标版本上线", upgradeFailed: "升级失败，当前版本保留", manualUpgrade: "0.1.x 需要先手动安装 0.2.0，之后可在此远程升级。",
    title: "连接设备", description: "让 Cybion 在你的电脑或服务器上执行任务。推荐使用 eXe 桌面客户端，从下载到验证一步完成连接。",
    add: "连接新设备", legacyDevices: "Cybion Worker（旧版）", legacyBadge: "维护模式", legacyDescription: "已接入的旧版 Cybion Worker 仍可在此管理、远程升级、共享与运行连接检查；新设备请使用上方的 eXe。", legacyEmpty: "当前没有旧版 Cybion Worker；新设备请使用上方的 eXe。",
    security: "连接后，Cybion 可在目标设备的运行账户权限范围内执行命令，并使用可用的浏览器和桌面操作能力。不是每条命令都会再次弹窗确认。",
    approve: "旧版 Cybion Worker 配对授权", codeHint: "正在处理来自旧版 Cybion Worker 的配对链接。不要批准其他人发送的配对码。",
    confirm: "确认连接这台设备", cancel: "拒绝配对", name: "设备名称", verify: "核对设备信息和配对码一致后再授权。以下设备信息由 Worker 自报，并非身份认证证明。",
    expires: "有效期至", expired: "配对已过期。请在目标设备重新运行 Worker，获取新配对码。", cancelled: "已拒绝这次配对。需要连接时，请重新运行 Worker。",
    deviceMissing: "设备列表中尚未找到这台设备。请刷新列表；如果已移除设备，请在目标设备重新配对。",
    approved: "已授权，等待设备连接", waitingHint: "尚未收到这台设备的连接。请保持目标设备上的 Worker 运行；不要重复创建配对。",
    check: "检查并开始使用", checkButton: "运行连接检查", checking: "正在验证任务下发、命令执行和结果回传…", timedOut: "检查超时。可能是设备未运行或任务通道不可用；请检查设备状态与日志，然后重试。",
    ready: "命令执行已验证，可开始使用", notReady: "尚未通过执行检查", start: "开始使用这台设备", checkHint: "检查只运行固定的 echo 测试，不读取你的文件，不点击或输入桌面内容。",
    shell: "命令执行", browser: "浏览器控制", desktop: "桌面操作", not_checked: "未检查", missing_dependency: "缺少依赖", unsupported: "不适用", failed: "检查失败", capabilityReady: "可用",
    shell_ok: "固定测试命令执行成功。", shell_failed: "无法执行测试命令，请运行 doctor 查看本机诊断。",
    browser_installed: "已发现浏览器，但未启动或测试；这不代表浏览器控制已经可用。", browser_missing: "请安装 Chrome、Chromium 或 Edge，然后重新检查。",
    no_display: "未检测到 X11 显示会话，此环境不提供桌面操作。", desktop_permissions: "尚未验证系统权限。macOS 需在系统设置中检查辅助功能与自动化授权；Linux 需有受支持的桌面会话及 xdotool。",
    logs: "日志位于配置目录的 worker.log。默认配置目录：macOS/Linux 为 ~/.cybion；Windows 为 %USERPROFILE%\\.cybion。",
    waiting: "等待首次连接", online: "在线", offline: "离线", lastSeen: "最后连接", created: "创建于", rename: "重命名", save: "保存", remove: "移除", removeConfirm: "移除此设备会撤销连接凭证。正在本机执行的任务不会因此自动终止。确认移除？",
    retry: "重试", copied: "已复制", copy: "复制", copyFailed: "复制失败，请手动选择并复制内容。", close: "关闭", remaining: "你可以安全刷新页面，授权进度由服务端保存。", checkTime: "检查时间",
  },
  en: {
    shared: "Shared with me", sharedBadge: "Shared", sharedEmpty: "No devices shared with you yet.", owner: "Owner", unknown: "Unknown · not queried live", sharedHint: "Shared discovery is cached locally. Online status and execution capabilities are not verified. Start a new Thread to query and use this Worker by ID. The owner can audit commands and results.", share: "Share access",
    workerVersion: "Running version", versionUnknown: "Waiting for version report", upgrade: "Upgrade Worker", upgradeConfirm: "Wait for running tasks and result uploads, verify the official release, then restart Worker with its existing configuration. Upgrade this device?", upgradePending: "Waiting for tasks to finish or installing…", upgradeCompleted: "Target version confirmed online", upgradeFailed: "Upgrade failed; current version retained", manualUpgrade: "Install 0.2.0 manually once on a 0.1.x Worker; subsequent upgrades can be requested here.",
    title: "Connect a device", description: "Run Cybion tasks on your computer or server. Install the eXe desktop app, exchange addresses, and verify in one place.",
    add: "Connect a new device", legacyDevices: "Cybion Worker (Legacy)", legacyBadge: "Maintenance", legacyDescription: "Existing Cybion Workers can still be managed, upgraded, shared, and checked here. Use eXe above for new devices.", legacyEmpty: "No legacy Cybion Workers connected; use eXe above for new devices.",
    security: "Once connected, Cybion can execute commands with the Worker's OS account permissions and use available browser and desktop controls. This is not a per-command approval prompt.",
    approve: "Legacy Cybion Worker pairing", codeHint: "Reviewing a pairing link from an existing Cybion Worker. Do not approve codes sent by others.",
    confirm: "Confirm connection to this device", cancel: "Reject pairing", name: "Device name", verify: "Check that the device and code match before authorizing. Device details are self-reported, not proof of identity.",
    expires: "Expires at", expired: "Pairing expired. Run Worker on the target device again to get a new code.", cancelled: "Pairing rejected. Run Worker again when you want to connect.",
    deviceMissing: "Device not found in the list. Refresh the list; if it was removed, re-pair on the target device.",
    approved: "Authorized; waiting for device", waitingHint: "No connection received from this device yet. Keep Worker running on the target device; do not create another pairing.",
    check: "Check and start using", checkButton: "Run connection check", checking: "Checking task delivery, command execution and result upload…", timedOut: "Check timed out. The device may not be running or the task channel may be unavailable. Inspect status and logs, then retry.",
    ready: "Command execution verified; ready to use", notReady: "Execution not yet verified", start: "Start using this device", checkHint: "Runs only a fixed echo test. Does not read your files or click/type on your desktop.",
    shell: "Command execution", browser: "Browser control", desktop: "Desktop control", not_checked: "Not checked", missing_dependency: "Missing dependency", unsupported: "Not applicable", failed: "Check failed", capabilityReady: "Ready",
    shell_ok: "Fixed test command succeeded.", shell_failed: "Test command failed. Run doctor for local diagnostics.",
    browser_installed: "Browser found but not launched or tested; browser control is not yet verified.", browser_missing: "Install Chrome, Chromium or Edge, then check again.",
    no_display: "No X11 display session detected; desktop control is unavailable in this environment.", desktop_permissions: "OS permissions have not been verified. On macOS, check Accessibility and Automation in System Settings; Linux requires a supported desktop session and xdotool.",
    logs: "Logs: worker.log in the config directory. Default directory: ~/.cybion on macOS/Linux; %USERPROFILE%\\.cybion on Windows.",
    waiting: "Waiting for first connection", online: "Online", offline: "Offline", lastSeen: "Last connected", created: "Created", rename: "Rename", save: "Save", remove: "Remove", removeConfirm: "Removing this device revokes its credentials. It does not terminate commands already running locally. Remove device?",
    retry: "Retry", copied: "Copied", copy: "Copy", copyFailed: "Copy failed. Select and copy the text manually.", close: "Close", remaining: "You can safely refresh this page. Authorization progress is stored on the server.", checkTime: "Checked at",
  },
} satisfies Record<Language, Record<string, string>>

function ErrorNotice({ error }: { error: unknown }) { return error ? <Alert variant="destructive"><AlertDescription>{error instanceof Error ? error.message : String(error)}</AlertDescription></Alert> : null }

export function CopyBlock({ text, language }: { text: string; language: Language }) {
  const t = copy[language]
  const [status, setStatus] = useState<"idle" | "copied" | "failed">("idle")
  useEffect(() => setStatus("idle"), [text])
  return <div className="space-y-2"><div className="flex items-start gap-2 rounded-lg border bg-muted/40 p-3"><pre className="min-w-0 flex-1 overflow-x-auto whitespace-pre-wrap break-all text-xs leading-6">{text}</pre><Button size="icon-sm" variant="outline" aria-label={t.copy} onClick={async () => { try { await navigator.clipboard.writeText(text); setStatus("copied") } catch { setStatus("failed") } }}>{status === "copied" ? <CheckIcon /> : <CopyIcon />}</Button></div><p role="status" className="text-xs text-muted-foreground">{status === "copied" ? t.copied : status === "failed" ? t.copyFailed : ""}</p></div>
}

export function ConnectionCheck({ device, language, request, sessionId, automatic = false }: { device: Device; language: Language; request: Request; sessionId: string | null | undefined; automatic?: boolean }) {
  const t = copy[language]
  const client = useQueryClient()
  const key = ["worker-check", sessionId, device.id]
  const check = useQuery({ queryKey: key, queryFn: () => request<Check | null>(`/api/workers/${device.id}/check`), refetchInterval: (q) => q.state.data && ["queued", "delivered"].includes(q.state.data.status) ? 2000 : false })
  const run = useMutation({ mutationFn: () => request<Check>(`/api/workers/${device.id}/check`, { method: "POST" }), onSuccess: (value) => client.setQueryData(key, value) })
  useEffect(() => { if (automatic && device.status === "online" && check.isSuccess && check.data === null && run.status === "idle") run.mutate() }, [automatic, device.status, check.isSuccess, check.data, run])
  const busy = run.isPending || Boolean(check.data && ["queued", "delivered"].includes(check.data.status))
  const ready = checkReady(check.data, device)
  const result = check.data?.result
  const prompt = language === "zh" ? `请在 ${device.label}（worker_id: ${device.id}）上运行一个只输出系统名称的命令，不修改文件。` : `On ${device.label} (worker_id: ${device.id}), run a read-only command that prints the operating system name. Do not modify files.`
  return <div className="space-y-4">
    <div className="flex flex-wrap items-center gap-3"><Badge variant={ready ? "secondary" : "outline"}>{ready ? t.ready : t.notReady}</Badge><Button variant="outline" size="sm" disabled={busy || device.status !== "online"} onClick={() => run.mutate()}>{busy ? <Spinner /> : <RefreshCwIcon />}{t.checkButton}</Button></div>
    <p className="text-xs text-muted-foreground">{t.checkHint}</p>
    {busy && <p role="status" className="text-sm">{t.checking}</p>}
    {check.data?.status === "timed_out" && <Alert><AlertDescription>{t.timedOut}</AlertDescription></Alert>}
    <ErrorNotice error={check.error || run.error} />
    {result && <div className="grid gap-3 md:grid-cols-3">{(["shell", "browser", "desktop"] as const).map((kind) => {
      const capability = result[kind]
      const status = capability?.status ?? "not_checked"
      return <div className="rounded-lg border p-3" key={kind}><div className="flex items-center justify-between gap-2"><h4 className="text-sm font-medium">{t[kind]}</h4><Badge variant="outline">{status === "ready" ? t.capabilityReady : t[status]}</Badge></div><p className="mt-2 text-xs leading-5 text-muted-foreground">{capability && (t[capability.detail as keyof typeof t] ?? capability.detail)}</p></div>
    })}</div>}
    {check.data?.completed_at && <p className="text-xs text-muted-foreground">{t.checkTime}: {formattedTime(language, check.data.completed_at)}</p>}
    {ready && <Button asChild><Link to="/threads/new" state={{ initialInput: prompt }}>{t.start}</Link></Button>}
  </div>
}

type WorkerConnectionsProps = { language: Language; request: Request; sessionId: string | null | undefined; userId: string }
export function WorkerConnections(props: WorkerConnectionsProps) {
  return <WorkerConnectionsSession key={props.sessionId} {...props} />
}
function WorkerConnectionsSession({ language, request, sessionId, userId }: WorkerConnectionsProps) {
  const t = copy[language]
  const client = useQueryClient()
  const [params, setParams] = useSearchParams()
  const routeCode = normalizeCode(params.get("code") ?? "")
  const [showGuide, setShowGuide] = useState(false)
  const [name, setName] = useState("")
  const [confirmed, setConfirmed] = useState(false)
  const [expanded, setExpanded] = useState<string | null>(null)
  const [sharing, setSharing] = useState<string | null>(null)
  const [editing, setEditing] = useState<string | null>(null)
  const [editName, setEditName] = useState("")
  const workers = useQuery({ queryKey: ["workers", sessionId], queryFn: ({ signal }) => request<Device[]>("/api/workers", { signal }), refetchInterval: 3000 })
  const release = useQuery({ queryKey: ["worker-release"], queryFn: () => request<Release>("/api/worker-release"), staleTime: 60000 })
  const pairing = useQuery({ queryKey: ["worker-pairing", sessionId, routeCode], queryFn: () => request<Pairing>(`/api/worker-pairings/${routeCode}`), enabled: validCode(routeCode), retry: false, refetchInterval: (q) => q.state.data && ["pending", "approving"].includes(q.state.data.status) ? 5000 : false })
  useEffect(() => { setConfirmed(false); setName("") }, [routeCode])
  const approval = useMutation({ mutationFn: () => request<Pairing>(`/api/worker-pairings/${routeCode}`, { method: "POST", body: JSON.stringify({ label: name.trim() || pairing.data?.hostname }) }), onSuccess: (value) => { client.setQueryData(["worker-pairing", sessionId, value.user_code], value); void client.invalidateQueries({ queryKey: ["workers", sessionId] }) } })
  const cancel = useMutation({ mutationFn: () => request(`/api/worker-pairings/${routeCode}`, { method: "DELETE" }), onSuccess: () => { void pairing.refetch() } })
  const rename = useMutation({ mutationFn: ({ id, label }: { id: string; label: string }) => request(`/api/workers/${id}`, { method: "PATCH", body: JSON.stringify({ label }) }), onSuccess: () => { setEditing(null); void client.invalidateQueries({ queryKey: ["workers", sessionId] }) } })
  const remove = useMutation({ mutationFn: (id: string) => request(`/api/workers/${id}`, { method: "DELETE" }), onSuccess: () => { void client.invalidateQueries({ queryKey: ["workers", sessionId] }) } })
  const upgrade = useMutation({ mutationFn: (id: string) => request(`/api/workers/${id}/upgrade`, { method: "POST" }), onSuccess: () => { void client.invalidateQueries({ queryKey: ["workers", sessionId] }) } })
  const pairedDevice = workers.data?.find((device) => ownedDevice(device) && device.id === pairing.data?.worker_id)
  const legacyWorkers = workers.data?.filter((device) => ownedDevice(device) && device.kind !== "exe") ?? []
  const sharedWorkers = workers.data?.filter((device) => !ownedDevice(device)) ?? []
  const exeGuideOpen = showGuide || (workers.data !== undefined && workers.data.length === 0 && !routeCode)
  return <main className="mx-auto flex w-full max-w-5xl flex-col gap-6 p-4 md:p-6">
    <div className="flex flex-wrap items-start justify-between gap-4">
      <div>
        <div className="flex items-center gap-2"><h1 className="text-2xl font-semibold">{t.title}</h1><ConceptHelp topic="worker" language={language} /></div>
        <p className="mt-2 max-w-2xl text-sm text-muted-foreground">{t.description}</p>
        <p className="mt-2 max-w-2xl text-sm text-muted-foreground">{onboardingCopy[language].workerOptional}</p>
        <Button asChild size="sm" variant="outline" className="mt-3"><Link to="/threads/new">{onboardingCopy[language].threadAction}</Link></Button>
      </div>
      <Button onClick={() => { setShowGuide(true); setParams({}); approval.reset(); cancel.reset() }}><PlusIcon />{t.add}</Button>
    </div>
    <ErrorNotice error={workers.error || release.error} />
    {workers.error && <Button className="self-start" variant="outline" onClick={() => void workers.refetch()}>{t.retry}</Button>}
    {routeCode && <div className="space-y-4">
      <Card>
        <CardHeader className="flex flex-row items-start justify-between gap-3"><div><CardTitle>{t.approve}</CardTitle><CardDescription>{t.codeHint}</CardDescription></div><Button size="sm" variant="ghost" onClick={() => setParams({})}>{t.close}</Button></CardHeader>
        <CardContent className="space-y-4">
          <ErrorNotice error={pairing.error || approval.error || cancel.error} />
          {pairing.isFetching && !pairing.data && <Spinner />}
          {pairing.data && <div className="space-y-4" aria-live="polite">
            <div className="rounded-lg border p-4"><p className="font-medium">{pairing.data.hostname}</p><p className="mt-1 text-sm text-muted-foreground">{pairing.data.platform} · Worker {pairing.data.version}</p><p className="my-3 font-mono text-xl tracking-wider">{pairing.data.user_code}</p><p className="text-xs text-muted-foreground">{t.expires}: {formattedTime(language, pairing.data.expires_at)}</p></div>
            {["pending", "approving"].includes(pairing.data.status) && <><Alert><ShieldCheckIcon /><AlertDescription>{t.security}</AlertDescription></Alert><Input aria-label={t.name} maxLength={80} placeholder={pairing.data.hostname} value={name} onChange={(e) => setName(e.target.value)} /><label className="flex items-start gap-3 text-sm"><input type="checkbox" className="mt-1" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />{t.verify}</label><div className="flex flex-wrap gap-3"><Button disabled={!confirmed || approval.isPending || cancel.isPending} onClick={() => approval.mutate()}>{approval.isPending && <Spinner />}{t.confirm}</Button><Button variant="outline" disabled={approval.isPending || cancel.isPending || pairing.data.status === "approving"} onClick={() => cancel.mutate()}>{t.cancel}</Button></div></>}
            {pairing.data.status === "expired" && <Alert><AlertDescription>{t.expired}</AlertDescription></Alert>}
            {pairing.data.status === "cancelled" && <Alert><AlertDescription>{t.cancelled}</AlertDescription></Alert>}
            {pairing.data.status === "approved" && <p className="text-sm">{pairedDevice?.status === "online" ? t.online : t.approved}</p>}
            <p className="text-xs text-muted-foreground">{t.remaining}</p>
          </div>}
        </CardContent>
      </Card>
      {pairing.data?.status === "approved" && <Card><CardHeader><CardTitle>{t.check}</CardTitle></CardHeader><CardContent>{pairedDevice ? <ConnectionCheck automatic device={pairedDevice} language={language} request={request} sessionId={sessionId} /> : <div className="space-y-3"><p className="text-sm">{t.deviceMissing}</p><Button variant="outline" onClick={() => void workers.refetch()}>{t.retry}</Button></div>}{pairedDevice && pairedDevice.last_seen_at == null && <p className="mt-3 text-sm text-muted-foreground">{t.waitingHint}</p>}</CardContent></Card>}
    </div>}
    <ExeDevices language={language} request={request} sessionId={sessionId} showGuide={exeGuideOpen} onShowGuideChange={setShowGuide} />
    {legacyWorkers.length > 0 ? <Card className="border-dashed">
      <CardHeader><CardTitle className="flex flex-wrap items-center gap-2 text-base"><span>{t.legacyDevices}</span><Badge variant="outline">{t.legacyBadge}</Badge></CardTitle><CardDescription>{t.legacyDescription}</CardDescription></CardHeader>
      <CardContent className="space-y-3">
        <ErrorNotice error={rename.error || remove.error || upgrade.error} />
        {legacyWorkers.map((device) => <div key={device.id} className="rounded-xl border p-4"><div className="flex flex-wrap items-center gap-3"><MonitorIcon className="size-4" /><div className="min-w-0 flex-1">{editing === device.id ? <form className="flex gap-2" onSubmit={(e) => { e.preventDefault(); if (editName.trim()) rename.mutate({ id: device.id, label: editName.trim() }) }}><Input aria-label={t.name} value={editName} maxLength={80} onChange={(e) => setEditName(e.target.value)} /><Button size="sm" disabled={rename.isPending || !editName.trim()}>{t.save}</Button></form> : <p className="font-medium">{device.label}</p>}<p className="mt-1 text-xs text-muted-foreground">{device.last_seen_at ? t.lastSeen : t.created}: {formattedTime(language, device.last_seen_at ?? device.created_at)}</p></div><Badge variant="outline">{t[deviceStatus(device)]}</Badge><Badge variant="outline">{t.workerVersion}: {device.version ?? t.versionUnknown}</Badge><Button size="sm" variant="outline" disabled={upgrade.isPending || !upgradeAvailable(device, release.data)} onClick={() => { if (window.confirm(t.upgradeConfirm)) upgrade.mutate(device.id) }}>{t.upgrade}{upgradeTargetVersion(device, release.data) ? ` → ${upgradeTargetVersion(device, release.data)}` : ""}</Button><Button size="sm" variant="ghost" aria-expanded={sharing === device.id} onClick={() => setSharing(sharing === device.id ? null : device.id)}>{t.share}</Button><Button size="sm" variant="ghost" onClick={() => setExpanded(expanded === device.id ? null : device.id)}>{t.checkButton}</Button><Button size="sm" variant="ghost" onClick={() => { setEditing(device.id); setEditName(device.label) }}>{t.rename}</Button><Button size="sm" variant="ghost" disabled={remove.isPending} onClick={() => { if (window.confirm(t.removeConfirm)) remove.mutate(device.id) }}>{t.remove}</Button></div>{sharing === device.id && <WorkerSharing key={`${sessionId}:${device.id}`} language={language} request={request} sessionId={sessionId} userId={userId} workerId={device.id} />}{!device.can_upgrade && <p className="mt-2 text-xs text-muted-foreground">{t.manualUpgrade}</p>}{device.upgrade && <p role="status" className="mt-2 text-sm">{device.upgrade.status === "completed" ? t.upgradeCompleted : device.upgrade.status === "failed" ? t.upgradeFailed : t.upgradePending} {device.upgrade.error}</p>}{expanded === device.id && <div className="mt-4 border-t pt-4"><ConnectionCheck device={device} language={language} request={request} sessionId={sessionId} /><p className="mt-4 text-xs text-muted-foreground">{t.logs}</p></div>}</div>)}
      </CardContent>
    </Card> : <details className="rounded-xl border border-dashed px-4 py-3 text-muted-foreground">
      <summary className="cursor-pointer text-xs font-medium">{t.legacyDevices} · {t.legacyBadge}</summary>
      <p className="mt-2 text-xs leading-5">{t.legacyEmpty}</p>
    </details>}
    <Card><CardHeader><CardTitle>{t.shared}</CardTitle><CardDescription>{t.sharedHint}</CardDescription></CardHeader><CardContent className="flex flex-col gap-3">
      {workers.isLoading && <Spinner />}
      {sharedWorkers.length === 0 && <p className="text-sm text-muted-foreground">{t.sharedEmpty}</p>}
      {sharedWorkers.map((device) => <div key={device.id} className="flex flex-col gap-3 rounded-xl border p-4">
        <div className="flex flex-wrap items-center gap-2"><p className="min-w-0 flex-1 break-words font-medium">{device.label}</p><Badge variant="secondary">{t.sharedBadge}</Badge><Badge variant="outline">{t[deviceStatus(device)]}</Badge></div>
        {device.owner_user_id && <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground"><span>{t.owner}:</span><LinkitUserInfo userId={device.owner_user_id} compact /></div>}
        <code className="break-all text-xs text-muted-foreground">{device.id}</code>
        <Button className="self-start" asChild variant="outline"><Link to="/threads/new" state={{ initialInput: language === "zh" ? `请在共享设备 ${device.label}（worker_id: ${device.id}）上运行一个只输出系统名称的命令，不修改文件。` : `On shared device ${device.label} (worker_id: ${device.id}), run a read-only command that prints the operating system name. Do not modify files.` }}>{t.start}</Link></Button>
      </div>)}
    </CardContent></Card>
  </main>
}
