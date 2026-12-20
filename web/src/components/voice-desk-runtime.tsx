import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { errorMessage } from "@zccz14/cybion-components/internal"
import type { VoiceSettingsDraft } from "@/components/voice-desk-panels"
import {
  consumeVoiceEventStream,
  isAutoplayBlockedError,
  SentenceSpeechPlayer,
  VoiceCaptureEngine,
  type InterruptedPlaybackContext,
  type VoiceSegmentMeta,
} from "@/lib/voice-audio"
import {
  allFillerEntries,
  pickCachedFiller,
  readFillersEnabled,
  warmVoiceFillers,
  writeFillersEnabled,
  type FillerCategory,
  type FillerProgress,
} from "@/lib/voice-fillers"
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
  type VoiceThreadSummary,
} from "@/lib/voice-desk"

const ALWAYS_ON_STORAGE_KEY = "cybion:voice-always-on"

type UpstreamCatalog = {
  upstreams: { name: string; models: string[]; error: string | null }[]
}

export type VoiceDeskModalTab = "control" | "settings"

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

function readAlwaysOn(): boolean {
  try {
    return window.localStorage.getItem(ALWAYS_ON_STORAGE_KEY) === "1"
  } catch {
    return false
  }
}

function writeAlwaysOn(enabled: boolean): void {
  try {
    window.localStorage.setItem(ALWAYS_ON_STORAGE_KEY, enabled ? "1" : "0")
  } catch {
    // ignore storage failures
  }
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
  const hasModels = data.upstreams.some((u) => u.models.length > 0)
  return hasModels ? null : errors.join("; ")
}

