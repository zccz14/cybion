import { WEBM_OPUS_MIME_TYPE } from "../audio.ts"
import {
  createSnrGateState,
  stepSnrGate,
  VAD_FRAME_MS,
  type PresenceMode,
  type SnrGateState,
  type VoiceServerEvent,
} from "./voice-desk.ts"

export type VoiceSegmentMeta = {
  wasInterrupting: boolean
  voicedMs: number
  mediaType: string
}

export type VoiceCaptureCallbacks = {
  onLevels: (bars: number[]) => void
  onSpeechStart: (info: { duringPlayback: boolean }) => void
  onBargeInConfirm?: () => void
  onSpeechAbort?: () => void
  onSegment: (audio: Blob, meta: VoiceSegmentMeta) => void
  onError: (message: string) => void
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

export type InterruptedPlaybackContext = {
  spokenText: string
  unspokenText: string
  hasSuspendedAudio: boolean
}

const BAR_COUNT = 24
const MIN_SEGMENT_BYTES = 1200
const TARGET_PCM_SAMPLE_RATE = 16_000
const PRE_ROLL_MS = 350
const PRE_ROLL_SAMPLES = Math.round((TARGET_PCM_SAMPLE_RATE * PRE_ROLL_MS) / 1000)
const DUCK_FADE_MS = 85
const RESUME_FADE_MS = 120
const RESUME_REWIND_SEC = 0.35

export type WakeChimeNote = {
  freqHz: number
  startOffsetSec: number
  durationSec: number
  peakGain: number
}

/**
 * Gentle two-note ascending fifth (D5 -> A5, ~155ms total) played once when
 * Shared-room mode transitions from cold standby into the 45s hot window.
 */
export const WAKE_CHIME_NOTES: readonly WakeChimeNote[] = [
  { freqHz: 587.33, startOffsetSec: 0, durationSec: 0.075, peakGain: 0.14 },
  { freqHz: 880.0, startOffsetSec: 0.055, durationSec: 0.1, peakGain: 0.16 },
]

export function scheduleWakeChime(ctx: AudioContext): boolean {
  try {
    if ((ctx.state as string) !== "running") {
      void ctx.resume().catch(() => {})
    }
    const baseTime = ctx.currentTime + 0.005
    for (const note of WAKE_CHIME_NOTES) {
      const osc = ctx.createOscillator()
      const gain = ctx.createGain()
      osc.type = "sine"
      osc.frequency.setValueAtTime(note.freqHz, baseTime + note.startOffsetSec)
      const startAt = baseTime + note.startOffsetSec
      const attackAt = startAt + 0.008
      const endAt = startAt + note.durationSec
      gain.gain.setValueAtTime(0.0001, startAt)
      gain.gain.linearRampToValueAtTime(note.peakGain, attackAt)
      gain.gain.exponentialRampToValueAtTime(0.0001, endAt)
      osc.connect(gain)
      gain.connect(ctx.destination)
      osc.onended = () => {
        try {
          osc.disconnect()
          gain.disconnect()
        } catch {
          // ignore disconnect errors
        }
      }
      osc.start(startAt)
      osc.stop(endAt + 0.01)
    }
    return true
  } catch {
    return false
  }
}

export type VoiceFeedbackCue =
  | "call_start"
  | "call_end"
  | "turn_ack"
  | "mic_mute"
  | "mic_unmute"
  | "interrupt"

export type VoiceFeedbackNote = {
  freqHz: number
  startOffsetSec: number
  durationSec: number
  peakGain: number
}

export const VOICE_FEEDBACK_CUES: Record<VoiceFeedbackCue, readonly VoiceFeedbackNote[]> = {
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
        try {
          osc.disconnect()
          gain.disconnect()
        } catch {
          // ignore disconnect errors
        }
      }
      osc.start(startAt)
      osc.stop(endAt + 0.01)
    }
    return true
  } catch {
    return false
  }
}

/**
 * Linear-interpolation downsampler from browser AudioContext rate (typically 44.1/48kHz)
 * to 16kHz mono float samples for crisp, low-overhead STT WAV encoding.
 */
