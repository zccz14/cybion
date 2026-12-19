import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { Link } from "react-router-dom"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  AlertCircleIcon,
  ChevronDownIcon,
  ChevronUpIcon,
  ExternalLinkIcon,
  ListTreeIcon,
  MicIcon,
  MicOffIcon,
  SendIcon,
  Settings2Icon,
  SkipForwardIcon,
  Volume2Icon,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card"
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Spinner } from "@/components/ui/spinner"
import { cn, errorMessage } from "@zccz14/cybion-components/internal"
import {
  VoiceLevelMeter,
  VoiceSettingsDialog,
  VoiceSetupCard,
  VoiceThreadBoard,
  type VoiceSettingsDraft,
} from "@/components/voice-desk-panels"
import {
  consumeVoiceEventStream,
  SentenceSpeechPlayer,
  VoiceCaptureEngine,
} from "@/lib/voice-audio"
import {
  appendAmbient,
  appendTimeline,
  dequeueNextBriefing,
  effectivePriority,
  enqueueBriefing,
  FOCUS_GOLDEN_WINDOW_MS,
  HOT_WINDOW_MS,
  isConfirmCommand,
  isUndoCommand,
  sortVoiceThreads,
  UNDO_WINDOW_MS,
  voiceCopy,
  type AmbientIgnoredEntry,
  type BriefingQueueItem,
  type DeskMeterState,
  type InputMode,
  type PendingDispatch,
  type PresenceMode,
  type SpokenTimelineEntry,
  type UtteranceResponse,
  type VoiceDeskState,
  type VoiceLanguage,
  type VoiceOption,
  type VoiceServerEvent,
  type VoiceSettings,
} from "@/lib/voice-desk"

type UpstreamCatalog = {
  upstreams: { name: string; models: string[]; error: string | null }[]
}

export type VoiceDeskProps = {
  language: VoiceLanguage
  sessionId: string | null | undefined
  request: <T>(path: string, init?: RequestInit) => Promise<T>
  requestForm: <T>(path: string, form: FormData) => Promise<T>
  requestSpeechBlob: (
    payload: { text: string; model?: string; voice?: string },
    signal?: AbortSignal,
  ) => Promise<Blob>
  getBearer: () => Promise<string>
  initialTimeline?: SpokenTimelineEntry[]
  initialAmbient?: AmbientIgnoredEntry[]
  initialPending?: PendingDispatch | null
  disableLiveStream?: boolean
}

function flattenCatalog(data: UpstreamCatalog | undefined): string[] {
  if (!data) return []
  const seen = new Set<string>()
  const models: string[] = []
  for (const upstream of data.upstreams) {
    for (const model of upstream.models) {
      if (!seen.has(model)) {
        seen.add(model)
        models.push(model)
      }
    }
  }
  return models
}

function catalogErrorMessage(data: UpstreamCatalog | undefined, error: unknown): string | null {
  if (error) return errorMessage(error)
  if (!data) return null
  const errors = data.upstreams.map((u) => u.error).filter((e): e is string => Boolean(e))
  if (errors.length === 0) return null
  // Only surface upstream error when no upstream produced any models.
  const hasModels = data.upstreams.some((u) => u.models.length > 0)
  return hasModels ? null : errors.join("; ")
}

export function VoiceDesk(props: VoiceDeskProps) {
  return <VoiceDeskSession key={props.sessionId ?? "anon"} {...props} />
}

