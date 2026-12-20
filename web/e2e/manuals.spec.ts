import { expect, test, type Locator, type Page } from "@playwright/test"
import { stubWorkspace } from "./workspace-fixture"

const createContext = async (page: Page, name: string) => {
  await page.getByRole("button", { name: "新建手册", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill(name)
  await page.getByRole("button", { name: "创建手册", exact: true }).click()
  await expect(page.getByText(name, { exact: true }).first()).toBeVisible()
}

const dragManualRow = async (page: Page, tree: Locator, sourceId: string, targetId: string, zone: "before" | "inside") => {
  const sourceBox = await tree.locator(`[data-manual-id="${sourceId}"]`).boundingBox()
  const targetBox = await tree.locator(`[data-manual-id="${targetId}"]`).boundingBox()
  expect(sourceBox && targetBox).toBeTruthy()
  const startX = sourceBox!.x + sourceBox!.width / 2
  const startY = sourceBox!.y + sourceBox!.height / 2
  await page.mouse.move(startX, startY)
  await page.mouse.down()
  await page.mouse.move(startX, startY + 12, { steps: 4 })
  const targetX = targetBox!.x + targetBox!.width / 2
  const targetY = zone === "before" ? targetBox!.y + targetBox!.height * 0.15 : targetBox!.y + targetBox!.height * 0.5
  await page.mouse.move(targetX, targetY, { steps: 10 })
  await page.mouse.move(targetX, targetY, { steps: 2 })
  await page.mouse.up()
}

test("the Manuals page keeps an edge-to-edge tree beside a full-width reading pane", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")
  await expect(page.locator(".markdown-editor")).toBeVisible()

  // the page title lives in the shared app header; the page itself owns no title block
  await expect(page.locator(".ux-app-header__title")).toHaveText("手册")

  // unified tree: both built-in common manuals sit alongside each other above local manuals
  await expect(page.getByText("内置手册", { exact: true })).toBeVisible()
  await expect(page.getByText("Cybion 用户帮助手册", { exact: true }).first()).toBeVisible()
  await expect(page.getByText("语音交互手册", { exact: true }).first()).toBeVisible()
  await expect(page.getByText("你的手册", { exact: true })).toBeVisible()

  // node labels stack the name over the purpose instead of squeezing both into one row
  const commonNode = page.getByRole("button", { name: /Cybion 用户帮助手册/ }).first()
  const nameSpan = commonNode.locator("span span").nth(0)
  const purposeSpan = commonNode.locator("span span").nth(1)
  await expect(nameSpan).toHaveText("Cybion 用户帮助手册")
  await expect(purposeSpan).toContainText("随 Cybion 源码编译发布")
  const nameBox = await nameSpan.boundingBox()
  const purposeBox = await purposeSpan.boundingBox()
  expect(nameBox && purposeBox).toBeTruthy()
  expect(purposeBox!.y).toBeGreaterThanOrEqual(nameBox!.y + nameBox!.height - 1)
  expect(await nameSpan.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)

  // edge-to-edge columns: the tree sits flush at the app sidebar and the two columns share one boundary
  const sidebar = await page.locator(".ux-sidebar").boundingBox()
  const aside = await page.locator("main > aside").boundingBox()
  const section = await page.locator("main > section").boundingBox()
  expect(sidebar && aside && section).toBeTruthy()
  expect(Math.abs(aside!.x - (sidebar!.x + sidebar!.width))).toBeLessThanOrEqual(1)
  expect(Math.abs(aside!.x + aside!.width - section!.x)).toBeLessThanOrEqual(1)
  expect(Math.round(aside!.width)).toBe(320)
  expect(section!.width).toBeGreaterThan(aside!.width)
  await page.screenshot({ path: "test-results/layout-default.png" })

  // common manual selected -> read-only preview
  await page.getByRole("button", { name: /Cybion 用户帮助手册/ }).first().click()
  await expect(page.getByText("只读", { exact: true }).first()).toBeVisible()
  await expect(page.getByText("随 Cybion 版本编译发布", { exact: false })).toBeVisible()
  expect(await page.locator(".markdown-editor[aria-readonly=true]").count()).toBe(1)
  expect(await page.locator(".markdown-editor__toolbar").count()).toBe(0)
  await page.screenshot({ path: "test-results/layout-common.png" })

  // the selection is URL state: a refresh restores the same read-only pane
  await expect(page).toHaveURL(/manual=common-root/)
  await page.reload()
  await expect(page.getByText("只读", { exact: true }).first()).toBeVisible()

  // switching to the sibling built-in voice manual opens its own read-only preview
  await page.getByRole("button", { name: /语音交互手册/ }).first().click()
  await expect(page).toHaveURL(/manual=common-voice/)
  await expect(page.getByText("对讲机模型口语化播报夹具内容。", { exact: false }).first()).toBeVisible()

  // create a local manual and edit Markdown through the editor
  await page.getByRole("button", { name: "新建手册", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册")
  const editor = page.locator(".markdown-editor")
  await editor.getByRole("button", { name: "源码", exact: true }).click()
  await editor.locator("textarea").fill("# 手册\n\n- 第一条\n- 第二条")
  await editor.getByRole("button", { name: "编辑", exact: true }).click()
  await expect(editor.locator(".markdown-editor__canvas h1")).toHaveText("手册")
  await page.getByRole("button", { name: "创建手册", exact: true }).click()
  await expect(page.getByText("项目手册", { exact: true }).first()).toBeVisible()
  expect(fixture.references).toHaveLength(1)
  expect(fixture.references[0].content).toContain("- 第一条")
  expect(await page.locator('input[type="file"]').count()).toBe(0)
  await page.screenshot({ path: "test-results/layout-editor.png" })

  // two-pane geometry at desktop: tree left, editor right, editor pane wider
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.waitForTimeout(200)
  const treeBox = await page.getByRole("tree", { name: "你的手册" }).boundingBox()
  const editorBox = await page.locator(".markdown-editor").boundingBox()
  expect(treeBox && editorBox).toBeTruthy()
  expect(editorBox!.x).toBeGreaterThan(treeBox!.x + treeBox!.width)
  expect(editorBox!.width).toBeGreaterThan(treeBox!.width)

  // mobile: no horizontal overflow
  await page.setViewportSize({ width: 390, height: 844 })
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  await page.screenshot({ path: "test-results/layout-mobile.png" })

  expect(fixture.unexpected).toEqual([])
})

test("nested manual branches start folded and open manually", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")

  await createContext(page, "父手册")
  await createContext(page, "子手册")

  // parenting happens on the tree itself: drop the sibling inside its parent
  const tree = page.getByRole("tree", { name: "你的手册" })
  await dragManualRow(page, tree, "saved-reference-2", "saved-reference", "inside")
  await expect.poll(() => fixture.references.find((reference) => reference.id === "saved-reference-2")!.parent_id).toBe("saved-reference")

  // the nested node stays folded until the branch is opened by hand
  await expect(tree.getByRole("button", { name: "子手册", exact: true })).toHaveCount(0)
  await tree.locator('[data-manual-id="saved-reference"]').getByRole("button", { name: "展开手册" }).click()
  await expect(tree.getByRole("button", { name: "子手册", exact: true })).toBeVisible()
  await expect(tree.locator('[data-manual-id="saved-reference"]').getByRole("button", { name: "收起手册" })).toBeVisible()

  expect(fixture.references).toHaveLength(2)
  expect(fixture.references[1].parent_id).toBe("saved-reference")
  expect(fixture.unexpected).toEqual([])
})

test("manual branches drag to reorder and nest with sort keys", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")

  await createContext(page, "甲")
  await createContext(page, "乙")
  await createContext(page, "丙")

  const tree = page.getByRole("tree", { name: "你的手册" })
  const rowOrder = () => tree.locator("[data-manual-id]").evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-manual-id")))
  expect(await rowOrder()).toEqual(["saved-reference", "saved-reference-2", "saved-reference-3"])

  // 丙 drops above 甲: the move write anchors on the front of the root group
  await dragManualRow(page, tree, "saved-reference-3", "saved-reference", "before")
  await expect.poll(rowOrder).toEqual(["saved-reference-3", "saved-reference", "saved-reference-2"])
  expect(fixture.writes).toContainEqual({ path: "/api/manuals/saved-reference-3/move", body: { parent_id: null, after_id: null } })

  // dropping a node on its current position stays local and writes nothing
  await dragManualRow(page, tree, "saved-reference-3", "saved-reference", "before")
  await page.waitForTimeout(300)
  expect(fixture.writes.filter((write) => write.path.endsWith("/move"))).toHaveLength(1)
  expect(await rowOrder()).toEqual(["saved-reference-3", "saved-reference", "saved-reference-2"])

  // 乙 drops inside 甲 and nests under it
  await dragManualRow(page, tree, "saved-reference-2", "saved-reference", "inside")
  await expect.poll(rowOrder).toEqual(["saved-reference-3", "saved-reference"])
  expect(fixture.writes).toContainEqual({ path: "/api/manuals/saved-reference-2/move", body: { parent_id: "saved-reference", after_id: null } })
  expect(fixture.references.find((reference) => reference.id === "saved-reference-2")!.parent_id).toBe("saved-reference")
  await tree.locator('[data-manual-id="saved-reference"]').getByRole("button", { name: "展开手册" }).click()
  await expect.poll(rowOrder).toEqual(["saved-reference-3", "saved-reference", "saved-reference-2"])
  await page.screenshot({ path: "test-results/layout-drag.png" })

  expect(fixture.unexpected).toEqual([])
})

test("editing an existing manual auto-saves on blur and offers no save button", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")

  // creating stays an explicit action: typing a name alone writes nothing
  await page.getByRole("button", { name: "新建手册", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册")
  await page.keyboard.press("Escape")
  await page.waitForTimeout(300)
  expect(fixture.references).toHaveLength(0)
  await page.getByRole("button", { name: "创建手册", exact: true }).click()
  await expect(page.getByText("项目手册", { exact: true }).first()).toBeVisible()

  // editing relies on auto-save: no save button remains, and a fresh draft reports saved
  await expect(page.getByRole("button", { name: "保存手册", exact: true })).toHaveCount(0)
  await expect(page.getByText("所有修改已保存")).toBeVisible()

  // a pending edit inside the form is not saved yet
  await page.getByLabel("用途 Use When", { exact: true }).fill("记录项目资料的存放位置")
  await expect(page.getByText("修改等待保存")).toBeVisible()
  expect(fixture.references[0].description).toBe("")

  // leaving the form flushes the edit without any explicit save action; the
  // short poll timeout proves the blur, not the 5s debounce, did the save
  await page.locator("main > section h2").click()
  await expect.poll(() => fixture.references[0]?.description, { timeout: 3500 }).toBe("记录项目资料的存放位置")
  await expect(page.getByText("所有修改已保存")).toBeVisible()

  expect(fixture.unexpected).toEqual([])
})

test("a typing pause saves automatically after the debounce", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.clock.install()
  await page.goto("/#/manuals")

  await page.getByRole("button", { name: "新建手册", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册")
  await page.getByRole("button", { name: "创建手册", exact: true }).click()
  await expect(page.getByText("所有修改已保存")).toBeVisible()

  // the edit stays local until the debounce elapses, then saves on its own
  await page.getByLabel("用途 Use When", { exact: true }).fill("五秒后自动保存")
  await page.clock.runFor(6000)
  await expect.poll(() => fixture.references[0]?.description).toBe("五秒后自动保存")
  await expect(page.getByText("所有修改已保存")).toBeVisible()

  expect(fixture.unexpected).toEqual([])
})

test("an idle edit saves on the fixed interval, not only on the debounce", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.clock.install()
  await page.goto("/#/manuals")

  await page.getByRole("button", { name: "新建手册", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册")
  await page.getByRole("button", { name: "创建手册", exact: true }).click()
  await expect(page.getByText("所有修改已保存")).toBeVisible()

  // Freeze time and remount the page so the interval baseline is exact:
  // after 11s, edit, then let 4s pass. Only the interval (due at +4s) can
  // save before the 5s debounce, so a saved edit proves the interval fired.
  const pausedAt = await page.evaluate(() => Date.now())
  await page.clock.pauseAt(pausedAt + 100)
  await page.evaluate(() => { location.hash = "#/threads" })
  await page.evaluate(() => { location.hash = "#/manuals" })
  await expect(page.getByText("所有修改已保存")).toBeVisible()
  await page.clock.runFor(11000)
  await page.getByLabel("用途 Use When", { exact: true }).fill("定时保存")
  await page.clock.runFor(4000)
  await expect.poll(() => fixture.references[0]?.description).toBe("定时保存")

  expect(fixture.unexpected).toEqual([])
})

test("pending edits save when the page is hidden, covering refresh and close", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.goto("/#/manuals")

  await page.getByRole("button", { name: "新建手册", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册")
  await page.getByRole("button", { name: "创建手册", exact: true }).click()
  await expect(page.getByText("所有修改已保存")).toBeVisible()

  await page.getByRole("button", { name: "重命名", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册·改")
  await expect(page.getByText("修改等待保存")).toBeVisible()
  await page.evaluate(() => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" })
    document.dispatchEvent(new Event("visibilitychange"))
  })
  // the short poll timeout proves the hidden-page flush, not the debounce, saved
  await expect.poll(() => fixture.references[0]?.name, { timeout: 3500 }).toBe("项目手册·改")

  expect(fixture.unexpected).toEqual([])
})

test("the selected manual lives in the URL and reload restores it with its ancestry", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light", manuals: [
    ...Array.from({ length: 12 }, (_, index) => ({ id: `root-${index}`, name: `条目 ${String(index).padStart(2, "0")}` })),
    { id: "parent-manual", name: "父手册" },
    { id: "child-manual", name: "子手册", parent_id: "parent-manual" },
  ] })
  await page.setViewportSize({ width: 1440, height: 640 })
  await page.goto("/#/manuals")
  const tree = page.getByRole("tree", { name: "你的手册" })

  // the nested child is folded away until its parent opens
  await expect(tree.locator('[data-manual-id="child-manual"]')).toHaveCount(0)
  await tree.locator('[data-manual-id="parent-manual"]').getByRole("button", { name: "展开手册" }).click()
  await tree.getByRole("button", { name: /子手册/ }).click()
  await expect(page).toHaveURL(/manual=child-manual/)
  await expect(page.locator("main > section h2")).toHaveText("子手册")

  // reload: the editor, the expanded ancestor and the scrolled-into-view row all return
  await page.reload()
  await expect(page.locator("main > section h2")).toHaveText("子手册")
  const childRow = tree.locator('[data-manual-id="child-manual"]')
  await expect(childRow).toBeVisible()
  await expect(childRow).toBeInViewport()
  await expect(tree.locator('[data-manual-id="parent-manual"]').getByRole("button", { name: "收起手册" })).toBeVisible()
  await expect(page).toHaveURL(/manual=child-manual/)
  await page.screenshot({ path: "test-results/manual-url-restore.png" })
  expect(fixture.unexpected).toEqual([])
})

test("the title edits inline and the field labels explain themselves", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")
  await createContext(page, "项目手册")

  // the name is the heading itself, with rename and delete icons after it
  const section = page.locator("main > section")
  await expect(section.locator("h2")).toHaveText("项目手册")
  await expect(section.getByRole("button", { name: "重命名", exact: true })).toBeVisible()
  await expect(section.getByRole("button", { name: "删除手册", exact: true })).toBeVisible()

  // the edit icon swaps the title into an input; leaving it settles the name
  await section.getByRole("button", { name: "重命名", exact: true }).click()
  await page.getByLabel("手册名称", { exact: true }).fill("项目手册·改")
  await page.keyboard.press("Escape")
  await expect(section.locator("h2")).toHaveText("项目手册·改")
  await expect.poll(() => fixture.references[0]?.name, { timeout: 8000 }).toBe("项目手册·改")

  // the field labels carry their own explanations, opened as click-to-read modals
  await expect(section.getByText("用途 Use When", { exact: true })).toBeVisible()
  await expect(section.getByText("正文", { exact: true })).toBeVisible()
  await expect(section.getByText("名称、用途与 Markdown 内容", { exact: false })).toHaveCount(0)
  await section.getByRole("button", { name: "用途 Use When 说明" }).click()
  await expect(page.getByRole("dialog")).toContainText("判定条件")
  await page.keyboard.press("Escape")
  await expect(page.getByRole("dialog")).toHaveCount(0)
  await section.getByRole("button", { name: "正文 说明" }).click()
  await expect(page.getByRole("dialog")).toContainText("不会默认占用")
  await page.keyboard.press("Escape")
  await expect(page.getByRole("dialog")).toHaveCount(0)

  expect(fixture.unexpected).toEqual([])
})

test("a locked manual refuses Threads but stays the owner's to edit", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")
  await createContext(page, "项目手册")
  const section = page.locator("main > section")

  // Locking is one immediate write of the flag, not part of the draft.
  await section.getByRole("button", { name: "锁定（AI 只读）", exact: true }).click()
  await expect.poll(() => fixture.references[0]?.locked).toBe(true)
  expect(fixture.writes).toContainEqual({ path: "/api/manuals/saved-reference", body: { locked: true } })
  await expect(section.getByText("已锁定 · AI 只读", { exact: true })).toBeVisible()
  await expect(section.getByText("AI 不能用 write_manual 改动它", { exact: false })).toBeVisible()
  await expect(page.getByRole("tree", { name: "你的手册" }).locator('[data-locked="true"]')).toHaveCount(1)
  await page.screenshot({ path: "test-results/manual-locked.png" })

  // The owner keeps editing, and the save leaves the lock alone.
  await expect(section.getByRole("button", { name: "解除锁定", exact: true })).toBeVisible()
  await page.getByLabel("用途 Use When", { exact: true }).fill("记录项目资料的存放位置")
  await page.locator("main > section h2").click()
  await expect.poll(() => fixture.references[0]?.description, { timeout: 3500 }).toBe("记录项目资料的存放位置")
  expect(fixture.references[0]?.locked).toBe(true)

  // Unlocking hands the manual back to the Threads.
  await section.getByRole("button", { name: "解除锁定", exact: true }).click()
  await expect.poll(() => fixture.references[0]?.locked).toBe(false)
  await expect(section.getByText("已锁定 · AI 只读", { exact: true })).toHaveCount(0)
  await expect(page.getByRole("tree", { name: "你的手册" }).locator('[data-locked="true"]')).toHaveCount(0)

  expect(fixture.unexpected).toEqual([])
})