export function downsampleFloat32(
  input: Float32Array,
  inputRate: number,
  targetRate: number = TARGET_PCM_SAMPLE_RATE,
): Float32Array {
  if (input.length === 0 || inputRate <= 0) return new Float32Array(0)
  if (inputRate <= targetRate) return new Float32Array(input)
  const ratio = inputRate / targetRate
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

/**
 * Encodes 16kHz mono Float32 PCM samples into a standard RIFF PCM16 WAV Blob.
 * Zero startup latency compared to MediaRecorder, allowing lossless 350ms pre-roll.
 */
export function encodeMonoPcmWav(
  samples: Float32Array,
  sampleRate: number = TARGET_PCM_SAMPLE_RATE,
): Blob {
  const byteRate = sampleRate * 2
  const dataBytes = samples.length * 2
  const buffer = new ArrayBuffer(44 + dataBytes)
  const view = new DataView(buffer)

  const writeAscii = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i += 1) {
      view.setUint8(offset + i, text.charCodeAt(i))
    }
  }
  writeAscii(0, "RIFF")
  view.setUint32(4, 36 + dataBytes, true)
  writeAscii(8, "WAVE")
  writeAscii(12, "fmt ")
  view.setUint32(16, 16, true) // PCM fmt chunk size
  view.setUint16(20, 1, true)  // PCM format
  view.setUint16(22, 1, true)  // mono
  view.setUint32(24, sampleRate, true)
  view.setUint32(28, byteRate, true)
  view.setUint16(32, 2, true)  // block align
  view.setUint16(34, 16, true) // 16-bit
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

  // Compute speech-band (300Hz-3400Hz) energy ratio to reject low-frequency thumps & mic bumps.
  let totalEnergy = 0
  let voiceEnergy = 0
  const binHz = sampleRate > 0 && fftSize > 0 ? sampleRate / fftSize : 93.75
  for (let i = 0; i < freqData.length; i += 1) {
    const mag = freqData[i] / 255
    const energy = mag * mag
    totalEnergy += energy
    const hz = i * binHz
    if (hz >= 300 && hz <= 3400) {
      voiceEnergy += energy
    }
  }
  const voiceBandRatio = totalEnergy > 1e-6 ? voiceEnergy / totalEnergy : 1
  return { rms, bars, voiceBandRatio }
}

/**
 * Browser microphone controller supporting continuous hysteresis SNR-gated VAD
 * with a 350ms PCM pre-roll ring buffer (zero lost first syllables) and manual
 * Push-to-Talk recording. Falls back seamlessly to WebM/Opus MediaRecorder if
 * PCM capture is unavailable.
 */
