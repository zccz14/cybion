import { historyPayloadObject, screenshotImageSource, viewedImageSource } from "./history-payload"
import { isManualNotice } from "./thread-manual-loads"
import { generatedImageSource } from "./thread-response"

export type HistoryRecord = {
  id: number
  thread_id: string
  kind: "input" | "response_output" | "tool_output" | "checkpoint" | "activity"
  payload: unknown
  created_at: number
  // Set by the server for tool outputs the Worker call ledger records as screenshots.
  screenshot?: boolean
}

export type ThreadHistoryEntry =
  | { type: "message"; key: string; record: HistoryRecord }
  | { type: "process"; key: string; records: HistoryRecord[]; startedAt: number; finishedAt: number; spendNanos?: number }
  | { type: "image-group"; key: string; records: HistoryRecord[] }

export type ThreadImage = { source: string; kind: "generated" | "screenshot" | "viewed" }

// A record shows an image when it is a generated image carrying its base64
// result, a ledger-marked screenshot carrying PNG data, or a view_image output
// carrying its input_image part. Everything else stays ordinary protocol text.
export function threadImage(record: HistoryRecord): ThreadImage | null {
  const generated = generatedImageSource(record.payload)
  if (generated !== null) return { source: generated, kind: "generated" }
  const screenshot = record.screenshot === true ? screenshotImageSource(record.payload) : null
  if (screenshot !== null) return { source: screenshot, kind: "screenshot" }
  const viewed = viewedImageSource(record.payload)
  return viewed !== null ? { source: viewed, kind: "viewed" } : null
}

// A retry notice is the controller's own recovery bookkeeping too: the Thread scheduled
// another attempt instead of answering, so the record carries the time of that attempt and
// no turn output. Folding it into the process group keeps an automatic retry out of the
// conversation, where it would read as the turn's answer.
export function isRetryNotice(record: HistoryRecord) {
  if (record.kind !== "activity") return false
  return typeof historyPayloadObject(record.payload)?.next_retry_at === "number"
}

// A restart notice is the same kind of bookkeeping: the controller stopped while the request
// was open and closed it on the way back, so the turn produced nothing and this is not its
// answer. Records written since carry a type; the append-only history still holds earlier
// ones, which carry the single wording the controller ever used for it.
const RESTART_NOTICE_CONTENT = "Request interrupted by a Cybion restart"

export function isRestartNotice(record: HistoryRecord) {
  if (record.kind !== "activity") return false
  const payload = historyPayloadObject(record.payload)
  if (payload === null) return false
  return payload.type === "request_interrupted" || payload.content === RESTART_NOTICE_CONTENT
}

// The activity types the controller writes about the Thread's machinery rather than about what
// the turn produced: a host's injected context, a sharing grant or revoke, and a Stop, Continue
// or Compact request. Each one is a fact about the Thread, not something the conversation is
// supposed to answer with. The request tail is the frozen spend header the controller wrote for one
// inference, so it belongs to the group of records that inference produced.
const CONTROLLER_ACTIVITY_TYPES = new Set(["context", "thread_share", "thread_control", "late_worker_result", "request_tail", "audio_transcription", "reflex_feedback", "reflex_assignment", "children_continuation"])

// Every notice the controller writes about its own machinery: a Manual load or unload, a
// scheduled retry, a request it closed across a restart, injected context, a sharing change, a
// control request, and a Worker result it stored as activity because the call it answers had
// already settled or been superseded. None of them is something the turn produced, so all of
// them fold into the process group around them.
export function isControllerNotice(record: HistoryRecord) {
  if (record.kind !== "activity") return false
  if (isManualNotice(record) || isRetryNotice(record) || isRestartNotice(record)) return true
  const payload = historyPayloadObject(record.payload)
  if (payload === null) return false
  if (typeof payload.type === "string" && CONTROLLER_ACTIVITY_TYPES.has(payload.type)) return true
  // A Worker result stored as activity rather than as a tool output: the call it answers is no
  // longer the turn's, so its output is bookkeeping the process group can keep.
  return typeof payload.call_id === "string"
}

