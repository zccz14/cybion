/**
 * Internal black-box voice engine for `@zccz14/cybion-components`.
 *
 * Consumes `/api/threads/{id}/voice/*` where speech-to-text, the parallel
 * cached status prompts, sentence splitting, and TTS
 * synthesis all live on the Cybion server. This file owns only:
 * 1) the browser microphone VAD + 350ms pre-roll WAV capture;
 * 2) the gesture-unlocked sequential audio player with soft barge-in;
 * 3) the SSE frame parser for `speech` / `state` / `done` / `error`.
 */

export type VoiceAssistantState =
  | "idle"
  | "connecting"
  | "listening"
  | "thinking"
  | "working"
  | "speaking"
  | "muted"

export type VoiceAssistantTranscript = {
  role: "user" | "assistant"
  text: string
  createdAt: number
}

export type ThreadVoiceServerEvent = {
  id: string
  event_type: "ready" | "speech" | "state" | "done" | "error" | string
  thread_id: string
  turn_id?: string | null
  seq?: number | null
  state?: "thinking" | "working" | "speaking" | "idle" | string | null
  text?: string | null
  audio_base64?: string | null
  media_type?: string | null
  blocked?: boolean | null
  message?: string | null
  ready?: boolean
  created_at?: number
}

export type VoiceSegmentMeta = {
  wasInterrupting: boolean
  voicedMs: number
  mediaType: string
}

export type VoiceFeedbackCue =
  | "call_start"
  | "call_end"
  | "turn_ack"
  | "mic_mute"
  | "mic_unmute"
  | "interrupt"

type VoiceFeedbackNote = {
  freqHz: number
  startOffsetSec: number
  durationSec: number
  peakGain: number
}

const VOICE_FEEDBACK_CUES: Record<VoiceFeedbackCue, readonly VoiceFeedbackNote[]> = {
  call_start: [
    { freqHz: 523.25, startOffsetSec: 0, durationSec: 0.065, peakGain: 0.1 },
    { freqHz: 783.99, startOffsetSec: 0.05, durationSec: 0.095, peakGain: 0.11 },
  ],
  call_end: [
    { freqHz: 587.33, startOffsetSec: 0, durationSec: 0.055, peakGain: 0.085 },
    { freqHz: 392.0, startOffsetSec: 0.045, durationSec: 0.08, peakGain: 0.08 },
  ],
  turn_ack: [
    { freqHz: 523.25, startOffsetSec: 0, durationSec: 0.05, peakGain: 0.1 },
    { freqHz: 659.25, startOffsetSec: 0.04, durationSec: 0.075, peakGain: 0.11 },
  ],
  mic_mute: [{ freqHz: 349.23, startOffsetSec: 0, durationSec: 0.05, peakGain: 0.08 }],
  mic_unmute: [{ freqHz: 523.25, startOffsetSec: 0, durationSec: 0.05, peakGain: 0.085 }],
  interrupt: [
    { freqHz: 440.0, startOffsetSec: 0, durationSec: 0.045, peakGain: 0.08 },
    { freqHz: 329.63, startOffsetSec: 0.032, durationSec: 0.055, peakGain: 0.07 },
  ],
}

export function scheduleVoiceFeedbackCue(ctx: AudioContext, cue: VoiceFeedbackCue): boolean {
  const notes = VOICE_FEEDBACK_CUES[cue]
  if (!notes || notes.length === 0) return false
  try {
    if ((ctx.state as string) !== "running") void ctx.resume().catch(() => {})
    const baseTime = ctx.currentTime + 0.004
    for (const note of notes) {
      const osc = ctx.createOscillator()
      const gain = ctx.createGain()
      osc.type = "sine"
      const startAt = baseTime + note.startOffsetSec
      const endAt = startAt + note.durationSec
      osc.frequency.setValueAtTime(note.freqHz, startAt)
      gain.gain.setValueAtTime(0.0001, startAt)
      gain.gain.linearRampToValueAtTime(note.peakGain, startAt + 0.006)
      gain.gain.exponentialRampToValueAtTime(0.0001, endAt)
      osc.connect(gain)
      gain.connect(ctx.destination)
      osc.onended = () => {
        try { osc.disconnect(); gain.disconnect() } catch {}
      }
      osc.start(startAt)
      osc.stop(endAt + 0.01)
    }
    return true
  } catch {
    return false
  }
}

export type InterruptedPlaybackContext = {
  spokenText: string
  unspokenText: string
  hasSuspendedAudio: boolean
}

export function decodeAudioBase64(base64: string, mediaType = "audio/wav"): Blob {
  const binary = atob(base64)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i)
  }
  return new Blob([bytes], { type: mediaType })
}

export function isAutoplayBlockedError(error: unknown): boolean {
  if (!error) return false
  if (typeof error === "object" && "name" in error && (error as { name?: unknown }).name === "NotAllowedError") {
    return true
  }
  const msg = error instanceof Error ? error.message : String(error)
  return /not allowed by the user agent|didn't interact with the document|autoplay|play\(\) can only be initiated by a user gesture/i.test(
    msg,
  )
}

