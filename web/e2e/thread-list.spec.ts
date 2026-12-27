import { expect, test } from "@playwright/test"

test("the list opens on my threads and search reports empty results with a reset", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  await expect(page.getByRole("button", { name: "网页创建" })).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByRole("link")).toHaveCount(2)
  await page.getByRole("button", { name: "全部" }).click()
  await expect(page.getByRole("link")).toHaveCount(3)
  await page.getByRole("searchbox").fill("worker")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Worker 配对与导航")
  await page.getByRole("searchbox").fill("bridge")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Worker 配对与导航")
  await page.getByRole("searchbox").fill("没有这个线程")
  await expect(page.getByRole("link")).toHaveCount(0)
  await expect(page.getByText("没有匹配的对话")).toBeVisible()
  await page.getByRole("button", { name: "显示全部" }).click()
  await expect(page.getByRole("searchbox")).toHaveValue("")
  await expect(page.getByRole("link")).toHaveCount(3)
})

test("view chips switch between all, mine, api, running, failed, and archived", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  await expect(page.getByRole("button", { name: "网页创建" })).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByRole("link")).toHaveCount(2)
  await expect(page.getByRole("link", { name: /Worker 配对与导航/ })).toHaveCount(0)
  await page.getByRole("searchbox").fill("search")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Mobile thread list search")
  await page.getByRole("searchbox").fill("")
  await expect(page.getByRole("link")).toHaveCount(2)
  await page.getByRole("button", { name: "API" }).click()
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Worker 配对与导航")
  await page.getByRole("button", { name: "运行中" }).click()
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Worker 配对与导航")
  await page.getByRole("button", { name: "失败" }).click()
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("检查远程服务器连接")
  // The blocked chip carries how many Threads are waiting on the user, and the
  // chip itself is the filter into them.
  const blocked = page.getByRole("button", { name: /受阻/ })
  await expect(blocked).toContainText("1")
  await blocked.click()
  await expect(blocked).toHaveAttribute("aria-pressed", "true")
  // One preset is selected at a time: the origin chip must stand down.
  await expect(page.getByRole("button", { name: "网页创建" })).toHaveAttribute("aria-pressed", "false")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("部署卡在缺少生产环境令牌")
  await expect(page.getByRole("button", { name: "已归档" })).toHaveAttribute("aria-pressed", "false")
  await page.getByRole("button", { name: "全部" }).click()
  await expect(page.getByRole("link")).toHaveCount(3)
})

test("more threads load when the list footer scrolls into view", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 300 })
  await page.goto("/e2e/thread-list.html?paged=1")
  await expect(page.getByRole("link")).toHaveCount(3)
  await page.getByRole("button", { name: "加载更多" }).scrollIntoViewIfNeeded()
  await expect(page.getByRole("link")).toHaveCount(4)
  await expect(page.getByRole("link", { name: /Older thread B/ })).toHaveCount(1)
  await expect(page.getByRole("button", { name: "加载更多" })).toHaveCount(0)
})

test("integration-created rows show their API origin chip", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  await page.getByRole("button", { name: "全部" }).click()
  await expect(page.getByRole("link", { name: /修复 Worker 配对与导航/ }).getByText("API", { exact: true })).toBeVisible()
  await expect(page.getByRole("link", { name: /检查远程服务器连接/ }).getByText("API", { exact: true })).toHaveCount(0)
})

test("a Thread's child count rides on its secondary line instead of owning a column", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  const row = page.getByRole("link", { name: /Mobile thread list search/ })
  // The count belongs to the row itself, so the row's own link carries it.
  const badge = row.locator('[data-slot="thread-branches"]')
  await expect(badge).toHaveCount(1)
  await expect(badge).toHaveText("3")
  await expect(badge).toHaveAttribute("title", "3 个子线程")
  // …on the same line as the usage numbers, which is what keeps the row from
  // giving the count a column of its own.
  const usageBox = await row.locator('[data-slot="thread-usage-summary"]').boundingBox()
  const badgeBox = await badge.boundingBox()
  expect(badgeBox!.y).toBeGreaterThanOrEqual(usageBox!.y - 1)
  expect(badgeBox!.y).toBeLessThan(usageBox!.y + usageBox!.height)
  // A row without child Threads says nothing at all.
  await expect(page.getByRole("link", { name: /检查远程服务器连接/ }).locator('[data-slot="thread-branches"]')).toHaveCount(0)
})

