import { afterEach, describe, expect, it, vi } from "vitest"
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react"
import { CybionThreadProvider } from "../src/provider"
import { CybionVoiceAssistant } from "../src/components/voice-assistant"
import { useCybionVoice } from "../src/hooks/use-cybion-voice"

function sseResponse(frames: Array<{ event: string; data: unknown }>): Response {
  const encoder = new TextEncoder()
  const payload = frames.map((f) => `event: ${f.event}\ndata: ${JSON.stringify(f.data)}\n\n`).join("")
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(encoder.encode(payload))
    },
  })
  return new Response(stream, {
    status: 200,
    headers: { "Content-Type": "text/event-stream" },
  })
}

function installMockMedia() {
  const stopTrack = vi.fn()
  const stream = { getTracks: () => [{ stop: stopTrack }] } as unknown as MediaStream
  const getUserMedia = vi.fn().mockResolvedValue(stream)
  Object.defineProperty(globalThis.navigator, "mediaDevices", {
    configurable: true,
    value: { getUserMedia },
  })

  class FakeAudioContext {
    state = "running"
    sampleRate = 16000
    currentTime = 0
    destination = {}
    resume = vi.fn().mockResolvedValue(undefined)
    close = vi.fn().mockResolvedValue(undefined)
    createMediaStreamSource = vi.fn(() => ({ connect: vi.fn() }))
    createAnalyser = vi.fn(() => ({
      fftSize: 512,
      frequencyBinCount: 256,
      smoothingTimeConstant: 0.55,
      getByteTimeDomainData: (arr: Uint8Array) => arr.fill(128),
      getByteFrequencyData: (arr: Uint8Array) => arr.fill(0),
    }))
    createScriptProcessor = vi.fn(() => ({
      connect: vi.fn(),
      disconnect: vi.fn(),
      onaudioprocess: null,
    }))
    createGain = vi.fn(() => ({
      gain: { value: 1, setValueAtTime: vi.fn(), linearRampToValueAtTime: vi.fn(), cancelScheduledValues: vi.fn() },
      connect: vi.fn(),
      disconnect: vi.fn(),
    }))
    createBuffer = vi.fn(() => ({ duration: 0.1 }))
    createBufferSource = vi.fn(() => ({
      buffer: null,
      connect: vi.fn(),
      disconnect: vi.fn(),
      start: vi.fn(),
      stop: vi.fn(),
      onended: null as null | (() => void),
    }))
    decodeAudioData = vi.fn().mockResolvedValue({ duration: 0.05 })
  }

  Object.defineProperty(window, "AudioContext", {
    configurable: true,
    value: FakeAudioContext,
  })
  return { getUserMedia, stopTrack }
}

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
})

