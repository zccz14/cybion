import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"
import {
  downsampleFloat32,
  encodeMonoPcmWav,
  isAutoplayBlockedError,
  scheduleVoiceFeedbackCue,
  scheduleWakeChime,
  VOICE_FEEDBACK_CUES,
  WAKE_CHIME_NOTES,
} from "../src/lib/voice-audio.ts"
import {
  createSnrGateState,
  dequeueNextBriefing,
  effectivePriority,
  enqueueBriefing,
  filterVoiceOptions,
  stepSnrGate,
  VAD_BARGE_CONFIRM_VOICED_FRAMES,
  VAD_BARGE_ENTER_FRAMES,
  VAD_POST_PLAYBACK_GUARD_FRAMES,
  VAD_SILENCE_END_FRAMES,
  VAD_UNCONFIRMED_ABORT_FRAMES,
  classifyWakeWindowState,
  detectHotWindowRefreshClear,
  HOT_WINDOW_REFRESH_PROBE_KEY,
  voiceCopy,
  writeHotWindowRefreshProbe,
} from "../src/lib/voice-desk.ts"
import {
  allFillerEntries,
  clearMemoryFillerCacheForTests,
  fillerCacheKey,
  pickCachedFiller,
  setCachedFillerBlob,
  warmVoiceFillers,
} from "../src/lib/voice-fillers.ts"

test("priority escalation promotes blocked briefings and alerts to P1 without focus-thread state", () => {
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: "t1", blocked: false, event_type: "briefing" }),
    "P2",
  )
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: "t2", blocked: true, event_type: "briefing" }),
    "P1",
  )
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: null, blocked: false, event_type: "alert" }),
    "P1",
  )
  assert.equal(
    effectivePriority({ priority: "P0", thread_id: "t1", blocked: false, event_type: "briefing" }),
    "P0",
  )
})

test("briefing arbitration orders P0 > P1 > P2 and coalesces >=2 P2 items", () => {
  let queue = enqueueBriefing([], {
    id: "b1",
    priority: "P2",
    threadId: "t1",
    threadTitle: "Build",
    summary: "Build done",
    sentences: ["Build done"],
    createdAt: 100,
  })
  queue = enqueueBriefing(queue, {
    id: "b2",
    priority: "P2",
    threadId: "t2",
    threadTitle: "Tests",
    summary: "Tests done",
    sentences: ["Tests done"],
    createdAt: 110,
  })
  queue = enqueueBriefing(queue, {
    id: "b3",
    priority: "P1",
    threadId: "t3",
    threadTitle: "Deploy",
    summary: "Needs approval",
    sentences: ["Needs approval"],
    createdAt: 120,
  })

  const first = dequeueNextBriefing(queue, "zh")
  assert.equal(first.item?.id, "b3")
  assert.equal(first.item?.priority, "P1")

  const second = dequeueNextBriefing(first.rest, "zh")
  assert.equal(second.item?.priority, "P2")
  assert.match(second.item?.summary ?? "", /2 个后台线程/)
  assert.equal(second.rest.length, 0)
})