export async function consumeThreadVoiceResponse(
  response: Response,
  signal: AbortSignal,
  handlers: {
    onReady?: (event: ThreadVoiceServerEvent) => void
    onEvent: (event: ThreadVoiceServerEvent) => void
  },
): Promise<void> {
  if (!response.body) throw new Error("Voice stream response has no body")
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ""
  let eventName = "message"
  let dataLines: string[] = []

  const flush = () => {
    if (dataLines.length === 0) return
    const raw = dataLines.join("\n")
    dataLines = []
    try {
      const parsed = JSON.parse(raw) as ThreadVoiceServerEvent
      if (eventName === "ready") {
        handlers.onReady?.({ ...parsed, event_type: "ready" })
      } else if (
        eventName === "speech" ||
        eventName === "state" ||
        eventName === "done" ||
        eventName === "error"
      ) {
        handlers.onEvent({ ...parsed, event_type: parsed.event_type || eventName })
      }
    } catch {
      // ignore malformed frames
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
  flush()
}

const BAR_COUNT = 24
const MIN_SEGMENT_BYTES = 1200
const TARGET_PCM_SAMPLE_RATE = 16_000
const PRE_ROLL_MS = 350
const PRE_ROLL_SAMPLES = Math.round((TARGET_PCM_SAMPLE_RATE * PRE_ROLL_MS) / 1000)
const WEBM_OPUS_MIME_TYPE = "audio/webm;codecs=opus"
const VAD_FRAME_MS = 50
const VAD_IDLE_ENTER_FRAMES = 3
const VAD_BARGE_ENTER_FRAMES = 4
const VAD_BARGE_CONFIRM_VOICED_FRAMES = 7
const VAD_MIN_VALID_VOICED_FRAMES = 5
const VAD_SILENCE_END_FRAMES = 16
const VAD_UNCONFIRMED_ABORT_FRAMES = 8
const VAD_POST_PLAYBACK_GUARD_FRAMES = 5
const VAD_MAX_SPEECH_FRAMES = 900
const VAD_MIN_VOICE_BAND_RATIO = 0.25

type SnrGateState = {
  noiseFloor: number
  speechFrames: number
  silenceFrames: number
  voicedFrames: number
  totalSpeechFrames: number
  bargeInStartedDuringPlayback: boolean
  bargeInConfirmed: boolean
  postPlaybackHoldFrames: number
  speaking: boolean
}

function createGateState(): SnrGateState {
  return {
    noiseFloor: 0.012,
    speechFrames: 0,
    silenceFrames: 0,
    voicedFrames: 0,
    totalSpeechFrames: 0,
    bargeInStartedDuringPlayback: false,
    bargeInConfirmed: false,
    postPlaybackHoldFrames: 0,
    speaking: false,
  }
}

function stepGate(
  state: SnrGateState,
  rms: number,
  playbackActive: boolean,
  voiceBandRatio: number,
): { next: SnrGateState; event: "speech_start" | "barge_in_confirm" | "speech_end" | "speech_abort" | "none" } {
  const nextHoldFrames = playbackActive
    ? VAD_POST_PLAYBACK_GUARD_FRAMES
    : Math.max(0, state.postPlaybackHoldFrames - 1)
  const guard = playbackActive || state.postPlaybackHoldFrames > 0
  const enterThreshold = Math.max(guard ? 0.055 : 0.02, state.noiseFloor * (guard ? 3.8 : 2.1))
  const holdThreshold = Math.max(0.014, enterThreshold * (guard ? 0.55 : 0.58))

  if (!state.speaking) {
    const isVoice = rms >= enterThreshold && voiceBandRatio >= VAD_MIN_VOICE_BAND_RATIO
    const noiseFloor =
      isVoice || guard ? state.noiseFloor : state.noiseFloor * 0.94 + Math.min(rms, 0.08) * 0.06
    const speechFrames = isVoice ? state.speechFrames + 1 : 0
    const required = guard ? VAD_BARGE_ENTER_FRAMES : VAD_IDLE_ENTER_FRAMES
    if (speechFrames >= required) {
      return {
        next: {
          noiseFloor,
          speechFrames: 0,
          silenceFrames: 0,
          voicedFrames: speechFrames,
          totalSpeechFrames: speechFrames,
          bargeInStartedDuringPlayback: playbackActive,
          bargeInConfirmed: false,
          postPlaybackHoldFrames: nextHoldFrames,
          speaking: true,
        },
        event: "speech_start",
      }
    }
    return {
      next: { ...createGateState(), noiseFloor, speechFrames, postPlaybackHoldFrames: nextHoldFrames },
      event: "none",
    }
  }

  const isVoice = rms >= holdThreshold && voiceBandRatio >= 0.18
  const silenceFrames = isVoice ? 0 : state.silenceFrames + 1
  const voicedFrames = isVoice ? state.voicedFrames + 1 : state.voicedFrames
  const totalSpeechFrames = state.totalSpeechFrames + 1

  if (
    state.bargeInStartedDuringPlayback &&
    !state.bargeInConfirmed &&
    voicedFrames < VAD_MIN_VALID_VOICED_FRAMES &&
    silenceFrames >= VAD_UNCONFIRMED_ABORT_FRAMES
  ) {
    return {
      next: { ...createGateState(), noiseFloor: state.noiseFloor, postPlaybackHoldFrames: nextHoldFrames },
      event: "speech_abort",
    }
  }

  if (silenceFrames >= VAD_SILENCE_END_FRAMES || totalSpeechFrames >= VAD_MAX_SPEECH_FRAMES) {
    const valid = voicedFrames >= VAD_MIN_VALID_VOICED_FRAMES
    return {
      next: { ...createGateState(), noiseFloor: state.noiseFloor, postPlaybackHoldFrames: nextHoldFrames },
      event: valid ? "speech_end" : "speech_abort",
    }
  }

  if (
    state.bargeInStartedDuringPlayback &&
    !state.bargeInConfirmed &&
    voicedFrames >= VAD_BARGE_CONFIRM_VOICED_FRAMES
  ) {
    return {
      next: {
        ...state,
        speechFrames: 0,
        silenceFrames,
        voicedFrames,
        totalSpeechFrames,
        bargeInConfirmed: true,
        postPlaybackHoldFrames: nextHoldFrames,
      },
      event: "barge_in_confirm",
    }
  }

  return {
    next: {
      ...state,
      speechFrames: 0,
      silenceFrames,
      voicedFrames,
      totalSpeechFrames,
      postPlaybackHoldFrames: nextHoldFrames,
    },
    event: "none",
  }
}

function downsampleFloat32(input: Float32Array, inputRate: number): Float32Array {
  if (input.length === 0 || inputRate <= 0) return new Float32Array(0)
  if (inputRate <= TARGET_PCM_SAMPLE_RATE) return new Float32Array(input)
  const ratio = inputRate / TARGET_PCM_SAMPLE_RATE
  const outLength = Math.max(1, Math.floor(input.length / ratio))
  const out = new Float32Array(outLength)
  for (let i = 0; i < outLength; i += 1) {
    const pos = i * ratio
    const idx = Math.floor(pos)
    const frac = pos - idx
    const a = input[idx] ?? 0
    const b = input[Math.min(idx + 1, input.length - 1)] ?? a
    out[i] = a + (b - a) * frac
  }
  return out
}

function encodeMonoPcmWav(samples: Float32Array): Blob {
  const dataBytes = samples.length * 2
  const buffer = new ArrayBuffer(44 + dataBytes)
  const view = new DataView(buffer)
  const writeAscii = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i += 1) view.setUint8(offset + i, text.charCodeAt(i))
  }
  writeAscii(0, "RIFF")
  view.setUint32(4, 36 + dataBytes, true)
  writeAscii(8, "WAVE")
  writeAscii(12, "fmt ")
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, TARGET_PCM_SAMPLE_RATE, true)
  view.setUint32(28, TARGET_PCM_SAMPLE_RATE * 2, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  writeAscii(36, "data")
  view.setUint32(40, dataBytes, true)
  let offset = 44
  for (let i = 0; i < samples.length; i += 1) {
    const clamped = Math.max(-1, Math.min(1, samples[i]))
    view.setInt16(offset, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true)
    offset += 2
  }
  return new Blob([buffer], { type: "audio/wav" })
}

