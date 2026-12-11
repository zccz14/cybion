import { expect, test } from "@playwright/test"

test("high-resolution image preview supports zoom controls, 1:1 actual size, wheel zoom, double-click, drag pan and keyboard shortcuts", async ({ page }) => {
  const errors: string[] = []
  page.on("pageerror", (error) => errors.push(error.stack ?? error.message))
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.goto("/e2e/image-preview.html")

  await page.getByRole("button", { name: "查看截图", exact: true }).click()
  const dialog = page.getByRole("dialog")
  await expect(dialog).toBeVisible()

  const zoomLabel = dialog.locator('[data-slot="image-preview-zoom"]')
  const dimsLabel = dialog.locator('[data-slot="image-preview-dimensions"]')
  const stage = dialog.locator('[data-slot="image-preview-stage"]')
  const img = dialog.locator('[data-slot="image-preview-img"]')

  await expect(dimsLabel).toHaveText("2400 × 1600")
  await expect(zoomLabel).toHaveText("100%")
  await expect(dialog.getByRole("button", { name: "适应窗口", exact: true })).toBeDisabled()
  const actualButton = dialog.getByRole("button", { name: "原始尺寸 (1:1)", exact: true })
  await expect(actualButton).toBeVisible()

  await page.screenshot({ path: "test-results/image-preview-light-fit.png" })

  const baseRect = (await img.boundingBox())!
  expect(baseRect.width).toBeGreaterThan(400)
  expect(baseRect.width).toBeLessThan(2400)

  // Toggle 1:1 actual size to inspect full pixel resolution.
  await actualButton.click()
  await expect(actualButton).toHaveAttribute("aria-pressed", "true")
  await expect.poll(async () => (await img.boundingBox())!.width).toBeGreaterThan(2350)
  await expect(dialog.getByRole("button", { name: "适应窗口", exact: true })).toBeEnabled()
  await page.screenshot({ path: "test-results/image-preview-light-1to1.png" })

  // Drag to pan while zoomed in.
  const stageBox = (await stage.boundingBox())!
  const beforePan = (await img.boundingBox())!
  await page.mouse.move(stageBox.x + stageBox.width / 2, stageBox.y + stageBox.height / 2)
  await page.mouse.down()
  await page.mouse.move(stageBox.x + stageBox.width / 2 + 220, stageBox.y + stageBox.height / 2 + 160, { steps: 6 })
  await page.mouse.up()
  const afterPan = (await img.boundingBox())!
  expect(afterPan.x - beforePan.x).toBeGreaterThan(150)
  expect(afterPan.y - beforePan.y).toBeGreaterThan(100)

  // Reset via Fit to window button.
  await dialog.getByRole("button", { name: "适应窗口", exact: true }).click()
  await expect(zoomLabel).toHaveText("100%")
  await expect.poll(async () => Math.abs((await img.boundingBox())!.width - baseRect.width)).toBeLessThan(2)

  // Wheel zoom in and out.
  await page.mouse.move(stageBox.x + stageBox.width / 2, stageBox.y + stageBox.height / 2)
  await page.mouse.wheel(0, -300)
  await expect.poll(async () => Number.parseInt((await zoomLabel.textContent()) ?? "0", 10)).toBeGreaterThan(130)
  const zoomedPercent = Number.parseInt((await zoomLabel.textContent()) ?? "0", 10)
  await page.mouse.wheel(0, 200)
  await expect.poll(async () => Number.parseInt((await zoomLabel.textContent()) ?? "0", 10)).toBeLessThan(zoomedPercent)

  // Keyboard shortcuts: 0 resets, + zooms in, - zooms out.
  await page.keyboard.press("0")
  await expect(zoomLabel).toHaveText("100%")
  await page.keyboard.press("+")
  await expect(zoomLabel).toHaveText("125%")
  await page.keyboard.press("-")
  await expect(zoomLabel).toHaveText("100%")

  // Double-click zooms in and a second double-click resets to 100%.
  await stage.dblclick({ position: { x: stageBox.width / 2, y: stageBox.height / 2 } })
  await expect.poll(async () => Number.parseInt((await zoomLabel.textContent()) ?? "0", 10)).toBeGreaterThanOrEqual(200)
  await stage.dblclick({ position: { x: stageBox.width / 2, y: stageBox.height / 2 } })
  await expect(zoomLabel).toHaveText("100%")

  // Escape still closes the dialog cleanly.
  await page.keyboard.press("Escape")
  await expect(dialog).toBeHidden()
  expect(errors).toEqual([])
})

test("image preview dialog fits dark mode and narrow mobile viewports without overflow", async ({ page }) => {
  await page.goto("/e2e/image-preview.html")
  await page.getByRole("button", { name: "Theme", exact: true }).click()
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.getByRole("button", { name: "查看截图", exact: true }).click()
  const dialog = page.getByRole("dialog")
  await expect(dialog).toBeVisible()
  await expect.poll(() => dialog.evaluate((el) => getComputedStyle(el).opacity)).toBe("1")
  await page.screenshot({ path: "test-results/image-preview-dark-desktop.png" })

  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    const box = (await dialog.boundingBox())!
    expect(box.x).toBeGreaterThanOrEqual(0)
    expect(box.x + box.width).toBeLessThanOrEqual(width + 1)
    const toolbar = dialog.locator('[data-slot="image-preview-toolbar"]')
    const toolbarBox = (await toolbar.boundingBox())!
    expect(toolbarBox.x + toolbarBox.width).toBeLessThanOrEqual(box.x + box.width + 1)
    if (width === 390) {
      await dialog.getByRole("button", { name: "放大", exact: true }).click()
      await expect(dialog.locator('[data-slot="image-preview-zoom"]')).toHaveText("125%")
      await page.screenshot({ path: "test-results/image-preview-dark-mobile-390.png" })
    }
  }
})