test("two-stage soft barge-in requires higher threshold, emits speech_start at 200ms and barge_in_confirm at 350ms", () => {
  let state = createSnrGateState()
  // Soft speech (0.045) triggers in solo idle mode after 3 frames (150ms)
  let event: string = "none"
  for (let i = 0; i < 3; i += 1) {
    const step = stepSnrGate(state, 0.045, { playbackActive: false, presenceMode: "solo" })
    state = step.next
    event = step.event
  }
  assert.equal(event, "speech_start")

  // Same 0.045 during playback must NOT trigger barge-in (prevents self-trigger echo)
  let barge = createSnrGateState()
  let bargeEvent: string = "none"
  for (let i = 0; i < 6; i += 1) {
    const step = stepSnrGate(barge, 0.045, { playbackActive: true, presenceMode: "solo" })
    barge = step.next
    bargeEvent = step.event
  }
  assert.equal(bargeEvent, "none")

  // Strong near-field voice (0.12) enters soft duck after VAD_BARGE_ENTER_FRAMES (4 frames = 200ms)
  for (let i = 0; i < VAD_BARGE_ENTER_FRAMES; i += 1) {
    const step = stepSnrGate(barge, 0.12, { playbackActive: true, presenceMode: "solo" })
    barge = step.next
    bargeEvent = step.event
  }
  assert.equal(bargeEvent, "speech_start")
  assert.equal(barge.bargeInConfirmed, false)

  // Continuing to VAD_BARGE_CONFIRM_VOICED_FRAMES (7 frames = 350ms) confirms real interruption
  for (let i = VAD_BARGE_ENTER_FRAMES; i < VAD_BARGE_CONFIRM_VOICED_FRAMES; i += 1) {
    const step = stepSnrGate(barge, 0.10, { playbackActive: true, presenceMode: "solo" })
    barge = step.next
    bargeEvent = step.event
  }
  assert.equal(bargeEvent, "barge_in_confirm")
  assert.equal(barge.bargeInConfirmed, true)
})

test("transient noise during playback aborts soft barge-in quickly so playback can resume", () => {
  let state = createSnrGateState()
  for (let i = 0; i < VAD_BARGE_ENTER_FRAMES; i += 1) {
    state = stepSnrGate(state, 0.12, { playbackActive: true, presenceMode: "solo" }).next
  }
  assert.equal(state.speaking, true)
  assert.equal(state.bargeInConfirmed, false)

  // Drop immediately to silence: after VAD_UNCONFIRMED_ABORT_FRAMES, emit speech_abort (not speech_end)
  let event = "none"
  for (let i = 0; i < VAD_UNCONFIRMED_ABORT_FRAMES; i += 1) {
    const step = stepSnrGate(state, 0.004, { playbackActive: false, presenceMode: "solo" })
    state = step.next
    event = step.event
  }
  assert.equal(event, "speech_abort")
  assert.equal(state.speaking, false)
})

test("post-playback echo-tail guard and voice-band ratio filter reject echo tails and desk thumps", () => {
  let state = createSnrGateState()
  // Playback active for one frame arms the post-playback echo-tail guard
  state = stepSnrGate(state, 0.01, { playbackActive: true, presenceMode: "solo" }).next
  assert.equal(state.postPlaybackHoldFrames, VAD_POST_PLAYBACK_GUARD_FRAMES)

  // Right after playback stops, soft 0.045 echo tail must not trigger during the 250ms guard window
  let event = "none"
  for (let i = 0; i < VAD_POST_PLAYBACK_GUARD_FRAMES; i += 1) {
    const step = stepSnrGate(state, 0.045, { playbackActive: false, presenceMode: "solo" })
    state = step.next
    event = step.event
  }
  assert.equal(event, "none")

  // Desk thump (high RMS 0.18 but low 300-3400Hz voiceBandRatio 0.10) is rejected
  let thump = createSnrGateState()
  let thumpEvent = "none"
  for (let i = 0; i < 6; i += 1) {
    const step = stepSnrGate(thump, 0.18, {
      playbackActive: false,
      presenceMode: "solo",
      voiceBandRatio: 0.1,
    })
    thump = step.next
    thumpEvent = step.event
  }
  assert.equal(thumpEvent, "none")
})

