import { expect, test } from "@playwright/test"
import { stubWorkspace } from "./workspace-fixture"

const presetOptions = {
  language: "zh" as const,
  models: ["deepseek-flash", "gpt-6-astra"],
  presets: [{
    name: "researcher",
    use_when: "需要读多份手册做跨源取证、且要最强推理时",
    settings: { model: "gpt-6-astra", reasoning_effort: "max" as const, budget_usd_nanos: 2_000_000_000 },
  }],
}

test("the new-thread composer applies a thread preset in place and sends its snapshot", async ({ page }) => {
  const fixture = await stubWorkspace(page, presetOptions)
  await page.route("**/api/threads/*/history?after=*", (route) => route.fulfill({ json: [] }))
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.goto("/#/threads/new")
  await page.locator("#new-thread-input").fill("按预设起一条线程")
  await page.getByRole("button", { name: /^线程设置:/ }).click()
  const popover = page.locator('[data-slot="popover-content"]')
  await expect(popover).toBeVisible()
  const picker = popover.getByRole("combobox", { name: "线程预设" })
  await expect(picker).toContainText("默认预设")
  await picker.click()
  await page.getByRole("option", { name: "researcher", exact: true }).click()
  await expect(picker).toContainText("researcher")
  await expect(popover).toContainText("需要读多份手册做跨源取证、且要最强推理时")
  await expect(popover.getByRole("combobox", { name: "模型", exact: true })).toContainText("gpt-6-astra")
  await page.keyboard.press("Escape")
  await expect(page.getByText("预设 · researcher", { exact: true })).toBeVisible()
  const trigger = page.getByRole("button", { name: /^线程设置:/ })
  await expect(trigger).toHaveText("gpt-6-astra (max)")
  await page.screenshot({ path: "test-results/new-thread-preset-selected.png", fullPage: true })

  // A manual tweak leaves the preset snapshot behind: the picker says custom and
  // the header badge goes away, so the composer never claims a preset it no longer holds.
  await trigger.click()
  const model = popover.getByRole("combobox", { name: "模型", exact: true })
  await model.click()
  await page.getByRole("option", { name: "deepseek-flash", exact: true }).click()
  await expect(popover.getByRole("combobox", { name: "线程预设" })).toContainText("自定义")
  await expect(page.getByText("预设 · researcher", { exact: true })).toHaveCount(0)
  await page.screenshot({ path: "test-results/new-thread-preset-custom.png", fullPage: true })

  // Picking the preset again restores its whole snapshot, which is what the next message sends.
  await popover.getByRole("combobox", { name: "线程预设" }).click()
  await page.getByRole("option", { name: "researcher", exact: true }).click()
  await page.keyboard.press("Escape")
  await page.getByRole("button", { name: "开始对话", exact: true }).click()
  await expect(page).toHaveURL(/#\/threads\/created-thread/)
  const starts = fixture.writes.filter((entry) => entry.path === "/api/threads/start")
  expect(starts).toHaveLength(1)
  expect(starts[0].body).toMatchObject({
    model: "gpt-6-astra", reasoning_effort: "max", budget_usd_nanos: 2_000_000_000,
  })
  expect(fixture.unexpected).toEqual([])
})

test("the preset page shortcut still lands on the composer with that preset selected", async ({ page }) => {
  const fixture = await stubWorkspace(page, presetOptions)
  await page.goto("/#/presets")
  await page.getByRole("button", { name: "以此起线程", exact: true }).click()
  await expect(page).toHaveURL(/#\/threads\/new/)
  await expect(page.getByRole("button", { name: /^线程设置:/ })).toHaveText("gpt-6-astra (max)")
  await expect(page.getByText("预设 · researcher", { exact: true })).toBeVisible()
  await expect(page.getByRole("combobox", { name: "线程预设" })).toHaveCount(0)
  await page.getByRole("button", { name: /^线程设置:/ }).click()
  await expect(page.getByRole("combobox", { name: "线程预设" })).toContainText("researcher")
  expect(fixture.unexpected).toEqual([])
})

test("recently picked models stay on top across reloads and record what a Thread starts with", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", models: ["deepseek-flash", "gpt-6-astra", "claude-x"] })
  await page.route("**/api/threads/*/history?after=*", (route) => route.fulfill({ json: [] }))
  await page.goto("/#/threads/new")
  await page.locator("#new-thread-input").fill("记住这次选择")
  const trigger = page.getByRole("button", { name: /^线程设置:/ })
  await trigger.click()
  const popover = page.locator('[data-slot="popover-content"]')
  const model = popover.getByRole("combobox", { name: "模型", exact: true })
  await model.click()
  await expect(page.getByText("最近使用", { exact: true })).toHaveCount(0)
  await page.getByRole("option", { name: "gpt-6-astra", exact: true }).click()
  await model.click()
  await expect(page.getByText("最近使用", { exact: true })).toBeVisible()
  await expect(page.getByRole("option", { name: "gpt-6-astra", exact: true })).toHaveCount(1)
  await page.screenshot({ path: "test-results/new-thread-recent-models.png", fullPage: true })
  await page.keyboard.press("Escape")
  await page.keyboard.press("Escape")

  await page.reload()
  await page.locator("#new-thread-input").fill("刷新后还在")
  await page.getByRole("button", { name: /^线程设置:/ }).click()
  const reloaded = page.locator('[data-slot="popover-content"]')
  await reloaded.getByRole("combobox", { name: "模型", exact: true }).click()
  await expect(page.getByText("最近使用", { exact: true })).toBeVisible()
  await page.getByRole("option", { name: "gpt-6-astra", exact: true }).click()
  await page.keyboard.press("Escape")
  await page.getByRole("button", { name: "开始对话", exact: true }).click()
  await expect(page).toHaveURL(/#\/threads\/created-thread/)
  const starts = fixture.writes.filter((entry) => entry.path === "/api/threads/start")
  expect(starts[0].body).toMatchObject({ model: "gpt-6-astra" })
  await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("cybion.recent-models:onboarding-user") ?? "[]"))).toEqual(["gpt-6-astra"])
  // Wait for the conversation route to commit, so returning to the composer
  // mounts a fresh default snapshot instead of coalescing with the old one.
  await expect(page.getByRole("heading", { name: "Fixture conversation" })).toBeVisible()

  // Starting a Thread without touching the picker still records the model it used.
  await page.goto("/#/threads/new")
  await expect(page.getByRole("button", { name: /^线程设置:/ })).toHaveText("deepseek-flash (medium)")
  await page.locator("#new-thread-input").fill("默认模型也算用过")
  await page.getByRole("button", { name: "开始对话", exact: true }).click()
  await expect(page).toHaveURL(/#\/threads\/created-thread/)
  await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("cybion.recent-models:onboarding-user") ?? "[]"))).toEqual(["deepseek-flash", "gpt-6-astra"])
  expect(fixture.unexpected).toEqual([])
})

