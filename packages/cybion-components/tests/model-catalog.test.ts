import { describe, expect, it } from "vitest"

import { filterModelCatalogs, splitRecentModels, type ModelCatalog } from "../src/lib/model-catalog"

const catalogs: ModelCatalog[] = [
  { name: "DeepSeek", models: ["deepseek-flash", "gpt-6-astra"], error: null },
  { name: "OpenAI-LB", models: ["meta-llama"], error: "offline" },
]

describe("the recent-model split", () => {
  it("moves offered recent models to the front group and removes them from their upstream", () => {
    const split = splitRecentModels(catalogs, ["gpt-6-astra", "gone-model", "deepseek-flash"])
    expect(split.recent).toEqual(["gpt-6-astra", "deepseek-flash"])
    expect(split.groups).toEqual([
      { name: "DeepSeek", models: [], error: null },
      { name: "OpenAI-LB", models: ["meta-llama"], error: "offline" },
    ].filter((group) => group.models.length > 0 || group.error !== null))
  })

  it("keeps upstream order and error rows while dropping models no longer offered", () => {
    const split = splitRecentModels(catalogs, ["missing-model"])
    expect(split.recent).toEqual([])
    expect(split.groups).toEqual(catalogs)
  })
})

describe("model catalog search", () => {
  const searchCatalogs: ModelCatalog[] = [
    { name: "Google", models: ["gemini-2.5-pro", "gemini-2.5-flash"], error: null },
    { name: "Inception", models: ["mercury-2"], error: null },
    { name: "Offline", models: [], error: "Could not load models" },
  ]

  it("matches case-insensitively and ignores separators", () => {
    expect(filterModelCatalogs(searchCatalogs, "GEMINI25")).toEqual([
      { name: "Google", models: ["gemini-2.5-pro", "gemini-2.5-flash"], error: null },
    ])
  })

  it("accepts skipped characters and drops groups without a match", () => {
    expect(filterModelCatalogs(searchCatalogs, "gmni25p")).toEqual([
      { name: "Google", models: ["gemini-2.5-pro"], error: null },
    ])
    expect(filterModelCatalogs(searchCatalogs, "mer2")).toEqual([
      { name: "Inception", models: ["mercury-2"], error: null },
    ])
    expect(filterModelCatalogs(searchCatalogs, "zzz")).toEqual([])
  })

  it("keeps the original catalog for an empty query", () => {
    expect(filterModelCatalogs(searchCatalogs, "")).toBe(searchCatalogs)
  })
})
