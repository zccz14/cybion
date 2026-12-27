import assert from "node:assert/strict"
import test from "node:test"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { MemoryRouter } from "react-router-dom"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { createTestServer } from "./vite-server.ts"

test("reflex audit renders evolution lifecycle, pain points, and dual jump links", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    client.setQueryData(["reflex-audit", "sess-1", "30d"], {
      enabled: true,
      shadow_rate: 0.2,
      window: "30d",
      generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1",
      pack_hash: "abc",
      pack_source: "evolved",
      rules: [
        {
          id: "learned-pnpm-path",
          description: "Prepend homebrew bin for pnpm",
          prompt: "Prepend /opt/homebrew/bin before running pnpm.",
          max_lag: 4,
          refractory_events: 8,
          max_fires_per_session: 1,
          origin: "learned",
          stage: "candidate",
          shadow_rate: 0.5,
        },
      ],
      audit: {
        pack_id: "cybion-builtin-reflexes-v1",
        pack_hash: "abc",
        tapes_analyzed: 1,
        total_delivered: 1,
        total_shadow_withheld: 0,
        total_dropped_stale: 0,
        treatment_repeat_rate: 0,
        shadow_repeat_rate: null,
        repeat_rate_reduction: null,
        estimated_prevented_repeats: 0,
        receipts: { break_out: 1, ignored: 0, backfire: 0, inconclusive: 0 },
        rules: [],
      },
      recent_events: [
        {
          record_id: 908777,
          thread_id: "th-reflex-1",
          thread_title: "Deploy check",
          created_at: 1789373448,
          reflex_id: "learned-pnpm-path",
          hint_id: "h-99",
          status: "delivered",
          based_on_seq: 12,
          current_seq: 12,
        },
      ],
      evolution: {
        auto_train_enabled: true,
        last_run_at: 1789373400,
        last_consolidate_at: 1789373400,
        active_rules: 5,
        candidate_rules: 1,
        pruned_rules: 1,
        learned_rules: 1,
        uncovered_pain_points: [
          {
            cluster_id: "c_1234",
            tool: "bash",
            exit_code: 127,
            normalized_error: "zsh:#: command not found: pnpm",
            affected_tapes: 3,
            uncovered_repeats: 4,
          },
        ],
        recent_evolution: [
          {
            timestamp: 1789373400,
            kind: "learned_candidate",
            rule_id: "learned-pnpm-path",
            summary: "offline replay passed (hit=3/3, fp=0/4) -> candidate (50% shadow)",
          },
        ],
      },
    })
    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex"] },
          createElement(ReflexAudit, { language, sessionId: "sess-1", request: () => { throw new Error("cached") } }),
        ),
      ))
      assert.match(html, /href="\/threads\/th-reflex-1\?record=908777"/)
      assert.match(html, /href="\/archive\?id=908777"/)
      assert.ok(html.includes("#908777"))
      assert.ok(html.includes("learned-pnpm-path"))
      assert.ok(html.includes("zsh:#: command not found: pnpm"))
      assert.ok(html.includes("shadow 50%"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})
