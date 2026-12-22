import { expect, test, type Page } from "@playwright/test"
import { stubWorkspace } from "./workspace-fixture"

const SILENT_WAV = Buffer.from("UklGRiQAAABXQVZFZm10IBAAAAABAAEARKwAAIhYAQACABAAZGF0YQAAAAA=", "base64")

async function stubVoiceApi(page: Page, ready = true) {
  let settings = {
    effective_stt_model: ready ? "qwen-audio-3.0-asr-flash" : "",
    tts_model: ready ? "qwen3-tts-flash" : "",
    tts_voice: ready ? "Cherry" : "",
    effective_router_model: "gpt-5.4-mini",
    router_reasoning_effort: "none",
    presence_mode: "solo",
    wake_words: ["Cybion", "赛比翁"],
    master_thread_id: ready ? "th-master-1" : null,
    norm_configured: true,
    ready,
    updated_at: 1,
  }
  const modelQueries: string[] = []
  const savedPayloads: unknown[] = []
  let speakRequests = 0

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
      ready: Boolean(
        settings.effective_stt_model &&
          (body.tts_model ?? settings.tts_model) &&
          (body.tts_voice ?? settings.tts_voice),
      ),
    }
    return route.fulfill({ json: settings })
  })
  await page.route("**/api/voice/interrupt", (route) =>
    route.fulfill({ json: { ok: true, cancelled: true, master_thread_id: settings.master_thread_id } }),
  )
  await page.route("**/api/voice/speak", (route) => {
    speakRequests += 1
    return route.fulfill({ status: 200, contentType: "audio/wav", body: SILENT_WAV })
  })
  await page.route("**/api/integrations/upstreams/models**", (route) => {
    const url = new URL(route.request().url())
    const kind = url.searchParams.get("kind") ?? ""
    modelQueries.push(kind)
    const models =
      kind === "tts"
        ? ["cosyvoice-v3.5-flash", "deepseek-tts", "eleven_v3", "qwen3-tts-flash"]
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
  return {
    modelQueries,
    savedPayloads,
    getMasterResetCount: () => masterResetCount,
    getSpeakRequests: () => speakRequests,
  }
}

test("simplified Voice Desk renders 2 symmetric mic & speaker keys without separate call button, PTT toggle, chat log, or text input", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await expect(page.locator('[data-slot="voice-level-meter"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-mic-toggle"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-master-thread-bar"]')).toBeVisible()
  await expect(page.locator('[data-slot="voice-master-open"]')).toBeVisible()

  // Separate mute-mic button, call/hang-up button, PTT switch, and legacy boards must be absent
  await expect(page.locator('[data-slot="voice-mute-toggle"]')).toHaveCount(0)
  await expect(page.getByRole("button", { name: /接通通话|挂断通话/ })).toHaveCount(0)
  await expect(page.getByRole("button", { name: "按住对讲" })).toHaveCount(0)
  await expect(page.locator('[data-slot="voice-thread-board"]')).toHaveCount(0)
  await expect(page.locator('[data-slot="voice-desk"] input[type="text"], [data-slot="voice-desk"] textarea')).toHaveCount(0)

  // Both mic and speaker default to off on fresh page entry and require manual activation
  const micBtn = page.locator('[data-slot="voice-mic-toggle"]')
  const speakerBtn = page.locator('[data-slot="voice-output-mute-toggle"]')
  await expect(micBtn).toHaveAttribute("aria-pressed", "false")
  await expect(micBtn).toHaveAttribute("data-state", "off")
  await expect(speakerBtn).toHaveAttribute("aria-pressed", "false")
  await expect(speakerBtn).toHaveAttribute("data-state", "off")
  await expect(page.locator('[data-slot="voice-output-muted-badge"]')).toBeVisible()

  // Toggle speaker on via button, verify reload resets back to off, and verify shortcut S toggles on/off
  await speakerBtn.click()
  await expect(speakerBtn).toHaveAttribute("aria-pressed", "true")
  await expect(speakerBtn).toHaveAttribute("data-state", "on")
  await expect(page.locator('[data-slot="voice-output-muted-badge"]')).toHaveCount(0)

  await page.reload()
  await expect(page.locator('[data-slot="voice-mic-toggle"]')).toHaveAttribute("aria-pressed", "false")
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("aria-pressed", "false")
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("data-state", "off")
  await page.keyboard.press("s")
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("aria-pressed", "true")
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("data-state", "on")
  await page.keyboard.press("s")
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("aria-pressed", "false")
  await expect(page.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("data-state", "off")
})

test("settings dialog shows voice preset summary, filtered searchable TTS/decision pickers, and auto-selects matching voice", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const { modelQueries, savedPayloads } = await stubVoiceApi(page, true)
  await page.goto("/e2e/voice-desk.html")

  await page.getByRole("button", { name: /语音配置/ }).click()
  const dialog = page.getByRole("dialog", { name: "语音配置" })
  await expect(dialog).toBeVisible()

  // Only the tts catalog is fetched (STT and chat live in the built-in voice preset; cloud decision models are removed)
  await expect.poll(() => modelQueries).toEqual(["tts"])
  expect(modelQueries).not.toContain("decision")
  expect(modelQueries).not.toContain("stt")
  expect(modelQueries).not.toContain("chat")

  // Voice preset summary card shows effective model, effort, STT, and direct link to /presets?edit=voice
  const presetCard = dialog.locator('[data-slot="voice-preset-summary"]')
  await expect(presetCard).toBeVisible()
  await expect(presetCard).toContainText("gpt-5.4-mini")
  await expect(presetCard).toContainText("none")
  await expect(presetCard).toContainText("qwen-audio-3.0-asr-flash")
  await expect(presetCard.locator('[data-slot="voice-preset-edit-link"]')).toHaveAttribute("href", "#/presets?edit=voice")

  const ttsTrigger = dialog.locator("#voice-tts-select")
  await ttsTrigger.click()
  const listbox = page.getByRole("listbox", { name: "语音合成模型（TTS）" })
  await expect(listbox).toBeVisible()
  await expect(listbox).toContainText("qwen3-tts-flash")
  await expect(listbox).toContainText("eleven_v3")
  await expect(listbox).not.toContainText("gpt-5.4")

  const searchInput = page.getByPlaceholder("搜索或输入模型…")
  await searchInput.fill("eleven")
  await expect(listbox.locator('[data-slot="voice-select-option"]')).toHaveCount(1)
  await listbox.getByRole("option", { name: /eleven_v3/ }).click()

  await expect(dialog.locator("#voice-voice-select")).toContainText("Rachel")

  // Cloud filler decision selector is removed in favor of sub-20ms local Web Audio cues
  await expect(dialog.locator("#voice-filler-decision-select")).toHaveCount(0)

  await dialog.getByRole("button", { name: "保存并启用" }).click()
  await expect(dialog).toBeHidden()
  const payload = savedPayloads.at(-1) as Record<string, unknown>
  expect(payload).toMatchObject({
    tts_model: "eleven_v3",
    tts_voice: "rachel",
  })
  expect(payload).not.toHaveProperty("filler_decision_model")
  expect(payload).not.toHaveProperty("stt_model")
  expect(payload).not.toHaveProperty("router_model")
  expect(payload).not.toHaveProperty("router_reasoning_effort")
  expect(payload).not.toHaveProperty("input_mode")
})

