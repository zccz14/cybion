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
  fillerCategoryForBucket,
  pickCachedFiller,
  readFillersEnabled,
  warmVoiceFillers,
  writeFillersEnabled,
  type FillerCategory,
  type FillerProgress,
} from "@/lib/voice-fillers"
import {
  classifyWakeWindowState,
  dequeueNextBriefing,
  detectHotWindowRefreshClear,
  effectivePriority,
  enqueueBriefing,
  HOT_WINDOW_MS,
  voiceCopy,
  writeHotWindowRefreshProbe,
  type BriefingQueueItem,
  type DeskMeterState,
  type FillerPlaybackOutcome,
  type PresenceMode,
  type UtteranceResponse,
  type VoiceDeskState,
  type VoiceLanguage,
  type VoiceOption,
  type VoiceServerEvent,
  type VoiceSettings,
  type VoiceTelemetryEvent,
  type VoiceThreadSummary,
  type WakeFunnelStage,
} from "@/lib/voice-desk"

const OUTPUT_MUTED_STORAGE_KEY = "cybion:voice-output-muted"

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
  disableLiveStream?: boolean
}

function readOutputMuted(): boolean {
  try {
    return window.localStorage.getItem(OUTPUT_MUTED_STORAGE_KEY) === "1"
  } catch {
    return false
  }
}

