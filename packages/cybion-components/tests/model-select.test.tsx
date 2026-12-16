import { createElement, useState } from "react"
import { cleanup, fireEvent, render, screen } from "@testing-library/react"
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest"

import { ModelSelect } from "../src/components/model-select"
import type { ModelCatalog } from "../src/lib/model-catalog"

afterEach(cleanup)

beforeAll(() => {
  class Observer {
    observe() {} unobserve() {} disconnect() {} takeRecords() { return [] }
  }
  window.IntersectionObserver = Observer as unknown as typeof window.IntersectionObserver
  window.ResizeObserver = Observer as unknown as typeof window.ResizeObserver
  window.matchMedia = ((query: string) => ({
    matches: false, media: query, onchange: null,
    addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {},
    dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia
})

const groups: ModelCatalog[] = [
  { name: "Google", models: ["gemini-2.5-pro", "gemini-2.5-flash"], error: null },
  { name: "Inception", models: ["mercury-2"], error: null },
  { name: "Offline", models: [], error: "Could not load models" },
]

function Harness({ onChange }: { onChange: (model: string) => void }) {
  const [value, setValue] = useState("gemini-2.5-pro")
  return createElement(ModelSelect, {
    id: "model",
    value,
    groups,
    language: "zh",
    onChange: (next) => {
      setValue(next)
      onChange(next)
    },
  })
}

describe("the searchable model picker", () => {
  it("filters fuzzily, shows an empty state, selects an option and resets on reopen", async () => {
    const onChange = vi.fn()
    render(createElement(Harness, { onChange }))
    fireEvent.click(screen.getByRole("combobox", { name: "模型" }))
    const search = await screen.findByRole("searchbox", { name: "搜索模型…" }) as HTMLInputElement
    expect(screen.getByRole("option", { name: "gemini-2.5-pro" })).toBeTruthy()
    expect(screen.getByText("Could not load models")).toBeTruthy()

    fireEvent.change(search, { target: { value: "gmni25f" } })
    expect(screen.queryByRole("option", { name: "gemini-2.5-pro" })).toBeNull()
    expect(screen.getByRole("option", { name: "gemini-2.5-flash" })).toBeTruthy()
    expect(screen.queryByText("Could not load models")).toBeNull()

    fireEvent.change(search, { target: { value: "zzzz" } })
    expect(screen.getByText("没有匹配的模型")).toBeTruthy()

    fireEvent.change(search, { target: { value: "mer2" } })
    fireEvent.click(screen.getByRole("option", { name: "mercury-2" }))
    expect(onChange).toHaveBeenCalledWith("mercury-2")
    expect(screen.getByRole("combobox", { name: "模型" }).textContent).toBe("mercury-2")
    expect(screen.queryByRole("searchbox")).toBeNull()

    fireEvent.click(screen.getByRole("combobox", { name: "模型" }))
    expect((await screen.findByRole("searchbox", { name: "搜索模型…" }) as HTMLInputElement).value).toBe("")
    expect(screen.getByRole("option", { name: "mercury-2" }).getAttribute("aria-selected")).toBe("true")
  })

  it("moves through options with arrow keys and picks the active one with Enter", async () => {
    const onChange = vi.fn()
    render(createElement(Harness, { onChange }))
    fireEvent.click(screen.getByRole("combobox", { name: "模型" }))
    const search = await screen.findByRole("searchbox", { name: "搜索模型…" })
    fireEvent.keyDown(search, { key: "ArrowDown" })
    fireEvent.keyDown(search, { key: "Enter" })
    expect(onChange).toHaveBeenCalledWith("gemini-2.5-flash")
  })
})
