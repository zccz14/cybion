import type { FillerBucket, VoiceLanguage } from "@/lib/voice-desk"

export type OpeningFillerCategory =
  | "ack_neutral"
  | "check_lookup"
  | "think_analyze"
  | "execute_action"

export type FillerCategory =
  | OpeningFillerCategory
  | "working"
  | "briefing"
  | "alert"

export type FillerProfile = {
  ttsModel: string
  ttsVoice: string
  language: VoiceLanguage
}

export type FillerProgress = {
  ready: number
  total: number
  warming: boolean
}

const FILLERS_ENABLED_KEY = "cybion:voice-fillers-enabled"
const DB_NAME = "cybion-voice-fillers-v1"
const STORE_NAME = "clips"

export const FILLER_PHRASES: Record<VoiceLanguage, Record<FillerCategory, readonly string[]>> = {
  zh: {
    ack_neutral: [
      "嗯，收到。",
      "明白。",
    ],
    check_lookup: [
      "好的，我查一下。",
      "稍等，我看一眼。",
    ],
    think_analyze: [
      "嗯，我想一下。",
      "我分析一下。",
    ],
    execute_action: [
      "好的，我来处理。",
      "收到，这就办。",
    ],
    working: [
      "正在处理，稍等一下。",
      "还在跑，马上就好。",
    ],
    briefing: [
      "有结果了。",
      "刚刚有新进展。",
    ],
    alert: [
      "注意，有条告警。",
    ],
  },
  en: {
    ack_neutral: [
      "Got it.",
      "Understood.",
    ],
    check_lookup: [
      "Let me check.",
      "One sec, looking that up.",
    ],
    think_analyze: [
      "Let me think.",
      "Let me look into that.",
    ],
    execute_action: [
      "On it.",
      "Sure, handling that now.",
    ],
    working: [
      "Working on it.",
      "Almost there.",
    ],
    briefing: [
      "Results are in.",
      "Quick update.",
    ],
    alert: [
      "Heads up, an alert.",
    ],
  },
}

/**
 * Maps a server-classified semantic filler bucket onto a local cached phrase
 * category. Returns null for `"none"` or unrecognized values so greetings and
 * low-confidence turns stay silent instead of playing a jarring cue.
 */
export function fillerCategoryForBucket(
  bucket: FillerBucket | string | null | undefined,
): OpeningFillerCategory | null {
  switch (bucket) {
    case "ack_neutral":
    case "check_lookup":
    case "think_analyze":
    case "execute_action":
      return bucket
    default:
      return null
  }
}

const memoryCache = new Map<string, Blob>()
let dbPromise: Promise<IDBDatabase | null> | null = null

export function readFillersEnabled(): boolean {
  try {
    const raw = window.localStorage.getItem(FILLERS_ENABLED_KEY)
    return raw === null ? true : raw !== "0"
  } catch {
    return true
  }
}

export function writeFillersEnabled(enabled: boolean): void {
  try {
    window.localStorage.setItem(FILLERS_ENABLED_KEY, enabled ? "1" : "0")
  } catch {
    // ignore storage errors
  }
}

export function fillerCacheKey(profile: FillerProfile, phrase: string): string {
  return `${profile.ttsModel.trim()}::${profile.ttsVoice.trim()}::${profile.language}::${phrase}`
}

export function allFillerEntries(language: VoiceLanguage): { category: FillerCategory; phrase: string }[] {
  const bank = FILLER_PHRASES[language]
  const orderedCategories: FillerCategory[] = ["ack_neutral", "check_lookup", "think_analyze", "execute_action", "briefing", "alert", "working"]
  const entries: { category: FillerCategory; phrase: string }[] = []
  for (const category of orderedCategories) {
    for (const phrase of bank[category]) {
      entries.push({ category, phrase })
    }
  }
  return entries
}

function openFillerDb(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === "undefined") return Promise.resolve(null)
  if (!dbPromise) {
    dbPromise = new Promise((resolve) => {
      try {
        const req = indexedDB.open(DB_NAME, 1)
        req.onupgradeneeded = () => {
          const db = req.result
          if (!db.objectStoreNames.contains(STORE_NAME)) {
            db.createObjectStore(STORE_NAME)
          }
        }
        req.onsuccess = () => resolve(req.result)
        req.onerror = () => resolve(null)
      } catch {
        resolve(null)
      }
    })
  }
  return dbPromise
}

