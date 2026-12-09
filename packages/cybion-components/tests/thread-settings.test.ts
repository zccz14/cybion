import { describe, expect, it } from "vitest"

import type { Thread } from "../src/api"
import {
  THREAD_SETTINGS_FIELDS, budgetTooLarge, sameThreadSettings,
  threadSettingsFromThread, threadSettingsPatch, type ThreadSettings,
} from "../src/lib/thread-settings"

const presetSettings: ThreadSettings = {
  search_model: "deepseek-search",
  model: "deepseek-flash", reasoning_effort: "medium", service_tier_fast: false,
  context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "gpt-image-2",
  audio_transcription_model: "whisper-1", max_loaded_manuals: 12, initial_manual_ids: ["manual-a"],
  budget_usd_nanos: 10_000_000_000,
}

const thread: Thread = {
  search_model: "openai-search",
  id: "thread-a", title: "Fixture", status: "idle", display_status: "ready", running_summary: null,
  created_by: "web", external_ref: null, model: "gpt-6-astra", reasoning_effort: "high", service_tier_fast: true,
  context_budget_tokens: 200000, minimal_mode: false,
  image_generation_model: "", audio_transcription_model: "gpt-4o-transcribe", max_loaded_manuals: 20,
  budget_usd_nanos: 500_000_000, initial_manual_ids: ["manual-a"], archived_at: null, context_tokens: null,
  usage: { input_tokens: 0, output_tokens: 0, total_tokens: 0, cached_tokens: 0, cache_hit_rate: null, cost_usd_nanos: 0, cost_settled_requests: 0 },
  created_at: 1, updated_at: 1,
}

describe("the settings schema", () => {
  it("reads a Thread row as concrete ThreadSettings", () => {
    expect(threadSettingsFromThread(thread)).toEqual({
      model: "gpt-6-astra", reasoning_effort: "high", service_tier_fast: true,
      context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "",
      audio_transcription_model: "gpt-4o-transcribe", search_model: "openai-search", max_loaded_manuals: 20,
      budget_usd_nanos: 500_000_000, initial_manual_ids: ["manual-a"],
    })
  })

  it("lists every field once, so a reader that walks the list cannot skip one", () => {
    expect([...THREAD_SETTINGS_FIELDS]).toEqual([
      "model", "reasoning_effort", "service_tier_fast", "context_budget_tokens",
      "minimal_mode", "image_generation_model", "audio_transcription_model", "search_model", "max_loaded_manuals",
      "initial_manual_ids", "budget_usd_nanos",
    ])
  })

  it("compares manual lists by content instead of by identity", () => {
    const left = presetSettings
    expect(sameThreadSettings(left, { ...left, initial_manual_ids: ["manual-a"] })).toBe(true)
    expect(sameThreadSettings(left, { ...left, initial_manual_ids: [] })).toBe(false)
    expect(sameThreadSettings(left, { ...left })).toBe(true)
    expect(sameThreadSettings(left, { ...left, minimal_mode: true })).toBe(false)
  })
})

describe("the writers", () => {
  const saved = threadSettingsFromThread(thread)

  it("sends nothing when an edit changed nothing", () => {
    expect(threadSettingsPatch(saved, saved)).toBeNull()
  })

  it("sends only the settings that differ", () => {
    expect(threadSettingsPatch({ ...saved, budget_usd_nanos: 50_000_000 }, saved)).toEqual({ budget_usd_nanos: 50_000_000 })
    expect(threadSettingsPatch({ ...saved, context_budget_tokens: 150000 }, saved)).toEqual({ context_budget_tokens: 150000 })
    expect(threadSettingsPatch({ ...saved, audio_transcription_model: null }, saved)).toEqual({ audio_transcription_model: null })
    expect(threadSettingsPatch({ ...saved, initial_manual_ids: ["manual-b"] }, saved)).toEqual({ initial_manual_ids: ["manual-b"] })
  })

  it("writes the model on its own, because the endpoint is the account's", () => {
    expect(threadSettingsPatch({ ...saved, model: "deepseek-flash" }, saved)).toEqual({ model: "deepseek-flash" })
    expect(threadSettingsPatch({ ...saved, reasoning_effort: "max", service_tier_fast: false }, saved)).toEqual({ reasoning_effort: "max", service_tier_fast: false })
  })

  it("refuses an amount past the controller's ceiling before it is sent", () => {
    expect(budgetTooLarge(null)).toBe(false)
    expect(budgetTooLarge(10_000_000_000_000)).toBe(false)
    expect(budgetTooLarge(10_000_000_000_001)).toBe(true)
  })
})

describe("the settings value type", () => {
  it("is the concrete shape every preset and Thread shares", () => {
    const value: ThreadSettings = presetSettings
    for (const field of THREAD_SETTINGS_FIELDS) expect(value).toHaveProperty(field)
  })
})
