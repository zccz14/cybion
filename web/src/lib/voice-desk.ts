export type VoiceLanguage = "en" | "zh"
export type PresenceMode = "solo" | "shared"
export type VoicePriority = "P0" | "P1" | "P2"
export type DeskMeterState = "idle" | "listening" | "processing" | "speaking" | "muted" | "hot_window"
export type VoiceReasoningEffort = "none" | "low" | "medium" | "high" | "xhigh" | "max"
export type FillerBucket =
  | "none"
  | "ack_neutral"
  | "check_lookup"
  | "think_analyze"
  | "execute_action"
export const DEFAULT_FILLER_DECISION_MODEL = "gemini-decision-1"

export type VoiceSettings = {
  effective_stt_model: string
  tts_model: string
  tts_voice: string
  effective_router_model: string
  router_reasoning_effort: VoiceReasoningEffort
  presence_mode: PresenceMode
  wake_words: string[]
  master_thread_id?: string | null
  filler_decision_model: string
  norm_configured: boolean
  ready: boolean
  updated_at: number
}

export type VoiceOption = {
  id: string
  name: string
  note?: string | null
}

export type VoiceThreadSummary = {
  id: string
  title: string
  status: string
  display_status: string
  blocked: boolean
  running_summary: string | null
  latest_preview: string
  updated_at: number
}

export type VoiceDeskState = {
  settings: VoiceSettings
  master_thread?: VoiceThreadSummary | null
}

export type RouterDecision = {
  action: "master_thread" | "ignore_ambient" | "resume_playback" | string
  thread_id?: string | null
  control_op?: string | null
  title?: string | null
  prompt?: string | null
  reply: string
  confirm_required: boolean
  ambient_reason?: string | null
}

export type UtteranceResponse = {
  transcript: string
  audio_ref: string | null
  media_type: string | null
  decision: RouterDecision
  sentences: string[]
  dispatched: boolean
  dispatched_thread_id: string | null
  target_thread_title: string | null
  master_thread_id?: string | null
  turn_record_idx?: number | null
  streaming?: boolean
  filler_bucket?: FillerBucket | null
}

export type VoiceServerEvent = {
  id: string
  event_type: "briefing" | "alert" | "master_sentence" | "master_status" | "master_done"
  priority: VoicePriority
  thread_id: string | null
  thread_title: string
  turn_id?: string | null
  blocked: boolean
  summary: string
  sentences: string[]
  created_at: number
}

export type BriefingQueueItem = {
  id: string
  priority: VoicePriority
  threadId: string | null
  threadTitle: string
  summary: string
  sentences: string[]
  createdAt: number
}

export const HOT_WINDOW_MS = 45_000
export const HOT_WINDOW_REFRESH_PROBE_KEY = "cybion:voice-hot-window-probe"

export type WakeWindowState = "cold" | "hot" | "solo"

export type FillerPlaybackOutcome =
  | "played"
  | "preempted_by_reply"
  | "interrupted_by_user"
  | "dropped_cache_miss"
  | "dropped_disabled"
  | "dropped_muted"
  | "dropped_cooldown"
  | "dropped_user_speaking"
  | "dropped_already_speaking"
  | "dropped_autoplay_blocked"
  | "decision_none"

export type WakeFunnelStage =
  | "cold_speech_start"
  | "cold_speech_abort"
  | "cold_segment_emitted"
  | "hot_speech_start"
  | "hot_speech_abort"
  | "hot_segment_emitted"
  | "solo_speech_start"
  | "solo_speech_abort"
  | "solo_segment_emitted"
  | "queue_dropped"
  | "wake_false_positive_cancel"

export type HotWindowAction =
  | "opened"
  | "extended"
  | "expired"
  | "cleared_refresh"
  | "cleared_mode_switch"
  | "cleared_hangup"

export type ChimeStatus = "played" | "muted" | "failed" | "none"

export type VoiceTelemetryEvent =
  | {
      kind: "filler_playback"
      outcome: FillerPlaybackOutcome
      bucket: string
      turn_id?: string
      delay_ms?: number
    }
  | {
      kind: "wake_funnel"
      presence_mode: PresenceMode
      window_state: WakeWindowState
      stage: WakeFunnelStage
      voiced_ms?: number
      audio_bytes?: number
    }
  | {
      kind: "hot_window"
      action: HotWindowAction
      chime_status?: ChimeStatus
      remaining_ms?: number
    }