async function readIdbClip(key: string): Promise<Blob | null> {
  const db = await openFillerDb()
  if (!db) return null
  return new Promise((resolve) => {
    try {
      const tx = db.transaction(STORE_NAME, "readonly")
      const req = tx.objectStore(STORE_NAME).get(key)
      req.onsuccess = () => {
        resolve(req.result instanceof Blob ? req.result : null)
      }
      req.onerror = () => resolve(null)
    } catch {
      resolve(null)
    }
  })
}

async function writeIdbClip(key: string, blob: Blob): Promise<void> {
  const db = await openFillerDb()
  if (!db) return
  await new Promise<void>((resolve) => {
    try {
      const tx = db.transaction(STORE_NAME, "readwrite")
      tx.objectStore(STORE_NAME).put(blob, key)
      tx.oncomplete = () => resolve()
      tx.onerror = () => resolve()
    } catch {
      resolve()
    }
  })
}

export function getCachedFillerBlob(profile: FillerProfile, phrase: string): Blob | null {
  return memoryCache.get(fillerCacheKey(profile, phrase)) ?? null
}

export function setCachedFillerBlob(profile: FillerProfile, phrase: string, blob: Blob): void {
  const key = fillerCacheKey(profile, phrase)
  memoryCache.set(key, blob)
  void writeIdbClip(key, blob)
}

export function clearMemoryFillerCacheForTests(): void {
  memoryCache.clear()
}

export function pickCachedFiller(
  profile: FillerProfile,
  category: FillerCategory,
  lastPhrase: string | null,
  randomFn: () => number = Math.random,
): { phrase: string; blob: Blob } | null {
  if (!profile.ttsModel.trim() || !profile.ttsVoice.trim()) return null
  const phrases = FILLER_PHRASES[profile.language][category]
  const available: { phrase: string; blob: Blob }[] = []
  for (const phrase of phrases) {
    const blob = getCachedFillerBlob(profile, phrase)
    if (blob) available.push({ phrase, blob })
  }
  if (available.length === 0) return null
  const candidates =
    available.length > 1 && lastPhrase
      ? available.filter((item) => item.phrase !== lastPhrase)
      : available
  const pool = candidates.length > 0 ? candidates : available
  const index = Math.min(pool.length - 1, Math.floor(randomFn() * pool.length))
  return pool[index]
}

/**
 * Hydrates cached filler clips from IndexedDB into memory and serially
 * synthesizes any missing phrases in the background for the active TTS voice.
 */
export async function warmVoiceFillers(
  profile: FillerProfile,
  fetchAudio: (phrase: string, signal: AbortSignal) => Promise<Blob>,
  onProgress: (progress: FillerProgress) => void,
  signal: AbortSignal,
): Promise<void> {
  const entries = allFillerEntries(profile.language)
  const total = entries.length
  if (!profile.ttsModel.trim() || !profile.ttsVoice.trim() || total === 0) {
    onProgress({ ready: 0, total, warming: false })
    return
  }

  let ready = 0
  const missing: string[] = []

  for (const { phrase } of entries) {
    if (signal.aborted) return
    const key = fillerCacheKey(profile, phrase)
    if (memoryCache.has(key)) {
      ready += 1
      continue
    }
    const stored = await readIdbClip(key)
    if (stored && stored.size > 0) {
      memoryCache.set(key, stored)
      ready += 1
    } else {
      missing.push(phrase)
    }
  }

  onProgress({ ready, total, warming: missing.length > 0 })
  if (missing.length === 0) return

  for (const phrase of missing) {
    if (signal.aborted) return
    try {
      const blob = await fetchAudio(phrase, signal)
      if (signal.aborted) return
      if (blob.size > 0) {
        setCachedFillerBlob(profile, phrase, blob)
        ready += 1
        onProgress({ ready, total, warming: ready < total })
      }
    } catch {
      if (signal.aborted) return
      // Keep warming remaining entries; transient TTS failures stay non-fatal.
    }
  }

  if (!signal.aborted) {
    onProgress({ ready, total, warming: false })
  }
}