test("the common manual copy follows the UI language", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "en", theme: "light" })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")

  // the tree, the node purpose and the reading pane all serve the English copy
  await expect(page.getByText("Built-in manuals", { exact: true })).toBeVisible()
  await expect(page.getByText("Cybion User Help Manual", { exact: true }).first()).toBeVisible()
  await expect(page.getByText("Voice Interaction Manual", { exact: true }).first()).toBeVisible()
  const commonNode = page.getByRole("button", { name: /Cybion User Help Manual/ }).first()
  await expect(commonNode.locator("span span").nth(1)).toContainText("Compiled into Cybion")
  await commonNode.click()
  await expect(page.getByText("Read-only", { exact: true }).first()).toBeVisible()
  await expect(page.getByText("Fixture content.", { exact: false }).first()).toBeVisible()
  await page.getByRole("button", { name: /Voice Interaction Manual/ }).first().click()
  await expect(page.getByText("Walkie-talkie spoken fixture content.", { exact: false }).first()).toBeVisible()

  expect(fixture.unexpected).toEqual([])
})

test("trashed manuals leave the tree, stay in the trash section, and restore", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light", manuals: [
    { id: "kept-manual", name: "保留手册" },
    { id: "trashed-parent", name: "旧手册", trashed_at: 1 },
    { id: "trashed-child", name: "旧手册·附录", parent_id: "trashed-parent" },
    { id: "kept-parent", name: "在读手册" },
    { id: "trashed-in-kept", name: "在读手册·废页", parent_id: "kept-parent", trashed_at: 2 },
  ] })
  await page.setViewportSize({ width: 1440, height: 960 })
  await page.goto("/#/manuals")

  const tree = page.getByRole("tree", { name: "你的手册" })
  // A trashed subtree leaves the tree whole; its unmarked child is parked
  // with it instead of surfacing anywhere else.
  await expect(tree.getByText("保留手册", { exact: true })).toBeVisible()
  await expect(tree.getByText("在读手册", { exact: true })).toBeVisible()
  await expect(tree.getByText("旧手册", { exact: true })).toHaveCount(0)
  await expect(tree.getByText("旧手册·附录", { exact: true })).toHaveCount(0)
  // A trashed child leaves its parent without expandable children.
  const keptRow = tree.locator('[data-manual-id="kept-parent"]')
  await expect(keptRow.getByRole("button", { name: "展开手册" })).toBeDisabled()

  // The trash section lists the trashed roots; the child under 旧手册 stays
  // with its parent instead of listing on its own.
  const trash = page.getByRole("list", { name: "回收站" })
  await expect(trash.getByText("旧手册", { exact: true })).toBeVisible()
  await expect(trash.getByText("在读手册·废页", { exact: true })).toBeVisible()
  await expect(trash.getByText("旧手册·附录", { exact: true })).toHaveCount(0)

  // Restoring the parent returns the subtree exactly where it sat.
  await trash.locator("li", { hasText: "旧手册" }).getByRole("button", { name: "还原" }).click()
  await expect.poll(() => fixture.references.find((reference) => reference.id === "trashed-parent")!.trashed_at).toBe(undefined)
  await expect(tree.getByText("旧手册", { exact: true })).toBeVisible()
  await expect(trash.getByText("旧手册", { exact: true })).toHaveCount(0)
  await tree.locator('[data-manual-id="trashed-parent"]').getByRole("button", { name: "展开手册" }).click()
  await expect(tree.getByText("旧手册·附录", { exact: true })).toBeVisible()

  // Restoring the child returns it under its parent, and empties the trash.
  await trash.locator("li", { hasText: "在读手册·废页" }).getByRole("button", { name: "还原" }).click()
  await expect(trash).toHaveCount(0)
  await keptRow.getByRole("button", { name: "展开手册" }).click()
  await expect(tree.getByText("在读手册·废页", { exact: true })).toBeVisible()
  expect(fixture.writes).toContainEqual({ path: "/api/manuals/trashed-parent/restore", body: {} })
  expect(fixture.writes).toContainEqual({ path: "/api/manuals/trashed-in-kept/restore", body: {} })

  expect(fixture.unexpected).toEqual([])
})