export function classifyWakeWindowState(
  presenceMode: PresenceMode,
  hotWindowUntil: number,
  nowMs: number,
): WakeWindowState {
  if (presenceMode !== "shared") return "solo"
  return hotWindowUntil > nowMs ? "hot" : "cold"
}

/**
 * Probes sessionStorage on mount to detect whether a page refresh wiped an
 * active hot window (without restoring it, preserving current semantics).
 */
export function detectHotWindowRefreshClear(
  storage: Pick<Storage, "getItem" | "removeItem"> | null | undefined,
  nowMs: number,
): number | null {
  if (!storage) return null
  try {
    const raw = storage.getItem(HOT_WINDOW_REFRESH_PROBE_KEY)
    storage.removeItem(HOT_WINDOW_REFRESH_PROBE_KEY)
    if (!raw) return null
    const until = Number(raw)
    if (Number.isFinite(until) && until > nowMs) {
      return Math.round(until - nowMs)
    }
  } catch {
    // ignore storage errors
  }
  return null
}

export function writeHotWindowRefreshProbe(
  storage: Pick<Storage, "setItem" | "removeItem"> | null | undefined,
  untilMs: number,
): void {
  if (!storage) return
  try {
    if (untilMs > 0) {
      storage.setItem(HOT_WINDOW_REFRESH_PROBE_KEY, String(untilMs))
    } else {
      storage.removeItem(HOT_WINDOW_REFRESH_PROBE_KEY)
    }
  } catch {
    // ignore storage errors
  }
}

const PRIORITY_WEIGHT: Record<VoicePriority, number> = { P0: 0, P1: 1, P2: 2 }

/**
 * Resolves effective broadcast priority for spoken background briefings and alerts.
 */
export function effectivePriority(
  event: Pick<VoiceServerEvent, "priority" | "blocked" | "event_type">,
): VoicePriority {
  if (event.event_type === "alert" || event.blocked || event.priority === "P0" || event.priority === "P1") {
    return event.priority === "P0" ? "P0" : "P1"
  }
  return "P2"
}

/**
 * Enqueues a spoken item into the auditory arbitration queue (P0 > P1 > P2).
 */
export function enqueueBriefing(
  queue: readonly BriefingQueueItem[],
  item: BriefingQueueItem,
): BriefingQueueItem[] {
  const next = [...queue, item]
  next.sort((a, b) => {
    const diff = PRIORITY_WEIGHT[a.priority] - PRIORITY_WEIGHT[b.priority]
    return diff !== 0 ? diff : a.createdAt - b.createdAt
  })
  return next
}

/**
 * Dequeues the next spoken briefing. When two or more P2 items are queued and no
 * P0/P1 item is ahead of them, coalesces them into one concise digest.
 */
export function dequeueNextBriefing(
  queue: readonly BriefingQueueItem[],
  language: VoiceLanguage,
): { item: BriefingQueueItem | null; rest: BriefingQueueItem[] } {
  if (queue.length === 0) return { item: null, rest: [] }
  const first = queue[0]
  if (first.priority !== "P2") {
    return { item: first, rest: queue.slice(1) }
  }
  const p2Items = queue.filter((entry) => entry.priority === "P2")
  if (p2Items.length < 2) {
    return { item: first, rest: queue.slice(1) }
  }
  const titles = p2Items.slice(0, 3).map((entry) => entry.threadTitle).join(language === "zh" ? "、" : ", ")
  const summary = language === "zh"
    ? `有 ${p2Items.length} 个后台线程刚刚结算，包括 ${titles}。要逐条听细节可以直接问我。`
    : `${p2Items.length} background threads just settled, including ${titles}. Ask me if you want details.`
  const merged: BriefingQueueItem = {
    id: `digest-${p2Items[0].id}`,
    priority: "P2",
    threadId: p2Items[0].threadId,
    threadTitle: p2Items[0].threadTitle,
    summary,
    sentences: [summary],
    createdAt: p2Items[0].createdAt,
  }
  const remaining = queue.filter((entry) => entry.priority !== "P2")
  return { item: merged, rest: remaining }
}

