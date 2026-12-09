import { StrictMode, useState } from "react"
import { createRoot } from "react-dom/client"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { CybionThreadProvider, ThreadSettingsPopover, type ThreadSettings } from "@zccz14/cybion-components"
import { type ModelCatalog } from "@zccz14/cybion-components/internal"
import { Button } from "../src/components/ui/button"
import "../src/styles.css"

const catalogs: ModelCatalog[] = [
  { name: "DeepSeek", models: ["deepseek-flash", "gpt-6-astra"], error: null },
  { name: "OpenAI-LB", models: ["meta-llama/Llama-3.1-8B-Instruct"], error: "Could not load models" },
]

// Image and speech-to-text catalogs come from the same endpoint, narrowed by
// `?kind=`; the control asks for all three itself.
const audioCatalogs: ModelCatalog[] = [
  { name: "DeepSeek", models: ["whisper-1"], error: null },
  { name: "OpenAI-LB", models: ["gpt-4o-transcribe"], error: null },
]

const imageCatalogs: ModelCatalog[] = [
  { name: "DeepSeek", models: ["gpt-image-2"], error: null },
  { name: "OpenAI-LB", models: ["gpt-image-2-mini"], error: null },
]

const manualChoices = [
  { manual_id: "11111111-1111-4111-8111-111111111111", name: "必读手册" },
  { manual_id: "22222222-2222-4222-8222-222222222222", name: "Codex 指南" },
  { manual_id: "33333333-3333-4333-8333-333333333333", name: "前端开发指南" },
]

const fetch: typeof globalThis.fetch = async (input) => {
  const url = new URL(String(input))
  const path = url.pathname + url.search
  const body = path === "/api/manual-summaries" ? { manuals: manualChoices }
    : path.endsWith("kind=image") ? { upstreams: imageCatalogs }
    : path.endsWith("kind=sst") ? { upstreams: audioCatalogs }
    : { upstreams: catalogs }
  return new Response(JSON.stringify(body), { headers: { "Content-Type": "application/json" } })
}

function Fixture() {
  const [language, setLanguage] = useState<"zh" | "en">("zh")
  // Concrete ThreadSettings — the exact shape every preset and Thread holds.
  const [value, setValue] = useState<ThreadSettings>({
    model: "deepseek-flash", reasoning_effort: "medium", service_tier_fast: false,
    context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "gpt-image-2",
    audio_transcription_model: "whisper-1", search_model: "deepseek-search",
    max_loaded_manuals: 12, initial_manual_ids: [manualChoices[0].manual_id], budget_usd_nanos: 0,
  })
  return <main className="flex min-h-svh flex-col gap-6 p-5">
    <header className="flex items-center gap-3">
      <h1 className="mr-auto text-sm font-semibold">Cybion · Thread settings</h1>
      <button onClick={() => setLanguage(language === "zh" ? "en" : "zh")}>Language</button>
      <button onClick={() => document.documentElement.classList.toggle("dark")}>Theme</button>
    </header>
    <div className="flex flex-wrap gap-2 text-xs text-muted-foreground">
      <span data-testid="selection">{value.model}</span>
      <span data-testid="effort">{value.reasoning_effort}</span>
      <span data-testid="fast">{String(value.service_tier_fast)}</span>
      <span data-testid="budget">{String(value.context_budget_tokens)}</span>
      <span data-testid="usd-budget">{String(value.budget_usd_nanos)}</span>
      <span data-testid="minimal">{String(value.minimal_mode)}</span>
      <span data-testid="image-model">{String(value.image_generation_model)}</span>
      <span data-testid="audio-model">{String(value.audio_transcription_model)}</span>
      <span data-testid="search-model">{String(value.search_model)}</span>
      <span data-testid="loaded-cap">{String(value.max_loaded_manuals)}</span>
      <span data-testid="initial-manuals">{JSON.stringify(value.initial_manual_ids)}</span>
    </div>
    <div className="mt-auto flex items-center justify-between gap-3 border-t pt-4">
      <ThreadSettingsPopover value={value} onChange={setValue} language={language} />
      <Button>发送</Button>
    </div>
  </main>
}

const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
createRoot(document.getElementById("root")!).render(<StrictMode>
  <QueryClientProvider client={queryClient}>
    <CybionThreadProvider baseUrl="https://cybion.test" getToken={() => "token"} fetch={fetch} identity="e2e" language="zh" queryClient={queryClient}>
      <Fixture />
    </CybionThreadProvider>
  </QueryClientProvider>
</StrictMode>)
