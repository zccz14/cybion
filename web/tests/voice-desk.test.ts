import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"
import {
  downsampleFloat32,
  encodeMonoPcmWav,
  isAutoplayBlockedError,
} from "../src/lib/voice-audio.ts"
import {
  appendAmbient,
  appendTimeline,
  createSnrGateState,
  dequeueNextBriefing,
  effectivePriority,
  enqueueBriefing,
  filterVoiceOptions,
  isConfirmCommand,
  isUndoCommand,
  MAX_AMBIENT_ITEMS,
  MAX_TIMELINE_ITEMS,
  sortVoiceThreads,
  stepSnrGate,
  VAD_BARGE_CONFIRM_VOICED_FRAMES,
  VAD_BARGE_ENTER_FRAMES,
  VAD_POST_PLAYBACK_GUARD_FRAMES,
  VAD_SILENCE_END_FRAMES,
  VAD_UNCONFIRMED_ABORT_FRAMES,
  VOICE_REASONING_EFFORTS,
  voiceCopy,
} from "../src/lib/voice-desk.ts"
import {
  allFillerEntries,
  clearMemoryFillerCacheForTests,
  fillerCacheKey,
  pickCachedFiller,
  setCachedFillerBlob,
  warmVoiceFillers,
} from "../src/lib/voice-fillers.ts"

test("priority escalation promotes focused thread P2 briefings to P1", () => {
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: "t1", blocked: false, event_type: "briefing" }, "t1"),
    "P1",
  )
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: "t2", blocked: false, event_type: "briefing" }, "t1"),
    "P2",
  )
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: "t2", blocked: true, event_type: "briefing" }, "t1"),
    "P1",
  )
  assert.equal(
    effectivePriority({ priority: "P2", thread_id: null, blocked: false, event_type: "alert" }, "t1"),
    "P1",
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

test("timeline and ambient buffers enforce bounded rendering caps", () => {
  let timeline = [] as Parameters<typeof appendTimeline>[0]
  for (let i = 0; i < MAX_TIMELINE_ITEMS + 10; i += 1) {
    timeline = appendTimeline(timeline, {
      id: `item-${i}`,
      role: "user",
      priority: "P0",
      threadId: null,
      threadTitle: null,
      text: `msg ${i}`,
      sentences: [],
      createdAt: i,
    })
  }
  assert.equal(timeline.length, MAX_TIMELINE_ITEMS)
  assert.equal(timeline[0].id, "item-10")

  let ambient = [] as Parameters<typeof appendAmbient>[0]
  for (let i = 0; i < MAX_AMBIENT_ITEMS + 5; i += 1) {
    ambient = appendAmbient(ambient, {
      id: `a-${i}`,
      transcript: `noise ${i}`,
      reason: "ambient",
      createdAt: i,
    })
  }
  assert.equal(ambient.length, MAX_AMBIENT_ITEMS)
  assert.equal(ambient[0].id, `a-${MAX_AMBIENT_ITEMS + 4}`)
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

test("voice thread sorting pins blocked then running then recent", () => {
  const sorted = sortVoiceThreads([
    { id: "idle", title: "Idle", status: "idle", display_status: "idle", blocked: false, running_summary: null, latest_preview: "", updated_at: 300 },
    { id: "run", title: "Run", status: "running", display_status: "running", blocked: false, running_summary: "inference", latest_preview: "", updated_at: 100 },
    { id: "blk", title: "Blocked", status: "idle", display_status: "blocked", blocked: true, running_summary: null, latest_preview: "", updated_at: 50 },
  ])
  assert.deepEqual(sorted.map((t) => t.id), ["blk", "run", "idle"])
})

test("undo, confirm helpers and EN/ZH flat copy stay complete", () => {
  assert.equal(isUndoCommand("算了"), true)
  assert.equal(isUndoCommand("cancel!"), true)
  assert.equal(isUndoCommand("继续跑吧"), false)
  assert.equal(isConfirmCommand("确认"), true)
  assert.equal(isConfirmCommand("yes"), true)
  assert.equal(isConfirmCommand("别发了"), false)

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

test("global Voice Desk mounts in AppShell headerSlot, preserves /voice redirect, and enforces iOS/barge-in/mobile invariants", () => {
  const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8")
  const runtime = readFileSync(new URL("../src/components/voice-desk-runtime.tsx", import.meta.url), "utf8")
  const audio = readFileSync(new URL("../src/lib/voice-audio.ts", import.meta.url), "utf8")
  const desk = readFileSync(new URL("../src/components/voice-desk.tsx", import.meta.url), "utf8")
  const panels = readFileSync(new URL("../src/components/voice-desk-panels.tsx", import.meta.url), "utf8")

  assert.match(main, /<VoiceDeskProvider[\s\S]*?<AppLayout[\s\S]*?headerSlot=\{<VoiceDeskHeaderControl \/>\}/)
  assert.doesNotMatch(main, /to: "\/voice"/)
  assert.match(main, /path="\/voice" element=\{<VoiceDeskRouteRedirect \/>\}/)

  // Idle economy invariant: global SSE only connects when alwaysOn, micActive, or modalOpen
  assert.match(runtime, /const isLiveInterested = !globalMode \|\| alwaysOn \|\| micActive \|\| modalOpen/)
  assert.match(runtime, /const shortcutsActive = !globalMode \|\| modalOpen/)
  assert.match(runtime, /router_reasoning_effort: draft\.router_reasoning_effort/)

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

  assert.deepEqual([...VOICE_REASONING_EFFORTS], ["none", "low", "medium", "high", "xhigh", "max"])
  assert.match(panels, /VOICE_REASONING_EFFORTS/)
  assert.match(panels, /export function VoiceSettingsPanel/)
})

test("backchannel filler engine caches by voice profile, avoids repeats, and warms missing phrases only", async () => {
  clearMemoryFillerCacheForTests()
  const profileA = { ttsModel: "edge-tts", ttsVoice: "zh-CN-XiaoyiNeural", language: "zh" as const }
  const profileB = { ttsModel: "edge-tts", ttsVoice: "zh-CN-YunxiNeural", language: "zh" as const }

  assert.notEqual(fillerCacheKey(profileA, "嗯嗯。"), fillerCacheKey(profileB, "嗯嗯。"))
  assert.equal(pickCachedFiller(profileA, "ack", null), null)

  // Pre-seed two ack phrases on profile A and ensure no consecutive repeat
  const blob1 = new Blob([new Uint8Array([1, 2, 3])], { type: "audio/wav" })
  const blob2 = new Blob([new Uint8Array([4, 5, 6])], { type: "audio/wav" })
  setCachedFillerBlob(profileA, "嗯嗯。", blob1)
  setCachedFillerBlob(profileA, "让我想想。", blob2)

  // Profile B must not see Profile A's cache
  assert.equal(pickCachedFiller(profileB, "ack", null), null)

  const picked1 = pickCachedFiller(profileA, "ack", "嗯嗯。", () => 0)
  assert.equal(picked1?.phrase, "让我想想。")
  const picked2 = pickCachedFiller(profileA, "ack", "让我想想。", () => 0)
  assert.equal(picked2?.phrase, "嗯嗯。")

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
  assert.equal(fetched.includes("嗯嗯。"), false)
  assert.equal(fetched.includes("让我想想。"), false)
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
