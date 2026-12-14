import { test, expect, type Page } from "@playwright/test"
import { readFileSync } from "node:fs"
const release = JSON.parse(readFileSync(new URL("../../worker-release.json", import.meta.url), "utf8"))
const exeRelease = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
const ADDRESS = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
async function fixture(page: Page, scenario = "success") {
  let approved = false
  let checking = false
  let posts = 0
  const created = Math.floor(Date.now()/1000)
  const device = { id: "target", label: "Fixture Mac", owner_user_id: "test-user", access: "owner", status: "online", created_at: created, last_seen_at: created }
  await page.route("**/api/**", async (route) => {
    const url = new URL(route.request().url())
    const path = url.pathname
    let body: unknown = {}
    if (path === "/api/me") body = { user_id: "test-user" }
    else if (path === "/api/worker-release") body = release
    else if (path === "/api/exe-release") body = exeRelease
    else if (path === "/api/exe") body = { address: ADDRESS, created_at: created, devices: [] }
    else if (path === "/api/workers") body = approved ? [device] : []
    else if (path.startsWith("/api/worker-pairings/")) {
      if (route.request().method() === "POST") { approved = true; posts++ }
      body = { id: "session", user_code: "ABCD-1234-EF56", hostname: "Fixture Mac", platform: "macos / aarch64", version: "0.1.4", expires_at: created+600, worker_id: "target", status: scenario === "expired" ? "expired" : approved ? "approved" : "pending" }
    } else if (path === "/api/workers/target/check") {
      if (route.request().method() === "POST") checking = true
      body = checking ? { id: "check", worker_id: "target", created_at: created, completed_at: created, status: scenario === "timeout" ? "timed_out" : "completed", result: scenario === "timeout" ? null : { shell: { status: "ready", detail: "shell_ok" }, browser: { status: "not_checked", detail: "browser_installed" }, desktop: { status: "not_checked", detail: "desktop_permissions" } } } : null
    }
    await route.fulfill({ json: body })
  })
  return { posts: () => posts }
}

test("new users are guided to install the eXe desktop app through Cybion's proxy instead of Cybion Worker", async ({ page }) => {
  await fixture(page)
  await page.setViewportSize({ width: 1280, height: 1100 })
  await page.goto("/e2e/fixture.html#/workers")
  await expect(page.getByRole("tab", { name: "桌面客户端（推荐）", selected: true })).toBeVisible()
  await expect(page.getByText(`推荐版本 ${exeRelease.version}`, { exact: true })).toBeVisible()
  const desktopLinks = page.getByRole("link", { name: "下载桌面版" })
  await expect(desktopLinks).toHaveCount(4)
  await expect(desktopLinks.first()).toHaveAttribute("href", new RegExp(`^https?://[^/]+/exe-release/${exeRelease.version}/exe-app-aarch64-apple-darwin\\.zip$`))
  await expect(desktopLinks.first()).toHaveAttribute("download", "exe-app-aarch64-apple-darwin.zip")
  await expect(page.getByRole("link", { name: "下载 Worker" })).toHaveCount(0)
  await expect(page.getByRole("link", { name: "下载 APK" })).toHaveCount(0)
  await expect(page.getByText("Cybion Worker（旧版） · 维护模式")).toBeVisible()
  await page.screenshot({ path: "test-results/exe-onboarding-desktop-zh.png", fullPage: true })
})

test("eXe CLI instructions and mobile layout remain usable in both languages", async ({ page }) => {
  await fixture(page)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto("/e2e/fixture.html#/workers")
  await page.getByRole("tab", { name: "无头服务器 / CLI" }).click()
  await page.getByRole("combobox", { name: "服务器平台" }).click()
  await page.getByRole("option", { name: "Linux · ARM64" }).click()
  const cliLink = page.getByRole("link", { name: "下载 CLI" })
  await expect(cliLink).toHaveAttribute("href", new RegExp(`^https?://[^/]+/exe-release/${exeRelease.version}/exe-aarch64-unknown-linux-gnu\\.tar\\.gz$`))
  await expect(page.locator("pre").first()).toContainText(`--trust '${ADDRESS}'`)
  await expect(page.locator("pre").first()).toContainText(`/exe-release/${exeRelease.version}/exe-aarch64-unknown-linux-gnu.tar.gz`)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await page.getByRole("button", { name: "Language", exact: true }).click()
  await expect(page.getByRole("heading", { name: "Connect a device", exact: true })).toBeVisible()
  await expect(page.getByRole("tab", { name: "Desktop app (Recommended)" })).toBeVisible()
  await page.screenshot({ path: "test-results/worker-onboarding-mobile.png", fullPage: true })
})