test("the new thread action stays reachable next to the search field", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  await page.getByRole("button", { name: "新建对话" }).click()
  await expect(page.getByTestId("created")).toHaveText("1")
})

test("rows stay within narrow light and dark layouts in both languages", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  for (const language of ["zh", "en"]) {
    if (language === "en") await page.getByRole("button", { name: "Language", exact: true }).click()
    for (const dark of [false, true]) {
      await page.evaluate((value) => document.documentElement.classList.toggle("dark", value), dark)
      for (const width of [390, 320]) {
        await page.setViewportSize({ width, height: 844 })
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
        await expect(page.getByRole("searchbox")).toHaveAttribute("placeholder", language === "en" ? "Search titles or external refs" : "搜索标题或外部引用")
        await expect(page.getByRole("link")).toHaveCount(2)
      }
    }
  }
  await page.screenshot({ path: "test-results/thread-list-mobile.png" })
})

test("the archived view is the place archived threads are listed, searched, and restored", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  // Active views never mix archived rows in, and the archived view is the only
  // place they show up.
  await expect(page.getByRole("link")).toHaveCount(2)
  await expect(page.getByRole("link", { name: /Legacy thread archive/ })).toHaveCount(0)
  await page.getByRole("button", { name: "已归档" }).click()
  await expect(page).toHaveURL(/view=archived/)
  await expect(page.getByRole("button", { name: "已归档" })).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link", { name: /Legacy thread archive/ })).toBeVisible()
  // The same search box narrows the archived roster, and a miss keeps the
  // archived empty state instead of "no conversations yet".
  await page.getByRole("searchbox").fill("没有这个线程")
  await expect(page.getByRole("link")).toHaveCount(0)
  await expect(page.getByText("没有匹配的对话")).toBeVisible()
  await page.getByRole("searchbox").fill("")
  await page.getByRole("button", { name: "恢复" }).click()
  await expect(page.getByTestId("restored")).toHaveText("legacy")
  await expect(page.getByRole("link")).toHaveCount(0)
  await expect(page.getByText("还没有归档的对话")).toBeVisible()
  await page.getByRole("button", { name: "网页创建" }).click()
  await expect(page.getByRole("link")).toHaveCount(2)
})

test("filters live in the URL and survive reload, back, and forward", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  await expect(page).not.toHaveURL(/view=/)
  await expect(page.getByRole("button", { name: "网页创建" })).toHaveAttribute("aria-pressed", "true")

  await page.goto("/e2e/thread-list.html#/?view=api")
  await expect(page.getByRole("button", { name: "API" })).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Worker 配对与导航")

  await page.getByRole("button", { name: "失败" }).click()
  await expect(page).toHaveURL(/#\/\?view=failed$/)
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("检查远程服务器连接")

  await page.goBack()
  await expect(page).toHaveURL(/#\/\?view=api$/)
  await expect(page.getByRole("button", { name: "API" })).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByRole("link")).toHaveCount(1)
  await expect(page.getByRole("link")).toContainText("Worker 配对与导航")

  await page.goForward()
  await expect(page.getByRole("button", { name: "失败" })).toHaveAttribute("aria-pressed", "true")
  await expect(page).toHaveURL(/#\/\?view=failed$/)

  await page.getByRole("button", { name: "网页创建" }).click()
  await expect(page).not.toHaveURL(/view=/)
  await expect(page.getByRole("link")).toHaveCount(2)

  await page.getByRole("searchbox").fill("search")
  await expect(page).toHaveURL(/q=search/)
  await expect(page.getByRole("link")).toHaveCount(1)
  await page.reload()
  await expect(page.getByRole("searchbox")).toHaveValue("search")
  await expect(page).toHaveURL(/q=search/)
  await expect(page.getByRole("link")).toHaveCount(1)
})

test("rows show how long ago each thread was last updated, and stay fresh while open", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-10-06T12:00:00Z") })
  await page.goto("/e2e/thread-list.html")
  const row = (name: RegExp) => page.getByRole("link", { name })
  await expect(row(/Mobile thread list search/).getByText("5 分钟前", { exact: true })).toBeVisible()
  await expect(row(/检查远程服务器连接/).getByText("3 小时前", { exact: true })).toBeVisible()
  await page.getByRole("button", { name: "全部" }).click()
  await expect(row(/修复 Worker 配对与导航/).getByText("刚刚", { exact: true })).toBeVisible()
  await page.clock.runFor("02:00")
  await expect(row(/Mobile thread list search/).getByText("7 分钟前", { exact: true })).toBeVisible()
  await expect(row(/修复 Worker 配对与导航/).getByText("2 分钟前", { exact: true })).toBeVisible()
  await page.getByRole("button", { name: "Language", exact: true }).click()
  await expect(row(/Mobile thread list search/).getByText("7m ago", { exact: true })).toBeVisible()
})

