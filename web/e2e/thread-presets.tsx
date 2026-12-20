import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import { HashRouter } from "react-router-dom"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { CybionThreadProvider } from "@zccz14/cybion-components"
import { type ModelCatalog } from "@zccz14/cybion-components/internal"
import { ThreadPresets } from "../src/components/thread-presets"
import "../src/styles.css"

const catalogs: ModelCatalog[] = [
  { id: "up-deepseek", name: "DeepSeek", models: ["deepseek-flash", "gpt-6-astra"], error: null },
]

const manualChoices = [
  { manual_id: "11111111-1111-4111-8111-111111111111", name: "必读手册" },
  { manual_id: "22222222-2222-4222-8222-222222222222", name: "量化交易指南" },
  { manual_id: "33333333-3333-4333-8333-333333333333", name: "深度研究指南" },
]

const defaults = {
  model: "deepseek-flash", reasoning_effort: "medium", service_tier_fast: false,
  context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "",
  audio_transcription_model: null, search_model: "deepseek-search", max_loaded_manuals: 12, budget_usd_nanos: 0,
  initial_manual_ids: [manualChoices[0].manual_id],
}

// 内置 default 与 voice 预设 + 三个具名预设。
const presets = [
  {
    name: "default",
    use_when: "The default preset: every Thread that names no preset copies this snapshot.",
    settings: { ...defaults },
    thread_count: 5,
    builtin: true,
  },
  {
    name: "voice",
    use_when: "The built-in Voice Desk preset: the Voice Desk master Thread and spoken ingress STT run from this snapshot.",
    settings: { ...defaults, model: "gpt-5.4-mini", reasoning_effort: "none", audio_transcription_model: "qwen-audio-3.0-asr-flash" },
    thread_count: 2,
    builtin: true,
  },
  {
    name: "researcher",
    use_when: "需要读多份手册做跨源取证、且要最强推理时",
    settings: { ...defaults, model: "gpt-6-astra", reasoning_effort: "max", initial_manual_ids: [manualChoices[2].manual_id, manualChoices[1].manual_id, manualChoices[0].manual_id] },
    thread_count: 12,
  },
  {
    name: "engineer",
    use_when: "要改一个已有仓库、按它自己的 CI 交付时",
    settings: { ...defaults, model: "deepseek-flash", reasoning_effort: "max", budget_usd_nanos: 2_000_000_000, initial_manual_ids: [manualChoices[0].manual_id] },
    thread_count: 41,
  },
  {
    name: "explorer",
    use_when: "只要快速看一眼、不该占用手册预算时",
    settings: { ...defaults, model: "deepseek-flash", reasoning_effort: "max", max_loaded_manuals: 4, initial_manual_ids: [] },
    thread_count: 0,
  },
]

/// 走查页替 API 作答：列表、默认值、手册目录与模型目录都从这里来。
const fetch: typeof globalThis.fetch = async (input, init) => {
  const url = new URL(String(input))
  const path = url.pathname
  const method = (init?.method ?? "GET").toUpperCase()
  if (path.startsWith("/api/thread-presets")) {
    if (method === "DELETE") return new Response(JSON.stringify({ deleted: true }), { headers: { "Content-Type": "application/json" } })
    if (method === "PUT") {
      const current = decodeURIComponent(path.slice("/api/thread-presets/".length))
      const body = JSON.parse(String(init?.body ?? "{}"))
      return new Response(JSON.stringify({ name: body.name ?? current, use_when: body.use_when, settings: body.settings, thread_count: 1 }), { headers: { "Content-Type": "application/json" } })
    }
    return new Response(JSON.stringify(presets), { headers: { "Content-Type": "application/json" } })
  }
  const body = path === "/api/manual-summaries" ? { manuals: manualChoices }
    : url.searchParams.get("kind") === "image" ? { upstreams: [] }
    : url.searchParams.get("kind") === "sst" ? { upstreams: [] }
    : { upstreams: catalogs }
  return new Response(JSON.stringify(body), { headers: { "Content-Type": "application/json" } })
}

const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
createRoot(document.getElementById("root")!).render(<StrictMode>
  <QueryClientProvider client={queryClient}>
    <HashRouter>
      <CybionThreadProvider baseUrl="https://cybion.test" getToken={() => "token"} fetch={fetch} identity="e2e" language="zh" queryClient={queryClient}>
        <main className="mx-auto flex max-w-3xl flex-col gap-6 p-5">
          <ThreadPresets language="zh" sessionId="e2e" />
        </main>
      </CybionThreadProvider>
    </HashRouter>
  </QueryClientProvider>
</StrictMode>)
