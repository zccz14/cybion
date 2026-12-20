import { expect, test, type Page } from "@playwright/test"
import { stubWorkspace } from "./workspace-fixture"

const SILENT_WAV = Buffer.from("UklGRiQAAABXQVZFZm10IBAAAAABAAEARKwAAIhYAQACABAAZGF0YQAAAAA=", "base64")

async function stubVoiceApi(page: Page, ready = true) {
  let settings = {
    stt_model: ready ? "qwen-audio-3.0-asr-flash" : "",
    effective_stt_model: ready ? "qwen-audio-3.0-asr-flash" : "",
    tts_model: ready ? "qwen3-tts-flash" : "",
    tts_voice: ready ? "Cherry" : "",
    router_model: "gpt-5.4-mini",
    effective_router_model: "gpt-5.4-mini",
    router_reasoning_effort: "none",
    presence_mode: "solo",
    wake_words: ["Cybion", "赛比翁"],
    input_mode: "vad",
    master_thread_id: ready ? "th-master-1" : null,
    filler_decision_model: "gemini-decision-1",
    norm_configured: true,
    ready,
    updated_at: 1,
  }
  const modelQueries: string[] = []
  const savedPayloads: unknown[] = []

  let masterThread = ready
    ? {
        id: "th-master-1",
        title: "语音总控",
        status: "idle",
        display_status: "idle",
        blocked: false,
        running_summary: null,
        latest_preview: "你好，我是语音总控主线程。",
        updated_at: 400,
      }
    : null
  let masterResetCount = 0

  await page.route("**/api/voice/master/reset", (route) => {
    masterResetCount += 1
    masterThread = {
      id: `th-master-${masterResetCount + 1}`,
      title: "语音总控",
      status: "idle",
      display_status: "idle",
      blocked: false,
      running_summary: null,
      latest_preview: "",
      updated_at: 500 + masterResetCount,
    }
    settings = { ...settings, master_thread_id: masterThread.id }
    return route.fulfill({ json: { master_thread: masterThread, settings } })
  })

  await page.route("**/api/voice/state", (route) =>
    route.fulfill({
      json: {
        settings,
        master_thread: masterThread,
      },
    }),
  )
  await page.route("**/api/voice/settings", async (route) => {
    const body = route.request().postDataJSON() as Partial<typeof settings>
    savedPayloads.push(body)
    settings = {
      ...settings,
      ...body,
      effective_stt_model: body.stt_model ?? settings.effective_stt_model,
      router_reasoning_effort: body.router_reasoning_effort ?? settings.router_reasoning_effort,
      ready: Boolean(
        (body.stt_model ?? settings.effective_stt_model) &&
          (body.tts_model ?? settings.tts_model) &&
          (body.tts_voice ?? settings.tts_voice),
      ),
    }
    return route.fulfill({ json: settings })
  })
  await page.route("**/api/voice/interrupt", (route) =>
    route.fulfill({ json: { ok: true, cancelled: true, master_thread_id: settings.master_thread_id } }),
  )
  await page.route("**/api/voice/speak", (route) =>
    route.fulfill({ status: 200, contentType: "audio/wav", body: SILENT_WAV }),
  )
  await page.route("**/api/integrations/upstreams/models**", (route) => {
    const url = new URL(route.request().url())
    const kind = url.searchParams.get("kind") ?? ""
    modelQueries.push(kind)
    const models =
      kind === "tts"
        ? ["cosyvoice-v3.5-flash", "deepseek-tts", "eleven_v3", "qwen3-tts-flash"]
        : kind === "sst"
          ? ["gpt-4o-transcribe", "qwen-audio-3.0-asr-flash", "scribe_v2"]
          : kind === "decision"
            ? ["gemini-decision-1", "gpt-6-luna-decision", "jev-1.14"]
            : ["claude-sonnet-4-6", "gpt-5.4", "gpt-5.4-mini"]
    return route.fulfill({
      json: { upstreams: [{ name: "norm.ntnl.io", models, error: null }] },
    })
  })
  await page.route("**/api/voice/voices**", (route) => {
    const url = new URL(route.request().url())
    const model = url.searchParams.get("model") ?? ""
    const voices =
      model === "eleven_v3"
        ? [
            { id: "rachel", name: "Rachel", note: "calm narration" },
            { id: "adam", name: "Adam", note: "deep broadcast" },
          ]
        : [
            { id: "Cherry", name: "Cherry", note: "温柔女声" },
            { id: "Ethan", name: "Ethan", note: "沉稳男声" },
          ]
    return route.fulfill({
      json: { model, voices },
    })
  })
  return { modelQueries, savedPayloads, getMasterResetCount: () => masterResetCount }
}