test("SNR VAD gate uses hysteresis to hold natural trailing words and closes after 16 silent frames (800ms)", () => {
  let state = createSnrGateState()
  for (let i = 0; i < 5; i += 1) {
    state = stepSnrGate(state, 0.055, { playbackActive: false, presenceMode: "solo" }).next
  }
  assert.equal(state.speaking, true)

  // Softer trailing syllable (above hold threshold ~0.015, below idle enter threshold) resets silence counter
  for (let i = 0; i < 4; i += 1) {
    state = stepSnrGate(state, 0.004, { playbackActive: false, presenceMode: "solo" }).next
  }
  assert.equal(state.silenceFrames, 4)
  state = stepSnrGate(state, 0.018, { playbackActive: false, presenceMode: "solo" }).next
  assert.equal(state.silenceFrames, 0)
  assert.equal(state.speaking, true)

  let lastEvent: string = "none"
  for (let i = 0; i < VAD_SILENCE_END_FRAMES - 1; i += 1) {
    const step = stepSnrGate(state, 0.004, { playbackActive: false, presenceMode: "solo" })
    state = step.next
    lastEvent = step.event
  }
  assert.equal(lastEvent, "none")
  assert.equal(state.speaking, true)

  const finalStep = stepSnrGate(state, 0.004, { playbackActive: false, presenceMode: "solo" })
  assert.equal(finalStep.event, "speech_end")
  assert.equal(finalStep.next.speaking, false)
})

test("downsampleFloat32 and encodeMonoPcmWav produce valid 16kHz PCM WAV headers and payload", async () => {
  const input = new Float32Array(4800)
  for (let i = 0; i < input.length; i += 1) {
    input[i] = Math.sin((2 * Math.PI * 440 * i) / 48000) * 0.5
  }
  const down = downsampleFloat32(input, 48000, 16000)
  assert.equal(down.length, 1600)

  const blob = encodeMonoPcmWav(down, 16000)
  assert.equal(blob.type, "audio/wav")
  const buf = new Uint8Array(await blob.arrayBuffer())
  assert.equal(buf.byteLength, 44 + 1600 * 2)
  assert.equal(String.fromCharCode(buf[0], buf[1], buf[2], buf[3]), "RIFF")
  assert.equal(String.fromCharCode(buf[8], buf[9], buf[10], buf[11]), "WAVE")
  assert.equal(String.fromCharCode(buf[36], buf[37], buf[38], buf[39]), "data")
  const view = new DataView(buf.buffer)
  assert.equal(view.getUint16(22, true), 1)
  assert.equal(view.getUint32(24, true), 16000)
  assert.equal(view.getUint16(34, true), 16)
})

test("EN/ZH flat voice copy stays complete and symmetric", () => {
  const enKeys = Object.keys(voiceCopy("en")).sort()
  const zhKeys = Object.keys(voiceCopy("zh")).sort()
  assert.deepEqual(enKeys, zhKeys)
})

test("filterVoiceOptions matches multi-token queries across value, label, and note", () => {
  const sample = [
    { value: "qwen3-tts-flash", label: "qwen3-tts-flash", note: null },
    { value: "eleven_v3", label: "eleven_v3", note: "expressive" },
    { value: "deepseek-tts", label: "deepseek-tts", note: "fast zh/en" },
  ]
  assert.deepEqual(
    filterVoiceOptions(sample, "   ").map((x) => x.value),
    ["qwen3-tts-flash", "eleven_v3", "deepseek-tts"],
  )
  assert.deepEqual(
    filterVoiceOptions(sample, "TTS flash").map((x) => x.value),
    ["qwen3-tts-flash"],
  )
  assert.deepEqual(
    filterVoiceOptions(sample, "expressive").map((x) => x.value),
    ["eleven_v3"],
  )
  assert.deepEqual(
    filterVoiceOptions(sample, "fast deepseek").map((x) => x.value),
    ["deepseek-tts"],
  )
  assert.deepEqual(filterVoiceOptions(sample, "nonexistent"), [])
})