function isStandaloneRecord(record: HistoryRecord) {
  if (record.kind === "input") return true
  // Image records never join a process group, so a collapsed group cannot hide one — not even
  // when a superseded Worker result carries the image as bookkeeping.
  if (threadImage(record) !== null) return true
  // Every other activity is a status the turn itself produced; only the controller's own
  // notices are bookkeeping, so they belong to the process around them and stay folded with
  // the request that carried them.
  if (record.kind === "activity") return !isControllerNotice(record)
  // A checkpoint is a compression boundary, not process: it stays in the conversation like a
  // reply, ends the group before it, and starts none.
  if (record.kind === "checkpoint") return true
  const payload = record.payload
  return record.kind === "response_output" && payload !== null && typeof payload === "object"
    && "type" in payload && payload.type === "message"
}

export function threadHistoryRecordKey(record: HistoryRecord) {
  const payload = record.payload
  // INVARIANT: Responses item IDs survive the preview-to-history handoff; synthetic row IDs do not.
  if (record.kind === "response_output" && payload !== null && typeof payload === "object"
    && "id" in payload && typeof payload.id === "string") return `${record.thread_id}:output:${payload.id}`
  return `${record.thread_id}:record:${record.id}:${record.created_at}`
}

// INVARIANT: a Worker call is answered by a tool output that repeats its call_id,
// and history is append-only, so the calls still owed an answer are the ones the
// device is working on right now. A Thread settles only the newest turn's calls, so
// an input boundary drops any call an earlier turn left unanswered.
export function inFlightCallIds(records: readonly { kind: string; payload: unknown }[]): ReadonlySet<string> {
  const inFlight = new Set<string>()
  for (const record of records) {
    if (record.kind === "input") inFlight.clear()
    const callId = historyPayloadObject(record.payload)?.call_id
    if (typeof callId !== "string") continue
    if (record.kind === "response_output") inFlight.add(callId)
    if (record.kind === "tool_output") inFlight.delete(callId)
  }
  return inFlight
}

export function recordInFlight(record: { kind: string; payload: unknown }, inFlight: ReadonlySet<string>) {
  const callId = historyPayloadObject(record.payload)?.call_id
  return record.kind === "response_output" && typeof callId === "string" && inFlight.has(callId)
}

export type ThreadHistoryWindow = {
  records: HistoryRecord[]
  hasOlder: boolean
  /** Record id this older page was fetched strictly before (`?before=<id>`). */
  beforeId?: number
}

// INVARIANT: a Thread's transcript must be one contiguous suffix of its append-only history.
// Host-managed older pages can outlive a garbage-collected live tail window; walking back
// from the live window's oldest record drops any stale/disjoint pages instead of stitching
// them across a missing middle gap.
export function contiguousOlderPages(
  pages: readonly ThreadHistoryWindow[],
  window: ThreadHistoryWindow | undefined,
): ThreadHistoryWindow[] {
  if (!window) return []
  let cursor = oldestRecordId(window.records)
  const accepted: ThreadHistoryWindow[] = []
  for (let index = pages.length - 1; index >= 0; index -= 1) {
    const page = pages[index]
    if (cursor === null) break
    if (page.beforeId !== undefined && page.beforeId !== cursor) break
    if (page.records.length > 0 && newestRecordId(page.records) >= cursor) break
    accepted.push(page)
    if (page.records.length > 0) cursor = oldestRecordId(page.records)
  }
  accepted.reverse()
  return accepted
}

// INVARIANT: olderPages stays ordered oldest first, so flattening only the pages contiguous
// with the live window keeps every loaded record in ascending order with no silent gaps.
export function loadedThreadRecords(pages: readonly ThreadHistoryWindow[], window: ThreadHistoryWindow | undefined) {
  if (!window) return []
  return [...contiguousOlderPages(pages, window).flatMap((page) => page.records), ...window.records]
}

// Prepend a page fetched with `?before=<before>` onto the live window only while `before`
// still matches the window's oldest record, preventing both gaps and duplicate records when
// concurrent loads or cache reloads settle out of order.
export function prependHistoryPage(
  current: ThreadHistoryWindow | undefined,
  before: number,
  page: ThreadHistoryWindow,
): ThreadHistoryWindow | undefined {
  if (!current) return current
  if (oldestRecordId(current.records) !== before) return current
  const earlier = page.records.filter((record) => record.id < before)
  return {
    records: [...earlier, ...current.records],
    hasOlder: page.hasOlder,
  }
}