describe("CybionVoiceAssistant & useCybionVoice", () => {
  it("auto-creates a voice thread on call start, streams speech captions, and supports mute + hang up", async () => {
    const { getUserMedia, stopTrack } = installMockMedia()
    const createdThreads: string[] = []
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input)
      if (url.endsWith("/api/threads") && init?.method === "POST") {
        const body = JSON.parse(String(init.body ?? "{}"))
        expect(body.preset).toBe("voice")
        return new Response(JSON.stringify({ id: "t-auto-1", title: "Voice" }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        })
      }
      if (url.includes("/api/threads/t-auto-1/voice/events")) {
        return sseResponse([
          { event: "ready", data: { thread_id: "t-auto-1", ready: true } },
          {
            event: "speech",
            data: {
              id: "ev-1",
              event_type: "speech",
              thread_id: "t-auto-1",
              turn_id: "1",
              seq: 1,
              text: "好的，我查一下。",
              audio_base64: null,
              media_type: null,
            },
          },
          {
            event: "speech",
            data: {
              id: "ev-2",
              event_type: "speech",
              thread_id: "t-auto-1",
              turn_id: "1",
              seq: 2,
              text: "线上服务全部健康。",
              audio_base64: null,
              media_type: null,
            },
          },
          { event: "done", data: { id: "ev-3", event_type: "done", thread_id: "t-auto-1", turn_id: "1" } },
        ])
      }
      return new Response(JSON.stringify({ ok: true }), { status: 200 })
    })

    render(
      <CybionThreadProvider
        baseUrl="https://cybion.example"
        getToken={() => "tok-1"}
        fetch={fetchMock as unknown as typeof fetch}
        language="zh"
      >
        <CybionVoiceAssistant onThreadCreated={(thread) => createdThreads.push(thread.id)} />
      </CybionThreadProvider>,
    )

    const callBtn = screen.getByRole("button", { name: "接通通话" })
    await act(async () => {
      fireEvent.click(callBtn)
    })

    await waitFor(() => expect(createdThreads).toEqual(["t-auto-1"]))
    expect(getUserMedia).toHaveBeenCalledTimes(1)
    await waitFor(() => expect(screen.getByText(/线上服务全部健康。/)).toBeTruthy())

    // Toggle output mute
    const outputBtn = screen.getByRole("button", { name: "静音助手输出" })
    fireEvent.click(outputBtn)
    expect(screen.getByText("输出静音")).toBeTruthy()

    // Toggle mic mute
    const micBtn = screen.getByRole("button", { name: "闭麦" })
    fireEvent.click(micBtn)
    expect(screen.getByText("已闭麦")).toBeTruthy()

    // Hang up stops media tracks
    const hangupBtn = screen.getByRole("button", { name: "挂断通话" })
    fireEvent.click(hangupBtn)
    expect(stopTrack).toHaveBeenCalledTimes(1)
  })

  it("binds an existing threadId directly via useCybionVoice without creating a new thread", async () => {
    installMockMedia()
    const calls: string[] = []
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input)
      calls.push(`${init?.method ?? "GET"} ${url}`)
      if (url.includes("/api/threads/t-existing/voice/events")) {
        return sseResponse([{ event: "ready", data: { thread_id: "t-existing", ready: true } }])
      }
      if (url.includes("/api/threads/t-existing/voice/utterance")) {
        return new Response(
          JSON.stringify({
            accepted: true,
            resumed_playback: false,
            ignored: false,
            transcript: "你好",
            thread_id: "t-existing",
            turn_id: "9",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        )
      }
      if (url.includes("/api/threads/t-existing/voice/interrupt")) {
        return new Response(JSON.stringify({ ok: true, cancelled: true, thread_id: "t-existing" }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        })
      }
      return new Response(JSON.stringify({}), { status: 200 })
    })

    function Harness() {
      const voice = useCybionVoice({ threadId: "t-existing" })
      return (
        <div>
          <span data-testid="tid">{voice.threadId}</span>
          <span data-testid="caption">{voice.lastTranscript?.text ?? ""}</span>
          <button type="button" onClick={() => void voice.sendText("你好")}>send</button>
          <button type="button" onClick={voice.interrupt}>stop</button>
        </div>
      )
    }

    render(
      <CybionThreadProvider
        baseUrl="https://cybion.example"
        getToken={() => "tok-2"}
        fetch={fetchMock as unknown as typeof fetch}
        language="en"
      >
        <Harness />
      </CybionThreadProvider>,
    )

    expect(screen.getByTestId("tid").textContent).toBe("t-existing")
    await act(async () => {
      fireEvent.click(screen.getByText("send"))
    })
    await waitFor(() => expect(screen.getByTestId("caption").textContent).toBe("你好"))
    expect(calls.some((c) => c.startsWith("POST https://cybion.example/api/threads "))).toBe(false)

    fireEvent.click(screen.getByText("stop"))
    await waitFor(() =>
      expect(calls.some((c) => c.includes("/api/threads/t-existing/voice/interrupt"))).toBe(true),
    )
  })
})
