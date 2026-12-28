import { test, expect, type Page } from "@playwright/test"
import { readFileSync } from "node:fs"

const EXE_RELEASE = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
const ADDRESS = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
const DEVICES = [
  { worker_id: "exe-1", label: "客厅 Mac mini", address: "GyGKxMyg1p9SsHfm15MkNUu1u9TN2JtTspcdmrtGUdse", status: "online", last_seen_at: 1_770_000_000, platform: "macos", version: "0.8.0" },
  { worker_id: "exe-2", label: "机房 Linux", address: "5Q544fKrFoe6tsEbD7S8EmxGTJYAKtTVhAW5Q5pge4j1", status: "offline", last_seen_at: null, platform: "linux", version: "0.8.0" },
  { worker_id: "exe-3", label: "旧笔记本", address: "9xQeWvG816bUx9EPf7r1b1X5jEzj8m4j8m4j8m4j8m4j", status: "offline", last_seen_at: 1_760_000_000, platform: "windows", version: "0.7.2" },
]
const WORKER = { id: "worker-1", label: "MacMini", kind: "worker", status: "online", created_at: 1_770_000_000, last_seen_at: 1_770_000_000, version: "0.6.32", can_upgrade: false, upgrade_target: null, upgrade: null }

async function fixture(page: Page) {
  const requests: { path: string; method: string; body: string | null }[] = []
  let devices = [...DEVICES]
  await page.route("**/api/**", async (route) => {
    const request = route.request()
    const path = new URL(request.url()).pathname
    requests.push({ path, method: request.method(), body: request.postData() })
    if (path === "/api/me") return route.fulfill({ json: { user_id: "stable-owner" } })
    if (path === "/api/workers") return route.fulfill({ json: [WORKER] })
    if (path === "/api/worker-release") return route.fulfill({ json: { version: "v0.6.32", release_url: "", platforms: [] } })
    if (path === "/api/exe-release") return route.fulfill({ json: EXE_RELEASE })
    if (path === "/api/exe") return route.fulfill({ json: { address: ADDRESS, created_at: 1_770_000_000, devices } })
    if (path === "/api/exe/devices" && request.method() === "POST") {
      const body = JSON.parse(request.postData() ?? "{}")
      const device = { worker_id: `exe-${devices.length + 1}`, label: body.label ?? "eXe 设备", address: body.address, status: "online", last_seen_at: 1_770_000_100 }
      devices = [device, ...devices]
      return route.fulfill({ json: device })
    }
    if (path === "/api/workers/exe-1/check") {
      if (request.method() === "POST") {
        return route.fulfill({
          json: {
            id: "check-exe-1",
            worker_id: "exe-1",
            status: "completed",
            created_at: 1_770_000_050,
            completed_at: 1_770_000_051,
            result: {
              shell: { status: "ready", detail: "shell_ok" },
              browser: { status: "not_checked", detail: "browser_installed" },
              desktop: { status: "not_checked", detail: "desktop_permissions" },
            },
          },
        })
      }
      return route.fulfill({ json: null })
    }
    if (path.startsWith("/api/workers/") && request.method() === "PATCH") {
      const id = path.split("/").at(-1)!
      const body = JSON.parse(request.postData() ?? "{}")
      const label = typeof body.label === "string" ? body.label.trim() : ""
      if (!label || label === "FAIL_RENAME") {
        return route.fulfill({ status: 400, json: { error: "label must contain 1-80 visible characters" } })
      }
      const existing = devices.find((device) => device.worker_id === id)
      if (!existing) return route.fulfill({ status: 404, json: { error: "owned Worker not found" } })
      devices = devices.map((device) => device.worker_id === id ? { ...device, label } : device)
      return route.fulfill({ json: { id, label, kind: "exe", address: existing.address, status: existing.status, created_at: 1_770_000_000, last_seen_at: existing.last_seen_at, version: existing.version, can_upgrade: false, upgrade_target: null, upgrade: null } })
    }
    if (path.startsWith("/api/workers/") && request.method() === "DELETE") {
      const id = path.split("/").at(-1)!
      devices = devices.filter((device) => device.worker_id !== id)
      return route.fulfill({ status: 204 })
    }
    return route.fulfill({ status: 403, json: { error: `Unexpected fixture request: ${path}` } })
  })
  return { requests }
}