function VoiceDeskSession({
  language,
  sessionId,
  request,
  requestForm,
  requestSpeechBlob,
  getBearer,
  initialTimeline = [],
  initialAmbient = [],
  initialPending = null,
  disableLiveStream = false,
}: VoiceDeskProps) {
  const t = voiceCopy(language)
  const queryClient = useQueryClient()

  const [focusThreadId, setFocusThreadId] = useState<string | null>(null)
  const [focusUntil, setFocusUntil] = useState<number>(0)
  const [micActive, setMicActive] = useState(false)
  const [muted, setMuted] = useState(false)
  const [pttHolding, setPttHolding] = useState(false)
  const [processing, setProcessing] = useState(false)
  const [speaking, setSpeaking] = useState(false)
  const [sseConnected, setSseConnected] = useState(false)
  const [levels, setLevels] = useState<number[]>([])
  const [errorBanner, setErrorBanner] = useState<string | null>(null)
  const [timeline, setTimeline] = useState<SpokenTimelineEntry[]>(initialTimeline)
  const [ambient, setAmbient] = useState<AmbientIgnoredEntry[]>(initialAmbient)
  const [ambientExpanded, setAmbientExpanded] = useState(false)
  const [pending, setPending] = useState<PendingDispatch | null>(initialPending)
  const [pendingCountdown, setPendingCountdown] = useState<number>(3)
  const [briefingQueue, setBriefingQueue] = useState<BriefingQueueItem[]>([])
  const [hotWindowUntil, setHotWindowUntil] = useState<number>(0)
  const [nowTick, setNowTick] = useState<number>(() => Date.now())
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [drawerOpen, setDrawerOpen] = useState(false)
  const [quickText, setQuickText] = useState("")
  const [testingVoice, setTestingVoice] = useState(false)
  const [selectedTtsModelForVoices, setSelectedTtsModelForVoices] = useState("")

  const captureRef = useRef<VoiceCaptureEngine | null>(null)
  const playerRef = useRef<SentenceSpeechPlayer | null>(null)
  const speakingRef = useRef(false)
  const processingRef = useRef(false)
  const focusRef = useRef<string | null>(null)
  const hotWindowRef = useRef<number>(0)
  const pendingRef = useRef<PendingDispatch | null>(initialPending)
  const settingsRef = useRef<VoiceSettings | null>(null)

  const stateQuery = useQuery({
    queryKey: ["voice-desk-state", sessionId],
    queryFn: ({ signal }) => request<VoiceDeskState>("/api/voice/state", { signal }),
    refetchInterval: 8_000,
  })

  const settings = stateQuery.data?.settings ?? null
  const threads = useMemo(() => sortVoiceThreads(stateQuery.data?.threads ?? []), [stateQuery.data?.threads])
  const presenceMode: PresenceMode = settings?.presence_mode ?? "solo"
  const inputMode: InputMode = settings?.input_mode ?? "vad"

  const activeTtsModel = selectedTtsModelForVoices || settings?.tts_model || ""

  const sttCatalog = useQuery({
    queryKey: ["voice-models", "sst", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=sst", { signal }),
    enabled: settingsOpen || (settings !== null && !settings.ready),
    staleTime: 5 * 60_000,
    retry: false,
  })
  const ttsCatalog = useQuery({
    queryKey: ["voice-models", "tts", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=tts", { signal }),
    enabled: settingsOpen || (settings !== null && !settings.ready),
    staleTime: 5 * 60_000,
    retry: false,
  })
  const chatCatalog = useQuery({
    queryKey: ["voice-models", "chat", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=chat", { signal }),
    enabled: settingsOpen || (settings !== null && !settings.ready),
    staleTime: 5 * 60_000,
    retry: false,
  })
  const voicesCatalog = useQuery({
    queryKey: ["voice-voices", activeTtsModel, sessionId],
    queryFn: ({ signal }) =>
      request<{ model: string; voices: VoiceOption[] }>(
        `/api/voice/voices?model=${encodeURIComponent(activeTtsModel)}`,
        { signal },
      ),
    enabled: activeTtsModel.length > 0 && (settingsOpen || (settings !== null && !settings.ready)),
    staleTime: 5 * 60_000,
    retry: false,
  })

  const sttModels = useMemo(() => flattenCatalog(sttCatalog.data), [sttCatalog.data])
  const ttsModels = useMemo(() => flattenCatalog(ttsCatalog.data), [ttsCatalog.data])
  const chatModels = useMemo(() => flattenCatalog(chatCatalog.data), [chatCatalog.data])
  const sttError = catalogErrorMessage(sttCatalog.data, sttCatalog.error)
  const ttsError = catalogErrorMessage(ttsCatalog.data, ttsCatalog.error)
  const chatError = catalogErrorMessage(chatCatalog.data, chatCatalog.error)
  const voices = voicesCatalog.data?.voices ?? []
  const voicesModel = voicesCatalog.data?.model ?? ""
  const voicesError = voicesCatalog.error ? errorMessage(voicesCatalog.error) : null

  useEffect(() => {
    speakingRef.current = speaking
    processingRef.current = processing
    focusRef.current = focusThreadId
    hotWindowRef.current = hotWindowUntil
    pendingRef.current = pending
    settingsRef.current = settings
  }, [speaking, processing, focusThreadId, hotWindowUntil, pending, settings])

  const saveSettingsMutation = useMutation({
    mutationFn: (payload: Record<string, unknown>) =>
      request<VoiceSettings>("/api/voice/settings", {
        method: "PUT",
        body: JSON.stringify(payload),
      }),
    onSuccess: (updated) => {
      queryClient.setQueryData<VoiceDeskState | undefined>(
        ["voice-desk-state", sessionId],
        (prev) => (prev ? { ...prev, settings: updated } : prev),
      )
      setErrorBanner(null)
      setSettingsOpen(false)
    },
    onError: (error) => setErrorBanner(errorMessage(error)),
  })

  const dispatchMutation = useMutation({
    mutationFn: (payload: {
      action: "start_thread" | "append_input" | "cancel"
      thread_id?: string | null
      title?: string | null
      prompt?: string | null
      audio_ref?: string | null
      media_type?: string | null
    }) =>
      request<{ ok: boolean; action: string; thread_id: string; title: string }>("/api/voice/dispatch", {
        method: "POST",
        body: JSON.stringify(payload),
      }),
    onSuccess: (res) => {
      setFocusThreadId(res.thread_id)
      setFocusUntil(Date.now() + FOCUS_GOLDEN_WINDOW_MS)
      void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
    },
    onError: (error) => setErrorBanner(errorMessage(error)),
  })

  const speakNow = useCallback(
    async (sentences: readonly string[]) => {
      const currentSettings = settingsRef.current
      if (!currentSettings?.tts_model || !currentSettings?.tts_voice || sentences.length === 0) return
      if (!playerRef.current) playerRef.current = new SentenceSpeechPlayer()
      try {
        await playerRef.current.speakSentences(
          sentences,
          (sentence, signal) => requestSpeechBlob({ text: sentence }, signal),
          (isPlaying) => setSpeaking(isPlaying),
        )
      } catch (error) {
        setErrorBanner(errorMessage(error))
      }
    },
    [requestSpeechBlob],
  )

  const commitPending = useCallback(
    (item: PendingDispatch) => {
      setPending(null)
      dispatchMutation.mutate({
        action: item.action,
        thread_id: item.threadId,
        title: item.title,
        prompt: item.prompt,
        audio_ref: item.audioRef,
        media_type: item.mediaType,
      })
    },
    [dispatchMutation],
  )

  const handleUtteranceResult = useCallback(
    (res: UtteranceResponse) => {
      const createdAt = Date.now()
      const pendingNow = pendingRef.current
      if (pendingNow) {
        if (isUndoCommand(res.transcript)) {
          setPending(null)
          setTimeline((prev) =>
            appendTimeline(prev, {
              id: `undo-${createdAt}`,
              role: "router",
              priority: "P0",
              threadId: null,
              threadTitle: null,
              text: language === "zh" ? "好的，已撤销刚才的派发。" : "Undone. Dispatch cancelled.",
              sentences: [language === "zh" ? "好的，已撤销刚才的派发。" : "Undone. Dispatch cancelled."],
              createdAt,
            }),
          )
          void speakNow([language === "zh" ? "好的，已撤销刚才的派发。" : "Undone. Dispatch cancelled."])
          return
        }
        if (pendingNow.confirmRequired && isConfirmCommand(res.transcript)) {
          commitPending(pendingNow)
          return
        }
      }

      if (res.decision.action === "ignore_ambient") {
        setAmbient((prev) =>
          appendAmbient(prev, {
            id: `amb-${createdAt}`,
            transcript: res.transcript,
            reason:
              res.decision.ambient_reason === "wake_word_missing"
                ? t.ambientReasonWake
                : res.decision.ambient_reason || t.ambientReasonBystander,
            createdAt,
          }),
        )
        return
      }

      setHotWindowUntil(createdAt + HOT_WINDOW_MS)
      setTimeline((prev) =>
        appendTimeline(prev, {
          id: `u-${createdAt}`,
          role: "user",
          priority: "P0",
          threadId: res.decision.thread_id ?? focusRef.current,
          threadTitle: res.target_thread_title ?? null,
          text: res.transcript,
          sentences: [],
          createdAt,
        }),
      )

      if (res.decision.reply) {
        setTimeline((prev) =>
          appendTimeline(prev, {
            id: `r-${createdAt + 1}`,
            role: "router",
            priority: "P0",
            threadId: res.decision.thread_id ?? null,
            threadTitle: res.target_thread_title ?? null,
            text: res.decision.reply,
            sentences: res.sentences,
            createdAt: createdAt + 1,
          }),
        )
        void speakNow(res.sentences)
      }

      if (res.decision.action === "control" && res.decision.control_op === "focus" && res.decision.thread_id) {
        setFocusThreadId(res.decision.thread_id)
        setFocusUntil(createdAt + FOCUS_GOLDEN_WINDOW_MS)
        return
      }

      if (
        res.decision.action === "start_thread" ||
        res.decision.action === "append_input" ||
        (res.decision.action === "control" && res.decision.control_op === "cancel")
      ) {
        const action =
          res.decision.action === "control" ? "cancel" : res.decision.action
        const targetLabel =
          res.target_thread_title ||
          res.decision.title ||
          (language === "zh" ? "新建线程" : "New thread")
        setPending({
          id: `pend-${createdAt}`,
          action,
          threadId: res.decision.thread_id ?? null,
          title: res.decision.title ?? null,
          prompt: res.decision.prompt || res.transcript,
          audioRef: res.audio_ref,
          mediaType: res.media_type,
          confirmRequired: res.decision.confirm_required,
          targetLabel,
          deadlineAt: createdAt + UNDO_WINDOW_MS,
        })
        setPendingCountdown(Math.ceil(UNDO_WINDOW_MS / 1000))
      }
    },
    [commitPending, language, speakNow, t.ambientReasonBystander, t.ambientReasonWake],
  )

  const submitUtterance = useCallback(
    async (payload: { audio?: Blob; text?: string; forceSolo?: boolean }) => {
      if (processingRef.current) return
      setProcessing(true)
      setErrorBanner(null)
      try {
        const form = new FormData()
        if (payload.audio) {
          form.append("audio", payload.audio, "recording.webm")
        }
        if (payload.text) {
          form.append("text", payload.text)
        }
        if (focusRef.current) {
          form.append("focus_thread_id", focusRef.current)
        }
        const effectivePresence = payload.forceSolo
          ? "solo"
          : settingsRef.current?.presence_mode ?? "solo"
        form.append("presence_mode", effectivePresence)
        form.append("hot_window_active", Date.now() < hotWindowRef.current ? "true" : "false")
        form.append("language", language)
        const result = await requestForm<UtteranceResponse>("/api/voice/utterance", form)
        handleUtteranceResult(result)
      } catch (error) {
        setErrorBanner(errorMessage(error))
      } finally {
        setProcessing(false)
      }
    },
    [handleUtteranceResult, language, requestForm],
  )

  const handleServerEvent = useCallback(
    (event: VoiceServerEvent) => {
      const priority = effectivePriority(event, focusRef.current)
      setTimeline((prev) =>
        appendTimeline(prev, {
          id: event.id,
          role: event.event_type === "alert" ? "alert" : "briefing",
          priority,
          threadId: event.thread_id,
          threadTitle: event.thread_title,
          text: event.summary,
          sentences: event.sentences,
          createdAt: event.created_at * 1000,
        }),
      )
      setBriefingQueue((prev) =>
        enqueueBriefing(prev, {
          id: event.id,
          priority,
          threadId: event.thread_id,
          threadTitle: event.thread_title,
          summary: event.summary,
          sentences: event.sentences,
          createdAt: event.created_at * 1000,
        }),
      )
      void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
    },
    [queryClient, sessionId],
  )

  // SSE subscription to /api/voice/events
  useEffect(() => {
    if (disableLiveStream) return
    let active = true
    let controller = new AbortController()
    let retryTimer: number | null = null

    const connect = async () => {
      if (!active) return
      controller = new AbortController()
      try {
        await consumeVoiceEventStream("/api/voice/events", getBearer, controller.signal, {
          onConnected: () => {
            if (active) setSseConnected(true)
          },
          onEvent: (event) => {
            if (active) handleServerEvent(event)
          },
        })
      } catch {
        // retry silently unless aborted by unmount
      } finally {
        if (active) {
          setSseConnected(false)
          retryTimer = window.setTimeout(() => void connect(), 3_000)
        }
      }
    }
    void connect()
    return () => {
      active = false
      if (retryTimer !== null) window.clearTimeout(retryTimer)
      controller.abort()
    }
  }, [disableLiveStream, getBearer, handleServerEvent])

  // Drain briefing queue when idle (not speaking, not processing, not holding PTT)
  useEffect(() => {
    if (speaking || processing || pttHolding || briefingQueue.length === 0) return
    const { item, rest } = dequeueNextBriefing(briefingQueue, language)
    if (!item) return
    setBriefingQueue(rest)
    if (item.threadId) {
      setFocusThreadId(item.threadId)
      setFocusUntil(Date.now() + FOCUS_GOLDEN_WINDOW_MS)
    }
    void speakNow(item.sentences)
  }, [briefingQueue, language, processing, pttHolding, speakNow, speaking])

  // 3-second countdown timer for pending dispatch
  useEffect(() => {
    if (!pending || pending.confirmRequired) return
    const timer = window.setInterval(() => {
      const remaining = pending.deadlineAt - Date.now()
      if (remaining <= 0) {
        window.clearInterval(timer)
        commitPending(pending)
      } else {
        setPendingCountdown(Math.ceil(remaining / 1000))
      }
    }, 150)
    return () => window.clearInterval(timer)
  }, [commitPending, pending])

  // Hot-window & golden-focus countdown ticker
  useEffect(() => {
    if (hotWindowUntil <= Date.now() && focusUntil <= Date.now()) return
    const timer = window.setInterval(() => setNowTick(Date.now()), 500)
    return () => window.clearInterval(timer)
  }, [focusUntil, hotWindowUntil])

  // Sync capture engine options
  useEffect(() => {
    captureRef.current?.setOptions({
      muted,
      vadEnabled: inputMode === "vad",
      presenceMode,
      playbackActive: speaking,
    })
  }, [inputMode, muted, presenceMode, speaking])

  // Stop capture & speech on unmount
  useEffect(() => {
    return () => {
      captureRef.current?.stop()
      playerRef.current?.stop()
    }
  }, [])

  const toggleMic = useCallback(async () => {
    if (micActive) {
      captureRef.current?.stop()
      captureRef.current = null
      setMicActive(false)
      setLevels([])
      return
    }
    setErrorBanner(null)
    const engine = new VoiceCaptureEngine({
      onLevels: (bars) => setLevels(bars),
      onSpeechStart: () => {
        // Barge-in: immediately interrupt current TTS playback when user speaks
        if (speakingRef.current) {
          playerRef.current?.stop()
          setSpeaking(false)
        }
      },
      onSegment: (blob) => {
        void submitUtterance({ audio: blob })
      },
      onError: (msg) => setErrorBanner(msg),
    })
    engine.setOptions({
      muted,
      vadEnabled: inputMode === "vad",
      presenceMode,
      playbackActive: speaking,
    })
    try {
      await engine.start()
      captureRef.current = engine
      setMicActive(true)
    } catch (error) {
      const msg = error instanceof Error && error.message === "UNSUPPORTED_MEDIA_RECORDER"
        ? t.micUnsupported
        : t.micDenied
      setErrorBanner(msg)
    }
  }, [inputMode, micActive, muted, presenceMode, speaking, submitUtterance, t.micDenied, t.micUnsupported])

  const handleSkipSpeech = useCallback(() => {
    playerRef.current?.stop()
    setSpeaking(false)
  }, [])

  const handlePttDown = useCallback(async () => {
    if (!micActive) {
      await toggleMic()
    }
    setPttHolding(true)
    captureRef.current?.startManualHold()
  }, [micActive, toggleMic])

  const handlePttUp = useCallback(() => {
    if (!pttHolding) return
    setPttHolding(false)
    captureRef.current?.stopManualHold()
  }, [pttHolding])

  // Desktop keyboard shortcuts: Space (talk/interrupt), M (mute), Esc (undo/skip), 1-9 (focus)
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) {
        return
      }
      if (event.code === "Escape") {
        if (pendingRef.current) {
          event.preventDefault()
          setPending(null)
        } else if (speakingRef.current) {
          event.preventDefault()
          handleSkipSpeech()
        }
      } else if (event.key === "m" || event.key === "M") {
        event.preventDefault()
        setMuted((prev) => !prev)
      } else if (event.code === "Space" && !event.repeat) {
        if (inputMode === "ptt") {
          event.preventDefault()
          void handlePttDown()
        } else if (speakingRef.current) {
          event.preventDefault()
          handleSkipSpeech()
        }
      } else if (/^[1-9]$/.test(event.key)) {
        const idx = Number(event.key) - 1
        if (idx < threads.length) {
          event.preventDefault()
          setFocusThreadId(threads[idx].id)
          setFocusUntil(Date.now() + FOCUS_GOLDEN_WINDOW_MS)
        }
      }
    }
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.code === "Space" && inputMode === "ptt") {
        handlePttUp()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    window.addEventListener("keyup", onKeyUp)
    return () => {
      window.removeEventListener("keydown", onKeyDown)
      window.removeEventListener("keyup", onKeyUp)
    }
  }, [handlePttDown, handlePttUp, handleSkipSpeech, inputMode, threads])

  const handleSaveSettings = useCallback(
    (draft: VoiceSettingsDraft) => {
      saveSettingsMutation.mutate({
        stt_model: draft.stt_model,
        tts_model: draft.tts_model,
        tts_voice: draft.tts_voice,
        router_model: draft.router_model,
        wake_words: draft.wake_words,
      })
    },
    [saveSettingsMutation],
  )

  const handleTestVoice = useCallback(
    async (model: string, voice: string) => {
      setTestingVoice(true)
      setErrorBanner(null)
      try {
        const blob = await requestSpeechBlob({ text: t.testVoicePhrase, model, voice })
        const url = URL.createObjectURL(blob)
        const audio = new Audio(url)
        audio.onended = () => URL.revokeObjectURL(url)
        await audio.play()
      } catch (error) {
        setErrorBanner(errorMessage(error))
      } finally {
        setTestingVoice(false)
      }
    },
    [requestSpeechBlob, t.testVoicePhrase],
  )

  const hotWindowSeconds = Math.max(0, Math.ceil((hotWindowUntil - nowTick) / 1000))
  const meterState: DeskMeterState = muted
    ? "muted"
    : processing
      ? "processing"
      : speaking
        ? "speaking"
        : pttHolding || (micActive && inputMode === "vad")
          ? presenceMode === "shared" && hotWindowSeconds > 0
            ? "hot_window"
            : "listening"
          : "idle"

  const focusedThread = threads.find((thread) => thread.id === focusThreadId) ?? null

  if (stateQuery.isPending) {
    return (
      <Card>
        <CardContent className="flex items-center gap-2 pt-6 text-sm text-muted-foreground">
          <Spinner />
          <span>{t.title}</span>
        </CardContent>
      </Card>
    )
  }

  return (
    <div className="flex flex-col gap-4" data-slot="voice-desk">
      {(errorBanner || stateQuery.error) && (
        <Alert variant="destructive" data-slot="voice-error-banner">
          <AlertCircleIcon className="size-4" />
          <AlertTitle>{t.title}</AlertTitle>
          <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
            <span className="break-words">{errorBanner ?? errorMessage(stateQuery.error)}</span>
            {errorBanner && (
              <Button type="button" size="sm" variant="outline" onClick={() => setErrorBanner(null)}>
                {t.close}
              </Button>
            )}
          </AlertDescription>
        </Alert>
      )}

      {/* Top control strip */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-card px-3 py-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <Badge variant={sseConnected ? "default" : "outline"} className="gap-1.5 font-mono text-xs">
            <span className={cn("size-1.5 rounded-full", sseConnected ? "bg-background" : "bg-muted-foreground")} />
            {sseConnected ? t.connected : t.disconnected}
          </Badge>
          {presenceMode === "shared" && hotWindowSeconds > 0 && (
            <Badge variant="secondary" className="font-mono text-xs tabular-nums">
              {t.hotWindowSeconds.replace("{seconds}", String(hotWindowSeconds))}
            </Badge>
          )}
          <div className="inline-flex rounded-md border border-border p-0.5" role="group" aria-label="Presence mode">
            <Button
              type="button"
              size="sm"
              variant={presenceMode === "solo" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ presence_mode: "solo" })}
            >
              {t.modeSolo}
            </Button>
            <Button
              type="button"
              size="sm"
              variant={presenceMode === "shared" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ presence_mode: "shared" })}
            >
              {t.modeShared}
            </Button>
          </div>
          <div className="inline-flex rounded-md border border-border p-0.5" role="group" aria-label="Input mode">
            <Button
              type="button"
              size="sm"
              variant={inputMode === "vad" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ input_mode: "vad" })}
            >
              {t.inputVad}
            </Button>
            <Button
              type="button"
              size="sm"
              variant={inputMode === "ptt" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ input_mode: "ptt" })}
            >
              {t.inputPtt}
            </Button>
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="lg:hidden"
            onClick={() => setDrawerOpen(true)}
          >
            <ListTreeIcon className="mr-1.5 size-3.5" />
            {t.monitorDrawer}
            <Badge variant="secondary" className="ml-1.5 font-mono text-[10px] tabular-nums">
              {threads.length}
            </Badge>
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => setSettingsOpen(true)}
          >
            <Settings2Icon className="mr-1.5 size-3.5" />
            {t.settings}
          </Button>
        </div>
      </div>

      {/* Zero-config onboarding card when STT/TTS/Voice not yet configured */}
      {settings && !settings.ready && (
        <VoiceSetupCard
          language={language}
          settings={settings}
          sttModels={sttModels}
          ttsModels={ttsModels}
          chatModels={chatModels}
          voices={voices}
          voicesModel={voicesModel}
          loadingStt={sttCatalog.isFetching}
          loadingTts={ttsCatalog.isFetching}
          loadingChat={chatCatalog.isFetching}
          loadingVoices={voicesCatalog.isFetching}
          sttError={sttError}
          ttsError={ttsError}
          chatError={chatError}
          voicesError={voicesError}
          saving={saveSettingsMutation.isPending}
          testingVoice={testingVoice}
          onSave={handleSaveSettings}
          onTestVoice={handleTestVoice}
          onTtsModelChange={setSelectedTtsModelForVoices}
        />
      )}

      {/* Main workspace: Desktop 2-column control room + Mobile 3-segment blind-ops */}
      <div className="grid gap-4 lg:grid-cols-[320px_minmax(0,1fr)] lg:items-start">
        {/* Desktop Left Rail: Global Thread Board */}
        <Card className="hidden lg:flex lg:flex-col">
          <CardContent className="pt-5">
            <VoiceThreadBoard
              threads={threads}
              focusThreadId={focusThreadId}
              queuedCount={briefingQueue.length}
              language={language}
              onSelectFocus={(id) => {
                setFocusThreadId(id)
                setFocusUntil(id ? Date.now() + FOCUS_GOLDEN_WINDOW_MS : 0)
              }}
              onStopThread={(id) => dispatchMutation.mutate({ action: "cancel", thread_id: id })}
            />
          </CardContent>
        </Card>

        {/* Right Stage (Desktop) / Primary Stage (Mobile) */}
        <div className="flex min-w-0 flex-col gap-4">
          {/* Focus strip + 6-state monochrome meter + primary tactile controls */}
          <Card>
            <CardContent className="flex flex-col gap-4 pt-5">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex items-center gap-2 min-w-0">
                  <span className="text-muted-foreground">{t.focusLabel}:</span>
                  <Badge variant="outline" className="max-w-[16rem] truncate font-medium">
                    {focusedThread ? focusedThread.title : t.noFocus}
                  </Badge>
                </div>
                {focusedThread && (
                  <Button asChild size="sm" variant="ghost" className="h-7 px-2 text-xs">
                    <Link to={`/threads/${focusedThread.id}`}>
                      {t.openThread}
                      <ExternalLinkIcon className="ml-1 size-3" />
                    </Link>
                  </Button>
                )}
              </div>

              <VoiceLevelMeter
                state={meterState}
                levels={levels}
                language={language}
                hotWindowSeconds={hotWindowSeconds}
              />

              {/* Primary blind-ops tactile controls */}
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-[minmax(0,1fr)_auto_auto]">
                {inputMode === "vad" ? (
                  <Button
                    type="button"
                    size="lg"
                    variant={micActive ? "secondary" : "default"}
                    className="h-12 text-sm font-medium"
                    disabled={!settings?.ready}
                    onClick={() => void toggleMic()}
                  >
                    {micActive ? <MicOffIcon className="mr-2 size-4" /> : <MicIcon className="mr-2 size-4" />}
                    {micActive ? t.stopVad : t.startVad}
                  </Button>
                ) : (
                  <Button
                    type="button"
                    size="lg"
                    variant={pttHolding ? "secondary" : "default"}
                    className="h-12 select-none text-sm font-medium"
                    disabled={!settings?.ready}
                    onPointerDown={() => void handlePttDown()}
                    onPointerUp={handlePttUp}
                    onPointerLeave={handlePttUp}
                    onPointerCancel={handlePttUp}
                  >
                    <MicIcon className="mr-2 size-4" />
                    {pttHolding ? t.releaseToSend : t.holdToTalk}
                  </Button>
                )}

                <Button
                  type="button"
                  size="lg"
                  variant={muted ? "destructive" : "outline"}
                  className="h-12"
                  onClick={() => setMuted((prev) => !prev)}
                >
                  {muted ? <MicOffIcon className="mr-2 size-4" /> : <MicIcon className="mr-2 size-4" />}
                  {muted ? t.unmute : t.mute}
                </Button>

                <Button
                  type="button"
                  size="lg"
                  variant="outline"
                  className="h-12"
                  disabled={!speaking}
                  onClick={handleSkipSpeech}
                >
                  <SkipForwardIcon className="mr-2 size-4" />
                  {t.skipSpeech}
                </Button>
              </div>

              <p className="hidden text-center font-mono text-[11px] text-muted-foreground lg:block">
                {t.shortcutsHint}
              </p>
            </CardContent>
          </Card>

          {/* 3-second undo / high-risk confirmation strip */}
          {pending && (
            <Alert data-slot="voice-pending-bar">
              <AlertTitle className="text-sm font-medium">
                {pending.confirmRequired
                  ? t.pendingConfirmTitle.replace("{target}", pending.targetLabel)
                  : t.pendingDispatchTitle
                      .replace("{target}", pending.targetLabel)
                      .replace("{seconds}", String(pendingCountdown))}
              </AlertTitle>
              <AlertDescription className="mt-2 flex flex-wrap items-center justify-between gap-2">
                <span className="line-clamp-2 text-xs text-muted-foreground">{pending.prompt}</span>
                <div className="flex items-center gap-2">
                  <Button type="button" size="sm" variant="outline" onClick={() => setPending(null)}>
                    {pending.confirmRequired ? t.cancelRun : t.undo}
                  </Button>
                  <Button type="button" size="sm" onClick={() => commitPending(pending)}>
                    {pending.confirmRequired ? t.confirmRun : t.sendNow}
                  </Button>
                </div>
              </AlertDescription>
            </Alert>
          )}

          {/* Collapsed Ambient Interception bar */}
          {ambient.length > 0 && (
            <div className="rounded-lg border border-border bg-card/60" data-slot="voice-ambient-bar">
              <button
                type="button"
                onClick={() => setAmbientExpanded((prev) => !prev)}
                className="flex w-full items-center justify-between px-3.5 py-2.5 text-xs text-muted-foreground hover:text-foreground"
              >
                <span>{t.ambientToggle.replace("{count}", String(ambient.length))}</span>
                {ambientExpanded ? <ChevronUpIcon className="size-4" /> : <ChevronDownIcon className="size-4" />}
              </button>
              {ambientExpanded && (
                <div className="divide-y divide-border border-t border-border">
                  {ambient.map((entry) => (
                    <div key={entry.id} className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2 text-xs">
                      <div className="min-w-0 flex-1">
                        <span className="text-foreground">{entry.transcript}</span>
                        <span className="ml-2 font-mono text-[11px] text-muted-foreground">
                          ({entry.reason})
                        </span>
                      </div>
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        className="h-6 px-2 text-xs"
                        onClick={() => {
                          setAmbient((prev) => prev.filter((item) => item.id !== entry.id))
                          void submitUtterance({ text: entry.transcript, forceSolo: true })
                        }}
                      >
                        {t.ambientRescue}
                      </Button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {/* Spoken timeline (capped at 30 items) */}
          <Card>
            <CardHeader className="pb-3">
              <CardTitle className="text-sm font-medium">{t.timelineTitle}</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
              {timeline.length === 0 ? (
                <p className="rounded-md border border-dashed border-border px-4 py-8 text-center text-xs text-muted-foreground">
                  {t.timelineEmpty}
                </p>
              ) : (
                <div className="flex max-h-[22rem] flex-col gap-2.5 overflow-y-auto pr-1" data-slot="voice-timeline">
                  {timeline.map((item) => (
                    <div
                      key={item.id}
                      className={cn(
                        "flex flex-col gap-1 rounded-md border px-3 py-2.5 text-sm",
                        item.role === "user"
                          ? "border-border bg-muted/40"
                          : item.role === "alert"
                            ? "border-destructive/60 bg-card"
                            : "border-border bg-card",
                      )}
                    >
                      <div className="flex items-center justify-between gap-2 text-xs">
                        <div className="flex items-center gap-1.5">
                          <Badge variant={item.role === "alert" ? "destructive" : "outline"} className="text-[10px]">
                            {item.role === "user"
                              ? t.roleUser
                              : item.role === "router"
                                ? t.roleRouter
                                : item.role === "alert"
                                  ? t.roleAlert
                                  : t.roleBriefing}
                          </Badge>
                          {item.threadTitle && (
                            <span className="truncate text-muted-foreground">{item.threadTitle}</span>
                          )}
                        </div>
                        <div className="flex items-center gap-1">
                          {item.sentences.length > 0 && (
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              className="h-6 px-1.5 text-[11px]"
                              onClick={() => void speakNow(item.sentences)}
                            >
                              <Volume2Icon className="mr-1 size-3" />
                              {t.replay}
                            </Button>
                          )}
                          {item.threadId && (
                            <Button asChild size="sm" variant="ghost" className="h-6 px-1.5 text-[11px]">
                              <Link to={`/threads/${item.threadId}`}>
                                {t.openThread}
                              </Link>
                            </Button>
                          )}
                        </div>
                      </div>
                      <p className="text-sm leading-relaxed text-foreground">{item.text}</p>
                    </div>
                  ))}
                </div>
              )}

              {/* Silent text fallback input */}
              <form
                className="flex items-center gap-2 pt-1"
                onSubmit={(event) => {
                  event.preventDefault()
                  const trimmed = quickText.trim()
                  if (!trimmed || processing) return
                  setQuickText("")
                  void submitUtterance({ text: trimmed })
                }}
              >
                <Input
                  value={quickText}
                  onChange={(event) => setQuickText(event.target.value)}
                  placeholder={t.quickInputPlaceholder}
                  disabled={processing || !settings?.norm_configured}
                />
                <Button
                  type="submit"
                  size="sm"
                  variant="outline"
                  aria-label={t.quickSend}
                  disabled={processing || quickText.trim().length === 0 || !settings?.norm_configured}
                >
                  {processing ? <Spinner className="size-3.5" /> : <SendIcon className="size-3.5" />}
                  <span className="hidden sm:ml-1.5 sm:inline">{t.quickSend}</span>
                </Button>
              </form>
            </CardContent>
          </Card>
        </div>
      </div>

      {/* Mobile Monitor Drawer */}
      <Dialog open={drawerOpen} onOpenChange={setDrawerOpen}>
        <DialogContent className="bg-card sm:max-w-md">
          <DialogHeader>
            <DialogTitle>{t.globalBoard}</DialogTitle>
          </DialogHeader>
          <VoiceThreadBoard
            threads={threads}
            focusThreadId={focusThreadId}
            queuedCount={briefingQueue.length}
            language={language}
            hideHeader
            onSelectFocus={(id) => {
              setFocusThreadId(id)
              setFocusUntil(id ? Date.now() + FOCUS_GOLDEN_WINDOW_MS : 0)
              setDrawerOpen(false)
            }}
            onStopThread={(id) => dispatchMutation.mutate({ action: "cancel", thread_id: id })}
          />
        </DialogContent>
      </Dialog>

      {/* Audio settings dialog */}
      {settings && (
        <VoiceSettingsDialog
          open={settingsOpen}
          onOpenChange={setSettingsOpen}
          language={language}
          settings={settings}
          sttModels={sttModels}
          ttsModels={ttsModels}
          chatModels={chatModels}
          voices={voices}
          voicesModel={voicesModel}
          loadingStt={sttCatalog.isFetching}
          loadingTts={ttsCatalog.isFetching}
          loadingChat={chatCatalog.isFetching}
          loadingVoices={voicesCatalog.isFetching}
          sttError={sttError}
          ttsError={ttsError}
          chatError={chatError}
          voicesError={voicesError}
          saving={saveSettingsMutation.isPending}
          testingVoice={testingVoice}
          onSave={handleSaveSettings}
          onTestVoice={handleTestVoice}
          onTtsModelChange={setSelectedTtsModelForVoices}
        />
      )}
    </div>
  )
}
