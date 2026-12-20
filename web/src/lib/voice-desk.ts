export type VoiceLanguage = "en" | "zh"
export type PresenceMode = "solo" | "shared"
export type InputMode = "vad" | "ptt"
export type VoicePriority = "P0" | "P1" | "P2"
export type DeskMeterState = "idle" | "listening" | "processing" | "speaking" | "muted" | "hot_window"
export type VoiceReasoningEffort = "none" | "low" | "medium" | "high" | "xhigh" | "max"
export const VOICE_REASONING_EFFORTS: readonly VoiceReasoningEffort[] = ["none", "low", "medium", "high", "xhigh", "max"]

export type VoiceSettings = {
  stt_model: string
  effective_stt_model: string
  tts_model: string
  tts_voice: string
  router_model: string
  effective_router_model: string
  router_reasoning_effort: VoiceReasoningEffort
  presence_mode: PresenceMode
  wake_words: string[]
  input_mode: InputMode
  master_thread_id?: string | null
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
  threads: VoiceThreadSummary[]
}

export type RouterDecision = {
  action: "master_thread" | "append_input" | "start_thread" | "answer_directly" | "control" | "clarify" | "ignore_ambient" | "resume_playback"
  thread_id?: string | null
  control_op?: "cancel" | "focus" | "brief_status" | null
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

export type SpokenTimelineEntry = {
  id: string
  role: "user" | "router" | "briefing" | "alert"
  priority: VoicePriority
  threadId: string | null
  threadTitle: string | null
  turnId?: string | null
  streaming?: boolean
  text: string
  sentences: string[]
  createdAt: number
}

export type AmbientIgnoredEntry = {
  id: string
  transcript: string
  reason: string
  createdAt: number
}

export type PendingDispatch = {
  id: string
  action: "start_thread" | "append_input" | "cancel"
  threadId: string | null
  title: string | null
  prompt: string
  audioRef: string | null
  mediaType: string | null
  confirmRequired: boolean
  targetLabel: string
  deadlineAt: number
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

export const MAX_TIMELINE_ITEMS = 30
export const MAX_AMBIENT_ITEMS = 20
export const UNDO_WINDOW_MS = 3_000
export const HOT_WINDOW_MS = 45_000
export const FOCUS_GOLDEN_WINDOW_MS = 30_000

const PRIORITY_WEIGHT: Record<VoicePriority, number> = { P0: 0, P1: 1, P2: 2 }

export function appendTimeline(
  items: readonly SpokenTimelineEntry[],
  entry: SpokenTimelineEntry,
): SpokenTimelineEntry[] {
  const next = [...items, entry]
  return next.length > MAX_TIMELINE_ITEMS ? next.slice(next.length - MAX_TIMELINE_ITEMS) : next
}

export function appendAmbient(
  items: readonly AmbientIgnoredEntry[],
  entry: AmbientIgnoredEntry,
): AmbientIgnoredEntry[] {
  const next = [entry, ...items]
  return next.length > MAX_AMBIENT_ITEMS ? next.slice(0, MAX_AMBIENT_ITEMS) : next
}

/**
 * Resolves effective broadcast priority: a P2 thread completion becomes P1 if it
 * belongs to the currently focused thread.
 */
export function effectivePriority(
  event: Pick<VoiceServerEvent, "priority" | "thread_id" | "blocked" | "event_type">,
  focusThreadId: string | null,
): VoicePriority {
  if (event.event_type === "alert" || event.blocked || event.priority === "P0" || event.priority === "P1") {
    return event.priority === "P0" ? "P0" : "P1"
  }
  if (focusThreadId && event.thread_id === focusThreadId) return "P1"
  return "P2"
}

/**
 * Enqueues a spoken item into the 4-tier auditory arbitration queue (P0 > P1 > P2).
 * P0 preempts immediately; P1 waits for current sentence; P2 waits for idle.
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
 * Dequeues the next spoken item. When two or more P2 items are queued and no
 * P0/P1 item is ahead of them, coalesces them into one concise digest so the
 * user is never spammed with back-to-back low-priority briefings.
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

/**
 * Sorts threads for the control-room board: blocked first, then running,
 * then most recently updated.
 */
export function sortVoiceThreads(threads: readonly VoiceThreadSummary[]): VoiceThreadSummary[] {
  const rank = (thread: VoiceThreadSummary) => {
    if (thread.display_status === "blocked" || thread.blocked) return 0
    if (thread.display_status === "running" || thread.status === "running") return 1
    if (thread.display_status === "failed" || thread.status === "failed") return 2
    return 3
  }
  return [...threads].sort((a, b) => {
    const diff = rank(a) - rank(b)
    return diff !== 0 ? diff : b.updated_at - a.updated_at
  })
}

/**
 * Dynamic SNR / near-field energy gate state for local VAD.
 * Tracks an exponential moving average of ambient noise floor and compares
 * current RMS against SNR thresholds (raised during playback for barge-in).
 */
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

export function isUndoCommand(transcript: string): boolean {
  const normalized = transcript.trim().toLowerCase()
  return /^(算了|取消|撤销|别发了|不用了|等等|cancel|undo|never\s*mind|stop\s*that)[。！!.\s]*$/i.test(normalized)
}

export function isConfirmCommand(transcript: string): boolean {
  const normalized = transcript.trim().toLowerCase()
  return /^(确认|好|好的|发送|执行|继续|confirm|yes|send\s*it|go\s*ahead)[。！!.\s]*$/i.test(normalized)
}

export function voiceCopy(language: VoiceLanguage) {
  return copy[language]
}

const copy = {
  en: {
    title: "Voice Desk",
    description: "Always-on spoken command center for every active Thread and Ultimate Machine.",
    stateIdle: "Standby",
    stateListening: "Listening",
    stateProcessing: "Routing",
    stateSpeaking: "Speaking",
    stateMuted: "Muted",
    stateHotWindow: "Hot window",
    connected: "Live",
    disconnected: "Offline",
    modeSolo: "Solo",
    modeShared: "Shared room",
    inputVad: "VAD always-on",
    inputPtt: "Push-to-talk",
    startVad: "Start voice link",
    stopVad: "Disconnect mic",
    holdToTalk: "Hold to speak",
    releaseToSend: "Release to send",
    mute: "Mute",
    unmute: "Unmute",
    skipSpeech: "Skip",
    settings: "Audio settings",
    monitorDrawer: "Threads",
    focusLabel: "Focus",
    noFocus: "Global desk (auto-route)",
    globalBoard: "Active Threads",
    globalBoardEmpty: "No active threads yet. Speak a task to spin one up.",
    queuedBriefings: "{count} queued",
    statusBlocked: "Blocked",
    statusRunning: "Running",
    statusFailed: "Failed",
    statusIdle: "Idle",
    openThread: "Open",
    stopThread: "Stop",
    timelineTitle: "Spoken feed",
    timelineEmpty: "Connect your mic or type a quick command below. Completed threads and alerts will brief here.",
    roleUser: "You",
    roleRouter: "Desk",
    roleBriefing: "Briefing",
    roleAlert: "Alert",
    replay: "Replay",
    pendingDispatchTitle: "Dispatching to {target} in {seconds}s",
    pendingConfirmTitle: "Confirmation required for {target}",
    undo: "Undo",
    sendNow: "Send now",
    confirmRun: "Confirm",
    cancelRun: "Cancel",
    ambientToggle: "{count} ambient utterances ignored",
    ambientRescue: "Send anyway",
    ambientReasonWake: "No wake word",
    ambientReasonBystander: "Ambient speech",
    quickInputPlaceholder: "Silent mode? Type a spoken command and press Enter…",
    quickSend: "Send",
    setupTitle: "Voice Desk setup",
    setupDescription: "Pick speech-to-text and text-to-speech models once. Everything routes through your Norm account.",
    setupNormMissing: "Norm consumer key is missing. Paste your Norm key in Personal settings first.",
    setupOpenConfig: "Open Personal settings",
    sttModel: "Speech-to-text (STT)",
    ttsModel: "Text-to-speech (TTS)",
    ttsVoice: "Voice",
    routerModel: "Master thread model (optional)",
    masterThreadLabel: "Voice master thread",
    masterThreadEmpty: "Auto-created on first utterance",
    masterThreadThinking: "Thinking…",
    masterThreadTool: "Running {tool}…",
    masterThreadOpen: "Open thread",
    masterThreadReset: "New session",
    masterThreadResetting: "Starting…",
    fillersLabel: "Spoken backchannel fillers",
    fillersHint: "Pre-synthesize short replies locally (e.g. \"Mm-hmm\", \"Let me think\", \"Results are in\") so Voice Desk responds with zero awkward silence.",
    fillersCached: "Cached {ready}/{total}",
    fillersWarming: "Caching {ready}/{total}…",
    fillersDisabled: "Off",
    routerReasoningEffort: "Reasoning effort",
    routerReasoningEffortHint: "Used by Voice Router and spoken briefings. Default is none for lowest latency.",
    effortNone: "none (fastest · no thinking)",
    effortLow: "low",
    effortMedium: "medium",
    effortHigh: "high",
    effortXhigh: "xhigh",
    effortMax: "max",
    headerIdle: "Voice",
    headerOnline: "Voice live",
    headerSetup: "Voice setup",
    alwaysOnLabel: "Stay online",
    alwaysOnHint: "Keep voice link & briefings alive across pages",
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
    useDefaultModel: "Follow account default",
    testVoice: "Test voice",
    testVoicePhrase: "Voice Desk is online and ready for your instructions.",
    saveSettings: "Save & enable",
    saving: "Saving…",
    close: "Close",
    shortcutsHint: "Space: talk / interrupt · M: mute · Esc: undo / skip · 1–9: focus",
    hotWindowSeconds: "Hot window {seconds}s",
    micDenied: "Microphone permission was denied. Check browser permissions or use silent input below.",
    micUnsupported: "This browser does not support WebM/Opus voice capture.",
    sseReconnecting: "Voice event stream disconnected. Reconnecting…",
  },
  zh: {
    title: "语音总控台",
    description: "纯语音全局指挥中心：常驻收音、即时路由，所有活跃线程与终极机器结果主动口头播报。",
    stateIdle: "待机",
    stateListening: "聆听中",
    stateProcessing: "路由中",
    stateSpeaking: "播报中",
    stateMuted: "已静音",
    stateHotWindow: "热对话窗",
    connected: "在线",
    disconnected: "离线",
    modeSolo: "独处",
    modeShared: "有人",
    inputVad: "VAD 常驻",
    inputPtt: "按住对讲",
    startVad: "开始语音挂机",
    stopVad: "断开麦克风",
    holdToTalk: "按住说话",
    releaseToSend: "松开发送",
    mute: "静音",
    unmute: "取消静音",
    skipSpeech: "跳过播报",
    settings: "语音配置",
    monitorDrawer: "线程板",
    focusLabel: "当前焦点",
    noFocus: "全局总控（自动路由）",
    globalBoard: "活跃线程板",
    globalBoardEmpty: "暂无活跃线程。直接开口下达任务，会自动创建线程执行。",
    queuedBriefings: "待播 {count}",
    statusBlocked: "待决定",
    statusRunning: "运行中",
    statusFailed: "失败",
    statusIdle: "空闲",
    openThread: "查看",
    stopThread: "停止",
    timelineTitle: "语音记录",
    timelineEmpty: "点击开始语音挂机，或使用下方静音输入。线程完成与终极机器告警将在此播报。",
    roleUser: "你",
    roleRouter: "总控回执",
    roleBriefing: "主播简报",
    roleAlert: "紧急告警",
    replay: "重听",
    pendingDispatchTitle: "将在 {seconds} 秒后发给《{target}》",
    pendingConfirmTitle: "高危操作需要确认：《{target}》",
    undo: "撤销",
    sendNow: "立即发送",
    confirmRun: "确认执行",
    cancelRun: "取消",
    ambientToggle: "已静默忽略 {count} 条环境语音",
    ambientRescue: "其实是对我说的",
    ambientReasonWake: "未命中称呼",
    ambientReasonBystander: "旁白/环境音",
    quickInputPlaceholder: "不方便开口？直接输入一句话并回车…",
    quickSend: "发送",
    setupTitle: "语音总控台快速配置",
    setupDescription: "只需选择听写（STT）、合成（TTS）与音色，即刻开启纯语音总控。",
    setupNormMissing: "尚未配置 Norm 消费密钥，请先前往个人设置粘贴密钥。",
    setupOpenConfig: "前往个人设置",
    sttModel: "语音听写模型（STT）",
    ttsModel: "语音合成模型（TTS）",
    ttsVoice: "播报音色",
    routerModel: "语音主线程模型（可选）",
    masterThreadLabel: "语音主线程",
    masterThreadEmpty: "首次对话时自动创建",
    masterThreadThinking: "思考中…",
    masterThreadTool: "调用 {tool}…",
    masterThreadOpen: "进入主线程",
    masterThreadReset: "新开会话",
    masterThreadResetting: "创建中…",
    fillersLabel: "口头应答垫音（本地缓存）",
    fillersHint: "按当前音色提前合成并缓存简短口头垫音（如「嗯嗯」「让我想想」「有结果了」），0ms 应答消除静默等待。",
    fillersCached: "已缓存 {ready}/{total}",
    fillersWarming: "预热缓存 {ready}/{total}…",
    fillersDisabled: "已关闭",
    routerReasoningEffort: "推理强度（Reasoning effort）",
    routerReasoningEffortHint: "用于语音路由与主播简报语音稿生成，默认 none 以获得最低延迟。",
    effortNone: "none（默认 · 关闭思考，最快）",
    effortLow: "low（低）",
    effortMedium: "medium（中）",
    effortHigh: "high（高）",
    effortXhigh: "xhigh（极高）",
    effortMax: "max（最大）",
    headerIdle: "语音总控",
    headerOnline: "语音在线",
    headerSetup: "配置语音",
    alwaysOnLabel: "后台常驻",
    alwaysOnHint: "切换线程页面时保持播报与挂机不断线",
    tabControl: "总控台",
    tabSettings: "语音配置",
    wakeWords: "唤醒称呼（有人模式）",
    wakeWordsHint: "用逗号分隔。有人模式下命中称呼即可开启 45 秒连续对话热窗。",
    pickModel: "选择模型",
    pickVoice: "选择音色",
    searchModelPlaceholder: "搜索或输入模型…",
    searchVoicePlaceholder: "搜索或输入音色…",
    searchEmpty: "没有匹配的选项",
    useCustomValue: "使用自定义：{value}",
    loadingModels: "加载模型中…",
    loadingVoices: "加载音色中…",
    noModelsAvailable: "上游未返回匹配模型，可搜索后输入自定义模型 ID。",
    noVoicesAvailable: "该模型暂无预设音色，可输入自定义音色 ID。",
    voicesLoadFailed: "加载音色失败",
    catalogLoadFailed: "加载模型列表失败",
    useDefaultModel: "跟随账户默认模型",
    testVoice: "试听音色",
    testVoicePhrase: "语音总控台已就绪，随时听候指令。",
    saveSettings: "保存并启用",
    saving: "保存中…",
    close: "关闭",
    shortcutsHint: "Space 对讲/打断 · M 静音 · Esc 撤销/跳过 · 1–9 切焦点",
    hotWindowSeconds: "热窗 {seconds}s",
    micDenied: "未获得麦克风权限，请检查浏览器授权，或使用下方文字输入。",
    micUnsupported: "当前浏览器不支持 WebM/Opus 语音录制。",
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
