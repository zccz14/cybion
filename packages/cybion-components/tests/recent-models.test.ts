import { beforeEach, describe, expect, it } from "vitest"

import {
  RECENT_MODELS_LIMIT, parseRecentModels, readRecentModels, recentModelsKey,
  recordRecentModel, rememberModel,
} from "../src/lib/recent-models"

beforeEach(() => localStorage.clear())

describe("recent models", () => {
  it("keeps a most-recently-used list, each model once, capped", () => {
    expect(rememberModel([], "a")).toEqual(["a"])
    expect(rememberModel(["a", "b"], "b")).toEqual(["b", "a"])
    expect(rememberModel(["a", "b"], "c")).toEqual(["c", "a", "b"])
    expect(rememberModel(["a"], "")).toEqual(["a"])
    let list: string[] = []
    for (let i = 0; i < RECENT_MODELS_LIMIT + 2; i++) list = rememberModel(list, `m${i}`)
    expect(list).toHaveLength(RECENT_MODELS_LIMIT)
    expect(list[0]).toBe(`m${RECENT_MODELS_LIMIT + 1}`)
  })

  it("normalizes a stored value and falls back to empty when it is corrupt", () => {
    expect(parseRecentModels(null)).toEqual([])
    expect(parseRecentModels("not json")).toEqual([])
    expect(parseRecentModels('{"a":1}')).toEqual([])
    expect(parseRecentModels('["a", 3, "", "b", "a"]')).toEqual(["a", "b"])
  })

  it("persists per user and reads back what was recorded", () => {
    recordRecentModel("user-a", "gpt-6-astra")
    recordRecentModel("user-a", "deepseek-flash")
    recordRecentModel("user-b", "other-model")
    expect(readRecentModels("user-a")).toEqual(["deepseek-flash", "gpt-6-astra"])
    expect(readRecentModels("user-b")).toEqual(["other-model"])
    expect(localStorage.getItem(recentModelsKey("user-a"))).toContain("deepseek-flash")
    localStorage.setItem(recentModelsKey("user-a"), "{broken")
    expect(readRecentModels("user-a")).toEqual([])
  })
})