test("minimalist walkie-talkie renders single-column controls without chat log, text input, or focus thread board", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await expect(page.locator('[data-slot="voice-level-meter"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-mic-toggle"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-master-thread-bar"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-master-open"]')).toBeVisible()

  // Legacy focus thread board, ambient bar, undo bar, and quick text input must be completely absent
  await expect(page.locator('[data-slot="voice-thread-board"]')).toHaveCount(0)
  await expect(page.locator('[data-slot="voice-ambient-bar"]')).toHaveCount(0)
  await expect(page.locator('[data-slot="voice-pending-bar"]')).toHaveCount(0)
  await expect(page.locator('[data-slot="voice-desk"] input[type="text"], [data-slot="voice-desk"] textarea')).toHaveCount(0)
})

test("settings dialog uses filtered searchable TTS picker, reasoning effort select, and auto-selects matching voice", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const { modelQueries, savedPayloads } = await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await page.getByRole("button", { name: /语音配置/ }).click()
  const dialog = page.getByRole("dialog", { name: "语音配置" })
  await expect(dialog).toBeVisible()

  await expect.poll(() => modelQueries).toEqual(expect.arrayContaining(["sst", "tts", "chat", "decision"]))

  const ttsTrigger = dialog.locator("#voice-tts-select")
  await ttsTrigger.click()
  const listbox = page.getByRole("listbox", { name: "语音合成模型（TTS）" })
  await expect(listbox).toBeVisible()
  await expect(listbox).toContainText("qwen3-tts-flash")
  await expect(listbox).toContainText("eleven_v3")
  await expect(listbox).not.toContainText("gpt-5.4")
  await expect(listbox).not.toContainText("scribe_v2")

  const searchInput = page.getByPlaceholder("搜索或输入模型…")
  await searchInput.fill("eleven")
  await expect(listbox.locator('[data-slot="voice-select-option"]')).toHaveCount(1)
  await listbox.getByRole("option", { name: /eleven_v3/ }).click()

  await expect(dialog.locator("#voice-voice-select")).toContainText("Rachel")

  // Verify default reasoning effort is none and can be updated
  const effortTrigger = dialog.locator("#voice-effort-select")
  await expect(effortTrigger).toContainText("none")
  await effortTrigger.click()
  await page.getByRole("option", { name: /low/ }).click()

  // Verify filler decision model defaults to gemini-decision-1 and can be switched
  const decisionTrigger = dialog.locator("#voice-filler-decision-select")
  await expect(decisionTrigger).toContainText("gemini-decision-1")
  await decisionTrigger.click()
  const decisionListbox = page.getByRole("listbox", { name: "垫音决策模型" })
  await expect(decisionListbox).toContainText("jev-1.14")
  await decisionListbox.getByRole("option", { name: /jev-1\.14/ }).click()

  await dialog.getByRole("button", { name: "保存并启用" }).click()
  await expect(dialog).toBeHidden()
  expect(savedPayloads.at(-1)).toMatchObject({
    tts_model: "eleven_v3",
    tts_voice: "rachel",
    router_reasoning_effort: "low",
    filler_decision_model: "jev-1.14",
  })
})

