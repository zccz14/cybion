import { expect, test } from "@playwright/test"

test("each row shows compact lifetime usage and the header exposes exact totals and the calculation", async ({ page }) => {
  await page.goto("/e2e/thread-usage.html#/threads/measured")
  const measured = page.getByRole("link", { name: /长线程/ })
  await expect(measured).toContainText("1.2M tokens")
  await expect(measured).toContainText("缓存 75%")
  await expect(measured).toContainText("$0.0123")
  await expect(page.getByRole("link", { name: /New thread/ })).toContainText("0 tokens")
  await expect(page.getByRole("link", { name: /New thread/ })).toContainText("缓存 —")
  await expect(page.getByRole("link", { name: /No cache hit/ })).toContainText("缓存 0%")
  await expect(page.getByRole("link", { name: /Very large usage/ })).toContainText("1T tokens")
  await measured.focus()
  await expect(page.getByRole("tooltip")).toContainText("1,234,567")
  await expect(page.getByRole("tooltip")).toContainText("750,000")
  await expect(page.getByRole("tooltip")).toContainText("$0.0123")
  await expect(page.getByRole("tooltip").locator("dt")).toHaveCount(6)
  await expect(page.getByRole("tooltip").locator("p")).toHaveCount(1)
  await page.keyboard.press("Escape")
  const panel = page.locator('[data-testid="leaf-panel"] [data-slot="thread-usage-panel"]')
  await expect(panel.locator("summary")).toContainText("累计 Token 1,234,567")
  await panel.locator("summary").focus()
  await page.keyboard.press("Enter")
  await expect(panel).toContainText("缓存 Token 属于输入，不重复计入总量")
  await expect(panel).toContainText("输入 Token1,000,000")
  await page.getByRole("button", { name: "Poll update", exact: true }).click()
  await expect(panel).toHaveAttribute("open", "")
  await expect(panel.locator("summary")).toContainText("1,235,567")
  await expect(measured).toContainText("缓存 74.9%")
  await page.getByRole("button", { name: "No cache data", exact: true }).click()
  for (const language of ["zh", "en"]) {
    if (language === "en") await page.getByRole("button", { name: "Language", exact: true }).click()
    await expect(measured).toContainText(language === "en" ? "Cache —" : "缓存 —")
    await expect(measured.locator('[data-slot="thread-usage-summary"] > span')).toHaveCount(3)
    await expect(panel.locator("summary > span")).toHaveCount(3)
    await expect(panel.locator("summary")).toContainText("1,235,567")
    await expect(panel.locator("dt")).toHaveCount(6)
    await expect(panel.locator("dd")).toHaveText(["1,235,567", "1,001,000", "234,567", "750,000", "—", "$0.0123"])
    await expect(panel.locator("p")).toHaveCount(1)
  }
})

test("threads with subtrees distinguish Self and Subtree for every metric in panel and tooltip", async ({ page }) => {
  await page.goto("/e2e/thread-usage.html#/threads/branch")
  const branchRow = page.getByRole("link", { name: /未来场理论/ })
  await expect(branchRow).toContainText("520.5M tokens")
  await expect(branchRow).toContainText("缓存 80.5%")
  await expect(branchRow).toContainText("$428.5946")
  await branchRow.focus()
  const tooltip = page.getByRole("tooltip")
  await expect(tooltip.locator("thead th")).toHaveText(["", "本线程", "含子树"])
  await expect(tooltip.locator("tbody tr")).toHaveCount(6)
  await expect(tooltip).toContainText("10,234,567")
  await expect(tooltip).toContainText("520,484,138")
  await page.keyboard.press("Escape")

  const panel = page.locator('[data-testid="branch-panel"] [data-slot="thread-usage-panel"]')
  await panel.locator("summary").click()
  for (const [language, selfHeader, subtreeHeader] of [
    ["zh", "本线程", "含子树"],
    ["en", "Self", "Subtree"],
  ] as const) {
    if (language === "en") await page.getByRole("button", { name: "Language", exact: true }).click()
    await expect(panel.locator("summary")).toContainText("10,234,567")
    await expect(panel.locator("summary")).toContainText("520,484,138")
    await expect(panel.locator('[data-slot="thread-usage-scope"]')).toHaveText(`(${selfHeader} / ${subtreeHeader})`)
    await expect(panel.locator("thead th")).toHaveText(["", selfHeader, subtreeHeader])
    await expect(panel.locator("tbody tr")).toHaveCount(6)
    await expect(panel.locator("tbody td")).toHaveText([
      "10,234,567", "520,484,138",
      "10,000,000", "511,726,107",
      "234,567", "8,758,031",
      "7,920,000", "411,698,345",
      "79.2%", "80.5%",
      "$8.1234", "$428.5946",
    ])
  }
})

test("usage stays visible in narrow light/dark layouts and both languages", async ({ page }) => {
  await page.goto("/e2e/thread-usage.html#/threads/measured")
  await page.locator('[data-testid="leaf-panel"] [data-slot="thread-usage-panel"] summary').click()
  await page.locator('[data-testid="branch-panel"] [data-slot="thread-usage-panel"] summary').click()
  for (const language of ["zh", "en"]) {
    if (language === "en") await page.getByRole("button", { name: "Language", exact: true }).click()
    for (const dark of [false, true]) {
      await page.evaluate((value) => document.documentElement.classList.toggle("dark", value), dark)
      for (const width of [1280, 390, 320]) {
        await page.setViewportSize({ width, height: 844 })
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
        await expect(page.getByRole("link", { name: /长线程/ })).toContainText("1.2M tokens")
        await expect(page.getByRole("link", { name: /长线程/ })).toContainText(language === "en" ? "Cache 75%" : "缓存 75%")
      }
    }
  }
  await page.screenshot({ path: "test-results/thread-usage-mobile.png", fullPage: true })
})

test("the header shows the latest context size against the compaction budget", async ({ page }) => {
  await page.goto("/e2e/thread-usage.html#/threads/measured")
  const chip = page.locator('[data-testid="leaf-panel"] [data-slot="thread-context-usage"]')
  await expect(chip).toContainText("上下文 411.3K / 200K")
  await expect(chip).toHaveClass(/text-destructive/)
  await page.getByRole("button", { name: "Language", exact: true }).click()
  await expect(chip).toContainText("Context 411.3K / 200K")
})