test("legacy pairing URL still supports explicit consent, exact-device check, refresh restoration and prefilled first task", async ({ page }) => {
  const state = await fixture(page)
  await page.goto("/e2e/fixture.html#/workers?code=ABCD-1234-EF56")
  const approve = page.getByRole("button", { name: "确认连接这台设备" })
  await expect(approve).toBeDisabled()
  await page.getByRole("checkbox").check()
  await approve.click()
  await expect(page.getByText("命令执行已验证，可开始使用", { exact: true })).toBeVisible()
  expect(state.posts()).toBe(1)
  await page.reload()
  await expect(page.getByText("命令执行已验证，可开始使用", { exact: true })).toBeVisible()
  expect(state.posts()).toBe(1)
  await page.getByRole("link", { name: "开始使用这台设备" }).click()
  await expect(page.getByTestId("draft")).toContainText("worker_id: target")
})

test("expired codes and failed checks do not report readiness", async ({ page }) => {
  await fixture(page, "expired")
  await page.goto("/e2e/fixture.html#/workers?code=ABCD-1234-EF56")
  await expect(page.getByText("配对已过期。请在目标设备重新运行 Worker，获取新配对码。", { exact: true })).toBeVisible()
  await expect(page.getByRole("button", { name: "确认连接这台设备" })).toHaveCount(0)
})

test("timed-out task channel exposes recovery instead of a success CTA", async ({ page }) => {
  await fixture(page, "timeout")
  await page.goto("/e2e/fixture.html#/workers?code=ABCD-1234-EF56")
  await page.getByRole("checkbox").check()
  await page.getByRole("button", { name: "确认连接这台设备" }).click()
  await expect(page.getByText(/检查超时。可能是/)).toBeVisible()
  await expect(page.getByRole("link", { name: "开始使用这台设备" })).toHaveCount(0)
})

test("legacy Cybion Worker management still shows version and confirms owner-requested remote upgrade", async ({ page }) => {
  let posts = 0
  let status = "queued"
  const device = { id: "upgradable", label: "Upgrade Mac", owner_user_id: "test-user", access: "owner", created_at: 1, last_seen_at: Math.floor(Date.now()/1000), status: "online", version: "0.2.0", can_upgrade: true }
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname
    let body: unknown = {}
    if (path === "/api/me") body = { user_id: "test-user" }
    if (path === "/api/worker-release") body = { ...release, version: "v0.2.1" }
    if (path === "/api/exe-release") body = exeRelease
    if (path === "/api/exe") body = { address: ADDRESS, created_at: 1, devices: [] }
    if (path === "/api/workers") body = [{ ...device, upgrade: posts ? { version: "v0.2.1", status, error: status === "failed" ? "checksum mismatch" : null } : null }]
    if (path === "/api/workers/upgradable/upgrade") { posts++; body = { ok: true } }
    await route.fulfill({ json: body })
  })
  await page.goto("/e2e/fixture.html#/workers")
  await expect(page.getByText("Cybion Worker（旧版）", { exact: true })).toBeVisible()
  await expect(page.getByText("运行版本: 0.2.0", { exact: true })).toBeVisible()
  page.on("dialog", (dialog) => dialog.accept())
  await page.getByRole("button", { name: /升级 Worker/ }).click()
  await expect(page.getByText("正在等待任务结束或安装升级…", { exact: true })).toBeVisible()
  expect(posts).toBe(1)
  await expect(page.getByRole("button", { name: /升级 Worker/ })).toBeDisabled()
  status = "failed"
  await page.reload()
  await expect(page.getByText(/checksum mismatch/)).toBeVisible()
})