test("global Voice Desk replaces hosted header pill, opens modal, persists across page navigation, and jumps cleanly to master thread", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubWorkspace(page, { language: "zh", theme: "light" })
  const { savedPayloads, getMasterResetCount } = await stubVoiceApi(page, true)

  let sseRequests = 0
  await page.route("**/api/voice/events", (route) => {
    sseRequests += 1
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": ok\n\n",
    })
  })

  await page.goto("/#/threads")

  // Header shows Voice Desk trigger instead of the static Hosted pill, and sidebar has no /voice link
  const headerTrigger = page.locator('[data-slot="voice-header-trigger"]')
  await expect(headerTrigger).toBeVisible()
  await expect(headerTrigger).toContainText("语音总控")
  await expect(page.getByText("托管工作区")).toHaveCount(0)
  await expect(page.locator('a[href="#/voice"]')).toHaveCount(0)
  // Idle economy invariant: before opening modal or enabling always-on, SSE is not opened
  expect(sseRequests).toBe(0)

  // Open global modal from header
  await headerTrigger.click()
  const modal = page.locator('[data-slot="voice-desk-modal"]')
  await expect(modal).toBeVisible()
  await expect(modal.locator('[data-slot="voice-master-thread-bar"]')).toContainText("语音总控")
  await expect(modal.locator("input, textarea")).toHaveCount(0)

  // Enable always-on background persistence
  const alwaysOnToggle = modal.locator('[data-slot="voice-always-on-toggle"]')
  await alwaysOnToggle.click()
  await expect(alwaysOnToggle).toHaveAttribute("aria-pressed", "true")

  // Switch to inline settings tab (no nested dialog), update reasoning effort, and verify backchannel filler toggle
  await modal.locator('[data-slot="voice-tab-settings"]').click()
  await expect(modal.locator('[data-slot="voice-settings-panel"]')).toBeVisible()
  const fillersCard = modal.locator('[data-slot="voice-fillers-setting"]')
  await expect(fillersCard).toBeVisible()
  const fillersToggle = modal.locator('[data-slot="voice-fillers-toggle"]')
  await expect(fillersToggle).toHaveAttribute("aria-pressed", "true")
  await fillersToggle.click()
  await expect(fillersToggle).toHaveAttribute("aria-pressed", "false")
  await expect(fillersCard).toContainText("已关闭")

  await modal.locator("#voice-effort-select").click()
  await page.getByRole("option", { name: /medium/ }).click()
  await modal.getByRole("button", { name: "保存并启用" }).click()
  await expect(modal.locator('[data-slot="voice-desk"]')).toBeVisible()
  expect(savedPayloads.at(-1)).toMatchObject({ router_reasoning_effort: "medium" })

  // Reset master thread starts a fresh session
  await modal.locator('[data-slot="voice-master-reset"]').click()
  await expect.poll(() => getMasterResetCount()).toBe(1)

  // Close modal and navigate across multiple pages; always-on state persists without remounting
  await page.keyboard.press("Escape")
  await expect(modal).toBeHidden()
  await page.goto("/#/notes")
  await expect(headerTrigger).toBeVisible()
  await page.goto("/#/configuration")
  await expect(headerTrigger).toBeVisible()

  await headerTrigger.click()
  await expect(modal).toBeVisible()
  await expect(modal.locator('[data-slot="voice-always-on-toggle"]')).toHaveAttribute("aria-pressed", "true")

  // Clicking "进入主线程" navigates to the master thread and closes the modal automatically
  await modal.locator('[data-slot="voice-master-open"]').click()
  await expect(modal).toBeHidden()
  await expect(page).toHaveURL(/#\/threads\/th-master-2$/)

  // Legacy #/voice URL redirects to /threads and opens the global modal
  await page.goto("/#/voice")
  await expect(page).toHaveURL(/#\/threads$/)
  await expect(modal).toBeVisible()
})