export type SnrGateEvent = "speech_start" | "barge_in_confirm" | "speech_end" | "speech_abort" | "none"

export const VAD_FRAME_MS = 50
export const VAD_IDLE_ENTER_FRAMES = 3          // 150ms to start listening when idle
export const VAD_BARGE_ENTER_FRAMES = 4         // 200ms sustained speech to soft-duck playback
export const VAD_BARGE_CONFIRM_VOICED_FRAMES = 7 // 350ms cumulative voiced energy to confirm real interruption
export const VAD_MIN_VALID_VOICED_FRAMES = 5    // <250ms total voiced energy is treated as transient noise/cough
export const VAD_SILENCE_END_FRAMES = 16        // 800ms natural pause hangover before finalizing a turn
export const VAD_UNCONFIRMED_ABORT_FRAMES = 8   // 400ms silence after unconfirmed soft-duck quickly resumes playback
export const VAD_POST_PLAYBACK_GUARD_FRAMES = 5 // 250ms echo-tail guard after playback stops
export const VAD_MAX_SPEECH_FRAMES = 900        // 45s hard cap per single utterance segment
export const VAD_MIN_VOICE_BAND_RATIO = 0.25    // 300-3400Hz energy ratio required to reject thumps/desk taps

export type SnrGateState = {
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

export function createSnrGateState(): SnrGateState {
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

export function stepSnrGate(
  state: SnrGateState,
  rms: number,
  options: { playbackActive: boolean; presenceMode: PresenceMode; voiceBandRatio?: number },
): { next: SnrGateState; event: SnrGateEvent } {
  const nextHoldFrames = options.playbackActive
    ? VAD_POST_PLAYBACK_GUARD_FRAMES
    : Math.max(0, state.postPlaybackHoldFrames - 1)
  const effectivePlaybackGuard = options.playbackActive || state.postPlaybackHoldFrames > 0

  const enterMultiplier = effectivePlaybackGuard ? 3.8 : options.presenceMode === "shared" ? 2.8 : 2.1
  const enterMinRms = effectivePlaybackGuard ? 0.055 : options.presenceMode === "shared" ? 0.032 : 0.02
  const enterThreshold = Math.max(enterMinRms, state.noiseFloor * enterMultiplier)
  // Lower hold threshold (hysteresis) keeps natural trailing syllables and mid-sentence
  // dips from prematurely tripping the silence counter.
  const holdThreshold = Math.max(0.014, enterThreshold * (effectivePlaybackGuard ? 0.55 : 0.58))
  const voiceBandOk = options.voiceBandRatio === undefined || options.voiceBandRatio >= VAD_MIN_VOICE_BAND_RATIO

  if (!state.speaking) {
    const isVoice = rms >= enterThreshold && voiceBandOk
    // Freeze noise floor tracking during playback / echo tail so assistant audio never inflates it.
    const noiseFloor =
      isVoice || effectivePlaybackGuard
        ? state.noiseFloor
        : state.noiseFloor * 0.94 + Math.min(rms, 0.08) * 0.06
    const speechFrames = isVoice ? state.speechFrames + 1 : 0
    const requiredEnter = effectivePlaybackGuard ? VAD_BARGE_ENTER_FRAMES : VAD_IDLE_ENTER_FRAMES
    if (speechFrames >= requiredEnter) {
      return {
        next: {
          noiseFloor,
          speechFrames: 0,
          silenceFrames: 0,
          voicedFrames: speechFrames,
          totalSpeechFrames: speechFrames,
          bargeInStartedDuringPlayback: options.playbackActive,
          bargeInConfirmed: false,
          postPlaybackHoldFrames: nextHoldFrames,
          speaking: true,
        },
        event: "speech_start",
      }
    }
    return {
      next: {
        noiseFloor,
        speechFrames,
        silenceFrames: 0,
        voicedFrames: 0,
        totalSpeechFrames: 0,
        bargeInStartedDuringPlayback: false,
        bargeInConfirmed: false,
        postPlaybackHoldFrames: nextHoldFrames,
        speaking: false,
      },
      event: "none",
    }
  }

  // Once speaking, use the lower hold threshold so natural cadence never gets chopped mid-sentence.
  const isVoice = rms >= holdThreshold && (options.voiceBandRatio === undefined || options.voiceBandRatio >= 0.18)
  const silenceFrames = isVoice ? 0 : state.silenceFrames + 1
  const voicedFrames = isVoice ? state.voicedFrames + 1 : state.voicedFrames
  const totalSpeechFrames = state.totalSpeechFrames + 1

  // If this turn began as a soft-duck during playback and never reached real-speech duration,
  // abort faster (400ms silence) so playback resumes smoothly without an awkward gap.
  if (
    state.bargeInStartedDuringPlayback &&
    !state.bargeInConfirmed &&
    voicedFrames < VAD_MIN_VALID_VOICED_FRAMES &&
    silenceFrames >= VAD_UNCONFIRMED_ABORT_FRAMES
  ) {
    return {
      next: {
        noiseFloor: state.noiseFloor,
        speechFrames: 0,
        silenceFrames: 0,
        voicedFrames: 0,
        totalSpeechFrames: 0,
        bargeInStartedDuringPlayback: false,
        bargeInConfirmed: false,
        postPlaybackHoldFrames: nextHoldFrames,
        speaking: false,
      },
      event: "speech_abort",
    }
  }

  if (silenceFrames >= VAD_SILENCE_END_FRAMES || totalSpeechFrames >= VAD_MAX_SPEECH_FRAMES) {
    const valid = voicedFrames >= VAD_MIN_VALID_VOICED_FRAMES
    return {
      next: {
        noiseFloor: state.noiseFloor,
        speechFrames: 0,
        silenceFrames: 0,
        voicedFrames: 0,
        totalSpeechFrames: 0,
        bargeInStartedDuringPlayback: false,
        bargeInConfirmed: false,
        postPlaybackHoldFrames: nextHoldFrames,
        speaking: false,
      },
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
        noiseFloor: state.noiseFloor,
        speechFrames: 0,
        silenceFrames,
        voicedFrames,
        totalSpeechFrames,
        bargeInStartedDuringPlayback: true,
        bargeInConfirmed: true,
        postPlaybackHoldFrames: nextHoldFrames,
        speaking: true,
      },
      event: "barge_in_confirm",
    }
  }

  return {
    next: {
      noiseFloor: state.noiseFloor,
      speechFrames: 0,
      silenceFrames,
      voicedFrames,
      totalSpeechFrames,
      bargeInStartedDuringPlayback: state.bargeInStartedDuringPlayback,
      bargeInConfirmed: state.bargeInConfirmed,
      postPlaybackHoldFrames: nextHoldFrames,
      speaking: true,
    },
    event: "none",
  }
}

export function voiceCopy(language: VoiceLanguage) {
  return copy[language]
}

const copy = {
  en: {
    title: "Voice Desk",
    description: "Always-on hands-free voice call backed by your Voice Master Thread.",
    stateIdle: "Standby",
    stateListening: "Listening",
    stateProcessing: "Thinking",
    stateSpeaking: "Speaking",
    stateMuted: "Mic muted",
    stateHotWindow: "Hot window",
    connected: "Live",
    disconnected: "Offline",
    modeSolo: "Solo",
    modeShared: "Shared room",
    startCall: "Start call",
    endCall: "Hang up",
    muteMic: "Mute mic",
    unmuteMic: "Unmute mic",
    muteOutput: "Mute assistant audio",
    unmuteOutput: "Unmute assistant audio",
    outputMutedBadge: "Audio muted",
    skipSpeech: "Skip",
    settings: "Audio settings",
    setupTitle: "Voice Desk setup",
    setupDescription: "Pick your speech synthesis (TTS) model and voice. Model, reasoning effort, and STT live in the built-in voice Thread preset.",
    setupNormMissing: "Norm consumer key is missing. Paste your Norm key in Personal settings first.",
    setupOpenConfig: "Open Personal settings",
    voicePresetTitle: "Voice Thread preset (voice)",
    voicePresetHint: "Controls the Voice Desk master Thread model, reasoning effort, STT model, and opening Manuals.",
    voicePresetEdit: "Edit voice preset",
    voicePresetSttMissing: "Speech-to-text (STT) is not set yet. Pick an STT model inside the voice preset to finish setup.",
    voicePresetModelLabel: "Model",
    voicePresetEffortLabel: "Reasoning",
    voicePresetSttLabel: "STT",
    voicePresetUnset: "Not set",
    ttsModel: "Text-to-speech (TTS)",
    ttsVoice: "Voice",
    masterThreadLabel: "Voice master thread",
    masterThreadEmpty: "Auto-created on first utterance",
    masterThreadThinking: "Thinking…",
    masterThreadTool: "Running {tool}…",
    masterThreadOpen: "Open thread",
    masterThreadReset: "New session",
    masterThreadResetting: "Starting…",
    fillersLabel: "Spoken backchannel fillers",
    fillersHint: "Pre-synthesize short intent-matched replies locally and classify each utterance in parallel with STT so greetings stay silent while lookups and actions get natural cues.",
    fillersCached: "Cached {ready}/{total}",
    fillersWarming: "Caching {ready}/{total}…",
    fillersDisabled: "Off",
    fillerDecisionModel: "Filler decision model",
    fillerDecisionModelHint: "Runs in parallel with STT (0ms extra wait for Gemini Decision); turn off to stay silent before replies.",
    fillerDecisionOff: "Off (no opening filler)",
    headerIdle: "Voice",
    headerOnline: "Voice live",
    headerSetup: "Voice setup",
    tabControl: "Control",
    tabSettings: "Settings",
    wakeWords: "Wake words (Shared room)",
    wakeWordsHint: "Comma-separated names used to open a 45s conversation window in Shared room mode.",
    pickModel: "Select model",
    pickVoice: "Select voice",
    searchModelPlaceholder: "Search or type model…",
    searchVoicePlaceholder: "Search or type voice…",
    searchEmpty: "No matching options",
    useCustomValue: "Use custom: {value}",
    loadingModels: "Loading models…",
    loadingVoices: "Loading voices…",
    noModelsAvailable: "No models returned by upstream; type a custom model ID.",
    noVoicesAvailable: "No preset voices returned; type a custom voice ID.",
    voicesLoadFailed: "Could not load voices",
    catalogLoadFailed: "Could not load models",
    testVoice: "Test voice",
    testVoicePhrase: "Voice Desk is online and ready for your instructions.",
    saveSettings: "Save & enable",
    saving: "Saving…",
    close: "Close",
    shortcutCall: "Call / hang up",
    shortcutMuteMic: "Mute mic",
    shortcutMuteOutput: "Mute audio",
    sectionChannels: "Speech output",
    sectionBehavior: "Listening & fillers",
    hotWindowSeconds: "Hot window {seconds}s",
    micDenied: "Microphone permission was denied. Check browser permissions or open the master thread to type.",
    micUnsupported: "This browser does not support voice capture.",
    sseReconnecting: "Voice event stream disconnected. Reconnecting…",
  },
  zh: {
    title: "语音总控台",
    description: "电话式免提双工语音，背后绑定你的语音总控主线程。",
    stateIdle: "待机",
    stateListening: "聆听中",
    stateProcessing: "思考中",
    stateSpeaking: "播报中",
    stateMuted: "已闭麦",
    stateHotWindow: "热窗免唤醒",
    connected: "在线",
    disconnected: "离线",
    modeSolo: "独处",
    modeShared: "有人",
    startCall: "接通通话",
    endCall: "挂断通话",
    muteMic: "闭麦",
    unmuteMic: "开麦",
    muteOutput: "静音助手输出",
    unmuteOutput: "开启助手输出",
    outputMutedBadge: "输出静音",
    skipSpeech: "跳过播报",
    settings: "语音配置",
    setupTitle: "首次配置语音总控台",
    setupDescription: "选择播报语音合成（TTS）模型与音色；主线程模型、思考强度与语音识别（STT）统一在内置 voice 预设中管理。",
    setupNormMissing: "尚未配置 Norm 密钥，请先前往「个人配置」粘贴你的 Norm Consumer Key。",
    setupOpenConfig: "前往个人配置",
    voicePresetTitle: "语音线程预设（voice）",
    voicePresetHint: "统一管理语音主线程的模型、思考强度、语音识别（STT）与开场手册，修改即同步。",
    voicePresetEdit: "编辑 voice 预设",
    voicePresetSttMissing: "尚未设置语音识别（STT）模型，请点击右侧先在 voice 预设中完成配置。",
    voicePresetModelLabel: "模型",
    voicePresetEffortLabel: "思考强度",
    voicePresetSttLabel: "语音识别",
    voicePresetUnset: "未配置",
    ttsModel: "语音合成模型（TTS）",
    ttsVoice: "播报音色",
    masterThreadLabel: "语音主线程",
    masterThreadEmpty: "首次开口时自动创建",
    masterThreadThinking: "思考中…",
    masterThreadTool: "正在调用 {tool}…",
    masterThreadOpen: "进入主线程",
    masterThreadReset: "新开会话",
    masterThreadResetting: "新建中…",
    fillersLabel: "本地垫音缓存",
    fillersHint: "按当前音色在本地缓存语义分桶短回应，并与语音识别并行决策：纯打招呼自动静默，查询、分析与执行任务秒播匹配提示。",
    fillersCached: "已缓存 {ready}/{total}",
    fillersWarming: "缓存中 {ready}/{total}…",
    fillersDisabled: "已关闭",
    fillerDecisionModel: "垫音决策模型",
    fillerDecisionModelHint: "与 STT 并行分类（Gemini Decision 零额外等待）；关闭后开口前不再播放开场垫音。",
    fillerDecisionOff: "关闭（不播开场垫音）",
    headerIdle: "语音总控",
    headerOnline: "语音在线",
    headerSetup: "配置语音",
    tabControl: "总控台",
    tabSettings: "语音配置",
    wakeWords: "唤醒词（有人模式）",
    wakeWordsHint: "逗号分隔；有人模式下只有含唤醒词的语音才会开启 45 秒连续对话窗口。",
    pickModel: "选择模型",
    pickVoice: "选择音色",
    searchModelPlaceholder: "搜索或输入模型…",
    searchVoicePlaceholder: "搜索或输入音色…",
    searchEmpty: "没有匹配的选项",
    useCustomValue: "使用自定义：{value}",
    loadingModels: "正在加载模型列表…",
    loadingVoices: "正在加载音色列表…",
    noModelsAvailable: "上游未返回模型，可直接输入模型 ID。",
    noVoicesAvailable: "上游未返回预设音色，可直接输入音色 ID。",
    voicesLoadFailed: "加载音色失败",
    catalogLoadFailed: "加载模型失败",
    testVoice: "试听音色",
    testVoicePhrase: "语音总控台已就绪，随时听候你的指令。",
    saveSettings: "保存并启用",
    saving: "保存中…",
    close: "关闭",
    shortcutCall: "接通 / 挂断",
    shortcutMuteMic: "闭麦",
    shortcutMuteOutput: "静音输出",
    sectionChannels: "语音播报",
    sectionBehavior: "收音与垫音",
    hotWindowSeconds: "热窗 {seconds}s",
    micDenied: "无法访问麦克风，请检查浏览器权限，或进入语音主线程打字交互。",
    micUnsupported: "当前浏览器不支持语音采集。",
    sseReconnecting: "语音事件流已断开，正在重连…",
  },
} as const

export type SelectableVoiceOption = {
  value: string
  label: string
  note?: string | null
}

/** Multi-token case-insensitive filter across value, label, and note. */
export function filterVoiceOptions<T extends SelectableVoiceOption>(
  options: readonly T[],
  query: string,
): T[] {
  const tokens = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter((token) => token.length > 0)
  if (tokens.length === 0) return [...options]
  return options.filter((option) => {
    const haystack = `${option.value} ${option.label} ${option.note ?? ""}`.toLowerCase()
    return tokens.every((token) => haystack.includes(token))
  })
}
