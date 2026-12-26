import { describe, expect, it, vi } from "vitest"

vi.mock("@zccz14/ux", () => ({ Markdown: ({ content }: { content: string }) => content }))
import { renderToStaticMarkup } from "react-dom/server"

import { CybionThreadProvider } from "../src/provider"
import { HistoryMessage } from "../src/components/history-message"
import { ThreadHistory } from "../src/components/thread-history"
import { findThreadHistoryEntryKey, type HistoryRecord } from "../src/lib/thread-history"
import { MessageScrollerProvider } from "../src/ui/message-scroller"

const sampleRecords: HistoryRecord[] = [
  { id: 10, thread_id: "t1", kind: "input", payload: { role: "user", content: "hi" }, created_at: 100 },
  {
    id: 11,
    thread_id: "t1",
    kind: "activity",
    payload: {
      type: "reflex_feedback",
      hint_id: "h-1",
      reflex_id: "github-403-use-gh",
      status: "delivered",
      based_on_seq: 4,
      current_seq: 5,
      prompt: "Switch to authenticated gh api.",
    },
    created_at: 101,
  },
  { id: 12, thread_id: "t1", kind: "response_output", payload: { type: "message", content: [{ type: "output_text", text: "done" }] }, created_at: 102 },
]

describe("reflex record focusing and rendering", () => {
  it("finds the process entry key containing a reflex_feedback record in both modes", () => {
    const normalKey = findThreadHistoryEntryKey(sampleRecords, false, 11)
    const minimalKey = findThreadHistoryEntryKey(sampleRecords, true, 11)
    expect(normalKey).toBe("process:t1:record:11:101")
    expect(minimalKey).toBe("process:t1:record:11:101")
    expect(findThreadHistoryEntryKey(sampleRecords, false, 999)).toBeNull()
  })

  it("auto-expands the containing process group and marks the targeted record focused", () => {
    const html = renderToStaticMarkup(
      <CybionThreadProvider baseUrl="https://cybion.example" getToken={() => "jwt"} identity="u1" language="zh">
        <MessageScrollerProvider>
          <ThreadHistory
            records={sampleRecords}
            language="zh"
            minimal={false}
            running={false}
            focusRecordId={11}
            renderRecord={(record) => <HistoryMessage language="zh" record={record} inFlight={false} />}
          />
        </MessageScrollerProvider>
      </CybionThreadProvider>,
    )
    expect(html).toMatch(/<details[^>]*\sopen=""[^>]*data-slot="thread-process-group"/)
    expect(html).toContain('data-history-record-id="11"')
    expect(html).toContain('data-record-focused="true"')
    expect(html).toContain('data-slot="reflex-feedback-message"')
    expect(html).toContain("github-403-use-gh")
    expect(html).toContain("Switch to authenticated gh api.")
    expect(html).toContain("seq 4 → 5")
    expect(html).toContain("#11")
  })
})