test("global Voice Desk modal stays inside viewport with clickable close button on desktop and mobile", async ({ page }) => {
  for (const [vp, ready] of [
    [{ width: 1280, height: 720 }, false],
    [{ width: 390, height: 844 }, true],
    [{ width: 375, height: 667 }, true],
  ] as const) {
    await page.unrouteAll({ behavior: "ignoreErrors" })
    await page.goto("about:blank")
    await page.setViewportSize(vp)
    await stubWorkspace(page, { language: "zh", theme: "dark" })
    await stubVoiceApi(page, ready)
    await page.route("**/api/voice/events", (route) =>
      route.fulfill({ status: 200, contentType: "text/event-stream", body: ": ok\n\n" }),
    )

    await page.goto("/#/threads")
    await page.locator('[data-slot="voice-header-trigger"]').click()
    const modal = page.locator('[data-slot="voice-desk-modal"]')
    await expect(modal).toBeVisible()
    if (!ready) {
      await expect(page.locator('[data-slot="voice-setup-card"]')).toBeVisible()
    } else {
      await expect(modal.locator('[data-slot="voice-level-meter"]')).toBeVisible()
      await expect(modal.locator('[data-slot="voice-master-thread-bar"]')).toBeVisible()
    }

    const modalBox = await modal.boundingBox()
    expect(modalBox).not.toBeNull()
    expect(modalBox!.x).toBeGreaterThanOrEqual(0)
    expect(modalBox!.y).toBeGreaterThanOrEqual(0)
    expect(modalBox!.x + modalBox!.width).toBeLessThanOrEqual(vp.width + 1)
    expect(modalBox!.y + modalBox!.height).toBeLessThanOrEqual(vp.height + 1)

    const closeBtn = modal.locator('[data-slot="dialog-close"]')
    await expect(closeBtn).toBeVisible()
    const closeBox = await closeBtn.boundingBox()
    expect(closeBox).not.toBeNull()
    expect(closeBox!.y).toBeGreaterThanOrEqual(0)
    expect(closeBox!.x + closeBox!.width).toBeLessThanOrEqual(vp.width + 1)

    const metrics = await page.evaluate(() => ({
      htmlScrollH: document.documentElement.scrollHeight,
      htmlClientH: document.documentElement.clientHeight,
      windowScrollY: window.scrollY,
    }))
    expect(metrics.htmlScrollH).toBe(metrics.htmlClientH)
    expect(metrics.windowScrollY).toBe(0)

    await closeBtn.click()
    await expect(modal).toBeHidden()
  }
})

test("Voice Settings 2-column grid truncates long voice names without overlapping adjacent columns", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubWorkspace(page, { language: "zh", theme: "dark" })
  await stubVoiceApi(page, true)
  await page.route("**/api/voice/events", (route) =>
    route.fulfill({ status: 200, contentType: "text/event-stream", body: ": ok\n\n" }),
  )
  await page.route("**/api/voice/voices**", (route) =>
    route.fulfill({
      json: {
        model: "qwen3-tts-flash",
        voices: [
          {
            id: "Cherry",
            name: "Xiaoyi - Chinese (Mainland)",
            note: "zh-CN · Female · Natural Conversational Expressive",
          },
        ],
      },
    }),
  )

  await page.goto("/#/threads")
  await page.locator('[data-slot="voice-header-trigger"]').click()
  const modal = page.locator('[data-slot="voice-desk-modal"]')
  await expect(modal).toBeVisible()
  await modal.locator('[data-slot="voice-tab-settings"]').click()
  await expect(modal.locator('[data-slot="voice-settings-panel"]')).toBeVisible()
  await expect(modal.locator("#voice-voice-select")).toContainText("Xiaoyi - Chinese (Mainland)")

  const modalBox = (await modal.boundingBox())!
  const voiceBox = (await modal.locator("#voice-voice-select").boundingBox())!
  const routerBox = (await modal.locator("#voice-router-select").boundingBox())!
  const testVoiceBtn = modal.getByRole("button", { name: "试听音色" })
  const testVoiceBox = (await testVoiceBtn.boundingBox())!
  const routerLabelBox = (await modal.locator('label[for="voice-router-select"]').boundingBox())!

  // Left column controls must never overlap the right column or overflow the modal
  expect(voiceBox.x + voiceBox.width).toBeLessThanOrEqual(routerBox.x - 4)
  expect(testVoiceBox.x + testVoiceBox.width).toBeLessThanOrEqual(routerLabelBox.x - 4)
  expect(routerBox.x + routerBox.width).toBeLessThanOrEqual(modalBox.x + modalBox.width)
})
