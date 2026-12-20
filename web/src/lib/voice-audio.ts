import { WEBM_OPUS_MIME_TYPE } from "@/audio"
import {
  createSnrGateState,
  stepSnrGate,
  type PresenceMode,
  type SnrGateState,
  type VoiceServerEvent,
} from "@/lib/voice-desk"

export type VoiceCaptureCallbacks = {
  onLevels: (bars: number[]) => void
  onSpeechStart: () => void
  onSegment: (audio: Blob) => void
  onError: (message: string) => void
}

const BAR_COUNT = 24
const FRAME_MS = 50
const MIN_SEGMENT_BYTES = 1200

function computeLevels(timeData: Uint8Array, freqData: Uint8Array): { rms: number; bars: number[] } {
  let sum = 0
  for (let i = 0; i < timeData.length; i += 1) {
    const normalized = (timeData[i] - 128) / 128
    sum += normalized * normalized
  }
  const rms = Math.sqrt(sum / Math.max(1, timeData.length))
  const step = Math.max(1, Math.floor(freqData.length / BAR_COUNT))
  const bars: number[] = []
  for (let i = 0; i < BAR_COUNT; i += 1) {
    let peak = 0
    for (let j = 0; j < step; j += 1) {
      const idx = i * step + j
      if (idx < freqData.length && freqData[idx] > peak) peak = freqData[idx]
    }
    bars.push(Math.min(1, peak / 220))
  }
  return { rms, bars }
}

/**
 * Browser microphone controller supporting both continuous SNR-gated VAD and
 * manual Push-to-Talk recording, outputting WebM/Opus segments.
 */
export class VoiceCaptureEngine {
  private stream: MediaStream | null = null
  private context: AudioContext | null = null
  private analyser: AnalyserNode | null = null
  private timer: number | null = null
  private recorder: MediaRecorder | null = null
  private chunks: Blob[] = []
  private gate: SnrGateState = createSnrGateState()
  private muted = false
  private vadEnabled = true
  private presenceMode: PresenceMode = "solo"
  private playbackActive = false
  private manualActive = false
  private callbacks: VoiceCaptureCallbacks

  constructor(callbacks: VoiceCaptureCallbacks) {
    this.callbacks = callbacks
  }

  setOptions(options: {
    muted: boolean
    vadEnabled: boolean
    presenceMode: PresenceMode
    playbackActive: boolean
  }) {
    this.muted = options.muted
    this.vadEnabled = options.vadEnabled
    this.presenceMode = options.presenceMode
    this.playbackActive = options.playbackActive
    if (this.muted && this.recorder?.state === "recording") {
      this.abortRecorder()
      this.gate = createSnrGateState()
    }
  }

  async start(): Promise<void> {
    if (this.stream) return
    if (typeof MediaRecorder === "undefined" || !MediaRecorder.isTypeSupported(WEBM_OPUS_MIME_TYPE)) {
      throw new Error("UNSUPPORTED_MEDIA_RECORDER")
    }
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
    })
    const context = new AudioContext()
    const source = context.createMediaStreamSource(stream)
    const analyser = context.createAnalyser()
    analyser.fftSize = 512
    analyser.smoothingTimeConstant = 0.65
    source.connect(analyser)

    this.stream = stream
    this.context = context
    this.analyser = analyser
    this.gate = createSnrGateState()

    const timeData = new Uint8Array(analyser.fftSize)
    const freqData = new Uint8Array(analyser.frequencyBinCount)

    this.timer = window.setInterval(() => {
      if (!this.analyser) return
      if (this.muted) {
        this.callbacks.onLevels(new Array<number>(BAR_COUNT).fill(0.06))
        return
      }
      this.analyser.getByteTimeDomainData(timeData)
      this.analyser.getByteFrequencyData(freqData)
      const { rms, bars } = computeLevels(timeData, freqData)
      this.callbacks.onLevels(bars)

      if (!this.vadEnabled || this.manualActive) return

      const step = stepSnrGate(this.gate, rms, {
        playbackActive: this.playbackActive,
        presenceMode: this.presenceMode,
      })
      this.gate = step.next
      if (step.event === "speech_start") {
        this.callbacks.onSpeechStart()
        this.beginRecorder()
      } else if (step.event === "speech_end") {
        this.finishRecorder()
      }
    }, FRAME_MS)
  }

  startManualHold() {
    if (!this.stream || this.muted) return
    this.manualActive = true
    this.callbacks.onSpeechStart()
    this.beginRecorder()
  }

  stopManualHold() {
    if (!this.manualActive) return
    this.manualActive = false
    this.finishRecorder()
  }

  stop() {
    if (this.timer !== null) {
      window.clearInterval(this.timer)
      this.timer = null
    }
    this.manualActive = false
    this.abortRecorder()
    this.stream?.getTracks().forEach((track) => track.stop())
    this.stream = null
    void this.context?.close().catch(() => {})
    this.context = null
    this.analyser = null
    this.gate = createSnrGateState()
  }

  private beginRecorder() {
    if (!this.stream || this.recorder?.state === "recording") return
    this.chunks = []
    try {
      const recorder = new MediaRecorder(this.stream, { mimeType: WEBM_OPUS_MIME_TYPE })
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) this.chunks.push(event.data)
      }
      recorder.start(100)
      this.recorder = recorder
    } catch (error) {
      this.callbacks.onError(error instanceof Error ? error.message : String(error))
    }
  }

  private finishRecorder() {
    const recorder = this.recorder
    this.recorder = null
    if (!recorder || recorder.state === "inactive") return
    recorder.onstop = () => {
      const blob = new Blob(this.chunks, { type: WEBM_OPUS_MIME_TYPE })
      this.chunks = []
      if (blob.size >= MIN_SEGMENT_BYTES) {
        this.callbacks.onSegment(blob)
      }
    }
    try {
      recorder.stop()
    } catch {
      this.chunks = []
    }
  }

  private abortRecorder() {
    const recorder = this.recorder
    this.recorder = null
    this.chunks = []
    if (!recorder || recorder.state === "inactive") return
    recorder.onstop = null
    try {
      recorder.stop()
    } catch {
      // ignore
    }
  }
}

