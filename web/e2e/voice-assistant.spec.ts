import { expect, test } from "@playwright/test"

test("embeddable CybionVoiceAssistant creates a thread, streams black-box speech, and handles call controls", async ({ page }) => {
  await page.addInitScript(() => {
    const fakeStream = {
      getTracks: () => [{ stop: () => {} }],
    }
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: {
        getUserMedia: async () => fakeStream,
      },
    })
    class FakeAudioContext {
      state = "running"
      sampleRate = 16000
      currentTime = 0
      destination = {}
      async resume() {}
      async close() {}
      createMediaStreamSource() {
        return { connect() {} }
      }
      createAnalyser() {
        return {
          fftSize: 512,
          frequencyBinCount: 256,
          smoothingTimeConstant: 0.55,
          getByteTimeDomainData(arr: Uint8Array) {
            arr.fill(128)
          },
          getByteFrequencyData(arr: Uint8Array) {
            for (let i = 0; i < arr.length; i += 1) arr[i] = 90
          },
        }
      }
      createScriptProcessor() {
        return { connect() {}, disconnect() {}, onaudioprocess: null }
      }
      createGain() {
        return {
          gain: { value: 1, setValueAtTime() {}, linearRampToValueAtTime() {}, cancelScheduledValues() {} },
          connect() {},
          disconnect() {},
        }
      }
      createBuffer() {
        return { duration: 0.05 }
      }
      createBufferSource() {
        return { buffer: null, connect() {}, disconnect() {}, start() {}, stop() {}, onended: null }
      }
      async decodeAudioData() {
        return { duration: 0.05 }
      }
    }
    ;(window as unknown as { AudioContext: unknown }).AudioContext = FakeAudioContext
  })

  await page.route("**/api/threads", async (route) => {
    if (route.request().method() === "POST") {
      const body = route.request().postDataJSON() as { preset?: string }
      expect(body.preset).toBe("voice")
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ id: "t-embed-1", title: "Embedded Voice" }),
      })
      return
    }
    await route.continue()
  })

  await page.route("**/api/threads/t-embed-1/voice/events*", async (route) => {
    const frames = [
      `event: ready\ndata: ${JSON.stringify({ connected: true, thread_id: "t-embed-1", ready: true })}\n\n`,
      `event: speech\ndata: ${JSON.stringify({
        id: "sp-1",
        event_type: "speech",
        thread_id: "t-embed-1",
        turn_id: "1",
        seq: 1,
        text: "好的，我查一下。",
        audio_base64: null,
        media_type: null,
      })}\n\n`,
      `event: speech\ndata: ${JSON.stringify({
        id: "sp-2",
        event_type: "speech",
        thread_id: "t-embed-1",
        turn_id: "1",
        seq: 2,
        text: "全部服务运行正常，延迟稳定在 28 毫秒。",
        audio_base64: null,
        media_type: null,
      })}\n\n`,
      `event: done\ndata: ${JSON.stringify({ id: "dn-1", event_type: "done", thread_id: "t-embed-1", turn_id: "1" })}\n\n`,
    ].join("")
    await route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: frames,
    })
  })

  await page.goto("/e2e/voice-assistant.html")
  const root = page.locator('[data-slot="cybion-voice-assistant"]')
  await expect(root).toBeVisible()
  await expect(root).toHaveAttribute("data-state", "idle")

  // Start call -> auto-creates voice thread and streams black-box speech caption
  await page.getByRole("button", { name: "接通通话" }).click()
  await expect(page.getByTestId("bound-thread")).toHaveText("t-embed-1")
  await expect(page.locator('[data-slot="voice-assistant-caption"]')).toContainText("全部服务运行正常")

  // Toggle output mute
  await page.getByRole("button", { name: "静音助手输出" }).click()
  await expect(page.locator('[data-slot="voice-assistant-output-muted"]')).toBeVisible()

  // Toggle mic mute
  await page.getByRole("button", { name: "闭麦" }).click()
  await expect(root).toHaveAttribute("data-state", "muted")

  // Hang up returns to idle
  await page.getByRole("button", { name: "挂断通话" }).click()
  await expect(root).toHaveAttribute("data-state", "idle")
})