export function newestRecordId(records: readonly HistoryRecord[]) {
  return records.reduce((newest, record) => Math.max(newest, record.id), 0)
}

// INVARIANT: loaded records stay ordered by record id, so the first record is the cursor for
// the page just before this window.
export function oldestRecordId(records: readonly HistoryRecord[]) {
  return records.length > 0 ? records[0].id : null
}

// INVARIANT: thread history is append-only, so incremental polling can ask the server for
// records newer than the newest loaded one instead of reloading the whole thread. The first
// load asks for the tail window that starts at the most recent user input. Reading the latest
// cached window again after the network round trip ensures a concurrent load-earlier prepend
// is never overwritten by an in-flight poll.
export async function pollThreadHistory(
  previous: ThreadHistoryWindow | undefined | (() => ThreadHistoryWindow | undefined),
  loadWindow: () => Promise<ThreadHistoryWindow>,
  fetchAfter: (after: number) => Promise<HistoryRecord[]>,
): Promise<ThreadHistoryWindow> {
  const read = () => (typeof previous === "function" ? previous() : previous)
  const start = read()
  if (!start) return loadWindow()
  const fresh = await fetchAfter(newestRecordId(start.records))
  const latest = (typeof previous === "function" ? read() : undefined) ?? start
  const newest = newestRecordId(latest.records)
  const unseen = fresh.filter((record) => record.id > newest)
  if (unseen.length === 0) return latest
  return { ...latest, records: [...latest.records, ...unseen] }
}

export function groupThreadHistory(records: readonly HistoryRecord[]): ThreadHistoryEntry[] {
  const entries: ThreadHistoryEntry[] = []
  for (const record of records) {
    const key = threadHistoryRecordKey(record)
    if (isStandaloneRecord(record)) {
      entries.push({ type: "message", key, record })
      continue
    }
    const previous = entries.at(-1)
    if (previous?.type === "process") {
      previous.records.push(record)
      previous.startedAt = Math.min(previous.startedAt, record.created_at)
      previous.finishedAt = Math.max(previous.finishedAt, record.created_at)
      continue
    }
    entries.push({ type: "process", key: `process:${key}`, records: [record], startedAt: record.created_at, finishedAt: record.created_at })
  }
  return attachThreadProcessSpend(entries)
}

// Minimal mode keeps one tail candidate per turn: the last activity or message record.
// Earlier activities, earlier replies, tool turns, and checkpoints all fold around it: a
// checkpoint keeps its own card only where the turn shows it, so minimal mode still folds it.
// A controller notice is never a candidate: it reports bookkeeping, not the turn's outcome.
function threadHistoryTailCandidate(record: HistoryRecord) {
  if (record.kind === "activity") return !isControllerNotice(record)
  return record.kind === "response_output"
    && record.payload !== null && typeof record.payload === "object"
    && "type" in record.payload && record.payload.type === "message"
}

// INVARIANT: a turn is the span from an input record to the next input; only its tail
// candidate stays visible, so every emitted entry still keys off a stable record key. The
// turn's images collect into one image group shown with that tail candidate, so minimal
// mode still never folds image content away.
export function groupThreadHistoryMinimal(records: readonly HistoryRecord[]): ThreadHistoryEntry[] {
  const entries: ThreadHistoryEntry[] = []
  let segment: HistoryRecord[] = []
  const flush = () => {
    let winner = -1
    for (let index = segment.length - 1; index >= 0; index -= 1) {
      if (threadHistoryTailCandidate(segment[index])) { winner = index; break }
    }
    const images = segment.filter((record, index) => index !== winner && threadImage(record) !== null)
    const flushImages = () => {
      if (images.length === 0) return
      entries.push({ type: "image-group", key: `images:${threadHistoryRecordKey(images[0])}`, records: images })
    }
    segment.forEach((record, index) => {
      if (index !== winner && threadImage(record) !== null) return
      if (record.kind === "input" || index === winner) {
        entries.push({ type: "message", key: threadHistoryRecordKey(record), record })
        if (index === winner) flushImages()
        return
      }
      const previous = entries.at(-1)
      if (previous?.type === "process") {
        previous.records.push(record)
        previous.startedAt = Math.min(previous.startedAt, record.created_at)
        previous.finishedAt = Math.max(previous.finishedAt, record.created_at)
        return
      }
      const key = threadHistoryRecordKey(record)
      entries.push({ type: "process", key: `process:${key}`, records: [record], startedAt: record.created_at, finishedAt: record.created_at })
    })
    if (winner < 0) flushImages()
    segment = []
  }
  for (const record of records) {
    if (record.kind === "input") flush()
    segment.push(record)
  }
  flush()
  return attachThreadProcessSpend(entries)
}