test("shows the account address, the trust command, connected eXe devices, and opens proxied desktop download guide", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  const card = page.getByRole("region", { name: "eXe 设备" })
  await expect(card.getByText(ADDRESS, { exact: true }).first()).toBeVisible()
  await expect(card.getByText(`exe trust ${ADDRESS}`, { exact: true })).toBeVisible()
  await expect(card.getByText("客厅 Mac mini")).toBeVisible()
  await expect(card.getByText("在线", { exact: true })).toHaveCount(1)
  await expect(card.getByText("离线", { exact: true })).toHaveCount(2)
  await expect(card.getByText("从未上线", { exact: false })).toBeVisible()
  // An eXe device handles its own upgrades and supports connection checks.
  await expect(card.getByRole("button", { name: "升级 Worker" })).toHaveCount(0)
  await expect(card.getByRole("button", { name: "共享访问" })).toHaveCount(0)
  await card.getByRole("button", { name: "运行连接检查" }).first().click()
  await card.getByRole("button", { name: "运行连接检查" }).nth(1).click()
  await expect(card.getByText("命令执行已验证，可开始使用")).toBeVisible()
  // Legacy Cybion Worker management remains available below eXe without any Worker install guide.
  await expect(page.getByText("Cybion Worker（旧版）", { exact: true })).toBeVisible()
  await expect(page.getByRole("link", { name: "下载 Worker" })).toHaveCount(0)
  await page.screenshot({ path: "test-results/exe-devices-desktop-zh.png", fullPage: true })
  // Opening the install guide promotes the eXe desktop app with Cybion-proxied links.
  await card.getByRole("button", { name: "下载 / 安装 eXe" }).click()
  await expect(card.getByRole("tab", { name: "桌面客户端（推荐）", selected: true })).toBeVisible()
  await expect(card.getByRole("link", { name: "下载桌面版" })).toHaveCount(4)
  await expect(card.getByRole("link", { name: "下载桌面版" }).first()).toHaveAttribute("href", new RegExp(`/exe-release/${EXE_RELEASE.version}/exe-app-aarch64-apple-darwin\\.zipimport { test, expect, type Page } from "@playwright/test"
import { readFileSync } from "node:fs"

const EXE_RELEASE = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
const ADDRESS = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
const DEVICES = [
  { worker_id: "exe-1", label: "客厅 Mac mini", address: "GyGKxMyg1p9SsHfm15MkNUu1u9TN2JtTspcdmrtGUdse", status: "online", last_seen_at: 1_770_000_000, platform: "macos", version: "0.8.0" },
  { worker_id: "exe-2", label: "机房 Linux", address: "5Q544fKrFoe6tsEbD7S8EmxGTJYAKtTVhAW5Q5pge4j1", status: "offline", last_seen_at: null, platform: "linux", version: "0.8.0" },
  { worker_id: "exe-3", label: "旧笔记本", address: "9xQeWvG816bUx9EPf7r1b1X5jEzj8m4j8m4j8m4j8m4j", status: "offline", last_seen_at: 1_760_000_000, platform: "windows", version: "0.7.2" },
]
const WORKER = { id: "worker-1", label: "MacMini", kind: "worker", status: "online", created_at: 1_770_000_000, last_seen_at: 1_770_000_000, version: "0.6.32", can_upgrade: false, upgrade_target: null, upgrade: null }

async function fixture(page: Page) {
  const requests: { path: string; method: string; body: string | null }[] = []
  let devices = [...DEVICES]
  await page.route("**/api/**", async (route) => {
    const request = route.request()
    const path = new URL(request.url()).pathname
    requests.push({ path, method: request.method(), body: request.postData() })
    if (path === "/api/me") return route.fulfill({ json: { user_id: "stable-owner" } })
    if (path === "/api/workers") return route.fulfill({ json: [WORKER] })
    if (path === "/api/worker-release") return route.fulfill({ json: { version: "v0.6.32", release_url: "", platforms: [] } })
    if (path === "/api/exe-release") return route.fulfill({ json: EXE_RELEASE })
    if (path === "/api/exe") return route.fulfill({ json: { address: ADDRESS, created_at: 1_770_000_000, devices } })
    if (path === "/api/exe/devices" && request.method() === "POST") {
      const body = JSON.parse(request.postData() ?? "{}")
      const device = { worker_id: `exe-${devices.length + 1}`, label: body.label ?? "eXe 设备", address: body.address, status: "online", last_seen_at: 1_770_000_100 }
      devices = [device, ...devices]
      return route.fulfill({ json: device })
    }
    if (path === "/api/workers/exe-1/check") {
      if (request.method() === "POST") {
        return route.fulfill({
          json: {
            id: "check-exe-1",
            worker_id: "exe-1",
            status: "completed",
            created_at: 1_770_000_050,
            completed_at: 1_770_000_051,
            result: {
              shell: { status: "ready", detail: "shell_ok" },
              browser: { status: "not_checked", detail: "browser_installed" },
              desktop: { status: "not_checked", detail: "desktop_permissions" },
            },
          },
        })
      }
      return route.fulfill({ json: null })
    }
    if (path.startsWith("/api/workers/") && request.method() === "PATCH") {
      const id = path.split("/").at(-1)!
      const body = JSON.parse(request.postData() ?? "{}")
      const label = typeof body.label === "string" ? body.label.trim() : ""
      if (!label || label === "FAIL_RENAME") {
        return route.fulfill({ status: 400, json: { error: "label must contain 1-80 visible characters" } })
      }
      const existing = devices.find((device) => device.worker_id === id)
      if (!existing) return route.fulfill({ status: 404, json: { error: "owned Worker not found" } })
      devices = devices.map((device) => device.worker_id === id ? { ...device, label } : device)
      return route.fulfill({ json: { id, label, kind: "exe", address: existing.address, status: existing.status, created_at: 1_770_000_000, last_seen_at: existing.last_seen_at, version: existing.version, can_upgrade: false, upgrade_target: null, upgrade: null } })
    }
    if (path.startsWith("/api/workers/") && request.method() === "DELETE") {
      const id = path.split("/").at(-1)!
      devices = devices.filter((device) => device.worker_id !== id)
      return route.fulfill({ status: 204 })
    }
    return route.fulfill({ status: 403, json: { error: `Unexpected fixture request: ${path}` } })
  })
  return { requests }
}

test("shows the account address, the trust command, connected eXe devices, and opens proxied desktop download guide", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  const card = page.getByRole("region", { name: "eXe 设备" })
  await expect(card.getByText(ADDRESS, { exact: true }).first()).toBeVisible()
  await expect(card.getByText(`exe trust ${ADDRESS}`, { exact: true })).toBeVisible()
  await expect(card.getByText("客厅 Mac mini")).toBeVisible()
  await expect(card.getByText("在线", { exact: true })).toHaveCount(1)
  await expect(card.getByText("离线", { exact: true })).toHaveCount(2)
  await expect(card.getByText("从未上线", { exact: false })).toBeVisible()
  // An eXe device handles its own upgrades and supports connection checks.
  await expect(card.getByRole("button", { name: "升级 Worker" })).toHaveCount(0)
  await expect(card.getByRole("button", { name: "共享访问" })).toHaveCount(0)
  await card.getByRole("button", { name: "运行连接检查" }).first().click()
  await card.getByRole("button", { name: "运行连接检查" }).nth(1).click()
  await expect(card.getByText("命令执行已验证，可开始使用")).toBeVisible()
  // Legacy Cybion Worker management remains available below eXe without any Worker install guide.
  await expect(page.getByText("Cybion Worker（旧版）", { exact: true })).toBeVisible()
  await expect(page.getByRole("link", { name: "下载 Worker" })).toHaveCount(0)
  await page.screenshot({ path: "test-results/exe-devices-desktop-zh.png", fullPage: true })
  // Opening the install guide promotes the eXe desktop app with Cybion-proxied links.
  await card.getByRole("button", { name: "下载 / 安装 eXe" }).click()
  await expect(card.getByRole("tab", { name: "桌面客户端（推荐）", selected: true })).toBeVisible()
  await expect(card.getByRole("link", { name: "下载桌面版" })).toHaveCount(4)
))
  await card.getByRole("tab", { name: "移动端（Android / iOS）" }).click()
  await expect(card.getByRole("link", { name: "下载移动端" })).toHaveCount(2)
  await expect(card.getByRole("link", { name: "下载移动端" }).first()).toHaveAttribute("href", new RegExp(`/exe-release/${EXE_RELEASE.version}/exe-app-android-aarch64\\.apkimport { test, expect, type Page } from "@playwright/test"
import { readFileSync } from "node:fs"

const EXE_RELEASE = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
const ADDRESS = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
const DEVICES = [
  { worker_id: "exe-1", label: "客厅 Mac mini", address: "GyGKxMyg1p9SsHfm15MkNUu1u9TN2JtTspcdmrtGUdse", status: "online", last_seen_at: 1_770_000_000, platform: "macos", version: "0.8.0" },
  { worker_id: "exe-2", label: "机房 Linux", address: "5Q544fKrFoe6tsEbD7S8EmxGTJYAKtTVhAW5Q5pge4j1", status: "offline", last_seen_at: null, platform: "linux", version: "0.8.0" },
  { worker_id: "exe-3", label: "旧笔记本", address: "9xQeWvG816bUx9EPf7r1b1X5jEzj8m4j8m4j8m4j8m4j", status: "offline", last_seen_at: 1_760_000_000, platform: "windows", version: "0.7.2" },
]
const WORKER = { id: "worker-1", label: "MacMini", kind: "worker", status: "online", created_at: 1_770_000_000, last_seen_at: 1_770_000_000, version: "0.6.32", can_upgrade: false, upgrade_target: null, upgrade: null }

async function fixture(page: Page) {
  const requests: { path: string; method: string; body: string | null }[] = []
  let devices = [...DEVICES]
  await page.route("**/api/**", async (route) => {
    const request = route.request()
    const path = new URL(request.url()).pathname
    requests.push({ path, method: request.method(), body: request.postData() })
    if (path === "/api/me") return route.fulfill({ json: { user_id: "stable-owner" } })
    if (path === "/api/workers") return route.fulfill({ json: [WORKER] })
    if (path === "/api/worker-release") return route.fulfill({ json: { version: "v0.6.32", release_url: "", platforms: [] } })
    if (path === "/api/exe-release") return route.fulfill({ json: EXE_RELEASE })
    if (path === "/api/exe") return route.fulfill({ json: { address: ADDRESS, created_at: 1_770_000_000, devices } })
    if (path === "/api/exe/devices" && request.method() === "POST") {
      const body = JSON.parse(request.postData() ?? "{}")
      const device = { worker_id: `exe-${devices.length + 1}`, label: body.label ?? "eXe 设备", address: body.address, status: "online", last_seen_at: 1_770_000_100 }
      devices = [device, ...devices]
      return route.fulfill({ json: device })
    }
    if (path === "/api/workers/exe-1/check") {
      if (request.method() === "POST") {
        return route.fulfill({
          json: {
            id: "check-exe-1",
            worker_id: "exe-1",
            status: "completed",
            created_at: 1_770_000_050,
            completed_at: 1_770_000_051,
            result: {
              shell: { status: "ready", detail: "shell_ok" },
              browser: { status: "not_checked", detail: "browser_installed" },
              desktop: { status: "not_checked", detail: "desktop_permissions" },
            },
          },
        })
      }
      return route.fulfill({ json: null })
    }
    if (path.startsWith("/api/workers/") && request.method() === "PATCH") {
      const id = path.split("/").at(-1)!
      const body = JSON.parse(request.postData() ?? "{}")
      const label = typeof body.label === "string" ? body.label.trim() : ""
      if (!label || label === "FAIL_RENAME") {
        return route.fulfill({ status: 400, json: { error: "label must contain 1-80 visible characters" } })
      }
      const existing = devices.find((device) => device.worker_id === id)
      if (!existing) return route.fulfill({ status: 404, json: { error: "owned Worker not found" } })
      devices = devices.map((device) => device.worker_id === id ? { ...device, label } : device)
      return route.fulfill({ json: { id, label, kind: "exe", address: existing.address, status: existing.status, created_at: 1_770_000_000, last_seen_at: existing.last_seen_at, version: existing.version, can_upgrade: false, upgrade_target: null, upgrade: null } })
    }
    if (path.startsWith("/api/workers/") && request.method() === "DELETE") {
      const id = path.split("/").at(-1)!
      devices = devices.filter((device) => device.worker_id !== id)
      return route.fulfill({ status: 204 })
    }
    return route.fulfill({ status: 403, json: { error: `Unexpected fixture request: ${path}` } })
  })
  return { requests }
}

test("shows the account address, the trust command, connected eXe devices, and opens proxied desktop download guide", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  const card = page.getByRole("region", { name: "eXe 设备" })
  await expect(card.getByText(ADDRESS, { exact: true }).first()).toBeVisible()
  await expect(card.getByText(`exe trust ${ADDRESS}`, { exact: true })).toBeVisible()
  await expect(card.getByText("客厅 Mac mini")).toBeVisible()
  await expect(card.getByText("在线", { exact: true })).toHaveCount(1)
  await expect(card.getByText("离线", { exact: true })).toHaveCount(2)
  await expect(card.getByText("从未上线", { exact: false })).toBeVisible()
  // An eXe device handles its own upgrades and supports connection checks.
  await expect(card.getByRole("button", { name: "升级 Worker" })).toHaveCount(0)
  await expect(card.getByRole("button", { name: "共享访问" })).toHaveCount(0)
  await card.getByRole("button", { name: "运行连接检查" }).first().click()
  await card.getByRole("button", { name: "运行连接检查" }).nth(1).click()
  await expect(card.getByText("命令执行已验证，可开始使用")).toBeVisible()
  // Legacy Cybion Worker management remains available below eXe without any Worker install guide.
  await expect(page.getByText("Cybion Worker（旧版）", { exact: true })).toBeVisible()
  await expect(page.getByRole("link", { name: "下载 Worker" })).toHaveCount(0)
  await page.screenshot({ path: "test-results/exe-devices-desktop-zh.png", fullPage: true })
  // Opening the install guide promotes the eXe desktop app with Cybion-proxied links.
  await card.getByRole("button", { name: "下载 / 安装 eXe" }).click()
  await expect(card.getByRole("tab", { name: "桌面客户端（推荐）", selected: true })).toBeVisible()
  await expect(card.getByRole("link", { name: "下载桌面版" })).toHaveCount(4)
))
  await expect(card.getByRole("link", { name: "下载移动端" }).nth(1)).toHaveAttribute("href", new RegExp(`/exe-release/${EXE_RELEASE.version}/exe-app-ios-aarch64\\.ipaimport { test, expect, type Page } from "@playwright/test"
import { readFileSync } from "node:fs"

const EXE_RELEASE = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
const ADDRESS = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
const DEVICES = [
  { worker_id: "exe-1", label: "客厅 Mac mini", address: "GyGKxMyg1p9SsHfm15MkNUu1u9TN2JtTspcdmrtGUdse", status: "online", last_seen_at: 1_770_000_000, platform: "macos", version: "0.8.0" },
  { worker_id: "exe-2", label: "机房 Linux", address: "5Q544fKrFoe6tsEbD7S8EmxGTJYAKtTVhAW5Q5pge4j1", status: "offline", last_seen_at: null, platform: "linux", version: "0.8.0" },
  { worker_id: "exe-3", label: "旧笔记本", address: "9xQeWvG816bUx9EPf7r1b1X5jEzj8m4j8m4j8m4j8m4j", status: "offline", last_seen_at: 1_760_000_000, platform: "windows", version: "0.7.2" },
]
const WORKER = { id: "worker-1", label: "MacMini", kind: "worker", status: "online", created_at: 1_770_000_000, last_seen_at: 1_770_000_000, version: "0.6.32", can_upgrade: false, upgrade_target: null, upgrade: null }

async function fixture(page: Page) {
  const requests: { path: string; method: string; body: string | null }[] = []
  let devices = [...DEVICES]
  await page.route("**/api/**", async (route) => {
    const request = route.request()
    const path = new URL(request.url()).pathname
    requests.push({ path, method: request.method(), body: request.postData() })
    if (path === "/api/me") return route.fulfill({ json: { user_id: "stable-owner" } })
    if (path === "/api/workers") return route.fulfill({ json: [WORKER] })
    if (path === "/api/worker-release") return route.fulfill({ json: { version: "v0.6.32", release_url: "", platforms: [] } })
    if (path === "/api/exe-release") return route.fulfill({ json: EXE_RELEASE })
    if (path === "/api/exe") return route.fulfill({ json: { address: ADDRESS, created_at: 1_770_000_000, devices } })
    if (path === "/api/exe/devices" && request.method() === "POST") {
      const body = JSON.parse(request.postData() ?? "{}")
      const device = { worker_id: `exe-${devices.length + 1}`, label: body.label ?? "eXe 设备", address: body.address, status: "online", last_seen_at: 1_770_000_100 }
      devices = [device, ...devices]
      return route.fulfill({ json: device })
    }
    if (path === "/api/workers/exe-1/check") {
      if (request.method() === "POST") {
        return route.fulfill({
          json: {
            id: "check-exe-1",
            worker_id: "exe-1",
            status: "completed",
            created_at: 1_770_000_050,
            completed_at: 1_770_000_051,
            result: {
              shell: { status: "ready", detail: "shell_ok" },
              browser: { status: "not_checked", detail: "browser_installed" },
              desktop: { status: "not_checked", detail: "desktop_permissions" },
            },
          },
        })
      }
      return route.fulfill({ json: null })
    }
    if (path.startsWith("/api/workers/") && request.method() === "PATCH") {
      const id = path.split("/").at(-1)!
      const body = JSON.parse(request.postData() ?? "{}")
      const label = typeof body.label === "string" ? body.label.trim() : ""
      if (!label || label === "FAIL_RENAME") {
        return route.fulfill({ status: 400, json: { error: "label must contain 1-80 visible characters" } })
      }
      const existing = devices.find((device) => device.worker_id === id)
      if (!existing) return route.fulfill({ status: 404, json: { error: "owned Worker not found" } })
      devices = devices.map((device) => device.worker_id === id ? { ...device, label } : device)
      return route.fulfill({ json: { id, label, kind: "exe", address: existing.address, status: existing.status, created_at: 1_770_000_000, last_seen_at: existing.last_seen_at, version: existing.version, can_upgrade: false, upgrade_target: null, upgrade: null } })
    }
    if (path.startsWith("/api/workers/") && request.method() === "DELETE") {
      const id = path.split("/").at(-1)!
      devices = devices.filter((device) => device.worker_id !== id)
      return route.fulfill({ status: 204 })
    }
    return route.fulfill({ status: 403, json: { error: `Unexpected fixture request: ${path}` } })
  })
  return { requests }
}

test("shows the account address, the trust command, connected eXe devices, and opens proxied desktop download guide", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  const card = page.getByRole("region", { name: "eXe 设备" })
  await expect(card.getByText(ADDRESS, { exact: true }).first()).toBeVisible()
  await expect(card.getByText(`exe trust ${ADDRESS}`, { exact: true })).toBeVisible()
  await expect(card.getByText("客厅 Mac mini")).toBeVisible()
  await expect(card.getByText("在线", { exact: true })).toHaveCount(1)
  await expect(card.getByText("离线", { exact: true })).toHaveCount(2)
  await expect(card.getByText("从未上线", { exact: false })).toBeVisible()
  // An eXe device handles its own upgrades and supports connection checks.
  await expect(card.getByRole("button", { name: "升级 Worker" })).toHaveCount(0)
  await expect(card.getByRole("button", { name: "共享访问" })).toHaveCount(0)
  await card.getByRole("button", { name: "运行连接检查" }).first().click()
  await card.getByRole("button", { name: "运行连接检查" }).nth(1).click()
  await expect(card.getByText("命令执行已验证，可开始使用")).toBeVisible()
  // Legacy Cybion Worker management remains available below eXe without any Worker install guide.
  await expect(page.getByText("Cybion Worker（旧版）", { exact: true })).toBeVisible()
  await expect(page.getByRole("link", { name: "下载 Worker" })).toHaveCount(0)
  await page.screenshot({ path: "test-results/exe-devices-desktop-zh.png", fullPage: true })
  // Opening the install guide promotes the eXe desktop app with Cybion-proxied links.
  await card.getByRole("button", { name: "下载 / 安装 eXe" }).click()
  await expect(card.getByRole("tab", { name: "桌面客户端（推荐）", selected: true })).toBeVisible()
  await expect(card.getByRole("link", { name: "下载桌面版" })).toHaveCount(4)
))
})

test("connects a device by address, refuses a malformed one, and removes it", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  const state = await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  const card = page.getByRole("region", { name: "eXe 设备" })
  const input = card.getByLabel("设备地址")
  const connect = card.getByRole("button", { name: "接入", exact: true })
  await expect(connect).toBeDisabled()
  await input.fill("not-an-address")
  await expect(connect).toBeDisabled()
  await expect(card.getByText("设备地址应为 32 字节公钥的 base58 形式", { exact: false })).toBeVisible()
  const fresh = "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU"
  await input.fill(fresh)
  await card.getByLabel("设备名称 (可选)").fill("新手机")
  await connect.click()
  await expect(card.getByText("新手机")).toBeVisible()
  const posted = state.requests.find((request) => request.path === "/api/exe/devices" && request.method === "POST")
  expect(JSON.parse(posted!.body!)).toEqual({ address: fresh, label: "新手机" })
  await page.screenshot({ path: "test-results/exe-devices-connected.png", fullPage: true })

  page.on("dialog", (dialog) => void dialog.accept())
  await card.getByRole("button", { name: "移除" }).first().click()
  await expect(card.getByText("新手机")).toHaveCount(0)
  expect(state.requests.some((request) => request.path === "/api/workers/exe-4" && request.method === "DELETE")).toBe(true)
})

test("stays readable in English, dark mode and a narrow viewport", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  await page.getByRole("button", { name: "Language", exact: true }).click()
  await page.getByRole("button", { name: "Theme", exact: true }).click()
  const card = page.getByRole("region", { name: "eXe devices" })
  await expect(card.getByText("An eXe device supports shell commands, browser control, desktop control, image reading, and connection checks", { exact: false })).toBeVisible()
  await expect(card.getByText(ADDRESS, { exact: true }).first()).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await page.screenshot({ path: "test-results/exe-devices-mobile-en-dark.png", fullPage: true })
  await card.getByRole("button", { name: "Rename" }).first().click()
  await expect(card.getByLabel("Device name", { exact: true })).toHaveValue("客厅 Mac mini")
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await page.screenshot({ path: "test-results/exe-devices-mobile-en-dark-rename.png", fullPage: true })
})

test("renames an eXe device inline, handles Escape/cancel, and surfaces errors inline", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 })
  const state = await fixture(page)
  await page.goto("/e2e/exe-devices.html#/workers")
  const card = page.getByRole("region", { name: "eXe 设备" })
  await card.getByRole("button", { name: "重命名" }).first().click()
  const input = card.getByLabel("设备名称", { exact: true })
  await expect(input).toHaveValue("客厅 Mac mini")
  await page.screenshot({ path: "test-results/exe-devices-rename-editing.png", fullPage: true })

  // Escape exits editing without sending a PATCH request.
  await input.press("Escape")
  await expect(card.getByLabel("设备名称", { exact: true })).toHaveCount(0)
  expect(state.requests.some((request) => request.method === "PATCH")).toBe(false)

  // Blank input disables Save; server failure renders inline inside the row and Cancel clears it.
  await card.getByRole("button", { name: "重命名" }).first().click()
  await input.fill("   ")
  await expect(card.getByRole("button", { name: "保存" })).toBeDisabled()
  await input.fill("FAIL_RENAME")
  await card.getByRole("button", { name: "保存" }).click()
  await expect(card.getByText("label must contain 1-80 visible characters")).toBeVisible()
  await page.screenshot({ path: "test-results/exe-devices-rename-error.png", fullPage: true })
  await card.getByRole("button", { name: "取消" }).click()
  await expect(card.getByText("label must contain 1-80 visible characters")).toHaveCount(0)

  // Valid rename trims, sends PATCH /api/workers/{id}, and updates the list.
  await card.getByRole("button", { name: "重命名" }).first().click()
  await card.getByLabel("设备名称", { exact: true }).fill("  书房 Mac mini  ")
  await card.getByRole("button", { name: "保存" }).click()
  await expect(card.getByText("书房 Mac mini")).toBeVisible()
  await expect(card.getByLabel("设备名称", { exact: true })).toHaveCount(0)
  const patched = state.requests.filter((request) => request.path === "/api/workers/exe-1" && request.method === "PATCH").at(-1)
  expect(JSON.parse(patched!.body!)).toEqual({ label: "书房 Mac mini" })
  await page.screenshot({ path: "test-results/exe-devices-renamed.png", fullPage: true })
})
