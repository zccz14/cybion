import { useMemo, type ReactNode } from "react"
import { groupThreadHistory, groupThreadHistoryMinimal, liveThreadProcessKey, threadHistoryEntryContainsRecord, threadHistoryRecordKey, type HistoryRecord } from "../lib/thread-history"
import { MessageScrollerItem } from "../ui/message-scroller"
import { ThreadImageGroup } from "./thread-image-group"
import { ThreadProcessGroup } from "./thread-process-group"

const FOCUSED_RECORD_CLASS = "rounded-xl bg-primary/5 p-1.5 ring-2 ring-primary/70 ring-offset-2 ring-offset-background transition-colors"

export function ThreadHistory({ records, language, minimal, running, focusRecordId = null, renderRecord }: {
  records: readonly HistoryRecord[]
  language: "en" | "zh"
  minimal: boolean
  running: boolean
  focusRecordId?: number | null
  renderRecord: (record: HistoryRecord) => ReactNode
}) {
  const entries = useMemo(() => minimal ? groupThreadHistoryMinimal(records) : groupThreadHistory(records), [minimal, records])
  // While the Thread runs, only the newest process group keeps growing; every earlier group
  // keeps the span its own records prove.
  const liveKey = useMemo(() => running ? liveThreadProcessKey(entries) : null, [entries, running])
  // INVARIANT: a stable messageId per entry keeps the scroller able to anchor the viewport while
  // older pages are prepended.
  return entries.map((entry) => {
    const containsFocus = focusRecordId !== null && threadHistoryEntryContainsRecord(entry, focusRecordId)
    return <MessageScrollerItem key={entry.key} messageId={entry.key}>
      {entry.type === "process" && <ThreadProcessGroup language={language} count={entry.records.length} startedAt={entry.startedAt} finishedAt={entry.finishedAt} spendNanos={entry.spendNanos} running={entry.key === liveKey} defaultOpen={containsFocus}>
        {entry.records.map((record) => {
          const focused = focusRecordId !== null && record.id === focusRecordId
          return <div
            key={threadHistoryRecordKey(record)}
            data-history-record-id={record.id}
            data-record-focused={focused ? "true" : undefined}
            className={focused ? `min-w-0 ${FOCUSED_RECORD_CLASS}` : "min-w-0"}
          >
            {renderRecord(record)}
          </div>
        })}
      </ThreadProcessGroup>}
      {entry.type === "message" && (() => {
        const focused = focusRecordId !== null && entry.record.id === focusRecordId
        return <div
          data-history-record-id={entry.record.id}
          data-record-focused={focused ? "true" : undefined}
          className={focused ? `min-w-0 ${FOCUSED_RECORD_CLASS}` : "min-w-0"}
        >
          {renderRecord(entry.record)}
        </div>
      })()}
      {entry.type === "image-group" && <div
        data-history-record-id={containsFocus && focusRecordId !== null ? focusRecordId : undefined}
        data-record-focused={containsFocus ? "true" : undefined}
        className={containsFocus ? `min-w-0 ${FOCUSED_RECORD_CLASS}` : "min-w-0"}
      >
        <ThreadImageGroup language={language} images={entry.records} />
      </div>}
    </MessageScrollerItem>
  })
}