test("the model picker caps its height and filters models fuzzily", async ({ page }) => {
  const models = [
    "deepseek-flash", "gemini-2.5-pro", "gemini-2.5-flash", "mercury-2",
    ...Array.from({ length: 40 }, (_, index) => `google/gemini-live-${index}`),
  ]
  const fixture = await stubWorkspace(page, { language: "zh", models })
  await page.route("**/api/threads/*/history?after=*", (route) => route.fulfill({ json: [] }))
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.goto("/#/threads/new")
  await page.getByRole("button", { name: /^线程设置:/ }).click()
  const popover = page.locator('[data-slot="popover-content"]')
  const model = popover.getByRole("combobox", { name: "模型", exact: true })
  await model.click()
  const search = page.getByRole("searchbox", { name: "搜索模型…" })
  await expect(search).toBeFocused()
  const listbox = page.getByRole("listbox", { name: "模型", exact: true })
  const metrics = await listbox.evaluate((element) => ({ client: element.clientHeight, scroll: element.scrollHeight }))
  expect(metrics.client).toBeLessThanOrEqual(256)
  expect(metrics.scroll).toBeGreaterThan(metrics.client)
  const box = await listbox.boundingBox()
  expect(box !== null && box.y >= 0 && box.y + box.height <= 900).toBe(true)
  await page.screenshot({ path: "test-results/model-picker-capped.png", fullPage: true })

  await search.fill("gmni25fl")
  await expect(page.getByRole("option", { name: "gemini-2.5-flash", exact: true })).toBeVisible()
  await expect(page.getByRole("option", { name: "gemini-2.5-pro", exact: true })).toHaveCount(0)
  await search.fill("zzzz")
  await expect(page.getByText("没有匹配的模型", { exact: true })).toBeVisible()
  await search.fill("mer2")
  await expect(page.getByRole("option", { name: "mercury-2", exact: true })).toBeVisible()
  await page.screenshot({ path: "test-results/model-picker-search.png", fullPage: true })
  await page.getByRole("option", { name: "mercury-2", exact: true }).click()
  await expect(page.getByRole("searchbox", { name: "搜索模型…" })).toHaveCount(0)
  await expect(model).toContainText("mercury-2")
  await page.keyboard.press("Escape")
  await expect(popover).toBeHidden()

  await page.getByRole("button", { name: /^线程设置:/ }).click()
  await page.locator('[data-slot="popover-content"]').getByRole("combobox", { name: "模型", exact: true }).click()
  await expect(page.getByText("最近使用", { exact: true })).toBeVisible()
  await expect(page.getByRole("searchbox", { name: "搜索模型…" })).toHaveValue("")
  expect(fixture.unexpected).toEqual([])
})
