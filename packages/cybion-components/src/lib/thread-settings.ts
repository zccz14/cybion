import type { Thread, ThreadPatch } from "../api"
import { MAX_BUDGET_USD_NANOS } from "./budget-stop"

export const REASONING_EFFORTS = ["none", "low", "medium", "high", "xhigh", "max"] as const

/// 控制器只认这两个搜索型号：`deepseek-search` 直连搜索引擎，`openai-search` 由上游
/// 宿主模型 + `web_search` 工具包出来。选单就照这两个列——一个会被控制器拒掉的可选项，
/// 比一张短一点的单子更糟。
export const SEARCH_MODELS = ["deepseek-search", "openai-search"] as const
export const DEFAULT_SEARCH_MODEL = SEARCH_MODELS[0]
export type ReasoningEffort = (typeof REASONING_EFFORTS)[number]

export const FALLBACK_CONTEXT_BUDGET = 200000
export const FALLBACK_LOADED_MANUALS = 12

/**
 * The eleven concrete settings shared by every Thread preset (including the
 * built-in `default` preset), a new-Thread composer, and every Thread row.
 *
 * Creating a Thread copies a preset snapshot into the Thread row; afterwards
 * every Thread owns its own concrete values. Only `audio_transcription_model`
 * uses `null` (disabled); `image_generation_model` uses `""` (disabled), and
 * `budget_usd_nanos` uses `0` (no limit).
 */
export type ThreadSettings = {
  model: string
  reasoning_effort: ReasoningEffort
  service_tier_fast: boolean
  context_budget_tokens: number
  minimal_mode: boolean
  image_generation_model: string
  audio_transcription_model: string | null
  search_model: string
  max_loaded_manuals: number
  initial_manual_ids: string[]
  budget_usd_nanos: number
}

/** Every field of the schema, so a setting added later joins every reader below. */
export const THREAD_SETTINGS_FIELDS = [
  "model", "reasoning_effort", "service_tier_fast", "context_budget_tokens",
  "minimal_mode", "image_generation_model", "audio_transcription_model",
  "search_model", "max_loaded_manuals", "initial_manual_ids", "budget_usd_nanos",
] as const satisfies readonly (keyof ThreadSettings)[]

/** A Thread row as the value this form edits. */
export function threadSettingsFromThread(thread: Thread): ThreadSettings {
  return {
    model: thread.model,
    reasoning_effort: thread.reasoning_effort,
    service_tier_fast: thread.service_tier_fast,
    context_budget_tokens: thread.context_budget_tokens,
    minimal_mode: thread.minimal_mode,
    image_generation_model: thread.image_generation_model,
    audio_transcription_model: thread.audio_transcription_model,
    search_model: thread.search_model,
    max_loaded_manuals: thread.max_loaded_manuals,
    initial_manual_ids: thread.initial_manual_ids,
    budget_usd_nanos: thread.budget_usd_nanos,
  }
}

function sameList(left: string[], right: string[]) {
  if (left === right) return true
  return left.length === right.length && left.every((item, index) => item === right[index])
}

/** Whether two values hold the same settings, lists compared by content. */
export function sameThreadSettings(left: ThreadSettings, right: ThreadSettings) {
  return THREAD_SETTINGS_FIELDS.every((field) => field === "initial_manual_ids"
    ? sameList(left.initial_manual_ids, right.initial_manual_ids)
    : left[field] === right[field])
}

/**
 * One Thread's PATCH for this edit, or `null` when the edit changed nothing.
 * Nothing that did not change is sent, so a write carries one edit instead of
 * the whole panel.
 */
export function threadSettingsPatch(next: ThreadSettings, base: ThreadSettings): ThreadPatch | null {
  const patch: ThreadPatch = {}
  for (const field of THREAD_SETTINGS_FIELDS) {
    if (field === "initial_manual_ids") {
      if (!sameList(next.initial_manual_ids, base.initial_manual_ids)) patch.initial_manual_ids = next.initial_manual_ids
      continue
    }
    if (next[field] !== base[field]) Object.assign(patch, { [field]: next[field] })
  }
  return Object.keys(patch).length === 0 ? null : patch
}

/** The controller refuses an amount past its ceiling; the form may not offer one. */
export function budgetTooLarge(usdNanos: number | null) {
  return usdNanos !== null && usdNanos > MAX_BUDGET_USD_NANOS
}
