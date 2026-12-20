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
    norm_configured: true,
    ready,
    updated_at: 1,
  }
  const dispatched: unknown[] = []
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
        threads: [
          {
            id: "th-2",
            title: "终极机器 · 磁盘检查",
            status: "idle",
            display_status: "blocked",
            blocked: true,
            running_summary: null,
            latest_preview: "需要确认是否清理 /var/cache 释放 12GB 空间",
            updated_at: 200,
          },
          {
            id: "th-1",
            title: "发布 v0.9.17 检查",
            status: "running",
            display_status: "running",
            blocked: false,
            running_summary: "inference",
            latest_preview: "正在运行端到端验证与编译检查",
            updated_at: 300,
          },
          {
            id: "th-3",
            title: "语音总控台设计评审",
            status: "idle",
            display_status: "idle",
            blocked: false,
            running_summary: null,
            latest_preview: "已完成全局常驻控制室设计定稿",
            updated_at: 100,
          },
        ],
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
  await page.route("**/api/voice/utterance", (route) =>
    route.fulfill({
      json: {
        transcript: "继续推进发布",
        audio_ref: null,
        media_type: null,
        decision: {
          action: "append_input",
          thread_id: "th-1",
          title: null,
          prompt: "继续推进发布",
          reply: "收到，将在三秒后发给发布检查线程。",
          confirm_required: false,
          ambient_reason: null,
        },
        sentences: ["收到，将在三秒后发给发布检查线程。"],
        dispatched: false,
        dispatched_thread_id: null,
        target_thread_title: "发布 v0.9.17 检查",
      },
    }),
  )
  await page.route("**/api/voice/dispatch", (route) => {
    dispatched.push(route.request().postDataJSON())
    return route.fulfill({
      json: { ok: true, action: "append_input", thread_id: "th-1", title: "发布 v0.9.17 检查" },
    })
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
  return { dispatched, modelQueries, savedPayloads, getMasterResetCount: () => masterResetCount }
}

test("desktop control room renders two-column layout, undo window, and ambient collapse", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const { dispatched } = await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await expect(page.locator('[data-slot="voice-level-meter"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-thread-board"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-ambient-bar"]')).toContainText("已静默忽略 1 条环境语音")

  await page.getByPlaceholder("不方便开口？直接输入一句话并回车…").fill("继续推进发布")
  await page.getByRole("button", { name: "发送" }).click()
  const pendingBar = page.locator('[data-slot="voice-pending-bar"]')
  await expect(pendingBar).toBeVisible()
  await expect(pendingBar).toContainText("发布 v0.9.17 检查")

  await pendingBar.getByRole("button", { name: "撤销" }).click()
  await expect(pendingBar).toBeHidden()
  expect(dispatched.length).toBe(0)
})

test("settings dialog uses filtered searchable TTS picker, reasoning effort select, and auto-selects matching voice", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const { modelQueries, savedPayloads } = await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await page.getByRole("button", { name: /语音配置/ }).click()
  const dialog = page.getByRole("dialog", { name: "语音配置" })
  await expect(dialog).toBeVisible()

  await expect.poll(() => modelQueries).toEqual(expect.arrayContaining(["sst", "tts", "chat"]))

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

  await dialog.getByRole("button", { name: "保存并启用" }).click()
  await expect(dialog).toBeHidden()
  expect(savedPayloads.at(-1)).toMatchObject({
    tts_model: "eleven_v3",
    tts_voice: "rachel",
    router_reasoning_effort: "low",
  })
})

test("mobile layout renders blind-ops view and opens monitor drawer", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await expect(page.locator('[data-slot="voice-level-meter"]')).toBeVisible()

  await page.getByRole("button", { name: /线程板/ }).click()
  const dialog = page.getByRole("dialog")
  await expect(dialog).toBeVisible()
  await expect(dialog).toContainText("终极机器 · 磁盘检查")
})

