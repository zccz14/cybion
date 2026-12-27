import { expect, test } from "@playwright/test"
import { stubWorkspace } from "./workspace-fixture"

// A Thread opened straight from its URL has no Thread List row to render from, so the
// first render is the loading placeholder and the detail read only lands on a later
// render. Every hook of the conversation has to run before that placeholder returns;
// anything below it is called one render later and React throws #310 ("Rendered more
// hooks than during the previous render"), which kills the column instead of opening it.
test("a Thread opened from its URL survives the loading placeholder", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light" })
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.goto("/#/threads/created-thread")
  await expect(page).toHaveURL(/#\/threads\/created-thread/)
  await expect(page.getByRole("heading", { name: "Fixture conversation" })).toBeVisible()
  await expect(page.getByText("这个线程还没有消息。")).toBeVisible()
  await expect(page.getByPlaceholder("继续描述你的需求…")).toBeVisible()
  expect(fixture.unexpected).toEqual([])
})

test("unread root thread shows logo dot, favicon dot, and tab title count, clears on open, and respects manual unread toggle", async ({ page }) => {
  const fixture = await stubWorkspace(page, { language: "zh", theme: "light", activeTotal: 1, threadUnread: true })
  await page.setViewportSize({ width: 1280, height: 900 })
  // Land on a non-thread page first so the unread thread stays unread.
  await page.goto("/#/manuals")
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(1)
  await expect.poll(() => page.title()).toBe("(1) Cybion")
  await expect.poll(() => page.locator('link[rel~="icon"]').first().getAttribute("href")).toContain("%23ef4444")

  // Opening the unread thread in the visible focused tab automatically marks it read.
  await page.goto("/#/threads/created-thread")
  await expect(page.getByRole("heading", { name: "Fixture conversation" })).toBeVisible()
  await expect.poll(() => fixture.writes.some((w) => w.path === "/api/threads/created-thread" && w.body.unread === false)).toBe(true)
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(0)
  await expect.poll(() => page.title()).toBe("Cybion")
  await expect.poll(() => page.locator('link[rel~="icon"]').first().getAttribute("href")).not.toContain("%23ef4444")

  const sidebar = page.locator("aside")
  const conversation = page.locator("section")
  const headerMarkUnread = conversation.getByRole("button", { name: "标为未读" })
  const headerMarkRead = conversation.getByRole("button", { name: "标为已读" })

  // Manually marking the open thread unread from its header keeps it unread across polls.
  await headerMarkUnread.click()
  await expect.poll(() => fixture.writes.some((w) => w.path === "/api/threads/created-thread" && w.body.unread === true)).toBe(true)
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(1)
  await expect(headerMarkRead.locator('[data-slot="header-unread-dot"]')).toHaveCount(1)
  await expect.poll(() => page.title()).toBe("(1) Cybion")
  await expect(headerMarkRead).toBeVisible()
  await expect(sidebar.getByRole("button", { name: "标为已读" })).toBeVisible()

  // Manually marking it read from the header clears the badge again.
  await headerMarkRead.click()
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(0)
  await expect.poll(() => page.title()).toBe("Cybion")

  // Marking the currently open thread unread from the sidebar Thread List also keeps it unread
  // instead of letting the open conversation auto-mark it back to read.
  await sidebar.getByRole("button", { name: "标为未读" }).click()
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(1)
  await expect.poll(() => page.title()).toBe("(1) Cybion")
  await expect(headerMarkRead).toBeVisible()
  await page.waitForTimeout(1800)
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(1)
  await expect.poll(() => page.title()).toBe("(1) Cybion")

  // Leaving and reopening the manually-unread thread automatically marks it read again.
  await page.goto("/#/manuals")
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(1)
  await page.goto("/#/threads/created-thread")
  await expect(page.locator('.ux-sidebar__logo svg [data-slot="unread-dot"]')).toHaveCount(0)
  await expect.poll(() => page.title()).toBe("Cybion")
  expect(fixture.unexpected).toEqual([])
})
