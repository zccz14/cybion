import { createElement } from "react"
import { QueryClient } from "@tanstack/react-query"
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react"
import { afterEach, describe, expect, it } from "vitest"

import type { ThreadPreset } from "../src/api"
import { useNewThreadSettings, type NewThreadSettings } from "../src/hooks/use-thread-settings-form"
import { CybionThreadProvider } from "../src/provider"

afterEach(cleanup)

const defaults = {
  model: "deepseek-flash", reasoning_effort: "medium" as const, service_tier_fast: false,
  context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "",
  audio_transcription_model: null, search_model: "deepseek-search", max_loaded_manuals: 12,
  initial_manual_ids: [] as string[], budget_usd_nanos: 0,
}

const presets: ThreadPreset[] = [
  { name: "default", use_when: "Default", settings: { ...defaults }, thread_count: 0, builtin: true },
  { name: "researcher", use_when: "Research tasks", settings: { ...defaults, model: "gpt-6-astra", reasoning_effort: "max", initial_manual_ids: ["manual-a"] }, thread_count: 3, builtin: false },
]

function harness(current?: NewThreadSettings, initialPreset?: string) {
  const fetch: typeof globalThis.fetch = async () => new Response(JSON.stringify(presets), { headers: { "Content-Type": "application/json" } })
  function Probe() {
    current = useNewThreadSettings({ initialPreset: initialPreset ?? null })
    return createElement("div", null,
      createElement("output", { "data-testid": "state" }, JSON.stringify({ value: current.value, preset: current.preset })),
      createElement("button", { onClick: () => current!.selectPreset("researcher") }, "pick researcher"),
      createElement("button", { onClick: () => current!.selectPreset("custom") }, "pick custom"),
      createElement("button", { onClick: () => current!.onChange({ ...current!.value!, budget_usd_nanos: 50_000_000 }) }, "edit budget"),
    )
  }
  const view = createElement(CybionThreadProvider, {
    baseUrl: "https://cybion.test", identity: "user", sessionId: "session", getToken: () => "token",
    queryClient: new QueryClient({ defaultOptions: { queries: { retry: false } } }), fetch, language: "zh",
    children: createElement(Probe),
  })
  return {
    render: () => render(view),
    read: () => JSON.parse(screen.getByTestId("state").textContent!) as { value: typeof defaults | null; preset: string },
  }
}

describe("the new-thread settings hook", () => {
  it("starts from the default snapshot and applies a named preset as one copy", async () => {
    const fixture = harness()
    fixture.render()
    await waitFor(() => expect(fixture.read().value?.model).toBe("deepseek-flash"))
    expect(fixture.read().preset).toBe("default")
    fireEvent.click(screen.getByText("pick researcher"))
    expect(fixture.read().preset).toBe("researcher")
    expect(fixture.read().value).toMatchObject({ model: "gpt-6-astra", reasoning_effort: "max", initial_manual_ids: ["manual-a"] })
  })

  it("marks manual edits as custom and lets a preset replace them", async () => {
    const fixture = harness()
    fixture.render()
    await waitFor(() => expect(fixture.read().value?.model).toBe("deepseek-flash"))
    fireEvent.click(screen.getByText("edit budget"))
    expect(fixture.read().preset).toBe("custom")
    expect(fixture.read().value?.budget_usd_nanos).toBe(50_000_000)
    fireEvent.click(screen.getByText("pick researcher"))
    expect(fixture.read().preset).toBe("researcher")
    expect(fixture.read().value?.budget_usd_nanos).toBe(0)
    fireEvent.click(screen.getByText("pick custom"))
    expect(fixture.read().preset).toBe("custom")
    expect(fixture.read().value?.model).toBe("gpt-6-astra")
  })

  it("applies the preset named by the route once the list arrives", async () => {
    const fixture = harness(undefined, "researcher")
    fixture.render()
    await waitFor(() => expect(fixture.read().preset).toBe("researcher"))
    expect(fixture.read().value?.model).toBe("gpt-6-astra")
  })
})