/**
 * Pipelined sentence-by-sentence TTS player: prefetches the next sentence audio
 * while the current one plays, and supports zero-latency barge-in interruption.
 */
export class SentenceSpeechPlayer {
  private currentAudio: HTMLAudioElement | null = null
  private currentUrl: string | null = null
  private abortController: AbortController | null = null
  private runToken = 0
  private streamQueue: Promise<Blob>[] = []
  private streamDraining = false
  private streamOnPlayingChange: ((playing: boolean) => void) | null = null
  private streamOnError: ((error: unknown) => void) | null = null

  async speakSentences(
    sentences: readonly string[],
    fetchAudio: (sentence: string, signal: AbortSignal) => Promise<Blob>,
    onPlayingChange: (playing: boolean) => void,
  ): Promise<boolean> {
    this.stop()
    const clean = sentences.map((s) => s.trim()).filter((s) => s.length > 0)
    if (clean.length === 0) return true

    const token = ++this.runToken
    const controller = new AbortController()
    this.abortController = controller
    onPlayingChange(true)

    try {
      const prefetched = clean.map((sentence) => fetchAudio(sentence, controller.signal))
      for (const promise of prefetched) {
        if (this.runToken !== token || controller.signal.aborted) return false
        const blob = await promise
        if (this.runToken !== token || controller.signal.aborted) return false
        await this.playBlob(blob, token)
      }
      return this.runToken === token && !controller.signal.aborted
    } catch (error) {
      if (controller.signal.aborted || this.runToken !== token) return false
      throw error
    } finally {
      if (this.runToken === token) {
        this.cleanupAudio()
        this.abortController = null
        onPlayingChange(false)
      }
    }
  }

  /**
   * Appends a pre-synthesized local Blob (such as a cached backchannel filler)
   * onto the active streaming playback queue so subsequent streamed sentences
   * start immediately after it without an extra stop/start gap.
   */
  enqueueBlob(
    blob: Blob,
    onPlayingChange: (playing: boolean) => void,
    onError?: (error: unknown) => void,
  ) {
    this.ensureStreamSession(onPlayingChange, onError)
    this.streamQueue.push(Promise.resolve(blob))
    void this.drainStreamQueue()
  }

  /**
   * Immediately kicks off TTS fetch for an incoming streamed sentence and
   * plays it in arrival order while prefetching later sentences in parallel.
   */
  enqueueSentence(
    sentence: string,
    fetchAudio: (sentence: string, signal: AbortSignal) => Promise<Blob>,
    onPlayingChange: (playing: boolean) => void,
    onError?: (error: unknown) => void,
  ) {
    const clean = sentence.trim()
    if (!clean) return
    const controller = this.ensureStreamSession(onPlayingChange, onError)
    const pendingBlob = fetchAudio(clean, controller.signal)
    // Prevent unhandled rejection if barge-in stops playback before this item is dequeued.
    pendingBlob.catch(() => {})
    this.streamQueue.push(pendingBlob)
    void this.drainStreamQueue()
  }