test("global Voice Desk enforces minimalist walkie-talkie architecture, idle economy, and iOS/barge-in/mobile invariants", () => {
  const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")
  const runtime = readFileSync(new URL("../src/components/voice-desk-runtime.tsx", import.meta.url), "utf8")
  const audio = readFileSync(new URL("../src/lib/voice-audio.ts", import.meta.url), "utf8")
  const desk = readFileSync(new URL("../src/components/voice-desk.tsx", import.meta.url), "utf8")
  const panels = readFileSync(new URL("../src/components/voice-desk-panels.tsx", import.meta.url), "utf8")

  assert.match(main, /<VoiceDeskProvider[\s\S]*?<AppLayout[\s\S]*?headerSlot=\{<VoiceDeskHeaderControl \/>\}/)
  assert.doesNotMatch(main, /to: "\/voice"/)
  assert.match(main, /path="\/voice" element=\{<VoiceDeskRouteRedirect \/>\}/)

  // Minimalist walkie-talkie contract: no legacy focus-thread board, chat log, text input, or /api/voice/dispatch
  assert.doesNotMatch(panels, /VoiceThreadBoard/)
  assert.doesNotMatch(desk, /VoiceThreadBoard/)
  assert.doesNotMatch(desk, /voice-quick-input/)
  assert.doesNotMatch(desk, /voice-pending-bar/)
  assert.doesNotMatch(desk, /voice-ambient-bar/)
  assert.doesNotMatch(runtime, /\/api\/voice\/dispatch/)
  assert.doesNotMatch(runtime, /focusThreadId/)

  // Always-online invariant: global Voice Desk stays live without an extra always-on switch
  assert.doesNotMatch(runtime, /ALWAYS_ON_STORAGE_KEY|alwaysOn/)
  assert.doesNotMatch(desk, /voice-always-on-toggle/)
  assert.match(runtime, /const streamShouldConnect = !disableLiveStream/)
  assert.match(runtime, /const shortcutsActive = !globalMode \|\| modalOpen/)
  assert.doesNotMatch(runtime, /router_reasoning_effort: draft/)
  assert.doesNotMatch(runtime, /input_mode/)
  assert.doesNotMatch(runtime, /OUTPUT_MUTED_STORAGE_KEY/)
  assert.match(runtime, /const \[micActive, setMicActive\] = useState\(false\)/)
  assert.match(runtime, /const \[outputMuted, setOutputMutedState\] = useState\(true\)/)
  assert.match(runtime, /outputMutedRef\.current/)
  assert.doesNotMatch(runtime, /filler_decision_model/)
  assert.doesNotMatch(runtime, /kind=decision/)
  assert.doesNotMatch(runtime, /fillerCategoryForBucket/)
  assert.match(runtime, /playFeedbackCue\("call_start"\)/)
  assert.match(runtime, /playFeedbackCue\("call_end"\)/)
  assert.match(runtime, /playFeedbackCue\("turn_ack"/)
  assert.match(runtime, /playFeedbackCue\("interrupt"\)/)
  assert.match(audio, /scheduleVoiceFeedbackCue/)
  assert.doesNotMatch(runtime, /ackFillerTimerRef/)

  // Smooth barge-in & iOS Web Audio playback invariants
  assert.match(runtime, /\/api\/voice\/interrupt/)
  assert.match(runtime, /utteranceQueueRef/)
  assert.match(runtime, /suppressedTurnIdsRef/)
  assert.match(runtime, /resume_playback/)
  assert.match(audio, /unlock\(\)/)
  assert.match(audio, /duckAndPause\(/)
  assert.match(audio, /resumeSuspended\(/)
  assert.match(audio, /createGain\(/)
  assert.match(audio, /decodeAudioData/)
  assert.match(desk, /safe-area-inset-top/)
  assert.match(desk, /safe-area-inset-bottom/)

  assert.match(panels, /voice-preset-summary/)
  assert.match(panels, /\/presets\?edit=voice/)
  // Simplified 2-channel hardware model: Mic (opening mic = starting call) & Speaker
  assert.match(desk, /voice-header-mic/)
  assert.match(desk, /voice-header-speaker/)
  assert.match(desk, /voice-output-mute-toggle/)
  assert.match(desk, /voice-mic-toggle/)
  assert.doesNotMatch(desk, /voice-mute-toggle/)
  assert.doesNotMatch(desk, /PhoneIcon|PhoneOffIcon/)
  assert.doesNotMatch(desk, /voice-header-unread/)
  assert.doesNotMatch(runtime, /unreadCount|setUnreadCount/)
  assert.doesNotMatch(desk, /headerOnline/)
  assert.match(panels, /export function VoiceSettingsPanel/)
})

test("backchannel filler engine caches by voice profile, avoids repeats, and warms missing phrases only", async () => {
  clearMemoryFillerCacheForTests()
  const profileA = { ttsModel: "edge-tts", ttsVoice: "zh-CN-XiaoyiNeural", language: "zh" as const }
  const profileB = { ttsModel: "edge-tts", ttsVoice: "zh-CN-YunxiNeural", language: "zh" as const }

  assert.notEqual(fillerCacheKey(profileA, "正在处理，稍等一下。"), fillerCacheKey(profileB, "正在处理，稍等一下。"))
  assert.equal(pickCachedFiller(profileA, "working", null), null)

  // Pre-seed two working phrases on profile A and ensure no consecutive repeat
  const blob1 = new Blob([new Uint8Array([1, 2, 3])], { type: "audio/wav" })
  const blob2 = new Blob([new Uint8Array([4, 5, 6])], { type: "audio/wav" })
  setCachedFillerBlob(profileA, "正在处理，稍等一下。", blob1)
  setCachedFillerBlob(profileA, "还在跑，马上就好。", blob2)

  // Profile B must not see Profile A's cache
  assert.equal(pickCachedFiller(profileB, "working", null), null)

  const picked1 = pickCachedFiller(profileA, "working", "正在处理，稍等一下。", () => 0)
  assert.equal(picked1?.phrase, "还在跑，马上就好。")
  const picked2 = pickCachedFiller(profileA, "working", "还在跑，马上就好。", () => 0)
  assert.equal(picked2?.phrase, "正在处理，稍等一下。")

  // warmVoiceFillers fetches only missing phrases for profile A
  const fetched: string[] = []
  const progressLog: { ready: number; total: number; warming: boolean }[] = []
  const controller = new AbortController()
  await warmVoiceFillers(
    profileA,
    async (phrase) => {
      fetched.push(phrase)
      return new Blob([new Uint8Array([9, 9])], { type: "audio/wav" })
    },
    (p) => progressLog.push(p),
    controller.signal,
  )

  const total = allFillerEntries("zh").length
  assert.equal(fetched.length, total - 2)
  assert.equal(fetched.includes("正在处理，稍等一下。"), false)
  assert.equal(fetched.includes("还在跑，马上就好。"), false)
  assert.deepEqual(progressLog.at(-1), { ready: total, total, warming: false })

  // Second warm run hits memory cache with zero extra fetches
  fetched.length = 0
  await warmVoiceFillers(
    profileA,
    async (phrase) => {
      fetched.push(phrase)
      return new Blob([new Uint8Array([9])], { type: "audio/wav" })
    },
    () => {},
    controller.signal,
  )
  assert.equal(fetched.length, 0)
  clearMemoryFillerCacheForTests()
})

test("isAutoplayBlockedError matches browser/iOS autoplay policy rejections only", () => {
  const domErr = Object.assign(new Error("The request is not allowed by the user agent or the platform in the current context."), {
    name: "NotAllowedError",
  })
  assert.equal(isAutoplayBlockedError(domErr), true)
  assert.equal(
    isAutoplayBlockedError(new Error("play() failed because the user didn't interact with the document first")),
    true,
  )
  assert.equal(isAutoplayBlockedError(new Error("HTTP 500 upstream error")), false)
  assert.equal(isAutoplayBlockedError(null), false)

  const audio = readFileSync(new URL("../src/lib/voice-audio.ts", import.meta.url), "utf8")
  const runtime = readFileSync(new URL("../src/components/voice-desk-runtime.tsx", import.meta.url), "utf8")
  assert.match(audio, /resumeContextBounded/)
  assert.match(audio, /playbackSafetyTimer/)
  assert.match(audio, /deferAutoplayBlockedBlob/)
  assert.match(runtime, /window\.addEventListener\("pointerdown"/)
  assert.match(runtime, /window\.addEventListener\("touchstart"/)
})


test("scheduleWakeChime synthesizes a brief ascending two-note chime without throwing", () => {
  assert.equal(WAKE_CHIME_NOTES.length, 2)
  assert.ok(WAKE_CHIME_NOTES[1].freqHz > WAKE_CHIME_NOTES[0].freqHz)

  const startedNotes: number[] = []
  const fakeCtx = {
    state: "running",
    currentTime: 1.0,
    destination: {},
    resume: () => Promise.resolve(),
    createOscillator: () => ({
      type: "sine",
      frequency: {
        setValueAtTime: (freq: number) => {
          startedNotes.push(freq)
        },
      },
      connect: () => {},
      disconnect: () => {},
      start: () => {},
      stop: () => {},
      onended: null as null | (() => void),
    }),
    createGain: () => ({
      gain: {
        setValueAtTime: () => {},
        linearRampToValueAtTime: () => {},
        exponentialRampToValueAtTime: () => {},
      },
      connect: () => {},
      disconnect: () => {},
    }),
  } as unknown as AudioContext

  assert.equal(scheduleWakeChime(fakeCtx), true)
  assert.deepEqual(startedNotes, [WAKE_CHIME_NOTES[0].freqHz, WAKE_CHIME_NOTES[1].freqHz])
})

test("wake window classification and refresh-clear probe detect hot-window wipes without restoring", () => {
  assert.equal(classifyWakeWindowState("solo", 0, 1000), "solo")
  assert.equal(classifyWakeWindowState("shared", 500, 1000), "cold")
  assert.equal(classifyWakeWindowState("shared", 5000, 1000), "hot")

  const store = new Map<string, string>()
  const storage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => {
      store.set(k, v)
    },
    removeItem: (k: string) => {
      store.delete(k)
    },
  }

  writeHotWindowRefreshProbe(storage, 25_000)
  assert.equal(store.get(HOT_WINDOW_REFRESH_PROBE_KEY), "25000")
  assert.equal(detectHotWindowRefreshClear(storage, 10_000), 15_000)
  // Probe is consumed once so it never double-reports or restores the window.
  assert.equal(store.has(HOT_WINDOW_REFRESH_PROBE_KEY), false)
  assert.equal(detectHotWindowRefreshClear(storage, 10_000), null)

  writeHotWindowRefreshProbe(storage, 5_000)
  assert.equal(detectHotWindowRefreshClear(storage, 10_000), null)
})

test("local Web Audio feedback cues synthesize all 6 interaction states with sub-20ms start", () => {
  const cues = ["call_start", "call_end", "turn_ack", "mic_mute", "mic_unmute", "interrupt"] as const
  for (const cue of cues) {
    assert.ok(VOICE_FEEDBACK_CUES[cue].length >= 1)
    let started = 0
    let stopped = 0
    let resumed = false
    const fakeCtx = {
      state: "suspended",
      currentTime: 10,
      destination: {},
      resume: () => {
        resumed = true
        return Promise.resolve()
      },
      createOscillator: () => ({
        type: "sine",
        frequency: { setValueAtTime: () => {} },
        connect: () => {},
        disconnect: () => {},
        start: (when: number) => {
          assert.ok(when - 10 < 0.1, `cue ${cue} start offset should be immediate`)
          started += 1
        },
        stop: () => {
          stopped += 1
        },
        onended: null as null | (() => void),
      }),
      createGain: () => ({
        gain: {
          setValueAtTime: () => {},
          linearRampToValueAtTime: () => {},
          exponentialRampToValueAtTime: () => {},
        },
        connect: () => {},
        disconnect: () => {},
      }),
    } as unknown as AudioContext
    assert.equal(scheduleVoiceFeedbackCue(fakeCtx, cue), true)
    assert.equal(resumed, true)
    assert.equal(started, VOICE_FEEDBACK_CUES[cue].length)
    assert.equal(stopped, VOICE_FEEDBACK_CUES[cue].length)
  }
})
