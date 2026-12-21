import { useCallback, useEffect, useRef, useState } from "react"
import type { Thread } from "../api"
import { useCybion } from "../provider"
import { errorMessage } from "../lib/utils"
import {
  consumeThreadVoiceResponse,
  decodeAudioBase64,
  EmbeddedVoiceCapture,
  EmbeddedVoicePlayer,
  isAutoplayBlockedError,
  type InterruptedPlaybackContext,
  type VoiceFeedbackCue,
  type ThreadVoiceServerEvent,
  type VoiceAssistantState,
  type VoiceAssistantTranscript,
  type VoiceSegmentMeta,
} from "../lib/voice-session"

export type UseCybionVoiceOptions = {
  /** Bind an existing Cybion Thread. Omit to auto-create a Thread when the call starts. */
  threadId?: string | null
  /** Optional title used when auto-creating a Thread. */
  title?: string
  /** Thread preset used when auto-creating a Thread. Defaults to `"voice"`. */
  preset?: string
  onThreadCreated?: (thread: Thread) => void
  onStateChange?: (state: VoiceAssistantState) => void
  onTranscript?: (entry: VoiceAssistantTranscript) => void
}

export type CybionVoiceSession = {
  threadId: string | null
  state: VoiceAssistantState
  active: boolean
  connected: boolean
  muted: boolean
  outputMuted: boolean
  levels: number[]
  lastTranscript: VoiceAssistantTranscript | null
  error: string | null
  start: () => Promise<string | null>
  stop: () => void
  toggleCall: () => Promise<void>
  toggleMute: () => void
  toggleOutputMute: () => void
  interrupt: () => void
  sendText: (text: string) => Promise<void>
}

/**
 * Full-duplex black-box voice session attached to one Cybion Thread.
 *
 * The caller either passes an existing `threadId` or lets `start()` create one
 * automatically, then talks continuously. STT, sub-20ms local feedback tones,
 * cached status audio, sentence splitting, TTS synthesis, VAD, and barge-in are handled inside.
 */