// A Thread that is still running keeps writing into its newest process group, so that group is
// measured against the clock. A message — the user's input or an assistant reply — ends the
// group before it, so the newest one is live only while nothing but image groups follow it.
export function liveThreadProcessKey(entries: readonly ThreadHistoryEntry[]): string | null {
  for (let index = entries.length - 1; index >= 0; index -= 1) {
    const entry = entries[index]
    if (entry.type === "process") return entry.key
    if (entry.type === "message") return null
  }
  return null
}

// The clock is the browser's while `created_at` is the server's, so the clock never shortens the
// span the group's own records already prove: a client running behind cannot rewind the counter.
// What a group cost. Every inference request freezes the Thread's cumulative settled amount on
// its `request_tail` record, so a group's own share is the difference between the last amount it
// reached and the one the Thread had already reached before the group started. Records written
// before the spend line existed carry no `spend` field: such a group shows nothing rather than
// `$0.00`, because a call nobody priced is not a free call.
function threadRecordSpendNanos(record: HistoryRecord): number | null {
  const payload = historyPayloadObject(record.payload)
  if (payload?.type !== "request_tail") return null
  const spend = payload.spend
  if (spend === null || typeof spend !== "object" || !("cost_usd_nanos" in spend)) return null
  const nanos = spend.cost_usd_nanos
  return typeof nanos === "number" && Number.isFinite(nanos) ? nanos : null
}

// Attaches `spendNanos` to every process group, walking the whole loaded conversation so a group
// can subtract what the Thread had already spent before it began.
export function attachThreadProcessSpend(entries: ThreadHistoryEntry[]): ThreadHistoryEntry[] {
  let reached: number | null = null
  for (const entry of entries) {
    const records = entry.type === "message" ? [entry.record] : entry.records
    const before = reached
    let first: number | null = null
    let last: number | null = null
    for (const record of records) {
      const nanos = threadRecordSpendNanos(record)
      if (nanos === null) continue
      if (first === null) first = nanos
      last = nanos
      reached = nanos
    }
    if (entry.type !== "process" || last === null) continue
    entry.spendNanos = Math.max(0, last - (before ?? first ?? last))
  }
  return entries
}

// Locale-neutral on purpose: `$` is the settled amount's own unit, not a word to translate.
export function formatThreadProcessSpend(nanos: number) {
  const dollars = nanos / 1_000_000_000
  return dollars > 0 && dollars < 0.01 ? "<$0.01" : `$${dollars.toFixed(2)}`
}

export function threadProcessDuration(startedAt: number, finishedAt: number, now: number) {
  return Math.max(finishedAt, now) - startedAt
}

export function formatThreadProcessDuration(durationSeconds: number, language: "en" | "zh") {
  const total = Math.max(0, Math.floor(durationSeconds))
  const hours = String(Math.floor(total / 3600)).padStart(2, "0")
  const minutes = String(Math.floor(total / 60) % 60).padStart(2, "0")
  const seconds = String(total % 60).padStart(2, "0")
  return language === "zh"
    ? `运行了 ${hours} 小时 ${minutes} 分钟 ${seconds} 秒`
    : `Ran for ${hours}h ${minutes}m ${seconds}s`
}

export function threadHistoryEntryContainsRecord(entry: ThreadHistoryEntry, recordId: number): boolean {
  if (entry.type === "message") return entry.record.id === recordId
  return entry.records.some((record) => record.id === recordId)
}

export function findThreadHistoryEntryKey(
  records: readonly HistoryRecord[],
  minimal: boolean,
  recordId: number,
): string | null {
  const entries = minimal ? groupThreadHistoryMinimal(records) : groupThreadHistory(records)
  return entries.find((entry) => threadHistoryEntryContainsRecord(entry, recordId))?.key ?? null
}
