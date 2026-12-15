import { describe, expect, it } from "vitest"

import { splitRecentModels, type ModelCatalog } from "../src/lib/model-catalog"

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
