import { createElement, useState } from "react"
import { QueryClient } from "@tanstack/react-query"
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react"
import { afterEach, beforeAll, describe, expect, it } from "vitest"

import type { UpstreamModels } from "../src/api"
import { ThreadSettingsFields } from "../src/components/thread-settings-fields"
import type { ThreadSettings } from "../src/lib/thread-settings"
import { CybionThreadProvider } from "../src/provider"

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

const catalogs: UpstreamModels = { upstreams: [{ name: "DeepSeek", models: ["deepseek-flash"], error: null }] }

const concrete: ThreadSettings = {
  search_model: "deepseek-search",
  model: "deepseek-flash", reasoning_effort: "medium", service_tier_fast: false,
  context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "",
  audio_transcription_model: null, max_loaded_manuals: 12, initial_manual_ids: ["manual-a"], budget_usd_nanos: 0,
}

/** Renders the control with its own state, and reports the value it holds. */
function harness(initial: ThreadSettings) {
  const reads: string[] = []
  const fetch: typeof globalThis.fetch = async (input) => {
    const url = new URL(String(input))
    reads.push(url.pathname + url.search)
    const body = url.pathname === "/api/manual-summaries"
      ? { manuals: [{ manual_id: "manual-a", name: "必读手册" }, { manual_id: "manual-b", name: "Codex 指南" }] }
      : catalogs
    return new Response(JSON.stringify(body), { headers: { "Content-Type": "application/json" } })
  }
  function Controlled() {
    const [value, setValue] = useState(initial)
    return createElement("div", null,
      createElement(ThreadSettingsFields, { value, onChange: setValue, language: "zh" }),
      createElement("output", { "data-testid": "value" }, JSON.stringify(value)),
    )
  }
  return {
    reads,
    current: () => JSON.parse(screen.getByTestId("value").textContent!) as ThreadSettings,
    render: () => render(createElement(CybionThreadProvider, {
      baseUrl: "https://cybion.test", identity: "user", sessionId: "session", getToken: () => "token",
      queryClient: new QueryClient({ defaultOptions: { queries: { retry: false } } }), fetch, language: "zh",
      children: createElement(Controlled),
    })),
  }
}

describe("the settings form control", () => {
  it("reads every catalog from the provider without fetching retired thread-defaults", async () => {
    const fixture = harness(concrete)
    fixture.render()
    await waitFor(() => expect(fixture.reads).toContain("/api/manual-summaries"))
    expect(fixture.reads).toContain("/api/integrations/upstreams/models")
    expect(fixture.reads).toContain("/api/integrations/upstreams/models?kind=image")
    expect(fixture.reads).toContain("/api/integrations/upstreams/models?kind=sst")
    expect(fixture.reads).not.toContain("/api/thread-defaults")
    expect(await screen.findByLabelText("花费上限（USD）")).toBeTruthy()
  })

  it("hands back the whole next value, leaving every setting it did not touch alone", async () => {
    const fixture = harness(concrete)
    fixture.render()
    const limit = await screen.findByLabelText("花费上限（USD）") as HTMLInputElement
    fireEvent.change(limit, { target: { value: "0.05" } })
    await waitFor(() => expect(fixture.current().budget_usd_nanos).toBe(50_000_000))
    expect(fixture.current().model).toBe("deepseek-flash")
    expect(fixture.current().context_budget_tokens).toBe(200000)
    expect(fixture.current().initial_manual_ids).toEqual(["manual-a"])
  })

  it("renders concrete values directly with no follow-default affordance", async () => {
    const fixture = harness(concrete)
    fixture.render()
    const limit = await screen.findByLabelText("花费上限（USD）") as HTMLInputElement
    expect(limit.value).toBe("0")
    const cap = screen.getByLabelText("已加载手册上限") as HTMLInputElement
    expect(cap.value).toBe("12")
    const budget = screen.getByLabelText("上下文窗口限制") as HTMLInputElement
    expect(budget.value).toBe("200000")
    expect(screen.getByRole("combobox", { name: "极简模式" }).textContent).toBe("关闭")
    expect(screen.getByRole("combobox", { name: "搜索模型" }).textContent).toBe("deepseek-search")
    expect(screen.getByRole("combobox", { name: "图像生成" }).textContent).toBe("关闭")
    expect(screen.getByRole("combobox", { name: "语音识别" }).textContent).toBe("关闭")
    expect(screen.queryByRole("button", { name: "跟随默认" })).toBeNull()
    expect(screen.queryByRole("switch", { name: "工作区总控权限" })).toBeNull()
  })

  it("renders the workspace control switch when passed and reports toggles", async () => {
    const toggled: boolean[] = []
    const fetch: typeof globalThis.fetch = async (input) => {
      const url = new URL(String(input))
      const body = url.pathname === "/api/manual-summaries" ? { manuals: [] } : catalogs
      return new Response(JSON.stringify(body), { headers: { "Content-Type": "application/json" } })
    }
    render(createElement(CybionThreadProvider, {
      baseUrl: "https://cybion.test", identity: "user", sessionId: "session", getToken: () => "token",
      queryClient: new QueryClient({ defaultOptions: { queries: { retry: false } } }), fetch, language: "zh",
      children: createElement(ThreadSettingsFields, {
        value: concrete,
        onChange: () => {},
        language: "zh",
        workspaceControl: { checked: false, onChange: (next) => toggled.push(next) },
      }),
    }))
    const toggle = await screen.findByRole("switch", { name: "工作区总控权限" })
    expect(toggle.getAttribute("aria-checked")).toBe("false")
    fireEvent.click(toggle)
    expect(toggled).toEqual([true])
  })
})
