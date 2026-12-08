import { expect, test } from "@playwright/test"

const branch = (page: import("@playwright/test").Page) => page.locator('[data-slot="thread-branch"]')
const nodes = (page: import("@playwright/test").Page) => page.locator('[data-slot="thread-branch-node"]')
const toggle = (page: import("@playwright/test").Page) => page.locator('[data-slot="thread-branch-toggle"]')

test("a long child thread list collapses to 3 rows with running and blocked rows first, and can expand", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto("/e2e/thread-branch.html")
  await page.getByRole("button", { name: "Theme", exact: true }).click()

  await expect(branch(page)).toBeVisible()
  await expect(branch(page)).toContainText("分支 15")
  await expect(branch(page).locator('[data-slot="thread-branch-running"]')).toHaveText("2 运行中")
  await expect(branch(page).locator('[data-slot="thread-branch-blocked"]')).toHaveText("2 受阻")

  // Collapsed by default: height stays compact and shows only the top 3 prioritized rows.
  await expect(nodes(page)).toHaveCount(3)
  await expect(nodes(page).nth(0)).toHaveAttribute("data-thread-status", "running")
  await expect(nodes(page).nth(0)).toContainText("实时回归压测")
  await expect(nodes(page).nth(1)).toHaveAttribute("data-thread-status", "compacting")
  await expect(nodes(page).nth(1)).toContainText("压缩长对话上下文")
  await expect(nodes(page).nth(2)).toHaveAttribute("data-thread-status", "blocked")
  await expect(nodes(page).nth(2)).toContainText("等待确认线上回滚窗口与账号密钥")

  const collapsedBox = await branch(page).boundingBox()
  expect(collapsedBox !== null && collapsedBox.height < 260).toBe(true)
  await expect(toggle(page)).toHaveText("展开其余 12 个")
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "false")
  await expect(branch(page).locator('[data-slot="thread-branch-collapse-top"]')).toHaveCount(0)
  await page.screenshot({ path: "test-results/thread-branch-collapsed.png" })

  // Expand to reveal all 15 child threads in prioritized order.
  await toggle(page).click()
  await expect(nodes(page)).toHaveCount(15)
  await expect(nodes(page).nth(3)).toHaveAttribute("data-thread-status", "blocked")
  await expect(nodes(page).nth(3)).toContainText("等待补充交易所 API 权限配置")
  await expect(nodes(page).nth(4)).toHaveAttribute("data-thread-status", "completed")
  await expect(toggle(page)).toHaveText("收起")
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "true")
  const topCollapse = branch(page).locator('[data-slot="thread-branch-collapse-top"]')
  await expect(topCollapse).toBeVisible()
  await page.screenshot({ path: "test-results/thread-branch-expanded.png", fullPage: true })

  // Collapsing from the top header button returns to the 3-row compact view.
  await topCollapse.click()
  await expect(nodes(page)).toHaveCount(3)
  await expect(toggle(page)).toHaveText("展开其余 12 个")
})

test("short branch lists render without a toggle and follow language and narrow screens", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto("/e2e/thread-branch.html")
  await page.getByRole("button", { name: "Theme", exact: true }).click()

  // Narrow screen in collapsed state must not overflow horizontally.
  await expect(nodes(page)).toHaveCount(3)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  await page.screenshot({ path: "test-results/thread-branch-mobile-dark.png" })

  // English copy works cleanly.
  await page.getByRole("button", { name: "Language", exact: true }).click()
  await expect(branch(page)).toContainText("Branches 15")
  await expect(branch(page).locator('[data-slot="thread-branch-running"]')).toHaveText("2 running")
  await expect(branch(page).locator('[data-slot="thread-branch-blocked"]')).toHaveText("2 blocked")
  await expect(toggle(page)).toHaveText("Show 12 more")

  // Switching to a short branch (<= 3 nodes) omits the collapse toggle while keeping running first.
  await page.getByRole("button", { name: "Dataset", exact: true }).click()
  await expect(nodes(page)).toHaveCount(2)
  await expect(nodes(page).nth(0)).toHaveAttribute("data-thread-status", "running")
  await expect(toggle(page)).toHaveCount(0)
})
