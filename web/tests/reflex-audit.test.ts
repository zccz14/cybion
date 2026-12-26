import assert from "node:assert/strict"
import test from "node:test"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { MemoryRouter } from "react-router-dom"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { createTestServer } from "./vite-server.ts"

test("reflex audit recent firings link to both conversation record location and raw archive record", async () => {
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
      pack_source: "builtin",
      rules: [],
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
          reflex_id: "consecutive-tool-failures-reassess",
          hint_id: "h-99",
          status: "delivered",
          based_on_seq: 12,
          current_seq: 12,
        },
      ],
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
    }
  } finally {
    client.clear()
    await server.close()
  }
})
