import { StrictMode, useState } from "react"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { createRoot } from "react-dom/client"
import { HashRouter } from "react-router-dom"
import { ThreadBranch } from "../src/components/thread-branch"
import "../src/styles.css"

const now = Math.floor(Date.now() / 1000)

function makeNode(index: number, overrides: Partial<{
  thread_id: string
  title: string
  status: "idle" | "running" | "failed"
  display_status: "ready" | "running" | "compacting" | "completed" | "failed" | "stopped" | "blocked"
  blocked: boolean
  budget_usd: number | null
  subtree_spent_usd: number
  updated_at: number
}> = {}) {
  return {
    thread_id: overrides.thread_id ?? `child-${index}`,
    title: overrides.title ?? `Kunlun Phase ${index}: 子线程任务与链路验证`,
    depth: 1,
    status: overrides.status ?? "idle",
    display_status: overrides.display_status ?? "completed",
    blocked: overrides.blocked ?? false,
    budget_usd: overrides.budget_usd !== undefined ? overrides.budget_usd : 6,
    subtree_spent_usd: overrides.subtree_spent_usd ?? Number((1.05 + index * 0.17).toFixed(2)),
    children: 0,
    usage: {
      input_tokens: 2_800_000,
      output_tokens: 400_000,
      total_tokens: 3_200_000,
      cached_tokens: 2_600_000,
      cache_hit_rate: 0.928,
      cost_usd_nanos: 2_150_000_000,
      cost_settled_requests: 12,
    },
    model: "gemini-4-neon",
    reasoning_effort: "high",
    updated_at: overrides.updated_at ?? now - index * 3600,
  }
}

// Intentionally place running / compacting / blocked rows deep in the response
// array so the UI proves it sorts them to the top before slicing.
const manyNodes = [
  makeNode(1, { title: "实现自主研究全链路端点、候选 OOS 盲测与多轮研究循环状态机" }),
  makeNode(2, { title: "升级 kunlun-sim eval-ipc 直接支持真实 HFTBT004 磁带与录制 JSONL" }),
  makeNode(3, { title: "接入 Cloudflare Containers 云沙盒 KunlunSandboxDO 与沙盒优先调度" }),
  makeNode(4, { title: "修复控制面 Cybion/eXe 协议与 E2E Worker 契约对齐" }),
  makeNode(5, { title: "等待确认线上回滚窗口与账号密钥", status: "idle", display_status: "blocked", blocked: true, updated_at: now - 5400 }),
  makeNode(6, { title: "实现 kunlun-live 真实控制面 HTTP 心跳与 Fail-Closed 循环" }),
  makeNode(7, { title: "Kunlun A-Labs Upgrade B: Tombstone Registry & Recorders" }),
  makeNode(8, { title: "实时回归压测：撮合内核零分配路径", status: "running", display_status: "running", updated_at: now - 120 }),
  makeNode(9, { title: "Kunlun A-Labs Upgrade A: 4-Tier Param Governance" }),
  makeNode(10, { title: "压缩长对话上下文以便继续审计", status: "running", display_status: "compacting", updated_at: now - 300 }),
  makeNode(11, { title: "Kunlun Phase 3B: OKX Venue & HIT Signal Bridge" }),
  makeNode(12, { title: "等待补充交易所 API 权限配置", status: "idle", display_status: "blocked", blocked: true, updated_at: now - 7200 }),
  makeNode(13, { title: "Kunlun Phase 3A: Binance Venue Kernel" }),
  makeNode(14, { title: "Kunlun Control Plane (Workers + D1 + R2)" }),
  makeNode(15, { title: "Kunlun Rust Core & Singleton Simulator", status: "failed", display_status: "failed", blocked: true }),
]

const shortNodes = [
  makeNode(101, { title: "已完成：检查构建脚本" }),
  makeNode(102, { title: "运行中：拉取最新日志", status: "running", display_status: "running", updated_at: now - 60 }),
]

const views: Record<string, { pool: { thread_id: string; budget_usd: number | null; subtree_spent_usd: number; allotted_usd: number; remaining_usd: number | null }; nodes: typeof manyNodes; truncated: boolean }> = {
  many: {
    pool: { thread_id: "many", budget_usd: null, subtree_spent_usd: 50.47, allotted_usd: 0, remaining_usd: null },
    nodes: manyNodes,
    truncated: false,
  },
  short: {
    pool: { thread_id: "short", budget_usd: 20, subtree_spent_usd: 3.4, allotted_usd: 12, remaining_usd: 4.6 },
    nodes: shortNodes,
    truncated: false,
  },
}

const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })

function Fixture() {
  const [language, setLanguage] = useState<"zh" | "en">("zh")
  const [dataset, setDataset] = useState<"many" | "short">("many")
  return <QueryClientProvider client={queryClient}>
    <main className="flex min-h-screen flex-col justify-end bg-background p-4 text-foreground">
      <header className="mb-4 flex flex-wrap items-center gap-3 border-b pb-3 text-sm">
        <h1 className="mr-auto font-semibold">Cybion · Thread branch</h1>
        <button onClick={() => setLanguage(language === "zh" ? "en" : "zh")}>Language</button>
        <button onClick={() => document.documentElement.classList.toggle("dark")}>Theme</button>
        <button onClick={() => setDataset(dataset === "many" ? "short" : "many")}>Dataset</button>
      </header>
      <section className="mx-auto w-full max-w-4xl">
        <ThreadBranch
          threadId={dataset}
          active
          language={language}
          request={async (path) => {
            const id = path.includes("/short/") ? "short" : "many"
            return views[id] as never
          }}
        />
      </section>
    </main>
  </QueryClientProvider>
}

createRoot(document.getElementById("root")!).render(<StrictMode><HashRouter><Fixture /></HashRouter></StrictMode>)