test("sharing is a category of the list: it names the owner and hiding is a local toggle", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  // Owned rows and shared rows never mix: the category is the only way in.
  await expect(page.getByRole("link", { name: /Owner's private task/ })).toHaveCount(0)
  await page.getByRole("button", { name: "分享给我" }).click()
  await expect(page).toHaveURL(/view=shared/)
  await expect(page.getByRole("button", { name: "分享给我" })).toHaveAttribute("aria-pressed", "true")
  const row = page.getByRole("link", { name: /Owner's private task/ })
  await expect(row).toHaveCount(1)
  // The row says whose Thread it is, so a reader never mistakes it for their own.
  await expect(row).toContainText("user-1")
  // Hiding is one recipient's own choice: the row leaves this list and the toggle
  // brings it back, without a category of its own.
  await page.getByRole("button", { name: "从我的列表隐藏" }).click()
  await expect(page.getByTestId("toggled")).toHaveText("owner-task")
  await expect(page.getByRole("link", { name: /Owner's private task/ })).toHaveCount(0)
  await expect(page.getByText("还没有人把 Thread 分享给你。")).toBeVisible()
  const hidden = page.getByRole("button", { name: /已隐藏的分享|未隐藏的分享/ })
  await hidden.click()
  await expect(page).toHaveURL(/hidden=1/)
  await expect(page.getByRole("link", { name: /Owner's private task/ })).toBeVisible()
  await expect(page.getByText("没有隐藏的分享。")).toHaveCount(0)
  await page.getByRole("button", { name: "恢复" }).click()
  await expect(page.getByRole("link", { name: /Owner's private task/ })).toHaveCount(0)
  await expect(page.getByText("没有隐藏的分享。")).toBeVisible()
  // Leaving the category clears the hidden flag: it only narrows the shared list.
  await page.getByRole("button", { name: "网页创建" }).click()
  await expect(page).not.toHaveURL(/hidden=/)
})

test("unread threads display a red dot, populate the unread view with a count badge, light up the logo, and toggle from any list row", async ({ page }) => {
  await page.goto("/e2e/thread-list.html")
  await expect(page.locator('header svg [data-slot="unread-dot"]')).toHaveCount(1)
  const unreadRow = page.getByRole("link", { name: /Mobile thread list search/ })
  const readRow = page.getByRole("link", { name: /检查远程服务器连接/ })
  await expect(unreadRow).toHaveAttribute("data-thread-unread", "true")
  await expect(unreadRow.locator('[data-slot="thread-unread-dot"]')).toHaveCount(1)
  await expect(readRow.locator('[data-slot="thread-unread-dot"]')).toHaveCount(0)
  const unreadChip = page.getByRole("button", { name: /^未读/ })
  await expect(unreadChip).toContainText("2")

  // Manually marking a read row unread from the default list updates dot, chip badge, and unread view.
  await page.getByRole("button", { name: "标为未读" }).click()
  await expect(readRow).toHaveAttribute("data-thread-unread", "true")
  await expect(readRow.locator('[data-slot="thread-unread-dot"]')).toHaveCount(1)
  await expect(unreadChip).toContainText("3")

  await unreadChip.click()
  await expect(unreadChip).toHaveAttribute("aria-pressed", "true")
  await expect(page.getByRole("link")).toHaveCount(3)

  // Marking one row back to read shrinks the unread view and badge immediately.
  await page.getByRole("button", { name: "标为已读" }).first().click()
  await expect(unreadChip).toContainText("2")
  await expect(page.getByRole("link")).toHaveCount(2)
})