export function useCybionVoice(options: UseCybionVoiceOptions = {}): CybionVoiceSession {
  const {
    threadId: externalThreadId = null,
    title,
    preset = "voice",
    onThreadCreated,
    onStateChange,
    onTranscript,
  } = options
  const { client, language } = useCybion()

  const [ownedThreadId, setOwnedThreadId] = useState<string | null>(externalThreadId)
  const resolvedThreadId = externalThreadId ?? ownedThreadId

  const [active, setActive] = useState(false)
  const [connecting, setConnecting] = useState(false)
  const [connected, setConnected] = useState(false)
  const [muted, setMuted] = useState(false)
  const [outputMuted, setOutputMuted] = useState(false)
  const [speaking, setSpeaking] = useState(false)
  const [serverPhase, setServerPhase] = useState<"idle" | "thinking" | "working" | "speaking">("idle")
  const [processing, setProcessing] = useState(false)
  const [levels, setLevels] = useState<number[]>([])
  const [lastTranscript, setLastTranscript] = useState<VoiceAssistantTranscript | null>(null)
  const [error, setError] = useState<string | null>(null)

  const captureRef = useRef<EmbeddedVoiceCapture | null>(null)
  const playerRef = useRef<EmbeddedVoicePlayer | null>(null)
  const threadIdRef = useRef<string | null>(resolvedThreadId)
  const speakingRef = useRef(false)
  const outputMutedRef = useRef(false)
  const userSpeakingRef = useRef(false)
  const processingRef = useRef(false)
  const activeTurnRef = useRef<string | null>(null)
  const suppressedTurnsRef = useRef<Set<string>>(new Set())
  const pendingInterruptRef = useRef<InterruptedPlaybackContext | null>(null)
  const utteranceQueueRef = useRef<Array<{ audio?: Blob; text?: string; meta?: VoiceSegmentMeta }>>([])
  const lastTurnAckCueAtRef = useRef<number>(0)
  const callbacksRef = useRef({ onThreadCreated, onStateChange, onTranscript })
  callbacksRef.current = { onThreadCreated, onStateChange, onTranscript }

  useEffect(() => {
    threadIdRef.current = resolvedThreadId
  }, [resolvedThreadId])

  useEffect(() => {
    speakingRef.current = speaking
  }, [speaking])

  useEffect(() => {
    outputMutedRef.current = outputMuted
  }, [outputMuted])

  const ensurePlayer = useCallback(() => {
    if (!playerRef.current) playerRef.current = new EmbeddedVoicePlayer()
    return playerRef.current
  }, [])

  const playFeedbackCue = useCallback(
    (cue: VoiceFeedbackCue, options?: { minGapMs?: number }): boolean => {
      if (outputMutedRef.current) return false
      if (cue === "turn_ack" && options?.minGapMs) {
        const nowMs = Date.now()
        if (nowMs - lastTurnAckCueAtRef.current < options.minGapMs) return false
        lastTurnAckCueAtRef.current = nowMs
      }
      return ensurePlayer().playFeedbackCue(cue)
    },
    [ensurePlayer],
  )

  const pushTranscript = useCallback((role: "user" | "assistant", text: string) => {
    const clean = text.trim()
    if (!clean) return
    const entry: VoiceAssistantTranscript = { role, text: clean, createdAt: Date.now() }
    setLastTranscript(entry)
    callbacksRef.current.onTranscript?.(entry)
  }, [])

  const suppressActiveTurn = useCallback(() => {
    const turnId = activeTurnRef.current
    if (turnId) {
      suppressedTurnsRef.current.add(turnId)
      if (suppressedTurnsRef.current.size > 32) {
        const oldest = suppressedTurnsRef.current.values().next().value
        if (oldest) suppressedTurnsRef.current.delete(oldest)
      }
      activeTurnRef.current = null
    }
    setServerPhase("idle")
  }, [])

  const ensureThreadId = useCallback(async (): Promise<string> => {
    if (threadIdRef.current) return threadIdRef.current
    const created = await client.createThread({
      preset,
      ...(title ? { title } : {}),
    })
    threadIdRef.current = created.id
    setOwnedThreadId(created.id)
    callbacksRef.current.onThreadCreated?.(created)
    return created.id
  }, [client, preset, title])

  const interrupt = useCallback(() => {
    pendingInterruptRef.current = null
    suppressActiveTurn()
    playerRef.current?.stop()
    setSpeaking(false)
    const tid = threadIdRef.current
    if (tid) {
      void client.threadVoiceInterrupt(tid).catch(() => {})
    }
  }, [client, suppressActiveTurn])

  const submitTurn = useCallback(
    async (item: { audio?: Blob; text?: string; meta?: VoiceSegmentMeta }) => {
      if (processingRef.current) {
        if (utteranceQueueRef.current.length < 4) utteranceQueueRef.current.push(item)
        return
      }
      processingRef.current = true
      setProcessing(true)
      setError(null)
      let current: { audio?: Blob; text?: string; meta?: VoiceSegmentMeta } | undefined = item
      try {
        while (current) {
          const next = current
          current = undefined
          const tid = await ensureThreadId()
          const interruptSnap = pendingInterruptRef.current
          const wasInterrupting = Boolean(next.meta?.wasInterrupting || interruptSnap)
          const form = new FormData()
          if (next.audio) {
            const ext = next.audio.type.includes("wav") ? "wav" : "webm"
            form.append("audio", next.audio, `recording.${ext}`)
          } else if (next.text) {
            form.append("text", next.text)
          }
          form.append("language", language)
          if (wasInterrupting) {
            form.append("was_interrupting", "true")
            if (interruptSnap?.spokenText) form.append("interrupted_spoken", interruptSnap.spokenText)
            if (interruptSnap?.unspokenText) form.append("interrupted_unspoken", interruptSnap.unspokenText)
          }
          const result = await client.threadVoiceUtterance(tid, form)
          if (result.resumed_playback) {
            pendingInterruptRef.current = null
            if (playerRef.current?.hasSuspendedPlayback()) {
              playerRef.current.resumeSuspended()
            }
          } else if (result.ignored) {
            if (pendingInterruptRef.current && playerRef.current?.hasSuspendedPlayback()) {
              pendingInterruptRef.current = null
              playerRef.current.resumeSuspended()
            }
          } else if (result.accepted) {
            pendingInterruptRef.current = null
            playerRef.current?.discardSuspended()
            if (result.transcript) pushTranscript("user", result.transcript)
            if (result.turn_id) {
              activeTurnRef.current = result.turn_id
              suppressedTurnsRef.current.delete(result.turn_id)
            }
            setServerPhase("thinking")
          }
          if (utteranceQueueRef.current.length > 0) {
            current = utteranceQueueRef.current.shift()
          }
        }
      } catch (err) {
        const msg = errorMessage(err)
        if (/NO_WORDS|NO_SPEECH|AUDIO_TOO_SHORT/i.test(msg)) {
          pendingInterruptRef.current = null
          if (playerRef.current?.hasSuspendedPlayback()) {
            playerRef.current.resumeSuspended()
          }
        } else {
          setError(msg)
        }
      } finally {
        processingRef.current = false
        setProcessing(false)
      }
    },
    [client, ensureThreadId, language, pushTranscript],
  )

  const handleServerEvent = useCallback(
    (event: ThreadVoiceServerEvent) => {
      if (event.turn_id && suppressedTurnsRef.current.has(event.turn_id)) return
      if (activeTurnRef.current && event.turn_id && activeTurnRef.current !== event.turn_id) return

      if (event.event_type === "speech") {
        if (event.turn_id) activeTurnRef.current = event.turn_id
        const text = (event.text ?? "").trim()
        if (text) pushTranscript("assistant", text)
        if (outputMutedRef.current || userSpeakingRef.current) return
        if (event.audio_base64) {
          try {
            const blob = decodeAudioBase64(event.audio_base64, event.media_type ?? "audio/wav")
            ensurePlayer().enqueueBlob(
              blob,
              text,
              (isPlaying) => setSpeaking(isPlaying),
              (err) => {
                if (!isAutoplayBlockedError(err)) setError(errorMessage(err))
              },
            )
          } catch (err) {
            setError(errorMessage(err))
          }
        }
        return
      }

      if (event.event_type === "state") {
        if (event.state === "thinking" || event.state === "working" || event.state === "speaking" || event.state === "idle") {
          setServerPhase(event.state)
        }
        return
      }

      if (event.event_type === "done") {
        setServerPhase("idle")
        return
      }

      if (event.event_type === "error") {
        setServerPhase("idle")
        if (event.message) setError(event.message)
      }
    },
    [ensurePlayer, pushTranscript],
  )

  useEffect(() => {
    if (!active || !resolvedThreadId) {
      setConnected(false)
      return
    }
    let alive = true
    let controller = new AbortController()
    let retryTimer: number | null = null

    const connect = async () => {
      if (!alive) return
      controller = new AbortController()
      try {
        const response = await client.openThreadVoiceStream(resolvedThreadId, language, controller.signal)
        if (!alive) return
        setConnected(true)
        await consumeThreadVoiceResponse(response, controller.signal, {
          onReady: () => {
            if (alive) setConnected(true)
          },
          onEvent: (event) => {
            if (alive) handleServerEvent(event)
          },
        })
      } catch {
        // retry silently unless stopped
      } finally {
        if (alive) {
          setConnected(false)
          retryTimer = window.setTimeout(() => void connect(), 3_000)
        }
      }
    }
    void connect()
    return () => {
      alive = false
      if (retryTimer !== null) window.clearTimeout(retryTimer)
      controller.abort()
    }
  }, [active, client, handleServerEvent, language, resolvedThreadId])

  useEffect(() => {
    captureRef.current?.setOptions({ muted, playbackActive: speaking })
  }, [muted, speaking])

  useEffect(() => {
    return () => {
      captureRef.current?.stop()
      playerRef.current?.stop()
    }
  }, [])

  const stop = useCallback(() => {
    const wasActive = Boolean(captureRef.current)
    captureRef.current?.stop()
    captureRef.current = null
    playerRef.current?.stop()
    pendingInterruptRef.current = null
    utteranceQueueRef.current = []
    setActive(false)
    setConnecting(false)
    setConnected(false)
    setSpeaking(false)
    setServerPhase("idle")
    setLevels([])
    if (wasActive) playFeedbackCue("call_end")
  }, [playFeedbackCue])

  const start = useCallback(async (): Promise<string | null> => {
    if (active || connecting) return threadIdRef.current
    ensurePlayer().unlock()
    setConnecting(true)
    setError(null)
    try {
      const tid = await ensureThreadId()
      const engine = new EmbeddedVoiceCapture({
        onLevels: (bars) => setLevels(bars),
        onSpeechStart: ({ duringPlayback }) => {
          userSpeakingRef.current = true
          if (duringPlayback || speakingRef.current) {
            const snapshot = ensurePlayer().duckAndPause()
            if (snapshot.spokenText || snapshot.unspokenText || snapshot.hasSuspendedAudio) {
              pendingInterruptRef.current = snapshot
            }
            setSpeaking(false)
          }
        },
        onBargeInConfirm: () => {
          suppressActiveTurn()
          const id = threadIdRef.current
          if (id) void client.threadVoiceInterrupt(id).catch(() => {})
          playFeedbackCue("interrupt")
        },
        onSpeechAbort: () => {
          userSpeakingRef.current = false
          if (ensurePlayer().hasSuspendedPlayback()) {
            pendingInterruptRef.current = null
            ensurePlayer().resumeSuspended()
          }
        },
        onSegment: (blob, meta) => {
          userSpeakingRef.current = false
          const wasInterrupting = Boolean(meta?.wasInterrupting || pendingInterruptRef.current)
          if (!wasInterrupting && (meta?.voicedMs ?? 400) >= 300) {
            playFeedbackCue("turn_ack", { minGapMs: 1_500 })
          }
          void submitTurn({ audio: blob, meta })
        },
        onError: (msg) => setError(msg),
      })
      engine.setOptions({ muted, playbackActive: speakingRef.current })
      await engine.start()
      ensurePlayer().unlock()
      captureRef.current = engine
      setActive(true)
      playFeedbackCue("call_start")
      return tid
    } catch (err) {
      const msg =
        err instanceof Error &&
        (err.message === "UNSUPPORTED_MEDIA_RECORDER" || err.message === "UNSUPPORTED_MEDIA_DEVICES")
          ? language === "zh"
            ? "当前浏览器不支持语音采集。"
            : "This browser does not support voice capture."
          : err instanceof Error && /permission|denied|NotAllowedError/i.test(err.message)
            ? language === "zh"
              ? "无法访问麦克风，请检查浏览器权限。"
              : "Microphone permission was denied."
            : errorMessage(err)
      setError(msg)
      return null
    } finally {
      setConnecting(false)
    }
  }, [active, client, connecting, ensurePlayer, ensureThreadId, language, muted, playFeedbackCue, submitTurn, suppressActiveTurn])

  const toggleCall = useCallback(async () => {
    if (active) {
      stop()
    } else {
      await start()
    }
  }, [active, start, stop])

  const toggleMute = useCallback(() => {
    setMuted((prev) => {
      const next = !prev
      if (captureRef.current) playFeedbackCue(next ? "mic_mute" : "mic_unmute")
      return next
    })
  }, [playFeedbackCue])

  const toggleOutputMute = useCallback(() => {
    setOutputMuted((prev) => {
      const next = !prev
      outputMutedRef.current = next
      if (next) {
        pendingInterruptRef.current = null
        playerRef.current?.stop()
        setSpeaking(false)
      }
      return next
    })
  }, [])

  const sendText = useCallback(
    async (text: string) => {
      const clean = text.trim()
      if (!clean) return
      ensurePlayer().unlock()
      if (!active) {
        const tid = await ensureThreadId()
        setActive(true)
        threadIdRef.current = tid
      }
      await submitTurn({ text: clean })
    },
    [active, ensurePlayer, ensureThreadId, submitTurn],
  )

  const state: VoiceAssistantState = connecting
    ? "connecting"
    : !active
      ? speaking
        ? "speaking"
        : "idle"
      : muted
        ? "muted"
        : speaking
          ? "speaking"
          : serverPhase === "working"
            ? "working"
            : processing || serverPhase === "thinking"
              ? "thinking"
              : "listening"

  useEffect(() => {
    callbacksRef.current.onStateChange?.(state)
  }, [state])

  return {
    threadId: resolvedThreadId,
    state,
    active,
    connected,
    muted,
    outputMuted,
    levels,
    lastTranscript,
    error,
    start,
    stop,
    toggleCall,
    toggleMute,
    toggleOutputMute,
    interrupt,
    sendText,
  }
}