function writeOutputMuted(muted: boolean): void {
  try {
    window.localStorage.setItem(OUTPUT_MUTED_STORAGE_KEY, muted ? "1" : "0")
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
    disableLiveStream = false,
    globalMode,
  } = props
  const t = voiceCopy(language)
  const queryClient = useQueryClient()

  const [modalOpen, setModalOpenState] = useState(false)
  const [modalTab, setModalTab] = useState<VoiceDeskModalTab>("control")
  const [unreadCount, setUnreadCount] = useState(0)

  const [micActive, setMicActive] = useState(false)
  const [muted, setMuted] = useState(false)
  const [outputMuted, setOutputMutedState] = useState<boolean>(() => readOutputMuted())
  const [processing, setProcessing] = useState(false)
  const [speaking, setSpeaking] = useState(false)
  const [sseConnected, setSseConnected] = useState(false)
  const [levels, setLevels] = useState<number[]>([])
  const [errorBanner, setErrorBanner] = useState<string | null>(null)
  const [briefingQueue, setBriefingQueue] = useState<BriefingQueueItem[]>([])
  const [hotWindowUntil, setHotWindowUntil] = useState<number>(0)
  const [nowTick, setNowTick] = useState<number>(() => Date.now())
  const [settingsOpen, setSettingsOpen] = useState(false)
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
  const userSpeakingRef = useRef(false)
  const hotWindowRef = useRef<number>(0)
  const settingsRef = useRef<VoiceSettings | null>(null)
  const modalOpenRef = useRef(false)
  const activeMasterTurnRef = useRef<string | null>(null)
  const suppressedTurnIdsRef = useRef<Set<string>>(new Set())
  const pendingInterruptRef = useRef<InterruptedPlaybackContext | null>(null)
  const utteranceQueueRef = useRef<Array<{ audio: Blob; meta?: VoiceSegmentMeta }>>([])
  const briefingCooldownUntilRef = useRef<number>(0)
  const lastFillerByCategoryRef = useRef<Record<string, string | null>>({})
  const lastFillerAtRef = useRef<number>(0)
  const fillersEnabledRef = useRef<boolean>(fillersEnabled)
  const outputMutedRef = useRef<boolean>(outputMuted)
  const repliedTurnIdsRef = useRef<Set<string>>(new Set())
  const pendingChimeFillerTimerRef = useRef<number | null>(null)
  const lastColdWakeAtRef = useRef<number>(0)
  const coldWakeCancelReportedRef = useRef<boolean>(false)
  const hotWindowExpiredReportedForRef = useRef<number>(0)

  const ensurePlayer = useCallback(() => {
    if (!playerRef.current) {
      playerRef.current = new SentenceSpeechPlayer()
    }
    return playerRef.current
  }, [])

  const emitTelemetry = useCallback(
    (events: VoiceTelemetryEvent[]) => {
      if (disableLiveStream || events.length === 0) return
      void request("/api/voice/telemetry", {
        method: "POST",
        body: JSON.stringify({ events }),
      }).catch(() => {})
    },
    [disableLiveStream, request],
  )

  const maybeReportQuickFalseWakeCancel = useCallback(() => {
    if (coldWakeCancelReportedRef.current) return
    const wokeAt = lastColdWakeAtRef.current
    if (wokeAt > 0 && Date.now() - wokeAt <= 5_000) {
      coldWakeCancelReportedRef.current = true
      emitTelemetry([
        {
          kind: "wake_funnel",
          presence_mode: "shared",
          window_state: "hot",
          stage: "wake_false_positive_cancel",
        },
      ])
    }
  }, [emitTelemetry])

  const clearPendingChimeFillerTimer = useCallback(() => {
    if (pendingChimeFillerTimerRef.current !== null) {
      window.clearTimeout(pendingChimeFillerTimerRef.current)
      pendingChimeFillerTimerRef.current = null
    }
  }, [])

  const notifyServerInterrupt = useCallback(() => {
    void request<{ ok: boolean; cancelled: boolean }>("/api/voice/interrupt", {
      method: "POST",
    }).catch(() => {})
  }, [request])

  const suppressActiveMasterTurn = useCallback(() => {
    const turnId = activeMasterTurnRef.current
    if (turnId) {
      suppressedTurnIdsRef.current.add(turnId)
      if (suppressedTurnIdsRef.current.size > 32) {
        const oldest = suppressedTurnIdsRef.current.values().next().value
        if (oldest) suppressedTurnIdsRef.current.delete(oldest)
      }
      activeMasterTurnRef.current = null
    }
    setMasterRunning(false)
    setMasterToolStatus(null)
  }, [])

  const setFillersEnabled = useCallback((enabled: boolean) => {
    setFillersEnabledState(enabled)
    fillersEnabledRef.current = enabled
    writeFillersEnabled(enabled)
  }, [])

  const setOutputMuted = useCallback((next: boolean | ((prev: boolean) => boolean)) => {
    setOutputMutedState((prev) => {
      const resolved = typeof next === "function" ? next(prev) : next
      outputMutedRef.current = resolved
      writeOutputMuted(resolved)
      if (resolved) {
        pendingInterruptRef.current = null
        playerRef.current?.stop()
        setSpeaking(false)
      }
      return resolved
    })
  }, [])

  const setModalOpen = useCallback((open: boolean) => {
    if (open) ensurePlayer().unlock()
    setModalOpenState(open)
    if (open) setUnreadCount(0)
  }, [ensurePlayer])

  const openModal = useCallback((tab: VoiceDeskModalTab = "control") => {
    ensurePlayer().unlock()
    setModalTab(tab)
    setModalOpenState(true)
    setUnreadCount(0)
  }, [ensurePlayer])

  const stateQuery = useQuery({
    queryKey: ["voice-desk-state", sessionId],
    queryFn: ({ signal }) => request<VoiceDeskState>("/api/voice/state", { signal }),
    refetchInterval: 8_000,
  })

  const settings = stateQuery.data?.settings ?? null
  const masterThread: VoiceThreadSummary | null = stateQuery.data?.master_thread ?? null
  const presenceMode: PresenceMode = settings?.presence_mode ?? "solo"

  const activeTtsModel = selectedTtsModelForVoices || settings?.tts_model || ""
  const catalogNeeded = globalMode
    ? modalOpen && (modalTab === "settings" || (settings !== null && !settings.ready))
    : settingsOpen || (settings !== null && !settings.ready)

  const ttsCatalog = useQuery({
    queryKey: ["voice-models", "tts", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=tts", { signal }),
    enabled: catalogNeeded,
    staleTime: 5 * 60_000,
    retry: false,
  })
  const decisionCatalog = useQuery({
    queryKey: ["voice-models", "decision", sessionId],
    queryFn: ({ signal }) => request<UpstreamCatalog>("/api/integrations/upstreams/models?kind=decision", { signal }),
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

  const ttsModels = useMemo(() => flattenCatalog(ttsCatalog.data), [ttsCatalog.data])
  const decisionModels = useMemo(() => flattenCatalog(decisionCatalog.data), [decisionCatalog.data])
  const ttsError = catalogErrorMessage(ttsCatalog.data, ttsCatalog.error)
  const decisionError = catalogErrorMessage(decisionCatalog.data, decisionCatalog.error)
  const voices = voicesCatalog.data?.voices ?? []
  const voicesModel = voicesCatalog.data?.model ?? ""
  const voicesError = voicesCatalog.error ? errorMessage(voicesCatalog.error) : null

  useEffect(() => {
    speakingRef.current = speaking
    processingRef.current = processing
    hotWindowRef.current = hotWindowUntil
    settingsRef.current = settings
    modalOpenRef.current = modalOpen
  }, [speaking, processing, hotWindowUntil, settings, modalOpen])

  useEffect(() => {
    if (typeof window === "undefined") return
    const remainingMs = detectHotWindowRefreshClear(window.sessionStorage, Date.now())
    if (remainingMs !== null) {
      emitTelemetry([
        {
          kind: "hot_window",
          action: "cleared_refresh",
          chime_status: "none",
          remaining_ms: remainingMs,
        },
      ])
    }
  }, [emitTelemetry])

  const saveSettingsMutation = useMutation({
    mutationFn: (payload: Record<string, unknown>) =>
      request<VoiceSettings>("/api/voice/settings", {
        method: "PUT",
        body: JSON.stringify(payload),
      }),
    onSuccess: (updated) => {
      if (updated.presence_mode !== "shared" && hotWindowRef.current > Date.now()) {
        const remainingMs = Math.max(0, Math.round(hotWindowRef.current - Date.now()))
        hotWindowRef.current = 0
        setHotWindowUntil(0)
        writeHotWindowRefreshProbe(typeof window !== "undefined" ? window.sessionStorage : null, 0)
        emitTelemetry([
          {
            kind: "hot_window",
            action: "cleared_mode_switch",
            chime_status: "none",
            remaining_ms: remainingMs,
          },
        ])
      }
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
            : { settings: res.settings, master_thread: res.master_thread },
      )
      setErrorBanner(null)
      void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
    },
    onError: (error) => setErrorBanner(errorMessage(error)),
  })

  const playCachedFiller = useCallback(
    (
      category: FillerCategory,
      options?: { minGapMs?: number; turnId?: string; reportTelemetry?: boolean; delayMs?: number },
    ): boolean => {
      const report = (outcome: FillerPlaybackOutcome) => {
        if (!options?.reportTelemetry) return
        emitTelemetry([
          {
            kind: "filler_playback",
            outcome,
            bucket: category,
            turn_id: options.turnId,
            delay_ms: options.delayMs,
          },
        ])
      }
      if (!fillersEnabledRef.current) {
        report("dropped_disabled")
        return false
      }
      if (outputMutedRef.current) {
        report("dropped_muted")
        return false
      }
      const currentSettings = settingsRef.current
      if (!currentSettings?.tts_model || !currentSettings?.tts_voice) {
        report("dropped_cache_miss")
        return false
      }
      const nowMs = Date.now()
      if (options?.minGapMs && nowMs - lastFillerAtRef.current < options.minGapMs) {
        report("dropped_cooldown")
        return false
      }
      const picked = pickCachedFiller(
        {
          ttsModel: currentSettings.tts_model,
          ttsVoice: currentSettings.tts_voice,
          language,
        },
        category,
        lastFillerByCategoryRef.current[category] ?? null,
      )
      if (!picked) {
        report("dropped_cache_miss")
        return false
      }
      lastFillerByCategoryRef.current[category] = picked.phrase
      lastFillerAtRef.current = nowMs
      ensurePlayer().enqueueBlob(
        picked.blob,
        (isPlaying) => setSpeaking(isPlaying),
        (error) => {
          if (!isAutoplayBlockedError(error)) setErrorBanner(errorMessage(error))
        },
        (playbackOutcome) => {
          if (playbackOutcome === "played") {
            report("played")
          } else if (playbackOutcome === "autoplay_blocked") {
            report("dropped_autoplay_blocked")
          } else {
            report("interrupted_by_user")
          }
        },
      )
      return true
    },
    [emitTelemetry, ensurePlayer, language],
  )

  const enqueueStreamSentence = useCallback(
    (sentence: string) => {
      if (outputMutedRef.current) return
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
      if (outputMutedRef.current) return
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

  const handleUtteranceResult = useCallback(
    (result: UtteranceResponse) => {
      const { decision } = result

      if (decision.action === "resume_playback") {
        pendingInterruptRef.current = null
        if (playerRef.current?.hasSuspendedPlayback()) {
          playerRef.current.resumeSuspended()
        }
        return
      }

      if (decision.action === "ignore_ambient") {
        if (pendingInterruptRef.current && playerRef.current?.hasSuspendedPlayback()) {
          pendingInterruptRef.current = null
          playerRef.current.resumeSuspended()
        }
        return
      }

      pendingInterruptRef.current = null
      playerRef.current?.discardSuspended()

      let chimeJustPlayed = false
      if (settingsRef.current?.presence_mode === "shared") {
        const nowMs = Date.now()
        const wasHot = hotWindowRef.current > nowMs
        const nextUntil = nowMs + HOT_WINDOW_MS
        hotWindowRef.current = nextUntil
        hotWindowExpiredReportedForRef.current = 0
        setHotWindowUntil(nextUntil)
        writeHotWindowRefreshProbe(typeof window !== "undefined" ? window.sessionStorage : null, nextUntil)
        if (!wasHot) {
          lastColdWakeAtRef.current = nowMs
          coldWakeCancelReportedRef.current = false
          let chimeStatus: "played" | "muted" | "failed" = "muted"
          if (!outputMutedRef.current) {
            const ok = ensurePlayer().playWakeChime()
            chimeJustPlayed = ok
            chimeStatus = ok ? "played" : "failed"
          }
          emitTelemetry([
            {
              kind: "hot_window",
              action: "opened",
              chime_status: chimeStatus,
              remaining_ms: HOT_WINDOW_MS,
            },
          ])
        } else {
          emitTelemetry([
            {
              kind: "hot_window",
              action: "extended",
              chime_status: "none",
              remaining_ms: HOT_WINDOW_MS,
            },
          ])
        }
      }

      if (decision.action === "master_thread") {
        const turnKey =
          result.turn_record_idx !== null && result.turn_record_idx !== undefined
            ? String(result.turn_record_idx)
            : `pending-${Date.now()}`
        activeMasterTurnRef.current = turnKey
        suppressedTurnIdsRef.current.delete(turnKey)
        setMasterRunning(Boolean(result.streaming))
        setMasterToolStatus(null)

        const fillerCategory = fillerCategoryForBucket(result.filler_bucket)
        if (!fillerCategory) {
          emitTelemetry([
            {
              kind: "filler_playback",
              outcome: "decision_none",
              bucket: "none",
              turn_id: turnKey,
            },
          ])
        } else if (!result.streaming || repliedTurnIdsRef.current.has(turnKey)) {
          emitTelemetry([
            {
              kind: "filler_playback",
              outcome: "preempted_by_reply",
              bucket: fillerCategory,
              turn_id: turnKey,
            },
          ])
        } else if (userSpeakingRef.current) {
          emitTelemetry([
            {
              kind: "filler_playback",
              outcome: "dropped_user_speaking",
              bucket: fillerCategory,
              turn_id: turnKey,
            },
          ])
        } else if (speakingRef.current) {
          emitTelemetry([
            {
              kind: "filler_playback",
              outcome: "dropped_already_speaking",
              bucket: fillerCategory,
              turn_id: turnKey,
            },
          ])
        } else if (chimeJustPlayed) {
          clearPendingChimeFillerTimer()
          const delayMs = 160
          pendingChimeFillerTimerRef.current = window.setTimeout(() => {
            pendingChimeFillerTimerRef.current = null
            if (repliedTurnIdsRef.current.has(turnKey)) {
              emitTelemetry([
                {
                  kind: "filler_playback",
                  outcome: "preempted_by_reply",
                  bucket: fillerCategory,
                  turn_id: turnKey,
                  delay_ms: delayMs,
                },
              ])
              return
            }
            if (userSpeakingRef.current) {
              emitTelemetry([
                {
                  kind: "filler_playback",
                  outcome: "dropped_user_speaking",
                  bucket: fillerCategory,
                  turn_id: turnKey,
                  delay_ms: delayMs,
                },
              ])
              return
            }
            if (speakingRef.current) {
              emitTelemetry([
                {
                  kind: "filler_playback",
                  outcome: "dropped_already_speaking",
                  bucket: fillerCategory,
                  turn_id: turnKey,
                  delay_ms: delayMs,
                },
              ])
              return
            }
            playCachedFiller(fillerCategory, {
              minGapMs: 3_000,
              turnId: turnKey,
              reportTelemetry: true,
              delayMs,
            })
          }, delayMs)
        } else {
          playCachedFiller(fillerCategory, {
            minGapMs: 3_000,
            turnId: turnKey,
            reportTelemetry: true,
          })
        }

        if (result.sentences.length > 0 && !result.streaming) {
          void speakNow(result.sentences)
        }
        void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
        return
      }

      if (result.sentences.length > 0) {
        void speakNow(result.sentences)
      }
    },
    [clearPendingChimeFillerTimer, emitTelemetry, ensurePlayer, playCachedFiller, queryClient, sessionId, speakNow],
  )

  const submitUtterance = useCallback(
    async (payload: { audio: Blob; meta?: VoiceSegmentMeta }) => {
      if (processingRef.current) {
        if (utteranceQueueRef.current.length < 4) {
          utteranceQueueRef.current.push(payload)
        } else {
          const mode = settingsRef.current?.presence_mode ?? "solo"
          emitTelemetry([
            {
              kind: "wake_funnel",
              presence_mode: mode,
              window_state: classifyWakeWindowState(mode, hotWindowRef.current, Date.now()),
              stage: "queue_dropped",
              voiced_ms: payload.meta?.voicedMs,
              audio_bytes: payload.audio.size,
            },
          ])
        }
        return
      }
      processingRef.current = true
      setProcessing(true)
      setErrorBanner(null)
      let current: { audio: Blob; meta?: VoiceSegmentMeta } | undefined = payload
      try {
        while (current) {
          const item = current
          current = undefined
          const effectivePresence = settingsRef.current?.presence_mode ?? "solo"
          const inHotWindow = Date.now() < hotWindowRef.current
          const interruptSnap = pendingInterruptRef.current
          const wasInterrupting = Boolean(item.meta?.wasInterrupting || interruptSnap)

          const form = new FormData()
          const ext = item.audio.type.includes("wav") ? "wav" : "webm"
          form.append("audio", item.audio, `recording.${ext}`)
          if (wasInterrupting) {
            form.append("was_interrupting", "true")
            if (interruptSnap?.spokenText) {
              form.append("interrupted_spoken", interruptSnap.spokenText)
            }
            if (interruptSnap?.unspokenText) {
              form.append("interrupted_unspoken", interruptSnap.unspokenText)
            }
          }
          form.append("presence_mode", effectivePresence)
          form.append("hot_window_active", inHotWindow ? "true" : "false")
          form.append("language", language)
          const result = await requestForm<UtteranceResponse>("/api/voice/utterance", form)
          briefingCooldownUntilRef.current = Date.now() + 1_200
          handleUtteranceResult(result)
          if (utteranceQueueRef.current.length > 0) {
            current = utteranceQueueRef.current.shift()
          }
        }
      } catch (error) {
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
    [emitTelemetry, ensurePlayer, handleUtteranceResult, language, requestForm],
  )

  const handleServerEvent = useCallback(
    (event: VoiceServerEvent) => {
      if (event.event_type === "master_sentence") {
        if (event.turn_id && suppressedTurnIdsRef.current.has(event.turn_id)) return
        const turnKey = event.turn_id ?? activeMasterTurnRef.current ?? event.id
        if (activeMasterTurnRef.current && event.turn_id && activeMasterTurnRef.current !== event.turn_id) {
          return
        }
        repliedTurnIdsRef.current.add(turnKey)
        if (repliedTurnIdsRef.current.size > 32) {
          const oldest = repliedTurnIdsRef.current.values().next().value
          if (oldest) repliedTurnIdsRef.current.delete(oldest)
        }
        activeMasterTurnRef.current = turnKey
        setMasterRunning(true)
        setMasterToolStatus(null)
        const sentence = (event.sentences[0] ?? event.summary).trim()
        if (!sentence) return
        if (!userSpeakingRef.current) {
          enqueueStreamSentence(sentence)
        }
        return
      }

      if (event.event_type === "master_status") {
        if (event.turn_id && suppressedTurnIdsRef.current.has(event.turn_id)) return
        if (activeMasterTurnRef.current && event.turn_id && activeMasterTurnRef.current !== event.turn_id) {
          return
        }
        setMasterRunning(true)
        const toolName = event.summary.startsWith("tool:") ? event.summary.slice(5) : event.summary
        setMasterToolStatus(toolName || null)
        if (!speakingRef.current && !userSpeakingRef.current) {
          playCachedFiller("working", { minGapMs: 4500 })
        }
        return
      }

      if (event.event_type === "master_done") {
        if (event.turn_id && suppressedTurnIdsRef.current.has(event.turn_id)) return
        if (activeMasterTurnRef.current && event.turn_id && activeMasterTurnRef.current !== event.turn_id) {
          return
        }
        setMasterRunning(false)
        setMasterToolStatus(null)
        briefingCooldownUntilRef.current = Date.now() + 1_200
        const fallbackSentences = event.sentences.filter((s) => s.trim().length > 0)
        if (!userSpeakingRef.current) {
          for (const sentence of fallbackSentences) {
            enqueueStreamSentence(sentence)
          }
        }
        void queryClient.invalidateQueries({ queryKey: ["voice-desk-state", sessionId] })
        return
      }

      const priority = effectivePriority(event)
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
    [enqueueStreamSentence, globalMode, playCachedFiller, queryClient, sessionId],
  )

  const streamShouldConnect = !disableLiveStream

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
    if (disableLiveStream || !fillersEnabled || !fillerReady || outputMuted) {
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
  }, [disableLiveStream, fillerReady, fillerTtsModel, fillerTtsVoice, fillersEnabled, language, outputMuted, requestSpeechBlob])

  useEffect(() => {
    if (briefingQueue.length === 0) return
    if (outputMuted) {
      setBriefingQueue([])
      return
    }
    if (
      speaking ||
      processing ||
      masterRunning ||
      userSpeakingRef.current ||
      playerRef.current?.hasSuspendedPlayback()
    ) {
      return
    }
    const cooldownRemaining = briefingCooldownUntilRef.current - Date.now()
    if (cooldownRemaining > 0) {
      const timer = window.setTimeout(() => setNowTick(Date.now()), cooldownRemaining + 20)
      return () => window.clearTimeout(timer)
    }
    const { item, rest } = dequeueNextBriefing(briefingQueue, language)
    if (!item) return
    setBriefingQueue(rest)
    const leadCategory: FillerCategory = item.priority === "P1" ? "alert" : "briefing"
    void speakNow(item.sentences, leadCategory)
  }, [briefingQueue, language, masterRunning, nowTick, outputMuted, processing, speakNow, speaking])

  useEffect(() => {
    if (hotWindowUntil <= 0) return
    if (nowTick >= hotWindowUntil) {
      if (hotWindowExpiredReportedForRef.current !== hotWindowUntil) {
        hotWindowExpiredReportedForRef.current = hotWindowUntil
        hotWindowRef.current = 0
        setHotWindowUntil(0)
        writeHotWindowRefreshProbe(typeof window !== "undefined" ? window.sessionStorage : null, 0)
        emitTelemetry([
          {
            kind: "hot_window",
            action: "expired",
            chime_status: "none",
            remaining_ms: 0,
          },
        ])
      }
      return
    }
    const timer = window.setInterval(() => setNowTick(Date.now()), 500)
    return () => window.clearInterval(timer)
  }, [emitTelemetry, hotWindowUntil, nowTick])

  useEffect(() => {
    captureRef.current?.setOptions({
      muted,
      vadEnabled: true,
      presenceMode,
      playbackActive: speaking,
    })
  }, [muted, presenceMode, speaking])

  useEffect(() => {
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
  }, [ensurePlayer])

  useEffect(() => {
    return () => {
      clearPendingChimeFillerTimer()
      captureRef.current?.stop()
      playerRef.current?.stop()
    }
  }, [clearPendingChimeFillerTimer])

  const toggleMic = useCallback(async () => {
    if (micActive) {
      maybeReportQuickFalseWakeCancel()
      clearPendingChimeFillerTimer()
      if (hotWindowRef.current > Date.now()) {
        const remainingMs = Math.max(0, Math.round(hotWindowRef.current - Date.now()))
        hotWindowRef.current = 0
        setHotWindowUntil(0)
        writeHotWindowRefreshProbe(typeof window !== "undefined" ? window.sessionStorage : null, 0)
        emitTelemetry([
          {
            kind: "hot_window",
            action: "cleared_hangup",
            chime_status: "none",
            remaining_ms: remainingMs,
          },
        ])
      }
      captureRef.current?.stop()
      captureRef.current = null
      setMicActive(false)
      setLevels([])
      return
    }
    ensurePlayer().unlock()
    setErrorBanner(null)
    const funnelStage = (suffix: "speech_start" | "speech_abort" | "segment_emitted") => {
      const mode = settingsRef.current?.presence_mode ?? "solo"
      const windowState = classifyWakeWindowState(mode, hotWindowRef.current, Date.now())
      const stage = `${windowState}_${suffix}` as WakeFunnelStage
      return { mode, windowState, stage }
    }
    const engine = new VoiceCaptureEngine({
      onLevels: (bars) => setLevels(bars),
      onSpeechStart: ({ duringPlayback }) => {
        userSpeakingRef.current = true
        const { mode, windowState, stage } = funnelStage("speech_start")
        emitTelemetry([{ kind: "wake_funnel", presence_mode: mode, window_state: windowState, stage }])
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
        const { mode, windowState, stage } = funnelStage("speech_abort")
        emitTelemetry([{ kind: "wake_funnel", presence_mode: mode, window_state: windowState, stage }])
        if (ensurePlayer().hasSuspendedPlayback()) {
          pendingInterruptRef.current = null
          ensurePlayer().resumeSuspended()
        }
      },
      onSegment: (blob, meta) => {
        userSpeakingRef.current = false
        const { mode, windowState, stage } = funnelStage("segment_emitted")
        emitTelemetry([
          {
            kind: "wake_funnel",
            presence_mode: mode,
            window_state: windowState,
            stage,
            voiced_ms: meta.voicedMs,
            audio_bytes: blob.size,
          },
        ])
        void submitUtterance({ audio: blob, meta })
      },
      onError: (msg) => setErrorBanner(msg),
    })
    engine.setOptions({
      muted,
      vadEnabled: true,
      presenceMode,
      playbackActive: speaking,
    })
    try {
      await engine.start()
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
  }, [clearPendingChimeFillerTimer, emitTelemetry, ensurePlayer, maybeReportQuickFalseWakeCancel, micActive, muted, notifyServerInterrupt, presenceMode, speaking, submitUtterance, suppressActiveMasterTurn, t.micDenied, t.micUnsupported])

  const handleSkipSpeech = useCallback(() => {
    maybeReportQuickFalseWakeCancel()
    clearPendingChimeFillerTimer()
    pendingInterruptRef.current = null
    suppressActiveMasterTurn()
    notifyServerInterrupt()
    playerRef.current?.stop()
    setSpeaking(false)
  }, [clearPendingChimeFillerTimer, maybeReportQuickFalseWakeCancel, notifyServerInterrupt, suppressActiveMasterTurn])

  const shortcutsActive = !globalMode || modalOpen

  useEffect(() => {
    if (!shortcutsActive) return
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null
      if (
        target &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)
      ) {
        return
      }
      if (settingsOpen || (globalMode && modalTab === "settings")) return
      if (event.code === "Space" && !event.repeat) {
        event.preventDefault()
        if (speakingRef.current) {
          handleSkipSpeech()
          return
        }
        if (settingsRef.current?.ready) {
          void toggleMic()
        }
      } else if (event.key.toLowerCase() === "m" && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault()
        setMuted((prev) => !prev)
      } else if (event.key.toLowerCase() === "s" && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault()
        setOutputMuted((prev) => !prev)
      } else if (event.key === "Escape") {
        if (speakingRef.current) {
          event.preventDefault()
          handleSkipSpeech()
        }
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => {
      window.removeEventListener("keydown", onKeyDown)
    }
  }, [globalMode, handleSkipSpeech, modalTab, setOutputMuted, settingsOpen, shortcutsActive, toggleMic])

  const handleSaveSettings = useCallback(
    (draft: VoiceSettingsDraft) => {
      saveSettingsMutation.mutate({
        tts_model: draft.tts_model,
        tts_voice: draft.tts_voice,
        wake_words: draft.wake_words,
        filler_decision_model: draft.filler_decision_model,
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
          (err) => {
            if (!isAutoplayBlockedError(err)) setErrorBanner(errorMessage(err))
          },
        )
      } catch (error) {
        if (!isAutoplayBlockedError(error)) setErrorBanner(errorMessage(error))
      } finally {
        setTestingVoice(false)
      }
    },
    [ensurePlayer, requestSpeechBlob, t.testVoicePhrase],
  )

  const hotWindowSeconds = Math.max(0, Math.ceil((hotWindowUntil - nowTick) / 1000))
  const meterState: DeskMeterState = !micActive
    ? speaking
      ? "speaking"
      : processing || masterRunning
        ? "processing"
        : "idle"
    : muted
      ? "muted"
      : speaking
        ? "speaking"
        : processing || masterRunning
          ? "processing"
          : presenceMode === "shared" && hotWindowSeconds > 0
            ? "hot_window"
            : "listening"

  return {
    language,
    globalMode,
    stateQuery,
    settings,
    masterThread,
    presenceMode,
    modalOpen,
    setModalOpen,
    openModal,
    modalTab,
    setModalTab,
    unreadCount,
    micActive,
    muted,
    setMuted,
    outputMuted,
    setOutputMuted,
    processing,
    speaking,
    sseConnected,
    levels,
    errorBanner,
    setErrorBanner,
    settingsOpen,
    setSettingsOpen,
    testingVoice,
    masterRunning,
    masterToolStatus,
    fillersEnabled,
    setFillersEnabled,
    fillerProgress,
    ttsModels,
    decisionModels,
    ttsLoading: ttsCatalog.isLoading || ttsCatalog.isFetching,
    decisionLoading: decisionCatalog.isLoading || decisionCatalog.isFetching,
    ttsError,
    decisionError,
    voices,
    voicesModel,
    voicesLoading: voicesCatalog.isLoading || voicesCatalog.isFetching,
    voicesError,
    hotWindowSeconds,
    meterState,
    saveSettingsMutation,
    resetMasterThreadMutation,
    toggleMic,
    handleSkipSpeech,
    handleSaveSettings,
    handleTestVoice,
    setSelectedTtsModelForVoices,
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
