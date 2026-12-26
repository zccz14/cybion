import assert from "node:assert/strict"
import test from "node:test"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { MemoryRouter } from "react-router-dom"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { createTestServer } from "./vite-server.ts"
import { formattedTime } from "@zccz14/cybion-components/logic"

test("history table renders database fields and server pagination without transforming protocol payloads", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { HistoryTable } = await server.ssrLoadModule("/src/components/history-table.tsx")
    client.setQueryData(["history-table", "page=2"], {
      items: [{ id: 580, thread_id: "thread-raw-id", thread_title: "History inspection", kind: "response_output", payload: "not JSON: persisted text", created_at: 1789373448, payload_truncated: true }],
      total: 21, page: 2, page_size: 20, sort: "id", direction: "desc",
    })
    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/history?page=2&visible=0&sort=content"] },
          createElement(HistoryTable, { language, request: () => { throw new Error("Rows must use the page response; details load only when expanded") } }),
        ),
      ))
      assert.match(html, /aria-label="history_records"/)
      for (const column of ["id", "thread_id", "kind", "payload", "created_at"]) {
        assert.ok(html.includes(`<span class="font-mono">${column}</span>`), column)
      }
      assert.match(html, /aria-sort="descending"/)
      assert.match(html, />580<\/code>/)
      for (const column of ["request_input_id", "role", "content", "visible"]) {
        assert.ok(!html.includes(`<span class="font-mono">${column}</span>`), column)
      }
      assert.match(html, /not JSON: persisted text/)
      assert.ok(!html.includes("1789373448"))
      assert.ok(html.includes(formattedTime(language, 1789373448)))
      assert.match(html, /<time[^>]*>[^<]*\d{1,2}:\d{2}:48[^<]*<\/time>/)
      assert.match(html, /History inspection/)
      assert.ok(html.indexOf(">History inspection</span>") < html.indexOf(">thread-raw-id</code>"))
      assert.match(html, /aria-expanded="false"/)
      assert.ok(html.includes(language === "en" ? "21–21 of 21 rows" : "第 21–21 条，共 21 条"))
      assert.match(html, /href="\/threads\/thread-raw-id\?record=580"/)
      assert.ok(html.includes(language === "en" ? "Open thread: History inspection" : "打开线程: History inspection"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})

test("history table auto-expands when /archive?id=<id> matches a single record", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { HistoryTable } = await server.ssrLoadModule("/src/components/history-table.tsx")
    client.setQueryData(["history-table", "id=580"], {
      items: [{ id: 580, thread_id: "thread-raw-id", thread_title: "Reflex thread", kind: "activity", payload: '{"type":"reflex_feedback"}', created_at: 1789373448, payload_truncated: false }],
      total: 1, page: 1, page_size: 20, sort: "id", direction: "desc",
    })
    client.setQueryData(["history-table-record", 580], {
      id: 580, thread_id: "thread-raw-id", kind: "activity", payload: '{"type":"reflex_feedback","reflex_id":"github-403-use-gh"}', created_at: 1789373448,
    })
    const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
      createElement(MemoryRouter, { initialEntries: ["/archive?id=580"] },
        createElement(HistoryTable, { language: "zh", request: () => { throw new Error("cached in test") } }),
      ),
    ))
    assert.match(html, /aria-expanded="true"/)
    assert.match(html, /id="history-detail-580"/)
    assert.ok(html.includes("github-403-use-gh"))
    assert.match(html, /href="\/threads\/thread-raw-id\?record=580"/)
  } finally {
    client.clear()
    await server.close()
  }
})