export function useVoiceDeskRuntime(
  props: VoiceDeskProps & { globalMode: boolean },
) {
  const {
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
    globalMode,
  } = props
  const t = voiceCopy(language)
  const queryClient = useQueryClient()

  const [modalOpen, setModalOpenState] = useState(false)
  const [modalTab, setModalTab] = useState<VoiceDeskModalTab>("control")
  const [alwaysOn, setAlwaysOnState] = useState<boolean>(() => (globalMode ? readAlwaysOn() : true))
  const [unreadCount, setUnreadCount] = useState(0)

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
  const [masterRunning, setMasterRunning] = useState(false)
  const [masterToolStatus, setMasterToolStatus] = useState<string | null>(null)
  const [fillersEnabled, setFillersEnabledState] = useState<boolean>(() => readFillersEnabled())
  const [fillerProgress, setFillerProgress] = useState<FillerProgress>(() => ({
    ready: 0,
    total: allFillerEntries(language).length,
    warming: false,
  }))

  const captureRef = useRef<VoiceCaptureEngine | null>(null)
  const playerRef = useRef<SentenceSpeechPlayer | null>(null)
  const speakingRef = useRef(false)
  const processingRef = useRef(false)
  const focusRef = useRef<string | null>(null)
  const hotWindowRef = useRef<number>(0)
  const pendingRef = useRef<PendingDispatch | null>(initialPending)
  const settingsRef = useRef<VoiceSettings | null>(null)
  const modalOpenRef = useRef(false)
  const activeMasterTurnRef = useRef<string | null>(null)
  const suppressedTurnIdsRef = useRef<Set<string>>(new Set())
  const userSpeakingRef = useRef(false)
  const pendingInterruptRef = useRef<InterruptedPlaybackContext | null>(null)
  const utteranceQueueRef = useRef<
    { audio?: Blob; text?: string; forceSolo?: boolean; meta?: VoiceSegmentMeta }[]
  >([])
  const ackFillerTimerRef = useRef<number | null>(null)
  const briefingCooldownUntilRef = useRef<number>(0)
  const lastFillerByCategoryRef = useRef<Record<string, string | null>>({})
  const lastFillerAtRef = useRef<number>(0)
  const fillersEnabledRef = useRef<boolean>(fillersEnabled)

  const ensurePlayer = useCallback(() => {
    if (!playerRef.current) playerRef.current = new SentenceSpeechPlayer()
    return playerRef.current
  }, [])

  const clearAckFillerTimer = useCallback(() => {
    if (ackFillerTimerRef.current !== null) {
      window.clearTimeout(ackFillerTimerRef.current)
      ackFillerTimerRef.current = null
    }
  }, [])

  const suppressActiveMasterTurn = useCallback(() => {
    if (activeMasterTurnRef.current) {
      suppressedTurnIdsRef.current.add(activeMasterTurnRef.current)
      if (suppressedTurnIdsRef.current.size > 32) {
        const oldest = suppressedTurnIdsRef.current.values().next().value
        if (oldest !== undefined) suppressedTurnIdsRef.current.delete(oldest)
      }
      activeMasterTurnRef.current = null
    }
    setMasterRunning(false)
    setMasterToolStatus(null)
  }, [])

  const notifyServerInterrupt = useCallback(() => {
    void request<{ ok: boolean; cancelled: boolean }>("/api/voice/interrupt", {
      method: "POST",
    }).catch(() => {
      // Best-effort cancellation; next utterance also supersedes the turn server-side.
    })
  }, [request])

  const setFillersEnabled = useCallback((enabled: boolean) => {
    setFillersEnabledState(enabled)
    fillersEnabledRef.current = enabled
    writeFillersEnabled(enabled)
  }, [])

  const setModalOpen = useCallback((open: boolean) => {
    setModalOpenState(open)
    if (open) setUnreadCount(0)
  }, [])

  const openModal = useCallback((tab: VoiceDeskModalTab = "control") => {
    ensurePlayer().unlock()
    setModalTab(tab)
    setModalOpenState(true)
    setUnreadCount(0)
  }, [ensurePlayer])

  const setAlwaysOn = useCallback(
    (enabled: boolean) => {
      setAlwaysOnState(enabled)
      if (globalMode) writeAlwaysOn(enabled)
    },
    [globalMode],
  )

  const isLiveInterested = !globalMode || alwaysOn || micActive || modalOpen

  const stateQuery = useQuery({
    queryKey: ["voice-desk-state", sessionId],
    queryFn: ({ signal }) => request<VoiceDeskState>("/api/voice/state", { signal }),
    enabled: isLiveInterested,
    refetchInterval: isLiveInterested ? 8_000 : false,
  })

  const settings = stateQuery.data?.settings ?? null
  const masterThread: VoiceThreadSummary | null = stateQuery.data?.master_thread ?? null
  const threads = useMemo(() => sortVoiceThreads(stateQuery.data?.threads ?? []), [stateQuery.data?.threads])
  const presenceMode: PresenceMode = settings?.presence_mode ?? "solo"
  const inputMode: InputMode = settings?.input_mode ?? "vad"

  const activeTtsModel = selectedTtsModelForVoices || settings?.tts_model || ""
  const catalogNeeded = globalMode
    ? modalOpen && (modalTab === "settings" || (settings !== null && !settings.ready))
    : settingsOpen || (settings !== null && !settings.ready)

  const sttCatalog = useQuery({
    queryKey: ["voice-models", "sst", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=sst", { signal }),
    enabled: catalogNeeded,
    staleTime: 5 * 60_000,
    retry: false,
  })
  const ttsCatalog = useQuery({
    queryKey: ["voice-models", "tts", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=tts", { signal }),
    enabled: catalogNeeded,
    staleTime: 5 * 60_000,
    retry: false,
  })
  const chatCatalog = useQuery({
    queryKey: ["voice-models", "chat", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=chat", { signal }),
    enabled: catalogNeeded,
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
    enabled: activeTtsModel.length > 0 && catalogNeeded,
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
    modalOpenRef.current = modalOpen
  }, [speaking, processing, focusThreadId, hotWindowUntil, pending, settings, modalOpen])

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
      if (globalMode) setModalTab("control")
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

  const resetMasterThreadMutation = useMutation({
    mutationFn: () =>
      request<{ master_thread: VoiceThreadSummary; settings: VoiceSettings }>("/api/voice/master/reset", {
        method: "POST",
        body: JSON.stringify({ language }),
      }),
    onSuccess: (res) => {
      activeMasterTurnRef.current = null
      setMasterRunning(false)
      setMasterToolStatus(null)
      queryClient.setQueryData<VoiceDeskState | undefined>(
        ["voice-desk-state", sessionId],
        (prev) =>
          prev
            ? { ...prev, settings: res.settings, master_thread: res.master_thread }
            : { settings: res.settings, master_thread: res.master_thread, threads: [] },
      )
      setErrorBanner(null)
      void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
    },
    onError: (error) => setErrorBanner(errorMessage(error)),
  })

  const playCachedFiller = useCallback(
    (category: FillerCategory, options?: { minGapMs?: number }): boolean => {
      if (!fillersEnabledRef.current) return false
      const currentSettings = settingsRef.current
      if (!currentSettings?.tts_model || !currentSettings?.tts_voice) return false
      const nowMs = Date.now()
      const minGap = options?.minGapMs ?? 0
      if (minGap > 0 && nowMs - lastFillerAtRef.current < minGap) return false
      const picked = pickCachedFiller(
        {
          ttsModel: currentSettings.tts_model,
          ttsVoice: currentSettings.tts_voice,
          language,
        },
        category,
        lastFillerByCategoryRef.current[category] ?? null,
      )
      if (!picked) return false
      lastFillerByCategoryRef.current[category] = picked.phrase
      lastFillerAtRef.current = nowMs
      ensurePlayer().enqueueBlob(
        picked.blob,
        (isPlaying) => setSpeaking(isPlaying),
        (error) => {
          if (!isAutoplayBlockedError(error)) setErrorBanner(errorMessage(error))
        },
      )
      return true
    },
    [ensurePlayer, language],
  )

  const enqueueStreamSentence = useCallback(
    (sentence: string) => {
      const currentSettings = settingsRef.current
      if (!currentSettings?.tts_model || !currentSettings?.tts_voice || !sentence.trim()) return
      ensurePlayer().enqueueSentence(
        sentence,
        (text, signal) => requestSpeechBlob({ text }, signal),
        (isPlaying) => setSpeaking(isPlaying),
        (error) => {
          if (!isAutoplayBlockedError(error)) setErrorBanner(errorMessage(error))
        },
      )
    },
    [ensurePlayer, requestSpeechBlob],
  )

  const speakNow = useCallback(
    async (sentences: readonly string[], leadFiller?: FillerCategory) => {
      const currentSettings = settingsRef.current
      if (!currentSettings?.tts_model || !currentSettings?.tts_voice || sentences.length === 0) return
      const player = ensurePlayer()
      player.unlock()
      if (leadFiller) {
        player.stop()
        playCachedFiller(leadFiller)
        for (const sentence of sentences) {
          enqueueStreamSentence(sentence)
        }
        return
      }
      try {
        await player.speakSentences(
          sentences,
          (sentence, signal) => requestSpeechBlob({ text: sentence }, signal),
          (isPlaying) => setSpeaking(isPlaying),
        )
      } catch (error) {
        if (!isAutoplayBlockedError(error)) setErrorBanner(errorMessage(error))
      }
    },
    [enqueueStreamSentence, ensurePlayer, playCachedFiller, requestSpeechBlob],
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
          const reply = language === "zh" ? "好的，已撤销刚才的派发。" : "Undone. Dispatch cancelled."
          setTimeline((prev) =>
            appendTimeline(prev, {
              id: `undo-${createdAt}`,
              role: "router",
              priority: "P0",
              threadId: null,
              threadTitle: null,
              text: reply,
              sentences: [reply],
              createdAt,
            }),
          )
          void speakNow([reply])
          return
        }
        if (pendingNow.confirmRequired && isConfirmCommand(res.transcript)) {
          commitPending(pendingNow)
          return
        }
      }

      if (res.decision.action === "resume_playback") {
        clearAckFillerTimer()
        pendingInterruptRef.current = null
        if (!userSpeakingRef.current) {
          ensurePlayer().resumeSuspended()
        }
        return
      }

      if (res.decision.action === "ignore_ambient") {
        clearAckFillerTimer()
        if (pendingInterruptRef.current && !userSpeakingRef.current) {
          pendingInterruptRef.current = null
          ensurePlayer().resumeSuspended()
        }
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

      if (res.streaming && res.master_thread_id) {
        pendingInterruptRef.current = null
        ensurePlayer().discardSuspended()
        const turnKey = res.turn_record_idx ? String(res.turn_record_idx) : `turn-${createdAt}`
        suppressedTurnIdsRef.current.delete(turnKey)
        activeMasterTurnRef.current = turnKey
        setMasterRunning(true)
        setMasterToolStatus(null)
        setTimeline((prev) =>
          appendTimeline(prev, {
            id: `m-${turnKey}`,
            role: "router",
            priority: "P0",
            threadId: res.master_thread_id ?? null,
            threadTitle: res.target_thread_title ?? null,
            turnId: turnKey,
            streaming: true,
            text: "",
            sentences: [],
            createdAt: createdAt + 1,
          }),
        )
        void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
        return
      }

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
        const action = res.decision.action === "control" ? "cancel" : res.decision.action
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
    [clearAckFillerTimer, commitPending, ensurePlayer, language, queryClient, sessionId, speakNow, t.ambientReasonBystander, t.ambientReasonWake],
  )

  const submitUtterance = useCallback(
    async (payload: { audio?: Blob; text?: string; forceSolo?: boolean; meta?: VoiceSegmentMeta }) => {
      // Queue follow-up utterances instead of dropping them when the previous segment is still in STT.
      if (processingRef.current) {
        if (utteranceQueueRef.current.length < 4) {
          utteranceQueueRef.current.push(payload)
        }
        return
      }
      processingRef.current = true
      setProcessing(true)
      setErrorBanner(null)
      let current: { audio?: Blob; text?: string; forceSolo?: boolean; meta?: VoiceSegmentMeta } | undefined = payload
      try {
        while (current) {
          const item = current
          current = undefined
          const effectivePresence = item.forceSolo
            ? "solo"
            : settingsRef.current?.presence_mode ?? "solo"
          const inHotWindow = Date.now() < hotWindowRef.current
          const interruptCtx = pendingInterruptRef.current
          const wasInterrupting = Boolean(item.meta?.wasInterrupting || interruptCtx)

          clearAckFillerTimer()
          // Delay local ack filler by 350ms and skip during soft-interruption checks so it never
          // talks over a user who is mid-pause or uttering a passive backchannel ("嗯嗯").
          if (item.audio && !wasInterrupting && (effectivePresence === "solo" || inHotWindow)) {
            ackFillerTimerRef.current = window.setTimeout(() => {
              ackFillerTimerRef.current = null
              if (!userSpeakingRef.current && !speakingRef.current) {
                playCachedFiller("ack", { minGapMs: 3000 })
              }
            }, 350)
          }

          const form = new FormData()
          if (item.audio) {
            const ext = item.meta?.mediaType === "audio/wav" || item.audio.type === "audio/wav" ? "wav" : "webm"
            form.append("audio", item.audio, `recording.${ext}`)
          }
          if (item.text) form.append("text", item.text)
          if (focusRef.current) form.append("focus_thread_id", focusRef.current)
          form.append("presence_mode", effectivePresence)
          form.append("hot_window_active", inHotWindow ? "true" : "false")
          form.append("language", language)
          if (wasInterrupting) {
            form.append("was_interrupting", "true")
            if (interruptCtx?.spokenText) form.append("interrupted_spoken", interruptCtx.spokenText)
            if (interruptCtx?.unspokenText) form.append("interrupted_unspoken", interruptCtx.unspokenText)
          }
          const result = await requestForm<UtteranceResponse>("/api/voice/utterance", form)
          briefingCooldownUntilRef.current = Date.now() + 1_200
          handleUtteranceResult(result)
          if (utteranceQueueRef.current.length > 0) {
            current = utteranceQueueRef.current.shift()
          }
        }
      } catch (error) {
        clearAckFillerTimer()
        const msg = errorMessage(error)
        if (/ASR_RESPONSE_HAVE_NO_WORDS|NO_SPEECH|AUDIO_TOO_SHORT|NO_WORDS/i.test(msg)) {
          pendingInterruptRef.current = null
          if (ensurePlayer().hasSuspendedPlayback()) {
            ensurePlayer().resumeSuspended()
          }
        } else {
          setErrorBanner(msg)
        }
      } finally {
        processingRef.current = false
        setProcessing(false)
      }
    },
    [clearAckFillerTimer, handleUtteranceResult, language, playCachedFiller, requestForm],
  )

  const handleServerEvent = useCallback(
    (event: VoiceServerEvent) => {
      if (event.event_type === "master_sentence") {
        if (event.turn_id && suppressedTurnIdsRef.current.has(event.turn_id)) {
          return
        }
        const turnKey = event.turn_id ?? activeMasterTurnRef.current ?? event.id
        if (activeMasterTurnRef.current && event.turn_id && activeMasterTurnRef.current !== event.turn_id) {
          return
        }
        clearAckFillerTimer()
        activeMasterTurnRef.current = turnKey
        setMasterRunning(true)
        setMasterToolStatus(null)
        const sentence = (event.sentences[0] ?? event.summary).trim()
        if (!sentence) return
        setTimeline((prev) => {
          const existingIdx = prev.findIndex((entry) => entry.turnId === turnKey && entry.role === "router")
          if (existingIdx >= 0) {
            const existing = prev[existingIdx]
            const updated: SpokenTimelineEntry = {
              ...existing,
              text: existing.text ? `${existing.text} ${sentence}` : sentence,
              sentences: [...existing.sentences, sentence],
              streaming: true,
            }
            const next = [...prev]
            next[existingIdx] = updated
            return next
          }
          return appendTimeline(prev, {
            id: `m-${turnKey}`,
            role: "router",
            priority: "P0",
            threadId: event.thread_id,
            threadTitle: event.thread_title,
            turnId: turnKey,
            streaming: true,
            text: sentence,
            sentences: [sentence],
            createdAt: event.created_at * 1000,
          })
        })
        if (!userSpeakingRef.current) {
          enqueueStreamSentence(sentence)
        }
        return
      }

      if (event.event_type === "master_status") {
        if (event.turn_id && suppressedTurnIdsRef.current.has(event.turn_id)) {
          return
        }
        if (activeMasterTurnRef.current && event.turn_id && activeMasterTurnRef.current !== event.turn_id) {
          return
        }
        setMasterRunning(true)
        const toolName = event.summary.startsWith("tool:") ? event.summary.slice(5) : event.summary
        setMasterToolStatus(toolName || null)
        if (!speakingRef.current && !userSpeakingRef.current && !playerRef.current?.hasSuspendedPlayback()) {
          playCachedFiller("working", { minGapMs: 4500 })
        }
        return
      }

      if (event.event_type === "master_done") {
        if (event.turn_id && suppressedTurnIdsRef.current.has(event.turn_id)) {
          return
        }
        clearAckFillerTimer()
        const turnKey = event.turn_id ?? activeMasterTurnRef.current
        setMasterRunning(false)
        setMasterToolStatus(null)
        const fallbackSentences = event.sentences.filter((s) => s.trim().length > 0)
        setTimeline((prev) => {
          if (turnKey) {
            const idx = prev.findIndex((entry) => entry.turnId === turnKey && entry.role === "router")
            if (idx >= 0) {
              const existing = prev[idx]
              const nextText =
                existing.text || fallbackSentences.join(" ") || event.summary
              const nextSentences =
                existing.sentences.length > 0 ? existing.sentences : fallbackSentences
              const next = [...prev]
              next[idx] = {
                ...existing,
                text: nextText,
                sentences: nextSentences,
                streaming: false,
              }
              return next
            }
          }
          if (fallbackSentences.length === 0 && !event.summary) return prev
          return appendTimeline(prev, {
            id: event.id,
            role: "router",
            priority: "P0",
            threadId: event.thread_id,
            threadTitle: event.thread_title,
            turnId: turnKey ?? null,
            streaming: false,
            text: fallbackSentences.join(" ") || event.summary,
            sentences: fallbackSentences,
            createdAt: event.created_at * 1000,
          })
        })
        if (!userSpeakingRef.current) {
          for (const sentence of fallbackSentences) {
            enqueueStreamSentence(sentence)
          }
        }
        void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
        return
      }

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
      if (globalMode && !modalOpenRef.current) {
        setUnreadCount((count) => Math.min(99, count + 1))
      }
      void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
    },
    [clearAckFillerTimer, enqueueStreamSentence, globalMode, playCachedFiller, queryClient, sessionId],
  )

  const streamShouldConnect = !disableLiveStream && isLiveInterested

  useEffect(() => {
    if (!streamShouldConnect) {
      setSseConnected(false)
      return
    }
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
        // retry silently unless aborted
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
  }, [getBearer, handleServerEvent, streamShouldConnect])

  const fillerTtsModel = settings?.tts_model ?? ""
  const fillerTtsVoice = settings?.tts_voice ?? ""
  const fillerReady = Boolean(settings?.ready && fillerTtsModel && fillerTtsVoice)

  useEffect(() => {
    const total = allFillerEntries(language).length
    if (disableLiveStream || !isLiveInterested || !fillersEnabled || !fillerReady) {
      setFillerProgress((prev) => ({
        ready: fillersEnabled ? prev.ready : 0,
        total,
        warming: false,
      }))
      return
    }
    const controller = new AbortController()
    void warmVoiceFillers(
      { ttsModel: fillerTtsModel, ttsVoice: fillerTtsVoice, language },
      (phrase, signal) =>
        requestSpeechBlob({ text: phrase, model: fillerTtsModel, voice: fillerTtsVoice }, signal),
      (progress) => setFillerProgress(progress),
      controller.signal,
    )
    return () => controller.abort()
  }, [disableLiveStream, fillerReady, fillerTtsModel, fillerTtsVoice, fillersEnabled, isLiveInterested, language, requestSpeechBlob])

  useEffect(() => {
    if (
      speaking ||
      processing ||
      masterRunning ||
      pttHolding ||
      userSpeakingRef.current ||
      playerRef.current?.hasSuspendedPlayback() ||
      briefingQueue.length === 0
    ) {
      return
    }
    const waitMs = briefingCooldownUntilRef.current - Date.now()
    if (waitMs > 0) {
      const timer = window.setTimeout(() => setNowTick(Date.now()), waitMs + 40)
      return () => window.clearTimeout(timer)
    }
    const { item, rest } = dequeueNextBriefing(briefingQueue, language)
    if (!item) return
    setBriefingQueue(rest)
    if (item.threadId) {
      setFocusThreadId(item.threadId)
      setFocusUntil(Date.now() + FOCUS_GOLDEN_WINDOW_MS)
    }
    const leadCategory: FillerCategory = item.priority === "P1" ? "alert" : "briefing"
    void speakNow(item.sentences, leadCategory)
  }, [briefingQueue, language, masterRunning, nowTick, processing, pttHolding, speakNow, speaking])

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

  useEffect(() => {
    if (hotWindowUntil <= Date.now() && focusUntil <= Date.now()) return
    const timer = window.setInterval(() => setNowTick(Date.now()), 500)
    return () => window.clearInterval(timer)
  }, [focusUntil, hotWindowUntil])

  useEffect(() => {
    captureRef.current?.setOptions({
      muted,
      vadEnabled: inputMode === "vad",
      presenceMode,
      playbackActive: speaking,
    })
  }, [inputMode, muted, presenceMode, speaking])

  // Auto-unlock Web Audio on the next user gesture anywhere on the page (desktop & iOS Safari)
  // so background briefings, keyboard-triggered turns, and post-background resumes never go silent
  // or raise NotAllowedError.
  useEffect(() => {
    if (!isLiveInterested) return
    const handleGesture = () => {
      const player = ensurePlayer()
      if (player.needsUnlock()) {
        player.unlock()
      }
    }
    window.addEventListener("pointerdown", handleGesture, { capture: true, passive: true })
    window.addEventListener("touchstart", handleGesture, { capture: true, passive: true })
    window.addEventListener("keydown", handleGesture, { capture: true, passive: true })
    return () => {
      window.removeEventListener("pointerdown", handleGesture, true)
      window.removeEventListener("touchstart", handleGesture, true)
      window.removeEventListener("keydown", handleGesture, true)
    }
  }, [ensurePlayer, isLiveInterested])

  useEffect(() => {
    return () => {
      clearAckFillerTimer()
      captureRef.current?.stop()
      playerRef.current?.stop()
    }
  }, [clearAckFillerTimer])

  const toggleMic = useCallback(async () => {
    if (micActive) {
      captureRef.current?.stop()
      captureRef.current = null
      setMicActive(false)
      setLevels([])
      return
    }
    ensurePlayer().unlock()
    setErrorBanner(null)
    const engine = new VoiceCaptureEngine({
      onLevels: (bars) => setLevels(bars),
      onSpeechStart: ({ duringPlayback }) => {
        userSpeakingRef.current = true
        clearAckFillerTimer()
        if (duringPlayback || speakingRef.current) {
          const snapshot = ensurePlayer().duckAndPause()
          if (snapshot.spokenText || snapshot.unspokenText || snapshot.hasSuspendedAudio) {
            pendingInterruptRef.current = snapshot
          }
          setSpeaking(false)
        }
      },
      onBargeInConfirm: () => {
        suppressActiveMasterTurn()
        notifyServerInterrupt()
      },
      onSpeechAbort: () => {
        userSpeakingRef.current = false
        clearAckFillerTimer()
        if (pendingInterruptRef.current) {
          pendingInterruptRef.current = null
          ensurePlayer().resumeSuspended()
        }
      },
      onSegment: (blob, meta) => {
        userSpeakingRef.current = false
        void submitUtterance({ audio: blob, meta })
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
      // On iOS Safari / Bluetooth headsets, acquiring getUserMedia can briefly interrupt the
      // playback AudioContext; re-unlocking right after start keeps TTS output active.
      ensurePlayer().unlock()
      captureRef.current = engine
      setMicActive(true)
    } catch (error) {
      const msg =
        error instanceof Error && error.message === "UNSUPPORTED_MEDIA_RECORDER"
          ? t.micUnsupported
          : t.micDenied
      setErrorBanner(msg)
    }
  }, [clearAckFillerTimer, ensurePlayer, inputMode, micActive, muted, notifyServerInterrupt, presenceMode, speaking, submitUtterance, suppressActiveMasterTurn, t.micDenied, t.micUnsupported])

  const handleSkipSpeech = useCallback(() => {
    clearAckFillerTimer()
    pendingInterruptRef.current = null
    suppressActiveMasterTurn()
    notifyServerInterrupt()
    playerRef.current?.stop()
    setSpeaking(false)
  }, [clearAckFillerTimer, notifyServerInterrupt, suppressActiveMasterTurn])

  const handlePttDown = useCallback(async () => {
    ensurePlayer().unlock()
    if (!micActive) {
      await toggleMic()
    }
    setPttHolding(true)
    captureRef.current?.startManualHold()
  }, [ensurePlayer, micActive, toggleMic])

  const handlePttUp = useCallback(() => {
    if (!pttHolding) return
    setPttHolding(false)
    captureRef.current?.stopManualHold()
  }, [pttHolding])

  const shortcutsActive = !globalMode || modalOpen

  useEffect(() => {
    if (!shortcutsActive) return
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
  }, [handlePttDown, handlePttUp, handleSkipSpeech, inputMode, shortcutsActive, threads])

  const handleSaveSettings = useCallback(
    (draft: VoiceSettingsDraft) => {
      saveSettingsMutation.mutate({
        stt_model: draft.stt_model,
        tts_model: draft.tts_model,
        tts_voice: draft.tts_voice,
        router_model: draft.router_model,
        router_reasoning_effort: draft.router_reasoning_effort,
        wake_words: draft.wake_words,
      })
    },
    [saveSettingsMutation],
  )

  const handleTestVoice = useCallback(
    async (model: string, voice: string) => {
      const player = ensurePlayer()
      player.unlock()
      setTestingVoice(true)
      setErrorBanner(null)
      try {
        const blob = await requestSpeechBlob({ text: t.testVoicePhrase, model, voice })
        player.stop()
        player.enqueueBlob(
          blob,
          () => {},
          (err) => setErrorBanner(errorMessage(err)),
        )
      } catch (error) {
        setErrorBanner(errorMessage(error))
      } finally {
        setTestingVoice(false)
      }
    },
    [ensurePlayer, requestSpeechBlob, t.testVoicePhrase],
  )

  const hotWindowSeconds = Math.max(0, Math.ceil((hotWindowUntil - nowTick) / 1000))
  const meterState: DeskMeterState = muted
    ? "muted"
    : processing || (masterRunning && !speaking)
      ? "processing"
      : speaking
        ? "speaking"
        : pttHolding || (micActive && inputMode === "vad")
          ? presenceMode === "shared" && hotWindowSeconds > 0
            ? "hot_window"
            : "listening"
          : "idle"

  const focusedThread = threads.find((thread) => thread.id === focusThreadId) ?? null

  return {
    language,
    globalMode,
    modalOpen,
    setModalOpen,
    openModal,
    modalTab,
    setModalTab,
    alwaysOn,
    setAlwaysOn,
    unreadCount,
    stateQuery,
    settings,
    masterThread,
    masterRunning,
    masterToolStatus,
    resetMasterThreadMutation,
    fillersEnabled,
    setFillersEnabled,
    fillerProgress,
    threads,
    presenceMode,
    inputMode,
    focusThreadId,
    setFocusThreadId,
    setFocusUntil,
    focusedThread,
    micActive,
    muted,
    setMuted,
    pttHolding,
    processing,
    speaking,
    sseConnected,
    levels,
    errorBanner,
    setErrorBanner,
    timeline,
    ambient,
    setAmbient,
    ambientExpanded,
    setAmbientExpanded,
    pending,
    setPending,
    pendingCountdown,
    briefingQueue,
    hotWindowSeconds,
    meterState,
    settingsOpen,
    setSettingsOpen,
    drawerOpen,
    setDrawerOpen,
    quickText,
    setQuickText,
    testingVoice,
    setSelectedTtsModelForVoices,
    sttModels,
    ttsModels,
    chatModels,
    voices,
    voicesModel,
    sttCatalog,
    ttsCatalog,
    chatCatalog,
    voicesCatalog,
    sttError,
    ttsError,
    chatError,
    voicesError,
    saveSettingsMutation,
    dispatchMutation,
    speakNow,
    commitPending,
    submitUtterance,
    toggleMic,
    handleSkipSpeech,
    handlePttDown,
    handlePttUp,
    handleSaveSettings,
    handleTestVoice,
  }
}

export type VoiceDeskRuntime = ReturnType<typeof useVoiceDeskRuntime>

const VoiceDeskContext = createContext<VoiceDeskRuntime | null>(null)

export function VoiceDeskRuntimeProvider({
  children,
  ...props
}: VoiceDeskProps & { children: ReactNode }) {
  const runtime = useVoiceDeskRuntime({ ...props, globalMode: true })
  return <VoiceDeskContext.Provider value={runtime}>{children}</VoiceDeskContext.Provider>
}

export function useGlobalVoiceDesk(): VoiceDeskRuntime {
  const ctx = useContext(VoiceDeskContext)
  if (!ctx) {
    throw new Error("useGlobalVoiceDesk must be used inside VoiceDeskProvider")
  }
  return ctx
}

export function useOptionalGlobalVoiceDesk(): VoiceDeskRuntime | null {
  return useContext(VoiceDeskContext)
}
