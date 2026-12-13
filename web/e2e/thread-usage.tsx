import { StrictMode, useState } from "react"
import { createRoot } from "react-dom/client"
import { HashRouter } from "react-router-dom"
import { ThreadLink } from "../src/components/thread-status"
import { ThreadUsagePanel } from "@zccz14/cybion-components"
import { ThreadContextUsage } from "@zccz14/cybion-components/internal"
import { type ThreadUsage } from "@zccz14/cybion-components"
import { emptyThreadUsage } from "@zccz14/cybion-components/internal"
import { TooltipProvider } from "../src/components/ui/tooltip"
import "../src/styles.css"

const updated_at = Math.floor(Date.now() / 1000) - 90

const parentSelf: ThreadUsage = {
  input_tokens: 10_000_000,
  output_tokens: 234_567,
  total_tokens: 10_234_567,
  cached_tokens: 7_920_000,
  cache_hit_rate: 0.792,
  cost_usd_nanos: 8_123_400_000,
  cost_settled_requests: 12,
}

const parentSubtree: ThreadUsage = {
  input_tokens: 511_726_107,
  output_tokens: 8_758_031,
  total_tokens: 520_484_138,
  cached_tokens: 411_698_345,
  cache_hit_rate: 411_698_345 / 511_726_107,
  cost_usd_nanos: 428_594_600_000,
  cost_settled_requests: 95,
}

function Fixture() {
  const [language, setLanguage] = useState<"en" | "zh">("zh")
  const [usage, setUsage] = useState<ThreadUsage>({ input_tokens: 1000000, output_tokens: 234567, total_tokens: 1234567, cached_tokens: 750000, cache_hit_rate: 0.75, cost_usd_nanos: 12345678, cost_settled_requests: 3 })
  return <main className="p-4">
    <header className="mb-4 flex flex-wrap gap-3"><button onClick={() => setLanguage(language === "zh" ? "en" : "zh")}>Language</button><button onClick={() => document.documentElement.classList.toggle("dark")}>Theme</button><button onClick={() => setUsage({ ...usage, total_tokens: usage.total_tokens + 1000, input_tokens: usage.input_tokens + 1000, cache_hit_rate: usage.cached_tokens / (usage.input_tokens + 1000) })}>Poll update</button><button onClick={() => setUsage({ ...usage, cache_hit_rate: null })}>No cache data</button></header>
    <div className="flex flex-col gap-4 lg:flex-row">
      <nav aria-label="Threads" className="w-full rounded-lg border bg-sidebar/40 p-3 lg:w-64 lg:shrink-0">
        <ThreadLink thread={{ id: "measured", title: "长线程 · 累计用量", display_status: "running", updated_at, usage }} language={language} />
        <ThreadLink thread={{ id: "branch", title: "未来场理论", display_status: "running", updated_at, usage: parentSelf, subtree_usage: parentSubtree, branches: 5 }} language={language} />
        <ThreadLink thread={{ id: "empty", title: "New thread", display_status: "ready", updated_at, usage: emptyThreadUsage }} language={language} />
        <ThreadLink thread={{ id: "zero", title: "No cache hit", display_status: "completed", updated_at, usage: { ...emptyThreadUsage, input_tokens: 100, total_tokens: 100, cache_hit_rate: 0 } }} language={language} />
        <ThreadLink thread={{ id: "large", title: "Very large usage", display_status: "completed", updated_at, usage: { ...emptyThreadUsage, input_tokens: 1000000000000, total_tokens: 1000000000000, cached_tokens: 1000000000000, cache_hit_rate: 1 } }} language={language} />
      </nav>
      <div className="flex min-w-0 flex-1 flex-col gap-4">
        <section data-testid="leaf-panel" className="min-w-0 rounded-lg border bg-card"><ThreadUsagePanel usage={usage} language={language} /><div className="px-4 py-2"><ThreadContextUsage context={{ tokens: 411300, budget: 200000 }} language={language} /></div></section>
        <section data-testid="branch-panel" className="min-w-0 rounded-lg border bg-card"><div className="border-b px-4 py-2 text-sm font-semibold">未来场理论 <span className="ml-2 font-normal text-muted-foreground"><ThreadContextUsage context={{ tokens: 221600, budget: 400000 }} language={language} /></span></div><ThreadUsagePanel usage={parentSelf} subtreeUsage={parentSubtree} language={language} /></section>
      </div>
    </div>
  </main>
}
createRoot(document.getElementById("root")!).render(<StrictMode><TooltipProvider><HashRouter><Fixture /></HashRouter></TooltipProvider></StrictMode>)