test("global Voice Desk starts with mic and speaker off by default, supports one-click header toggles, keeps state across SPA routes, and jumps cleanly to master thread", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubWorkspace(page, { language: "zh", theme: "light" })
  const { savedPayloads, getMasterResetCount, getSpeakRequests } = await stubVoiceApi(page, true)

  let sseRequests = 0
  await page.route("**/api/voice/events", (route) => {
    sseRequests += 1
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: ": ok\n\n",
    })
  })

  // Stub microphone capture so one-click header mic toggle works deterministically in headless Chromium
  await page.addInitScript(() => {
    const fakeTrack = { stop: () => {}, kind: "audio", enabled: true }
    const fakeStream = { getTracks: () => [fakeTrack], getAudioTracks: () => [fakeTrack] }
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: { getUserMedia: async () => fakeStream },
    })
    class FakeAudioContext {
      state = "running"
      sampleRate = 48000
      currentTime = 0
      destination = {}
      resume() { return Promise.resolve() }
      close() { return Promise.resolve() }
      createMediaStreamSource() { return { connect: () => {}, disconnect: () => {} } }
      createAnalyser() {
        return {
          fftSize: 256,
          frequencyBinCount: 128,
          smoothingTimeConstant: 0.7,
          getByteFrequencyData: (arr: Uint8Array) => arr.fill(0),
          getFloatTimeDomainData: (arr: Float32Array) => arr.fill(0),
          connect: () => {},
          disconnect: () => {},
        }
      }
      createGain() {
        return {
          gain: { value: 1, setValueAtTime: () => {}, linearRampToValueAtTime: () => {}, exponentialRampToValueAtTime: () => {} },
          connect: () => {},
          disconnect: () => {},
        }
      }
      createOscillator() {
        return {
          type: "sine",
          frequency: { value: 440, setValueAtTime: () => {} },
          connect: () => {},
          start: () => {},
          stop: () => {},
          disconnect: () => {},
        }
      }
    }
    ;(window as unknown as { AudioContext: unknown }).AudioContext = FakeAudioContext
    class FakeMediaRecorder {
      state = "inactive"
      static isTypeSupported() { return true }
      start() { this.state = "recording" }
      stop() { this.state = "inactive" }
    }
    ;(window as unknown as { MediaRecorder: unknown }).MediaRecorder = FakeMediaRecorder
  })

  await page.goto("/#/threads")

  // Header shows Voice Desk trigger + one-click Mic & Speaker toggles instead of the static Hosted pill
  // or misleading "语音在线" label, with zero unread badge.
  const headerTrigger = page.locator('[data-slot="voice-header-trigger"]')
  const headerMic = page.locator('[data-slot="voice-header-mic"]')
  const headerSpeaker = page.locator('[data-slot="voice-header-speaker"]')
  await expect(headerTrigger).toBeVisible()
  await expect(headerTrigger).toContainText("语音总控")
  await expect(headerTrigger).not.toContainText("语音在线")
  await expect(headerMic).toHaveAttribute("data-state", "off")
  await expect(headerMic).toHaveAttribute("aria-pressed", "false")
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  await expect(headerSpeaker).toHaveAttribute("aria-pressed", "false")
  await expect(page.locator('[data-slot="voice-header-unread"]')).toHaveCount(0)
  await expect(page.getByText("托管工作区")).toHaveCount(0)
  await expect(page.locator('a[href="#/voice"]')).toHaveCount(0)
  await expect.poll(() => sseRequests).toBeGreaterThanOrEqual(1)
  // Default speaker-off state fires zero background TTS warm-up requests
  await page.waitForTimeout(150)
  expect(getSpeakRequests()).toBe(0)

  // One-click microphone toggle directly in AppHeader starts & stops listening without opening the modal
  await headerMic.click()
  await expect(headerMic).toHaveAttribute("data-state", "on")
  await expect(headerMic).toHaveAttribute("aria-pressed", "true")
  await expect(headerTrigger).toContainText("聆听中")
  await headerMic.click()
  await expect(headerMic).toHaveAttribute("data-state", "off")
  await expect(headerMic).toHaveAttribute("aria-pressed", "false")
  await expect(headerTrigger).toContainText("语音总控")

  // One-click speaker toggle directly in AppHeader turns speaker on and off immediately
  await headerSpeaker.click()
  await expect(headerSpeaker).toHaveAttribute("data-state", "on")
  await expect(headerSpeaker).toHaveAttribute("aria-pressed", "true")
  await headerSpeaker.click()
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  await expect(headerSpeaker).toHaveAttribute("aria-pressed", "false")
  await headerSpeaker.click()
  await expect(headerSpeaker).toHaveAttribute("data-state", "on")
  await expect(headerSpeaker).toHaveAttribute("aria-pressed", "true")

  // Open global modal from header
  await headerTrigger.click()
  const modal = page.locator('[data-slot="voice-desk-modal"]')
  await expect(modal).toBeVisible()
  await expect(modal.locator('[data-slot="voice-master-thread-bar"]')).toContainText("语音总控")
  await expect(modal.locator("input, textarea")).toHaveCount(0)
  await expect(modal.locator('[data-slot="voice-output-mute-toggle"]')).toHaveAttribute("data-state", "on")

  // Mute speaker inside modal and verify header speaker reflects off state and no further TTS requests fire
  await modal.locator('[data-slot="voice-output-mute-toggle"]').click()
  await expect(modal.locator('[data-slot="voice-output-muted-badge"]')).toBeVisible()
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  const speakCountAfterMute = getSpeakRequests()
  await page.waitForTimeout(150)
  expect(getSpeakRequests()).toBe(speakCountAfterMute)

  // No redundant always-on toggle — Voice Desk is always online by default
  await expect(modal.locator('[data-slot="voice-always-on-toggle"]')).toHaveCount(0)

  // Switch to inline settings tab, verify voice preset card & backchannel filler toggle, save wake words
  await modal.locator('[data-slot="voice-tab-settings"]').click()
  await expect(modal.locator('[data-slot="voice-settings-panel"]')).toBeVisible()
  await expect(modal.locator('[data-slot="voice-preset-summary"]')).toBeVisible()
  const fillersCard = modal.locator('[data-slot="voice-fillers-setting"]')
  await expect(fillersCard).toBeVisible()
  const fillersToggle = modal.locator('[data-slot="voice-fillers-toggle"]')
  await expect(fillersToggle).toHaveAttribute("aria-pressed", "true")
  await fillersToggle.click()
  await expect(fillersToggle).toHaveAttribute("aria-pressed", "false")
  await expect(fillersCard).toContainText("已关闭")

  await modal.locator("#voice-wake-words").fill("Cybion, 助手")
  await modal.getByRole("button", { name: "保存并启用" }).click()
  await expect(modal.locator('[data-slot="voice-desk"]')).toBeVisible()
  expect(savedPayloads.at(-1)).toMatchObject({ wake_words: ["Cybion", "助手"] })

  // Reset master thread starts a fresh session
  await modal.locator('[data-slot="voice-master-reset"]').click()
  await expect.poll(() => getMasterResetCount()).toBe(1)

  // Close modal and navigate across multiple pages; Voice Desk runtime persists without remounting
  await page.keyboard.press("Escape")
  await expect(modal).toBeHidden()
  await page.goto("/#/notes")
  await expect(headerTrigger).toBeVisible()
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  await page.goto("/#/configuration")
  await expect(headerTrigger).toBeVisible()
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")

  await headerTrigger.click()
  await expect(modal).toBeVisible()
  await expect(modal.locator('[data-slot="voice-output-muted-badge"]')).toBeVisible()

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
    const trigger = page.locator('[data-slot="voice-header-trigger"]')
    if (!ready) {
      await expect(trigger).toContainText("配置语音")
    }
    await trigger.click()
    const modal = page.locator('[data-slot="voice-desk-modal"]')
    await expect(modal).toBeVisible()
    if (!ready) {
      await expect(modal.locator('[data-slot="voice-settings-panel"]')).toBeVisible()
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

test("Voice Settings 2-column grid truncates long TTS & voice names without overlapping adjacent columns", async ({ page }) => {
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
  // Wait for the modal width transition (27rem -> 34rem, 200ms) to finish before measuring boxes.
  await expect.poll(async () => (await modal.boundingBox())?.width ?? 0).toBeGreaterThanOrEqual(543)

  const modalBox = (await modal.boundingBox())!
  const ttsBox = (await modal.locator("#voice-tts-select").boundingBox())!
  const voiceBox = (await modal.locator("#voice-voice-select").boundingBox())!
  const testVoiceBtn = modal.getByRole("button", { name: "试听音色" })
  const testVoiceBox = (await testVoiceBtn.boundingBox())!

  // Left TTS column and right Voice column must stay strictly separated and inside modal
  expect(ttsBox.x + ttsBox.width).toBeLessThanOrEqual(voiceBox.x - 4)
  expect(voiceBox.x + voiceBox.width).toBeLessThanOrEqual(modalBox.x + modalBox.width)
  expect(testVoiceBox.x + testVoiceBox.width).toBeLessThanOrEqual(modalBox.x + modalBox.width)
})


test("header speaker stays silent by default until manually turned on, then highlights while broadcasting SSE briefing", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await stubWorkspace(page, { language: "zh", theme: "light" })
  const { getSpeakRequests } = await stubVoiceApi(page, true)

  // Mock AudioContext decodeAudioData + BufferSource so playback stays active long enough to observe speaking highlight
  await page.addInitScript(() => {
    class PlayingAudioContext {
      state = "running"
      sampleRate = 48000
      currentTime = 0
      destination = {}
      resume() { return Promise.resolve() }
      close() { return Promise.resolve() }
      decodeAudioData() {
        return Promise.resolve({ duration: 1.5, numberOfChannels: 1, sampleRate: 16000, length: 24000 })
      }
      createGain() {
        return {
          gain: {
            value: 1,
            setValueAtTime: () => {},
            cancelScheduledValues: () => {},
            linearRampToValueAtTime: () => {},
            exponentialRampToValueAtTime: () => {},
          },
          connect: () => {},
          disconnect: () => {},
        }
      }
      createOscillator() {
        return {
          type: "sine",
          frequency: { value: 440, setValueAtTime: () => {} },
          connect: () => {},
          start: () => {},
          stop: () => {},
          disconnect: () => {},
        }
      }
      createBufferSource() {
        let onendedCb: (() => void) | null = null
        let timer: number | null = null
        return {
          buffer: null,
          get onended() { return onendedCb },
          set onended(cb: (() => void) | null) { onendedCb = cb },
          connect: () => {},
          disconnect: () => {},
          start: () => {
            timer = window.setTimeout(() => { onendedCb?.() }, 1200)
          },
          stop: () => {
            if (timer !== null) {
              window.clearTimeout(timer)
              timer = null
            }
          },
        }
      }
    }
    ;(window as unknown as { AudioContext: unknown }).AudioContext = PlayingAudioContext
  })

  let sseAttempt = 0
  await page.route("**/api/voice/events", async (route) => {
    sseAttempt += 1
    if (sseAttempt > 2) {
      return route.fulfill({ status: 200, contentType: "text/event-stream", body: ": ok\n\n" })
    }
    await new Promise((resolve) => setTimeout(resolve, 150))
    const payload = JSON.stringify({
      id: `ev-briefing-${sseAttempt}`,
      event_type: "briefing",
      priority: "P1",
      thread_id: "th-bg-1",
      thread_title: "后台巡检",
      blocked: false,
      summary: "后台任务已完成。",
      sentences: ["后台任务已完成。"],
      created_at: Math.floor(Date.now() / 1000),
    })
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: `event: briefing\ndata: ${payload}\n\n`,
    })
  })

  await page.goto("/#/threads")

  // Never renders any legacy unread badge
  await expect(page.locator('[data-slot="voice-header-unread"]')).toHaveCount(0)

  // On fresh load speaker is off by default; initial briefing stays silent with zero TTS calls
  const headerSpeaker = page.locator('[data-slot="voice-header-speaker"]')
  const headerTrigger = page.locator('[data-slot="voice-header-trigger"]')
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  await expect.poll(() => sseAttempt).toBeGreaterThanOrEqual(1)
  await page.waitForTimeout(250)
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  expect(getSpeakRequests()).toBe(0)

  // Manually turning on speaker allows the next SSE briefing to play and highlight the speaker
  await headerSpeaker.click()
  await expect(headerSpeaker).toHaveAttribute("data-state", "on")
  await expect(headerSpeaker).toHaveAttribute("data-state", "speaking", { timeout: 8000 })
  await expect(headerTrigger).toContainText("播报中")

  // Clicking header speaker immediately silences playback and flips to off
  await headerSpeaker.click()
  await expect(headerSpeaker).toHaveAttribute("data-state", "off")
  await expect(headerTrigger).toContainText("语音总控")
})