  private ensureStreamSession(
    onPlayingChange: (playing: boolean) => void,
    onError?: (error: unknown) => void,
  ): AbortController {
    this.streamOnPlayingChange = onPlayingChange
    if (onError) this.streamOnError = onError
    if (!this.abortController || this.abortController.signal.aborted) {
      this.runToken += 1
      this.abortController = new AbortController()
    }
    return this.abortController
  }

  private async drainStreamQueue() {
    if (this.streamDraining) return
    this.streamDraining = true
    const token = this.runToken
    const controller = this.abortController
    const onPlayingChange = this.streamOnPlayingChange
    onPlayingChange?.(true)

    try {
      while (this.streamQueue.length > 0) {
        if (this.runToken !== token || controller?.signal.aborted) return
        const nextPromise = this.streamQueue.shift()!
        const blob = await nextPromise
        if (this.runToken !== token || controller?.signal.aborted) return
        await this.playBlob(blob, token)
      }
    } catch (error) {
      if (this.runToken === token && !controller?.signal.aborted) {
        this.streamOnError?.(error)
      }
    } finally {
      this.streamDraining = false
      if (this.runToken === token) {
        if (this.streamQueue.length > 0) {
          void this.drainStreamQueue()
        } else {
          this.cleanupAudio()
          this.abortController = null
          onPlayingChange?.(false)
        }
      }
    }
  }

  stop() {
    this.runToken += 1
    this.streamQueue = []
    this.streamDraining = false
    this.abortController?.abort()
    this.abortController = null
    this.cleanupAudio()
  }

  private playBlob(blob: Blob, token: number): Promise<void> {
    return new Promise((resolve, reject) => {
      if (this.runToken !== token) {
        resolve()
        return
      }
      this.cleanupAudio()
      const url = URL.createObjectURL(blob)
      const audio = new Audio(url)
      this.currentUrl = url
      this.currentAudio = audio
      audio.onended = () => {
        this.cleanupAudio()
        resolve()
      }
      audio.onerror = () => {
        this.cleanupAudio()
        reject(new Error("Audio playback failed"))
      }
      audio.play().catch((error) => {
        this.cleanupAudio()
        reject(error)
      })
    })
  }

  private cleanupAudio() {
    if (this.currentAudio) {
      this.currentAudio.onended = null
      this.currentAudio.onerror = null
      this.currentAudio.pause()
      this.currentAudio.src = ""
      this.currentAudio = null
    }
    if (this.currentUrl) {
      URL.revokeObjectURL(this.currentUrl)
      this.currentUrl = null
    }
  }
}

/**
 * Authenticated SSE stream reader using fetch() so Auth Mini Bearer headers
 * stay attached without leaking credentials in query strings.
 */
export async function consumeVoiceEventStream(
  url: string,
  getBearer: () => Promise<string>,
  signal: AbortSignal,
  handlers: {
    onConnected: () => void
    onEvent: (event: VoiceServerEvent) => void
  },
): Promise<void> {
  const token = await getBearer()
  const response = await fetch(url, {
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: "text/event-stream",
    },
    signal,
  })
  if (!response.ok || !response.body) {
    throw new Error(`Voice SSE returned HTTP ${response.status}`)
  }
  handlers.onConnected()
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ""
  let eventName = "message"
  let dataLines: string[] = []

  const flush = () => {
    if (dataLines.length === 0) return
    const raw = dataLines.join("\n")
    dataLines = []
    if (eventName === "briefing" || eventName === "alert" || eventName === "master_sentence" || eventName === "master_status" || eventName === "master_done") {
      try {
        const parsed = JSON.parse(raw) as VoiceServerEvent
        handlers.onEvent(parsed)
      } catch {
        // ignore malformed event frames
      }
    }
    eventName = "message"
  }

  while (!signal.aborted) {
    const { value, done } = await reader.read()
    if (done) break
    buffer += decoder.decode(value, { stream: true })
    let idx = buffer.indexOf("\n")
    while (idx >= 0) {
      const line = buffer.slice(0, idx).replace(/\r$/, "")
      buffer = buffer.slice(idx + 1)
      if (line === "") {
        flush()
      } else if (line.startsWith("event:")) {
        eventName = line.slice(6).trim()
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice(5).trimStart())
      }
      idx = buffer.indexOf("\n")
    }
  }
}