function computeLevels(
  timeData: Uint8Array,
  freqData: Uint8Array,
  sampleRate: number,
  fftSize: number,
): { rms: number; bars: number[]; voiceBandRatio: number } {
  let sum = 0
  for (let i = 0; i < timeData.length; i += 1) {
    const n = (timeData[i] - 128) / 128
    sum += n * n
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
  let totalEnergy = 0
  let voiceEnergy = 0
  const binHz = sampleRate > 0 && fftSize > 0 ? sampleRate / fftSize : 93.75
  for (let i = 0; i < freqData.length; i += 1) {
    const mag = freqData[i] / 255
    const energy = mag * mag
    totalEnergy += energy
    const hz = i * binHz
    if (hz >= 300 && hz <= 3400) voiceEnergy += energy
  }
  return { rms, bars, voiceBandRatio: totalEnergy > 1e-6 ? voiceEnergy / totalEnergy : 1 }
}

export class EmbeddedVoiceCapture {
  private stream: MediaStream | null = null
  private context: AudioContext | null = null
  private analyser: AnalyserNode | null = null
  private processor: ScriptProcessorNode | null = null
  private silentGain: GainNode | null = null
  private timer: number | null = null
  private recorder: MediaRecorder | null = null
  private chunks: Blob[] = []
  private pcmPreRoll: Float32Array[] = []
  private pcmPreRollSamples = 0
  private pcmRecordingChunks: Float32Array[] = []
  private pcmCapturing = false
  private pcmActive = false
  private gate: SnrGateState = createGateState()
  private muted = false
  private playbackActive = false
  private segmentStartedDuringPlayback = false
  private segmentVoicedFrames = 0
  private readonly callbacks: {
    onLevels: (bars: number[]) => void
    onSpeechStart: (info: { duringPlayback: boolean }) => void
    onBargeInConfirm?: () => void
    onSpeechAbort?: () => void
    onSegment: (audio: Blob, meta: VoiceSegmentMeta) => void
    onError: (message: string) => void
  }

  constructor(callbacks: EmbeddedVoiceCapture["callbacks"]) {
    this.callbacks = callbacks
  }

  setOptions(options: { muted: boolean; playbackActive: boolean }) {
    this.muted = options.muted
    this.playbackActive = options.playbackActive
    if (this.muted && (this.pcmCapturing || this.recorder?.state === "recording")) {
      this.abortCapture()
      this.gate = createGateState()
    }
  }

  async start(): Promise<void> {
    if (this.stream) return
    if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) {
      throw new Error("UNSUPPORTED_MEDIA_DEVICES")
    }
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
        channelCount: 1,
      },
    })
    const Ctor =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
    const context = new Ctor()
    const source = context.createMediaStreamSource(stream)
    const analyser = context.createAnalyser()
    analyser.fftSize = 512
    analyser.smoothingTimeConstant = 0.55
    source.connect(analyser)

    this.pcmActive = false
    if (typeof context.createScriptProcessor === "function") {
      try {
        const processor = context.createScriptProcessor(2048, 1, 1)
        const silentGain = context.createGain()
        silentGain.gain.value = 0
        processor.onaudioprocess = (event) => {
          if (this.muted) return
          const downsampled = downsampleFloat32(event.inputBuffer.getChannelData(0), context.sampleRate)
          if (downsampled.length === 0) return
          this.pcmActive = true
          if (this.pcmCapturing) {
            this.pcmRecordingChunks.push(downsampled)
          } else {
            this.pcmPreRoll.push(downsampled)
            this.pcmPreRollSamples += downsampled.length
            while (this.pcmPreRollSamples > PRE_ROLL_SAMPLES && this.pcmPreRoll.length > 1) {
              const dropped = this.pcmPreRoll.shift()!
              this.pcmPreRollSamples -= dropped.length
            }
          }
        }
        source.connect(processor)
        processor.connect(silentGain)
        silentGain.connect(context.destination)
        this.processor = processor
        this.silentGain = silentGain
      } catch {
        this.processor = null
        this.silentGain = null
      }
    }

    if (
      !this.processor &&
      (typeof MediaRecorder === "undefined" || !MediaRecorder.isTypeSupported(WEBM_OPUS_MIME_TYPE))
    ) {
      stream.getTracks().forEach((track) => track.stop())
      void context.close().catch(() => {})
      throw new Error("UNSUPPORTED_MEDIA_RECORDER")
    }

    this.stream = stream
    this.context = context
    this.analyser = analyser
    this.gate = createGateState()

    const timeData = new Uint8Array(analyser.fftSize)
    const freqData = new Uint8Array(analyser.frequencyBinCount)
    this.timer = window.setInterval(() => {
      if (!this.analyser || !this.context) return
      if (this.muted) {
        this.callbacks.onLevels(new Array<number>(BAR_COUNT).fill(0.06))
        return
      }
      this.analyser.getByteTimeDomainData(timeData)
      this.analyser.getByteFrequencyData(freqData)
      const { rms, bars, voiceBandRatio } = computeLevels(
        timeData,
        freqData,
        this.context.sampleRate,
        this.analyser.fftSize,
      )
      this.callbacks.onLevels(bars)

      const prev = this.gate
      const step = stepGate(prev, rms, this.playbackActive, voiceBandRatio)
      this.gate = step.next
      if (step.event === "speech_start") {
        this.segmentStartedDuringPlayback = this.playbackActive
        this.segmentVoicedFrames = step.next.voicedFrames
        this.callbacks.onSpeechStart({ duringPlayback: this.segmentStartedDuringPlayback })
        this.beginCapture()
      } else if (step.event === "barge_in_confirm") {
        this.segmentVoicedFrames = step.next.voicedFrames
        this.callbacks.onBargeInConfirm?.()
      } else if (step.event === "speech_abort") {
        this.abortCapture()
        this.callbacks.onSpeechAbort?.()
      } else if (step.event === "speech_end") {
        const voicedFrames = Math.max(this.segmentVoicedFrames, prev.voicedFrames)
        this.finishCapture(voicedFrames * VAD_FRAME_MS)
      } else if (step.next.speaking) {
        this.segmentVoicedFrames = step.next.voicedFrames
      }
    }, VAD_FRAME_MS)
  }

  stop() {
    if (this.timer !== null) {
      window.clearInterval(this.timer)
      this.timer = null
    }
    this.abortCapture()
    this.pcmPreRoll = []
    this.pcmPreRollSamples = 0
    this.pcmActive = false
    try {
      this.processor?.disconnect()
      this.silentGain?.disconnect()
    } catch {
      // ignore
    }
    this.processor = null
    this.silentGain = null
    this.stream?.getTracks().forEach((track) => track.stop())
    this.stream = null
    void this.context?.close().catch(() => {})
    this.context = null
    this.analyser = null
    this.gate = createGateState()
  }

  private beginCapture() {
    if (this.pcmActive) {
      if (this.pcmCapturing) return
      this.pcmRecordingChunks = [...this.pcmPreRoll]
      this.pcmPreRoll = []
      this.pcmPreRollSamples = 0
      this.pcmCapturing = true
      return
    }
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

  private finishCapture(voicedMs: number) {
    const metaBase = { wasInterrupting: this.segmentStartedDuringPlayback, voicedMs }
    this.segmentStartedDuringPlayback = false
    this.segmentVoicedFrames = 0

    if (this.pcmCapturing) {
      this.pcmCapturing = false
      const chunks = this.pcmRecordingChunks
      this.pcmRecordingChunks = []
      let total = 0
      for (const chunk of chunks) total += chunk.length
      if (total === 0) return
      const merged = new Float32Array(total)
      let offset = 0
      for (const chunk of chunks) {
        merged.set(chunk, offset)
        offset += chunk.length
      }
      const wav = encodeMonoPcmWav(merged)
      if (wav.size >= MIN_SEGMENT_BYTES) {
        this.callbacks.onSegment(wav, { ...metaBase, mediaType: "audio/wav" })
      } else {
        this.callbacks.onSpeechAbort?.()
      }
      return
    }

    const recorder = this.recorder
    this.recorder = null
    if (!recorder || recorder.state === "inactive") return
    recorder.onstop = () => {
      const blob = new Blob(this.chunks, { type: WEBM_OPUS_MIME_TYPE })
      this.chunks = []
      if (blob.size >= MIN_SEGMENT_BYTES) {
        this.callbacks.onSegment(blob, { ...metaBase, mediaType: WEBM_OPUS_MIME_TYPE })
      } else {
        this.callbacks.onSpeechAbort?.()
      }
    }
    try {
      recorder.stop()
    } catch {
      this.chunks = []
    }
  }

  private abortCapture() {
    this.pcmCapturing = false
    this.pcmRecordingChunks = []
    this.segmentStartedDuringPlayback = false
    this.segmentVoicedFrames = 0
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

type QueuedAudioItem = {
  blob: Blob
  text: string
}

type SuspendedVoicePlayback = {
  buffer: AudioBuffer | null
  audio: HTMLAudioElement | null
  url: string | null
  pausedAt: number
  currentItem: QueuedAudioItem | null
  remainingQueue: QueuedAudioItem[]
  onPlayingChange: ((playing: boolean) => void) | null
  onError: ((error: unknown) => void) | null
  spokenTexts: string[]
}

const DUCK_FADE_MS = 85
const RESUME_FADE_MS = 120
const RESUME_REWIND_SEC = 0.35

export class EmbeddedVoicePlayer {
  private audioCtx: AudioContext | null = null
  private currentSource: AudioBufferSourceNode | null = null
  private currentGain: GainNode | null = null
  private currentBuffer: AudioBuffer | null = null
  private currentBufferStartedAt = 0
  private currentBufferOffset = 0
  private currentAudio: HTMLAudioElement | null = null
  private sharedAudioElement: HTMLAudioElement | null = null
  private currentUrl: string | null = null
  private currentItem: QueuedAudioItem | null = null
  private currentPlayResolve: (() => void) | null = null
  private runToken = 0
  private queue: QueuedAudioItem[] = []
  private draining = false
  private onPlayingChange: ((playing: boolean) => void) | null = null
  private onError: ((error: unknown) => void) | null = null
  private spokenTexts: string[] = []
  private suspended: SuspendedVoicePlayback | null = null
  private fadeTimer: number | null = null
  private safetyTimer: number | null = null
  private pendingBlocked: QueuedAudioItem[] = []

  needsUnlock(): boolean {
    if (this.pendingBlocked.length > 0) return true
    if (!this.audioCtx) return true
    return (this.audioCtx.state as string) !== "running"
  }

  unlock() {
    if (typeof window === "undefined") return
    const Ctor =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
    if (Ctor) {
      try {
        if (!this.audioCtx || this.audioCtx.state === "closed") {
          this.audioCtx = new Ctor()
        }
        if ((this.audioCtx.state as string) !== "running") {
          void this.audioCtx.resume().catch(() => {})
        }
        const silent = this.audioCtx.createBuffer(1, 1, 22_050)
        const src = this.audioCtx.createBufferSource()
        src.buffer = silent
        src.connect(this.audioCtx.destination)
        src.start(0)
      } catch {
        // ignore in headless/test runtimes
      }
    }
    if (!this.sharedAudioElement && typeof Audio !== "undefined") {
      try {
        const el = new Audio()
        el.setAttribute("playsinline", "true")
        this.sharedAudioElement = el
      } catch {
        // ignore
      }
    }
    if (this.pendingBlocked.length > 0 && this.onPlayingChange) {
      const deferred = this.pendingBlocked
      this.pendingBlocked = []
      const onPlaying = this.onPlayingChange
      const onErr = this.onError ?? undefined
      for (const item of deferred) {
        this.enqueueBlob(item.blob, item.text, onPlaying, onErr)
      }
    }
  }

  playFeedbackCue(cue: VoiceFeedbackCue): boolean {
    const ctx = this.ensureAudioContext()
    if (!ctx) return false
    return scheduleVoiceFeedbackCue(ctx, cue)
  }

  enqueueBlob(
    blob: Blob,
    text: string,
    onPlayingChange: (playing: boolean) => void,
    onError?: (error: unknown) => void,
  ) {
    this.discardSuspended()
    this.onPlayingChange = onPlayingChange
    if (onError) this.onError = onError
    this.queue.push({ blob, text })
    void this.drainQueue()
  }

  duckAndPause(): InterruptedPlaybackContext {
    this.clearFadeTimer()
    const spokenText = this.spokenTexts.join(" ").trim()
    const unspokenParts: string[] = []
    if (this.currentItem?.text) unspokenParts.push(this.currentItem.text)
    for (const item of this.queue) {
      if (item.text) unspokenParts.push(item.text)
    }
    const unspokenText = unspokenParts.join(" ").trim()

    const buffer = this.currentBuffer
    const source = this.currentSource
    const gain = this.currentGain
    const ctx = this.audioCtx
    const bufferElapsed =
      buffer && ctx
        ? Math.max(0, Math.min(buffer.duration, this.currentBufferOffset + (ctx.currentTime - this.currentBufferStartedAt)))
        : 0
    const audio = this.currentAudio
    const url = this.currentUrl
    const currentItem = this.currentItem
    const remainingQueue = this.queue
    const onPlayingChange = this.onPlayingChange
    const onError = this.onError
    const spokenCopy = [...this.spokenTexts]

    this.runToken += 1
    this.queue = []
    this.draining = false
    this.currentSource = null
    this.currentGain = null
    this.currentBuffer = null
    this.currentBufferStartedAt = 0
    this.currentBufferOffset = 0
    this.currentAudio = null
    this.currentUrl = null
    this.currentItem = null
    this.spokenTexts = []

    const resolvePending = this.currentPlayResolve
    this.currentPlayResolve = null
    resolvePending?.()

    const hasSuspendedAudio = Boolean(buffer || audio || remainingQueue.length > 0)
    if (source && gain && ctx) {
      source.onended = null
      const nowTime = ctx.currentTime
      try {
        gain.gain.cancelScheduledValues(nowTime)
        gain.gain.setValueAtTime(gain.gain.value, nowTime)
        gain.gain.linearRampToValueAtTime(0, nowTime + DUCK_FADE_MS / 1000)
        source.stop(nowTime + DUCK_FADE_MS / 1000 + 0.01)
      } catch {
        try {
          source.stop()
        } catch {
          // ignore
        }
      }
      this.suspended = hasSuspendedAudio
        ? {
            buffer,
            audio: null,
            url: null,
            pausedAt: bufferElapsed,
            currentItem,
            remainingQueue,
            onPlayingChange,
            onError,
            spokenTexts: spokenCopy,
          }
        : null
    } else if (audio) {
      audio.onended = null
      audio.onerror = null
      const pausedAt = Number.isFinite(audio.currentTime) ? audio.currentTime : 0
      this.fadeVolume(audio, audio.volume, 0, DUCK_FADE_MS, () => {
        try {
          audio.pause()
        } catch {
          // ignore
        }
      })
      this.suspended = hasSuspendedAudio
        ? {
            buffer: null,
            audio,
            url,
            pausedAt,
            currentItem,
            remainingQueue,
            onPlayingChange,
            onError,
            spokenTexts: spokenCopy,
          }
        : null
    } else if (remainingQueue.length > 0) {
      this.suspended = {
        buffer: null,
        audio: null,
        url: null,
        pausedAt: 0,
        currentItem: null,
        remainingQueue,
        onPlayingChange,
        onError,
        spokenTexts: spokenCopy,
      }
    } else {
      this.suspended = null
    }

    onPlayingChange?.(false)
    return { spokenText, unspokenText, hasSuspendedAudio }
  }

  resumeSuspended(): boolean {
    const snap = this.suspended
    if (!snap) return false
    this.suspended = null

    const token = ++this.runToken
    this.onPlayingChange = snap.onPlayingChange
    this.onError = snap.onError
    this.spokenTexts = [...snap.spokenTexts]
    this.queue = [...snap.remainingQueue]

    if (snap.buffer && snap.currentItem) {
      const buffer = snap.buffer
      const item = snap.currentItem
      const offset = Math.max(0, Math.min(Math.max(0, buffer.duration - 0.05), snap.pausedAt - RESUME_REWIND_SEC))
      this.currentItem = item
      this.draining = true
      snap.onPlayingChange?.(true)
      void (async () => {
        try {
          await this.playAudioBuffer(buffer, token, offset, RESUME_FADE_MS)
          if (this.runToken !== token) return
          if (item.text) this.spokenTexts.push(item.text)
          this.currentItem = null
        } catch (error) {
          if (this.runToken === token) this.onError?.(error)
        } finally {
          if (this.runToken === token) {
            this.draining = false
            if (this.queue.length > 0) {
              void this.drainQueue()
            } else {
              this.cleanupAudio()
              snap.onPlayingChange?.(false)
            }
          }
        }
      })()
      return true
    }

    if (snap.audio && snap.currentItem) {
      const audio = snap.audio
      const item = snap.currentItem
      this.currentAudio = audio
      this.currentUrl = snap.url
      this.currentItem = item
      this.draining = true
      snap.onPlayingChange?.(true)
      void (async () => {
        try {
          await new Promise<void>((resolve, reject) => {
            if (this.runToken !== token) {
              resolve()
              return
            }
            this.currentPlayResolve = resolve
            audio.onended = () => {
              this.currentPlayResolve = null
              this.cleanupAudio()
              resolve()
            }
            audio.onerror = () => {
              this.currentPlayResolve = null
              this.cleanupAudio()
              reject(new Error("Resumed audio playback failed"))
            }
            try {
              audio.currentTime = Math.max(0, snap.pausedAt - RESUME_REWIND_SEC)
            } catch {
              // ignore
            }
            audio.volume = 0
            audio
              .play()
              .then(() => {
                if (this.runToken === token) this.fadeVolume(audio, 0, 1, RESUME_FADE_MS)
              })
              .catch((err) => {
                this.currentPlayResolve = null
                this.cleanupAudio()
                reject(err)
              })
          })
          if (this.runToken !== token) return
          if (item.text) this.spokenTexts.push(item.text)
          this.currentItem = null
        } catch (error) {
          if (this.runToken === token) this.onError?.(error)
        } finally {
          if (this.runToken === token) {
            this.draining = false
            if (this.queue.length > 0) {
              void this.drainQueue()
            } else {
              this.cleanupAudio()
              snap.onPlayingChange?.(false)
            }
          }
        }
      })()
      return true
    }

    if (this.queue.length > 0) {
      void this.drainQueue()
      return true
    }
    return false
  }

  hasSuspendedPlayback(): boolean {
    return this.suspended !== null
  }

  discardSuspended() {
    const snap = this.suspended
    if (!snap) return
    this.suspended = null
    if (snap.audio) {
      snap.audio.onended = null
      snap.audio.onerror = null
      try {
        snap.audio.pause()
      } catch {
        // ignore
      }
      if (snap.audio !== this.sharedAudioElement) snap.audio.src = ""
    }
    if (snap.url) URL.revokeObjectURL(snap.url)
  }

  stop() {
    this.clearFadeTimer()
    this.clearSafetyTimer()
    this.pendingBlocked = []
    this.discardSuspended()
    this.runToken += 1
    this.queue = []
    this.draining = false
    this.currentItem = null
    this.spokenTexts = []
    const resolvePending = this.currentPlayResolve
    this.currentPlayResolve = null
    resolvePending?.()
    this.cleanupAudio()
  }

  private async drainQueue() {
    if (this.draining) return
    this.draining = true
    const token = this.runToken
    const onPlayingChange = this.onPlayingChange
    onPlayingChange?.(true)
    try {
      while (this.queue.length > 0) {
        if (this.runToken !== token) return
        const item = this.queue.shift()!
        this.currentItem = item
        await this.playBlob(item, token)
        if (this.runToken !== token) return
        if (item.text) this.spokenTexts.push(item.text)
        this.currentItem = null
      }
    } catch (error) {
      if (this.runToken === token) this.onError?.(error)
    } finally {
      this.draining = false
      if (this.runToken === token) {
        this.currentItem = null
        if (this.queue.length > 0) {
          void this.drainQueue()
        } else {
          this.cleanupAudio()
          onPlayingChange?.(false)
        }
      }
    }
  }

  private async playBlob(item: QueuedAudioItem, token: number): Promise<void> {
    if (this.runToken !== token) return
    const ctx = this.ensureAudioContext()
    if (ctx && typeof ctx.decodeAudioData === "function") {
      const running = await this.resumeBounded(ctx)
      if (this.runToken !== token) return
      if (running) {
        try {
          const raw = await item.blob.arrayBuffer()
          if (this.runToken !== token) return
          const decoded = await ctx.decodeAudioData(raw.slice(0))
          if (this.runToken !== token) return
          await this.playAudioBuffer(decoded, token, 0, 0)
          return
        } catch {
          // fall back to HTMLAudioElement
        }
      }
    }
    try {
      await this.playViaElement(item.blob, token)
    } catch (error) {
      if (isAutoplayBlockedError(error)) {
        if (this.pendingBlocked.length >= 3) this.pendingBlocked.shift()
        this.pendingBlocked.push(item)
        return
      }
      throw error
    }
  }

  private ensureAudioContext(): AudioContext | null {
    if (typeof window === "undefined") return null
    const Ctor =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
    if (!Ctor) return null
    try {
      if (!this.audioCtx || this.audioCtx.state === "closed") {
        this.audioCtx = new Ctor()
      }
      return this.audioCtx
    } catch {
      return null
    }
  }

  private async resumeBounded(ctx: AudioContext, timeoutMs = 250): Promise<boolean> {
    if ((ctx.state as string) === "running") return true
    try {
      await Promise.race([
        ctx.resume(),
        new Promise<void>((resolve) => window.setTimeout(resolve, timeoutMs)),
      ])
    } catch {
      return false
    }
    return (ctx.state as string) === "running"
  }

  private playAudioBuffer(
    buffer: AudioBuffer,
    token: number,
    offsetSec: number,
    fadeInMs: number,
  ): Promise<void> {
    return new Promise((resolve, reject) => {
      if (this.runToken !== token) {
        resolve()
        return
      }
      const ctx = this.ensureAudioContext()
      if (!ctx) {
        reject(new Error("AudioContext unavailable"))
        return
      }
      this.cleanupAudio()
      try {
        const source = ctx.createBufferSource()
        const gain = ctx.createGain()
        source.buffer = buffer
        source.connect(gain)
        gain.connect(ctx.destination)
        const nowTime = ctx.currentTime
        if (fadeInMs > 0) {
          gain.gain.setValueAtTime(0, nowTime)
          gain.gain.linearRampToValueAtTime(1, nowTime + fadeInMs / 1000)
        } else {
          gain.gain.setValueAtTime(1, nowTime)
        }
        this.currentSource = source
        this.currentGain = gain
        this.currentBuffer = buffer
        this.currentBufferOffset = offsetSec
        this.currentBufferStartedAt = nowTime
        this.currentPlayResolve = resolve

        const finish = () => {
          this.clearSafetyTimer()
          if (this.currentPlayResolve === resolve) this.currentPlayResolve = null
          if (this.currentSource === source) {
            this.currentSource = null
            this.currentGain = null
            this.currentBuffer = null
          }
          resolve()
        }
        source.onended = finish
        const remainingMs = Math.max(400, (buffer.duration - Math.max(0, offsetSec)) * 1000 + 1500)
        this.clearSafetyTimer()
        this.safetyTimer = window.setTimeout(() => {
          if (this.runToken === token && this.currentSource === source) finish()
        }, remainingMs)
        source.start(0, Math.max(0, offsetSec))
      } catch (error) {
        this.cleanupAudio()
        reject(error)
      }
    })
  }

  private playViaElement(blob: Blob, token: number): Promise<void> {
    return new Promise((resolve, reject) => {
      if (this.runToken !== token) {
        resolve()
        return
      }
      this.cleanupAudio()
      const url = URL.createObjectURL(blob)
      const audio = this.sharedAudioElement ?? new Audio()
      audio.setAttribute("playsinline", "true")
      audio.volume = 1
      audio.src = url
      this.currentUrl = url
      this.currentAudio = audio
      this.currentPlayResolve = resolve
      audio.onended = () => {
        this.currentPlayResolve = null
        this.cleanupAudio()
        resolve()
      }
      audio.onerror = () => {
        this.currentPlayResolve = null
        this.cleanupAudio()
        reject(new Error("Audio playback failed"))
      }
      audio.play().catch((error) => {
        this.currentPlayResolve = null
        this.cleanupAudio()
        reject(error)
      })
    })
  }

  private fadeVolume(
    audio: HTMLAudioElement,
    from: number,
    to: number,
    durationMs: number,
    onDone?: () => void,
  ) {
    this.clearFadeTimer()
    if (durationMs <= 0) {
      audio.volume = Math.max(0, Math.min(1, to))
      onDone?.()
      return
    }
    const steps = Math.max(1, Math.round(durationMs / 16))
    let step = 0
    this.fadeTimer = window.setInterval(() => {
      step += 1
      const progress = Math.min(1, step / steps)
      try {
        audio.volume = Math.max(0, Math.min(1, from + (to - from) * progress))
      } catch {
        // ignore
      }
      if (progress >= 1) {
        this.clearFadeTimer()
        onDone?.()
      }
    }, 16)
  }

  private clearFadeTimer() {
    if (this.fadeTimer !== null) {
      window.clearInterval(this.fadeTimer)
      this.fadeTimer = null
    }
  }

  private clearSafetyTimer() {
    if (this.safetyTimer !== null) {
      window.clearTimeout(this.safetyTimer)
      this.safetyTimer = null
    }
  }

  private cleanupAudio() {
    this.clearSafetyTimer()
    if (this.currentSource) {
      this.currentSource.onended = null
      try {
        this.currentSource.stop()
      } catch {
        // ignore
      }
      try {
        this.currentSource.disconnect()
      } catch {
        // ignore
      }
      this.currentSource = null
    }
    if (this.currentGain) {
      try {
        this.currentGain.disconnect()
      } catch {
        // ignore
      }
      this.currentGain = null
    }
    this.currentBuffer = null
    this.currentBufferStartedAt = 0
    this.currentBufferOffset = 0
    if (this.currentAudio) {
      this.currentAudio.onended = null
      this.currentAudio.onerror = null
      this.currentAudio.pause()
      if (this.currentAudio !== this.sharedAudioElement) this.currentAudio.src = ""
      this.currentAudio = null
    }
    if (this.currentUrl) {
      URL.revokeObjectURL(this.currentUrl)
      this.currentUrl = null
    }
  }
}