test("global Voice Desk replaces hosted header pill, opens modal, persists across page navigation, and supports /voice redirect", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubWorkspace(page, { language: "zh", theme: "light" })
  const { savedPayloads } = await stubVoiceApi(page, true)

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

  // Enable always-on background persistence
  const alwaysOnToggle = modal.locator('[data-slot="voice-always-on-toggle"]')
  await alwaysOnToggle.click()
  await expect(alwaysOnToggle).toHaveAttribute("aria-pressed", "true")

  // Switch to inline settings tab (no nested dialog) and update reasoning effort
  await modal.locator('[data-slot="voice-tab-settings"]').click()
  await expect(modal.locator('[data-slot="voice-settings-panel"]')).toBeVisible()
  await modal.locator("#voice-effort-select").click()
  await page.getByRole("option", { name: /medium/ }).click()
  await modal.getByRole("button", { name: "保存并启用" }).click()
  await expect(modal.locator('[data-slot="voice-desk"]')).toBeVisible()
  expect(savedPayloads.at(-1)).toMatchObject({ router_reasoning_effort: "medium" })

  // Send a quick command inside the modal so timeline has state
  await modal.getByPlaceholder("不方便开口？直接输入一句话并回车…").fill("继续推进发布")
  await modal.getByRole("button", { name: "发送" }).click()
  await expect(modal.locator('[data-slot="voice-pending-bar"]')).toBeVisible()
  await modal.locator('[data-slot="voice-pending-bar"]').getByRole("button", { name: "撤销" }).click()

  // Close modal and navigate across multiple pages; runtime stays alive without remounting
  await page.keyboard.press("Escape")
  await expect(modal).toBeHidden()
  await expect(headerTrigger).toBeVisible()

  await page.goto("/#/notes")
  await expect(headerTrigger).toBeVisible()
  await page.goto("/#/configuration")
  await expect(headerTrigger).toBeVisible()

  // Reopen modal from another route: previous spoken timeline is still intact
  await headerTrigger.click()
  await expect(modal).toBeVisible()
  await expect(modal).toContainText("收到，将在三秒后发给发布检查线程。")
  await expect(modal.locator('[data-slot="voice-always-on-toggle"]')).toHaveAttribute("aria-pressed", "true")

  // Legacy #/voice URL redirects to /threads and opens the global modal
  await page.keyboard.press("Escape")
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

test("global Voice Desk streams Voice Master Thread turns, resets session, and exposes local backchannel filler cache toggle", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubWorkspace(page, { language: "zh", theme: "light" })
  const { getMasterResetCount } = await stubVoiceApi(page, true)

  await page.route("**/api/voice/utterance", (route) =>
    route.fulfill({
      json: {
        transcript: "帮我检查生产状态",
        audio_ref: null,
        media_type: null,
        decision: {
          action: "master_thread",
          thread_id: "th-master-1",
          title: "语音总控",
          prompt: "帮我检查生产状态",
          reply: "",
          confirm_required: false,
          ambient_reason: null,
        },
        sentences: [],
        dispatched: true,
        dispatched_thread_id: "th-master-1",
        target_thread_title: "语音总控",
        master_thread_id: "th-master-1",
        turn_record_idx: 101,
        streaming: true,
      },
    }),
  )

  const sseBody = [
    'event: ready\ndata: {"connected":true,"ts":1}\n\n',
    'event: master_sentence\ndata: {"id":"ms-1","event_type":"master_sentence","priority":"P1","thread_id":"th-master-1","thread_title":"语音总控","turn_id":"101","blocked":false,"summary":"正在帮你查看生产状态。","sentences":["正在帮你查看生产状态。"],"created_at":2}\n\n',
    'event: master_sentence\ndata: {"id":"ms-2","event_type":"master_sentence","priority":"P1","thread_id":"th-master-1","thread_title":"语音总控","turn_id":"101","blocked":false,"summary":"目前全部节点运行正常。","sentences":["目前全部节点运行正常。"],"created_at":3}\n\n',
    'event: master_done\ndata: {"id":"md-1","event_type":"master_done","priority":"P1","thread_id":"th-master-1","thread_title":"语音总控","turn_id":"101","blocked":false,"summary":"正在帮你查看生产状态。目前全部节点运行正常。","sentences":[],"created_at":4}\n\n',
  ].join("")
  let sentStream = false
  await page.route("**/api/voice/events", (route) => {
    const body = sentStream ? 'event: ready\ndata: {"connected":true,"ts":1}\n\n' : sseBody
    sentStream = true
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body,
    })
  })

  await page.goto("/#/threads")
  await page.locator('[data-slot="voice-header-trigger"]').click()
  const modal = page.locator('[data-slot="voice-desk-modal"]')
  await expect(modal).toBeVisible()

  const masterBar = modal.locator('[data-slot="voice-master-thread-bar"]')
  await expect(masterBar).toBeVisible()
  await expect(masterBar).toContainText("语音总控")

  // Submit a silent command and verify streaming sentences populate the master thread bubble
  await modal.getByPlaceholder("不方便开口？直接输入一句话并回车…").fill("帮我检查生产状态")
  await modal.getByRole("button", { name: "发送" }).click()
  await expect(modal).toContainText("正在帮你查看生产状态。")
  await expect(modal).toContainText("目前全部节点运行正常。")

  // Reset master thread starts a fresh session
  await modal.locator('[data-slot="voice-master-reset"]').click()
  await expect.poll(() => getMasterResetCount()).toBe(1)

  // Settings tab exposes local backchannel fillers toggle and cache status
  await modal.locator('[data-slot="voice-tab-settings"]').click()
  const fillersCard = modal.locator('[data-slot="voice-fillers-setting"]')
  await expect(fillersCard).toBeVisible()
  const fillersToggle = modal.locator('[data-slot="voice-fillers-toggle"]')
  await expect(fillersToggle).toHaveAttribute("aria-pressed", "true")
  await fillersToggle.click()
  await expect(fillersToggle).toHaveAttribute("aria-pressed", "false")
  await expect(fillersCard).toContainText("已关闭")
})