export class VoiceCaptureEngine {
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
  private gate: SnrGateState = createSnrGateState()
  private muted = false
  private vadEnabled = true
  private presenceMode: PresenceMode = "solo"
  private playbackActive = false
  private manualActive = false
  private segmentStartedDuringPlayback = false
  private segmentVoicedFrames = 0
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
    if (this.muted && (this.pcmCapturing || this.recorder?.state === "recording")) {
      this.abortCapture()
      this.gate = createSnrGateState()
    }
  }

  async start(): Promise<void> {
    if (this.stream) return
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
        channelCount: 1,
      },
    })
    const context = new AudioContext()
    const source = context.createMediaStreamSource(stream)
    const analyser = context.createAnalyser()
    analyser.fftSize = 512
    analyser.smoothingTimeConstant = 0.55
    source.connect(analyser)

    // Attach PCM ring-buffer tap (muted output gain = 0 so browser schedules audio callbacks
    // without audible loopback). Preserves 350ms before speech_start so opening words never clip.
    this.pcmActive = false
    if (typeof context.createScriptProcessor === "function") {
      try {
        const processor = context.createScriptProcessor(2048, 1, 1)
        const silentGain = context.createGain()
        silentGain.gain.value = 0
        processor.onaudioprocess = (event) => {
          if (this.muted) return
          const channel = event.inputBuffer.getChannelData(0)
          const downsampled = downsampleFloat32(channel, context.sampleRate, TARGET_PCM_SAMPLE_RATE)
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

    if (!this.processor && (typeof MediaRecorder === "undefined" || !MediaRecorder.isTypeSupported(WEBM_OPUS_MIME_TYPE))) {
      stream.getTracks().forEach((track) => track.stop())
      void context.close().catch(() => {})
      throw new Error("UNSUPPORTED_MEDIA_RECORDER")
    }

    this.stream = stream
    this.context = context
    this.analyser = analyser
    this.gate = createSnrGateState()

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

      if (!this.vadEnabled || this.manualActive) return

      const prevGate = this.gate
      const step = stepSnrGate(prevGate, rms, {
        playbackActive: this.playbackActive,
        presenceMode: this.presenceMode,
        voiceBandRatio,
      })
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
        const voicedFrames = Math.max(this.segmentVoicedFrames, prevGate.voicedFrames)
        this.finishCapture(voicedFrames * VAD_FRAME_MS)
      } else if (step.next.speaking) {
        this.segmentVoicedFrames = step.next.voicedFrames
      }
    }, VAD_FRAME_MS)
  }

  startManualHold() {
    if (!this.stream || this.muted) return
    this.manualActive = true
    this.segmentStartedDuringPlayback = this.playbackActive
    this.segmentVoicedFrames = 10
    this.callbacks.onSpeechStart({ duringPlayback: this.segmentStartedDuringPlayback })
    if (this.segmentStartedDuringPlayback) {
      this.callbacks.onBargeInConfirm?.()
    }
    this.beginCapture()
  }

  stopManualHold() {
    if (!this.manualActive) return
    this.manualActive = false
    this.finishCapture(Math.max(400, this.segmentVoicedFrames * VAD_FRAME_MS))
  }

  stop() {
    if (this.timer !== null) {
      window.clearInterval(this.timer)
      this.timer = null
    }
    this.manualActive = false
    this.abortCapture()
    this.pcmPreRoll = []
    this.pcmPreRollSamples = 0
    this.pcmActive = false
    try {
      this.processor?.disconnect()
      this.silentGain?.disconnect()
    } catch {
      // ignore disconnect errors
    }
    this.processor = null
    this.silentGain = null
    this.stream?.getTracks().forEach((track) => track.stop())
    this.stream = null
    void this.context?.close().catch(() => {})
    this.context = null
    this.analyser = null
    this.gate = createSnrGateState()
  }

  private beginCapture() {
    if (this.pcmActive) {
      if (this.pcmCapturing) return
      // Prepend the 350ms ring buffer so the user's opening syllables are never clipped.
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
    const metaBase = {
      wasInterrupting: this.segmentStartedDuringPlayback,
      voicedMs,
    }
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
      const wav = encodeMonoPcmWav(merged, TARGET_PCM_SAMPLE_RATE)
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

export type BlobPlaybackOutcome = "played" | "interrupted" | "autoplay_blocked"

type SpeechQueueItem = {
  text: string
  isFiller: boolean
  promise: Promise<Blob>
  onSettled?: (outcome: BlobPlaybackOutcome) => void
}

type SuspendedPlayback = {
  // Web Audio resume payload (preferred — works on iOS Safari with real GainNode fades)
  buffer: AudioBuffer | null
  // HTMLAudioElement fallback payload
  audio: HTMLAudioElement | null
  url: string | null
  pausedAt: number
  currentItem: SpeechQueueItem | null
  remainingQueue: SpeechQueueItem[]
  abortController: AbortController | null
  onPlayingChange: ((playing: boolean) => void) | null
  onError: ((error: unknown) => void) | null
  spokenSentences: string[]
}

/**
 * Pipelined sentence-by-sentence TTS player with:
 * 1) Single gesture-unlocked Web Audio `AudioContext` + `GainNode` playback so
 *    iOS Safari / mobile browsers never throw `NotAllowedError` on async SSE/fetch
 *    sentences and support true smooth volume fades (iOS HTMLAudioElement.volume is read-only);
 * 2) Parallel prefetch of upcoming sentences while the current sentence plays;
 * 3) Two-stage soft barge-in (`duckAndPause` with 85ms fade-out) that preserves
 *    remaining sentences for seamless `resumeSuspended` (350ms rewind + 120ms fade-in);
 * 4) Exact spoken vs unspoken sentence tracking for seamless interruption context.
 */
export class SentenceSpeechPlayer {
  private audioCtx: AudioContext | null = null
  private currentSource: AudioBufferSourceNode | null = null
  private currentGain: GainNode | null = null
  private currentBuffer: AudioBuffer | null = null
  private currentBufferStartedAt = 0
  private currentBufferOffset = 0
  private currentAudio: HTMLAudioElement | null = null
  private sharedAudioElement: HTMLAudioElement | null = null
  private currentUrl: string | null = null
  private currentItem: SpeechQueueItem | null = null
  private currentPlayResolve: (() => void) | null = null
  private abortController: AbortController | null = null
  private runToken = 0
  private streamQueue: SpeechQueueItem[] = []
  private streamDraining = false
  private streamOnPlayingChange: ((playing: boolean) => void) | null = null
  private streamOnError: ((error: unknown) => void) | null = null
  private spokenSentences: string[] = []
  private suspended: SuspendedPlayback | null = null
  private fadeTimer: number | null = null
  private playbackSafetyTimer: number | null = null
  private pendingBlockedQueue: {
    blobs: Blob[]
    onPlayingChange: ((playing: boolean) => void) | null
    onError: ((error: unknown) => void) | null
  } | null = null

  /**
   * Call synchronously inside any user gesture (opening Voice Desk, toggling mic,
   * pressing PTT, sending text, clicking replay) to unlock Web Audio on iOS Safari
   * so all subsequent async SSE sentences and fillers play without NotAllowedError.
   */
  needsUnlock(): boolean {
    if (this.pendingBlockedQueue && this.pendingBlockedQueue.blobs.length > 0) return true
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
        // Handle both standard "suspended" and iOS Safari-specific "interrupted" audio session states.
        if ((this.audioCtx.state as string) !== "running") {
          void this.audioCtx.resume().catch(() => {})
        }
        // Play a 1-sample silent buffer inside the gesture to fully arm iOS WebKit audio output.
        const silent = this.audioCtx.createBuffer(1, 1, 22_050)
        const src = this.audioCtx.createBufferSource()
        src.buffer = silent
        src.connect(this.audioCtx.destination)
        src.start(0)
      } catch {
        // ignore if AudioContext is unavailable in headless/test runtimes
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
    // If earlier background playback was blocked by browser autoplay policy, flush it immediately now.
    if (this.pendingBlockedQueue && this.pendingBlockedQueue.blobs.length > 0) {
      const blocked = this.pendingBlockedQueue
      this.pendingBlockedQueue = null
      const onPlaying = blocked.onPlayingChange ?? (() => {})
      for (const blob of blocked.blobs) {
        this.enqueueBlob(blob, onPlaying, blocked.onError ?? undefined)
      }
    }
  }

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
    this.streamOnPlayingChange = onPlayingChange
    onPlayingChange(true)

    const items: SpeechQueueItem[] = clean.map((sentence) => {
      const promise = fetchAudio(sentence, controller.signal)
      promise.catch(() => {})
      return { text: sentence, isFiller: false, promise }
    })
    this.streamQueue = items

    try {
      while (this.streamQueue.length > 0) {
        if (this.runToken !== token || controller.signal.aborted) return false
        const item = this.streamQueue.shift()!
        this.currentItem = item
        const blob = await item.promise
        if (this.runToken !== token || controller.signal.aborted) return false
        await this.playBlob(blob, token)
        if (this.runToken !== token || controller.signal.aborted) return false
        if (!item.isFiller && item.text) this.spokenSentences.push(item.text)
        this.currentItem = null
      }
      return this.runToken === token && !controller.signal.aborted
    } catch (error) {
      if (controller.signal.aborted || this.runToken !== token) return false
      throw error
    } finally {
      if (this.runToken === token) {
        this.currentItem = null
        this.cleanupAudio()
        this.abortController = null
        onPlayingChange(false)
      }
    }
  }

  playFeedbackCue(cue: VoiceFeedbackCue): boolean {
    const ctx = this.ensureAudioContext()
    if (!ctx) return false
    return scheduleVoiceFeedbackCue(ctx, cue)
  }

  /**
   * Appends a pre-synthesized local Blob (such as a cached status prompt)
   * onto the active streaming playback queue so subsequent streamed sentences
   * start immediately after it without an extra stop/start gap.
   */
  /**
   * Plays a brief, non-intrusive ascending chime when cold mode enters the hot
   * conversation window. Uses the gesture-unlocked AudioContext directly so it
   * never disrupts queued speech items.
   */
  playWakeChime(): boolean {
    const ctx = this.ensureAudioContext()
    if (!ctx) return false
    return scheduleWakeChime(ctx)
  }

  enqueueBlob(
    blob: Blob,
    onPlayingChange: (playing: boolean) => void,
    onError?: (error: unknown) => void,
    onSettled?: (outcome: BlobPlaybackOutcome) => void,
  ) {
    this.discardSuspended()
    this.ensureStreamSession(onPlayingChange, onError)
    let settled = false
    const settleOnce = onSettled
      ? (outcome: BlobPlaybackOutcome) => {
          if (settled) return
          settled = true
          onSettled(outcome)
        }
      : undefined
    this.streamQueue.push({
      text: "",
      isFiller: true,
      promise: Promise.resolve(blob),
      onSettled: settleOnce,
    })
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
    this.discardSuspended()
    const controller = this.ensureStreamSession(onPlayingChange, onError)
    const pendingBlob = fetchAudio(clean, controller.signal)
    // Prevent unhandled rejection if barge-in stops playback before this item is dequeued.
    pendingBlob.catch(() => {})
    this.streamQueue.push({ text: clean, isFiller: false, promise: pendingBlob })
    void this.drainStreamQueue()
  }

  /**
   * Stage-1 soft barge-in: smoothly fades the active audio down over 85ms and
   * suspends both the active clip and queued sentences instead of destroying them.
   * Returns an exact spoken/unspoken transcript snapshot for interruption handoff.
   */
  duckAndPause(): InterruptedPlaybackContext {
    this.clearFadeTimer()
    const spokenText = this.spokenSentences.join(" ").trim()
    const unspokenParts: string[] = []
    if (this.currentItem && !this.currentItem.isFiller && this.currentItem.text) {
      unspokenParts.push(this.currentItem.text)
    }
    for (const item of this.streamQueue) {
      if (!item.isFiller && item.text) unspokenParts.push(item.text)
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
    const remainingQueue = this.streamQueue
    const abortController = this.abortController
    const onPlayingChange = this.streamOnPlayingChange
    const onError = this.streamOnError
    const spokenCopy = [...this.spokenSentences]

    if (currentItem?.isFiller) {
      currentItem.onSettled?.("interrupted")
    }
    for (const queued of remainingQueue) {
      if (queued.isFiller) queued.onSettled?.("interrupted")
    }

    // Detach active loop without aborting prefetched audio promises so resume is instant.
    this.runToken += 1
    this.streamQueue = []
    this.streamDraining = false
    this.currentSource = null
    this.currentGain = null
    this.currentBuffer = null
    this.currentBufferStartedAt = 0
    this.currentBufferOffset = 0
    this.currentAudio = null
    this.currentUrl = null
    this.currentItem = null
    this.abortController = null
    this.spokenSentences = []

    const resolvePending = this.currentPlayResolve
    this.currentPlayResolve = null
    resolvePending?.()

    const isResumableWebAudio = Boolean(buffer && currentItem && !currentItem.isFiller)
    const isResumableHtmlAudio = Boolean(audio && currentItem && !currentItem.isFiller)
    const hasResumableQueue = remainingQueue.some((item) => !item.isFiller)
    const hasSuspendedAudio = isResumableWebAudio || isResumableHtmlAudio || hasResumableQueue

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
      if (hasSuspendedAudio) {
        this.suspended = {
          buffer: isResumableWebAudio ? buffer : null,
          audio: null,
          url: null,
          pausedAt: bufferElapsed,
          currentItem: isResumableWebAudio ? currentItem : null,
          remainingQueue: remainingQueue.filter((item) => !item.isFiller),
          abortController,
          onPlayingChange,
          onError,
          spokenSentences: spokenCopy,
        }
      } else {
        abortController?.abort()
        this.suspended = null
      }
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
        if (!isResumableHtmlAudio) {
          audio.src = ""
          if (url) URL.revokeObjectURL(url)
        }
      })
      if (hasSuspendedAudio) {
        this.suspended = {
          buffer: null,
          audio: isResumableHtmlAudio ? audio : null,
          url: isResumableHtmlAudio ? url : null,
          pausedAt,
          currentItem: isResumableHtmlAudio ? currentItem : null,
          remainingQueue: remainingQueue.filter((item) => !item.isFiller),
          abortController,
          onPlayingChange,
          onError,
          spokenSentences: spokenCopy,
        }
      } else {
        abortController?.abort()
        this.suspended = null
      }
    } else if (hasResumableQueue) {
      this.suspended = {
        buffer: null,
        audio: null,
        url: null,
        pausedAt: 0,
        currentItem: null,
        remainingQueue: remainingQueue.filter((item) => !item.isFiller),
        abortController,
        onPlayingChange,
        onError,
        spokenSentences: spokenCopy,
      }
    } else {
      abortController?.abort()
      this.suspended = null
    }

    onPlayingChange?.(false)
    return { spokenText, unspokenText, hasSuspendedAudio }
  }

  /**
   * Resumes a soft-suspended playback after a false trigger or passive backchannel
   * ("嗯嗯", "好的", "go on"): rewinds 350ms on the paused sentence, fades back in
   * smoothly over 120ms, and continues draining queued sentences.
   */
  resumeSuspended(): boolean {
    const snap = this.suspended
    if (!snap) return false
    this.suspended = null

    const token = ++this.runToken
    this.abortController = snap.abortController ?? new AbortController()
    this.streamOnPlayingChange = snap.onPlayingChange
    this.streamOnError = snap.onError
    this.spokenSentences = [...snap.spokenSentences]
    this.streamQueue = [...snap.remainingQueue]

    if (snap.buffer && snap.currentItem) {
      const buffer = snap.buffer
      const item = snap.currentItem
      const resumeOffset = Math.max(0, Math.min(Math.max(0, buffer.duration - 0.05), snap.pausedAt - RESUME_REWIND_SEC))
      this.currentItem = item
      this.streamDraining = true
      snap.onPlayingChange?.(true)

      void (async () => {
        try {
          await this.playAudioBuffer(buffer, token, resumeOffset, RESUME_FADE_MS)
          if (this.runToken !== token) return
          if (!item.isFiller && item.text) this.spokenSentences.push(item.text)
          this.currentItem = null
        } catch (error) {
          if (this.runToken === token && !this.abortController?.signal.aborted) {
            this.streamOnError?.(error)
          }
        } finally {
          if (this.runToken === token) {
            this.streamDraining = false
            if (this.streamQueue.length > 0) {
              void this.drainStreamQueue()
            } else {
              this.cleanupAudio()
              this.abortController = null
              snap.onPlayingChange?.(false)
            }
          }
        }
      })()
      return true
    }

    if (snap.audio && snap.currentItem) {
      const audio = snap.audio
      const url = snap.url
      const item = snap.currentItem
      this.currentAudio = audio
      this.currentUrl = url
      this.currentItem = item
      this.streamDraining = true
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
              // ignore seek failure on non-seekable streams
            }
            audio.volume = 0
            audio
              .play()
              .then(() => {
                if (this.runToken === token) {
                  this.fadeVolume(audio, 0, 1, RESUME_FADE_MS)
                }
              })
              .catch((error) => {
                this.currentPlayResolve = null
                this.cleanupAudio()
                reject(error)
              })
          })
          if (this.runToken !== token) return
          if (!item.isFiller && item.text) this.spokenSentences.push(item.text)
          this.currentItem = null
        } catch (error) {
          if (this.runToken === token && !this.abortController?.signal.aborted) {
            this.streamOnError?.(error)
          }
        } finally {
          if (this.runToken === token) {
            this.streamDraining = false
            if (this.streamQueue.length > 0) {
              void this.drainStreamQueue()
            } else {
              this.cleanupAudio()
              this.abortController = null
              snap.onPlayingChange?.(false)
            }
          }
        }
      })()
      return true
    }

    if (this.streamQueue.length > 0) {
      void this.drainStreamQueue()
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
    snap.abortController?.abort()
    if (snap.audio) {
      snap.audio.onended = null
      snap.audio.onerror = null
      try {
        snap.audio.pause()
      } catch {
        // ignore
      }
      if (snap.audio !== this.sharedAudioElement) {
        snap.audio.src = ""
      }
    }
    if (snap.url) {
      URL.revokeObjectURL(snap.url)
    }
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
      this.spokenSentences = []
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
        const item = this.streamQueue.shift()!
        this.currentItem = item
        const blob = await item.promise
        if (this.runToken !== token || controller?.signal.aborted) {
          item.onSettled?.("interrupted")
          return
        }
        await this.playBlob(blob, token)
        if (this.runToken !== token || controller?.signal.aborted) {
          item.onSettled?.("interrupted")
          return
        }
        item.onSettled?.("played")
        if (!item.isFiller && item.text) this.spokenSentences.push(item.text)
        this.currentItem = null
      }
    } catch (error) {
      if (isAutoplayBlockedError(error)) {
        this.currentItem?.onSettled?.("autoplay_blocked")
      } else {
        this.currentItem?.onSettled?.("interrupted")
      }
      if (this.runToken === token && !controller?.signal.aborted) {
        this.streamOnError?.(error)
      }
    } finally {
      this.streamDraining = false
      if (this.runToken === token) {
        this.currentItem = null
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
    this.clearFadeTimer()
    this.clearPlaybackSafetyTimer()
    this.pendingBlockedQueue = null
    this.discardSuspended()
    if (this.currentItem?.isFiller) {
      this.currentItem.onSettled?.("interrupted")
    }
    for (const queued of this.streamQueue) {
      if (queued.isFiller) queued.onSettled?.("interrupted")
    }
    this.runToken += 1
    this.streamQueue = []
    this.streamDraining = false
    this.currentItem = null
    this.spokenSentences = []
    this.abortController?.abort()
    this.abortController = null
    const resolvePending = this.currentPlayResolve
    this.currentPlayResolve = null
    resolvePending?.()
    this.cleanupAudio()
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
        // ignore audio detached errors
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

  private clearPlaybackSafetyTimer() {
    if (this.playbackSafetyTimer !== null) {
      window.clearTimeout(this.playbackSafetyTimer)
      this.playbackSafetyTimer = null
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

  /**
   * Attempts to move AudioContext into "running" (covering both "suspended" and
   * iOS Safari's "interrupted" session state) with a bounded timeout so an
   * unactivated autoplay context can NEVER deadlock the speech queue silently.
   */
  private async resumeContextBounded(ctx: AudioContext, timeoutMs = 250): Promise<boolean> {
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

  private deferAutoplayBlockedBlob(blob: Blob) {
    if (!this.pendingBlockedQueue) {
      this.pendingBlockedQueue = {
        blobs: [blob],
        onPlayingChange: this.streamOnPlayingChange,
        onError: this.streamOnError,
      }
      return
    }
    // Keep only the latest 3 deferred clips so stale briefings do not pile up.
    if (this.pendingBlockedQueue.blobs.length >= 3) {
      this.pendingBlockedQueue.blobs.shift()
    }
    this.pendingBlockedQueue.blobs.push(blob)
  }

  private async playBlob(blob: Blob, token: number): Promise<void> {
    if (this.runToken !== token) return
    const ctx = this.ensureAudioContext()
    if (ctx && typeof ctx.decodeAudioData === "function") {
      const running = await this.resumeContextBounded(ctx)
      if (this.runToken !== token) return
      if (running) {
        try {
          const raw = await blob.arrayBuffer()
          if (this.runToken !== token) return
          const decoded = await ctx.decodeAudioData(raw.slice(0))
          if (this.runToken !== token) return
          await this.playAudioBuffer(decoded, token, 0, 0)
          return
        } catch {
          // Fall through to HTMLAudioElement if decodeAudioData rejects an exotic container or test stub.
        }
      }
    }
    try {
      await this.playBlobViaElement(blob, token)
    } catch (error) {
      if (isAutoplayBlockedError(error)) {
        // Defer silently until the next user pointer/key gesture unlocks audio; never surface raw NotAllowedError banners.
        this.deferAutoplayBlockedBlob(blob)
        return
      }
      throw error
    }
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
          this.clearPlaybackSafetyTimer()
          if (this.currentPlayResolve === resolve) {
            this.currentPlayResolve = null
          }
          if (this.currentSource === source) {
            this.currentSource = null
            this.currentGain = null
            this.currentBuffer = null
          }
          resolve()
        }
        source.onended = finish
        const remainingMs = Math.max(400, (buffer.duration - Math.max(0, offsetSec)) * 1000 + 1_500)
        this.clearPlaybackSafetyTimer()
        this.playbackSafetyTimer = window.setTimeout(() => {
          if (this.runToken === token && this.currentSource === source) {
            finish()
          }
        }, remainingMs)
        source.start(0, Math.max(0, offsetSec))
      } catch (error) {
        this.cleanupAudio()
        reject(error)
      }
    })
  }

  private playBlobViaElement(blob: Blob, token: number): Promise<void> {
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

  private cleanupAudio() {
    this.clearPlaybackSafetyTimer()
    if (this.currentSource) {
      this.currentSource.onended = null
      try {
        this.currentSource.stop()
      } catch {
        // ignore already-stopped nodes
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
      if (this.currentAudio !== this.sharedAudioElement) {
        this.currentAudio.src = ""
      }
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
