import assert from "node:assert/strict"
import { it as test } from "vitest"
import { contiguousOlderPages, formatThreadProcessDuration, groupThreadHistory, groupThreadHistoryMinimal, inFlightCallIds, isControllerNotice, isRestartNotice, isRetryNotice, liveThreadProcessKey, loadedThreadRecords, newestRecordId, oldestRecordId, pollThreadHistory, prependHistoryPage, recordInFlight, threadHistoryRecordKey, threadProcessDuration, type HistoryRecord, type ThreadHistoryWindow } from "../src/lib/thread-history"
import { pendingResponseRecords, type ThreadResponseView } from "../src/lib/thread-response"

function record(id: number, kind: HistoryRecord["kind"], payload: unknown = null, created_at = id, screenshot = false): HistoryRecord {
  return { id, thread_id: "thread-a", kind, payload, created_at, ...(screenshot ? { screenshot: true } : {}) }
}

function shape(entries: ReturnType<typeof groupThreadHistory>) {
  return entries.map((entry) => entry.type === "message" ? entry.record.id : entry.records.map((item) => item.id))
}

test("a Worker call stays in flight until its own output record lands", () => {
  const call = (id: number, callId: string) => record(id, "response_output", { type: "function_call", call_id: callId })
  const history = [record(1, "input"), call(2, "call-a"), record(3, "tool_output", { type: "function_call_output", call_id: "call-a" }), call(4, "call-b"), record(5, "response_output", { type: "message" })]
  assert.deepEqual([...inFlightCallIds(history)], ["call-b"])
  assert.equal(recordInFlight(history[3], inFlightCallIds(history)), true)
  assert.equal(recordInFlight(history[1], inFlightCallIds(history)), false)
  // Records outside the call/output pairing never claim a call is running.
  const settled = [record(1, "input"), call(2, "call-c"), record(3, "tool_output", { type: "function_call_output", call_id: "call-c" })]
  assert.deepEqual([...inFlightCallIds([...settled, record(4, "activity", { role: "system", content: "failed" })])], [])
  assert.equal(recordInFlight(settled[1], inFlightCallIds(settled)), false)
  // A stopped turn leaves its call unanswered; the next input ends it, because a
  // Thread settles only the newest turn's calls.
  const stopped = [record(1, "input"), call(2, "call-stopped"), record(3, "input"), call(4, "call-next")]
  assert.deepEqual([...inFlightCallIds(stopped)], ["call-next"])
  assert.deepEqual([...inFlightCallIds(stopped.slice(0, 2))], ["call-stopped"])
})

test("empty histories and histories containing only standalone messages do not create process groups", () => {
  assert.deepEqual(groupThreadHistory([]), [])
  const records = [
    record(1, "input", { role: "user", content: "Hello" }),
    record(2, "response_output", { type: "message", role: "assistant", content: [] }),
    record(3, "activity", { role: "system", content: "Request failed: error" }),
    record(4, "checkpoint", { role: "developer", content: "Checkpoint" }),
  ]
  const entries = groupThreadHistory(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["message", "message", "message", "message"])
  entries.forEach((entry, index) => {
    assert.equal(entry.type, "message")
    if (entry.type === "message") assert.equal(entry.record, records[index])
  })
})

test("all other record types form adjacent groups, including singletons at both ends", () => {
  const records = [
    record(1, "input"),
    record(2, "response_output", { type: "reasoning" }),
    record(3, "response_output", { type: "function_call" }),
    record(4, "tool_output", { type: "function_call_output" }),
    record(5, "response_output", { type: "web_search_call" }),
    record(6, "response_output", { type: "image_generation_call", result: "image" }),
    record(7, "response_output", { type: "future_protocol_type" }),
    record(8, "activity"),
    record(9, "tool_output"),
    record(10, "response_output", { type: "message" }),
    record(11, "response_output", { type: "reasoning" }),
  ]
  const entries = groupThreadHistory(records)
  // The image_generation_call record stays standalone: image content never joins a process group.
  assert.deepEqual(entries.map((entry) => entry.type === "message" ? entry.record.id : entry.records.map((item) => item.id)), [
    1, [2, 3, 4, 5], 6, [7], 8, [9], 10, [11],
  ])
})

test("a Manual load or unload is controller bookkeeping, so it folds into the process group around it", () => {
  const notice = (id: number, type: string, payload: Record<string, unknown> = {}) => record(id, "activity", { type, manual_id: "8f1d2e3a-4b5c-6d7e-8f90-1a2b3c4d5e6f", ...payload })
  const records = [
    record(1, "input"),
    notice(2, "manual_loaded"),
    record(3, "response_output", { type: "reasoning" }),
    record(4, "tool_output"),
    notice(5, "manual_unloaded"),
    record(6, "response_output", { type: "message", content: [] }),
    // A notice this browser cannot name is still the controller's record, so it folds too.
    record(7, "activity", { type: "manual_loaded" }),
    record(8, "tool_output"),
    // Every other activity is a status the turn produced and stays in the conversation.
    record(9, "activity", { role: "system", content: "Request failed: tls" }),
  ]
  assert.deepEqual(shape(groupThreadHistory(records)), [1, [2, 3, 4, 5], 6, [7, 8], 9])
  // The group still measures the whole span it now holds.
  const first = groupThreadHistory(records)[1]
  assert.equal(first.type, "process")
  if (first.type === "process") assert.deepEqual([first.startedAt, first.finishedAt], [2, 5])
  // Minimal mode never keeps a notice as the turn's outcome: it folds with the process either way.
  assert.deepEqual(shape(groupThreadHistoryMinimal([
    record(1, "input"),
    record(2, "response_output", { type: "message", content: [] }),
    notice(3, "manual_loaded"),
    record(4, "tool_output"),
  ])), [1, 2, [3, 4]])
  assert.deepEqual(shape(groupThreadHistoryMinimal([record(1, "input"), notice(2, "manual_loaded")])), [1, [2]])
})

test("a retry the Thread scheduled for itself is bookkeeping, so it folds into the process group", () => {
  const retry = (id: number) => record(id, "activity", {
    role: "system",
    content: "Transient error; retry 1/4 scheduled: upstream Responses stream: Transport error: error decoding response body",
    next_retry_at: id + 2,
  })
  const records = [
    record(1, "input"),
    retry(2),
    record(3, "response_output", { type: "reasoning" }),
    retry(4),
    record(5, "tool_output"),
  ]
  assert.deepEqual(shape(groupThreadHistory(records)), [1, [2, 3, 4, 5]])
  // The group spans the attempts it holds, notices included.
  const group = groupThreadHistory(records)[1]
  assert.equal(group.type, "process")
  if (group.type === "process") assert.deepEqual([group.startedAt, group.finishedAt], [2, 5])
  // A retry the Thread gave up on is the turn's outcome, so it keeps a card of its own.
  assert.deepEqual(shape(groupThreadHistory([...records, record(6, "activity", { role: "system", content: "Request failed: exhausted" })])), [1, [2, 3, 4, 5], 6])
  // Minimal mode never keeps a retry notice as the turn's outcome: it folds with the process.
  assert.deepEqual(shape(groupThreadHistoryMinimal([record(1, "input"), retry(2), record(3, "response_output", { type: "message", content: [] })])), [1, [2], 3])
  assert.deepEqual(shape(groupThreadHistoryMinimal([record(1, "input"), retry(2)])), [1, [2]])
})

test("a retry notice is recognised by the attempt it scheduled, not by its wording", () => {
  const notice = record(2, "activity", { role: "system", content: "Transient error; retry 1/4 scheduled: closed", next_retry_at: 4 })
  assert.equal(isRetryNotice(notice), true)
  // Rewording the notice cannot let it escape the fold.
  assert.equal(isRetryNotice({ ...notice, payload: { role: "system", content: "Retrying in 2s", next_retry_at: 4 } }), true)
  assert.equal(isRetryNotice({ ...notice, kind: "input" }), false)
  assert.equal(isRetryNotice({ ...notice, kind: "tool_output" }), false)
  // A record without a scheduled attempt stays a status card the reader can see.
  assert.equal(isRetryNotice({ ...notice, payload: { role: "system", content: "Transient error; retry 1/4 scheduled: closed" } }), false)
  assert.equal(isRetryNotice({ ...notice, payload: { role: "system", content: "Request failed: exhausted" } }), false)
  assert.equal(isRetryNotice({ ...notice, payload: { next_retry_at: "4" } }), false)
  assert.equal(isRetryNotice({ ...notice, payload: null }), false)
})

test("a request the controller closed across a restart is bookkeeping, so it folds into the process group", () => {
  const restart = (id: number, payload: Record<string, unknown> = {}) => record(id, "activity", { role: "system", content: "Request interrupted by a Cybion restart", ...payload })
  // A restart closes the request before the turn answers, so the notice sits with the process
  // instead of standing where the reply would have been.
  assert.deepEqual(shape(groupThreadHistory([
    record(1, "input"),
    restart(2, { type: "request_interrupted" }),
    record(3, "response_output", { type: "message", content: [] }),
  ])), [1, [2], 3])
  // The records written before the payload carried a type are still in append-only history.
  assert.deepEqual(shape(groupThreadHistory([
    record(1, "input"),
    restart(2),
    record(3, "tool_output"),
  ])), [1, [2, 3]])
  assert.equal(isRestartNotice(restart(2)), true)
  assert.equal(isRestartNotice(restart(2, { type: "request_interrupted" })), true)
  // A failure the turn gave up on is its outcome, so it keeps a card of its own.
  assert.equal(isRestartNotice(record(4, "activity", { role: "system", content: "Request failed: restart" })), false)
  assert.equal(isRestartNotice(record(5, "input", { role: "system", content: "Request interrupted by a Cybion restart" })), false)
  assert.equal(isRestartNotice(record(6, "activity", null)), false)
  // Minimal mode never keeps it as the turn's outcome either: it folds with the process.
  assert.deepEqual(shape(groupThreadHistoryMinimal([record(1, "input"), restart(2)])), [1, [2]])
})

test("injected context, sharing changes, control requests and Worker results stored as activity fold into the process", () => {
  const bookkeeping = (id: number, payload: Record<string, unknown>) => record(id, "activity", payload)
  const records = [
    record(1, "input"),
    bookkeeping(2, { type: "context", content: "Ticket #42 is open" }),
    bookkeeping(3, { type: "thread_share", action: "grant", role: "system", content: "Thread sharing: grant viewer access" }),
    bookkeeping(4, { type: "thread_control", action: "compact" }),
    bookkeeping(5, { type: "late_worker_result", call_id: "call-late", result: "ok" }),
    // A result the controller stored as activity because its call had already settled.
    bookkeeping(6, { type: "function_call_output", call_id: "call-old", output: "stale" }),
    bookkeeping(7, { type: "children_continuation", reason: "settled", input_record_id: 1, settled: 1, blocked: 0, running: 0 }),
    record(8, "response_output", { type: "message", content: [] }),
    // A failure the turn gave up on is its outcome, so it keeps a card of its own.
    record(9, "activity", { role: "system", content: "Request failed: tls" }),
  ]
  assert.deepEqual(shape(groupThreadHistory(records)), [1, [2, 3, 4, 5, 6, 7], 8, 9])
  for (const index of [1, 2, 3, 4, 5, 6]) assert.equal(isControllerNotice(records[index]), true)
  assert.equal(isControllerNotice(records[8]), false)
  // The image exemption wins over the fold: a superseded view_image result stays visible.
  const viewed = { type: "function_call_output", call_id: "call-view", output: [{ type: "input_image", image_url: "data:image/png;base64,AAAA" }] }
  assert.deepEqual(shape(groupThreadHistory([record(1, "input"), bookkeeping(2, viewed)])), [1, 2])
  // Minimal mode folds them around the turn's own outcome too.
  assert.deepEqual(shape(groupThreadHistoryMinimal([
    record(1, "input"),
    bookkeeping(2, { type: "thread_control", action: "cancel" }),
    record(3, "response_output", { type: "message", content: [] }),
  ])), [1, [2], 3])
})

test("a checkpoint is a compression boundary: it stays in the conversation and splits the groups around it", () => {
  const entries = groupThreadHistory([
    record(1, "input"),
    record(2, "tool_output"),
    record(3, "checkpoint", { role: "developer", content: "# Durable working context" }),
    record(4, "tool_output"),
    record(5, "response_output", { type: "message" }),
    record(6, "checkpoint"),
  ])
  assert.deepEqual(entries.map((entry) => entry.type === "message" ? entry.record.id : entry.records.map((item) => item.id)), [
    1, [2], 3, [4], 5, 6,
  ])
  // Minimal mode keeps its own contract: the checkpoint folds into the turn's process group.
  assert.deepEqual(groupThreadHistoryMinimal([record(1, "input"), record(2, "tool_output"), record(3, "checkpoint"), record(4, "response_output", { type: "message" })]).map((entry) => entry.type === "message" ? entry.record.id : entry.records.map((item) => item.id)), [1, [2, 3], 4])
})

test("only response message items are standalone; unexpected payload shapes remain inspectable in groups", () => {
  const records = [null, undefined, "message", 1, [], {}, { role: "assistant" }].map((payload, i) => record(i, "response_output", payload))
  records.push(record(8, "tool_output", { type: "message" }))
  const entries = groupThreadHistory(records)
  assert.equal(entries.length, 1)
  assert.equal(entries[0].type, "process")
  if (entries[0].type === "process") assert.deepEqual(entries[0].records, records)
})

test("grouping preserves exact record order and references without mutating input data", () => {
  const records = Object.freeze([
    Object.freeze(record(5, "tool_output", Object.freeze({ output: "a" }), 500)),
    Object.freeze(record(3, "checkpoint", Object.freeze({ summary: "b" }), 100)),
    Object.freeze(record(7, "activity", Object.freeze({ content: "c" }), 200)),
    Object.freeze(record(6, "tool_output", Object.freeze({ output: "d" }), 300)),
  ])
  const snapshot = JSON.stringify(records)
  const entries = groupThreadHistory(records)
  const flattened = entries.flatMap((entry) => entry.type === "message" ? [entry.record] : entry.records)
  flattened.forEach((item, index) => assert.equal(item, records[index]))
  assert.equal(JSON.stringify(records), snapshot)
  assert.deepEqual(groupThreadHistory(records), entries)
})

test("elapsed time uses minimum and maximum timestamps, not array endpoints or adjacent standalone messages", () => {
  const entries = groupThreadHistory([
    record(1, "input", null, 0),
    record(2, "tool_output", null, 500),
    record(3, "response_output", { type: "function_call" }, 100),
    record(4, "tool_output", null, 3765),
    record(5, "response_output", { type: "reasoning" }, 800),
    record(6, "activity", null, 99999),
  ])
  const group = entries[1]
  assert.equal(group.type, "process")
  if (group.type !== "process") return
  assert.equal(group.startedAt, 100)
  assert.equal(group.finishedAt, 3765)
  assert.equal(formatThreadProcessDuration(group.finishedAt - group.startedAt, "zh"), "运行了 01 小时 01 分钟 05 秒")
})

test("only the newest group of a running Thread is live, and only until a message closes it", () => {
  const growing = [record(1, "input", { role: "user", content: "Hello" }), record(2, "response_output", { type: "reasoning" }), record(3, "tool_output")]
  const open = groupThreadHistory(growing)
  assert.equal(liveThreadProcessKey(open), open[1].key)
  assert.equal(liveThreadProcessKey(groupThreadHistory([...growing, record(4, "response_output", { id: "msg_4", type: "message", content: [] })])), null)
  assert.equal(liveThreadProcessKey(groupThreadHistory([record(1, "input"), record(2, "response_output", { id: "msg_2", type: "message", content: [] })])), null)
  assert.equal(liveThreadProcessKey(groupThreadHistory([...growing, record(4, "checkpoint")])), null)
  const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl6OZ0AAAAASUVORK5CYII="
  const withTrailingImage = groupThreadHistoryMinimal([...growing, record(4, "tool_output", { type: "image_generation_call", status: "completed", result: png })])
  assert.deepEqual(withTrailingImage.map((entry) => entry.type), ["message", "process", "image-group"])
  assert.equal(liveThreadProcessKey(withTrailingImage), withTrailingImage[1].key)
})

test("a live duration runs to the clock without ever rewinding below the recorded span", () => {
  assert.equal(threadProcessDuration(100, 3765, 5000), 4900)
  // A browser clock behind the server keeps the span the records already prove.
  assert.equal(threadProcessDuration(100, 3765, 1000), 3665)
})

test("singleton and same-timestamp groups have zero elapsed time", () => {
  for (const records of [[record(1, "tool_output", null, 10)], [record(1, "tool_output", null, 10), record(2, "response_output", { type: "function_call" }, 10)]]) {
    const [group] = groupThreadHistory(records)
    assert.equal(group.type, "process")
    if (group.type === "process") assert.equal(group.finishedAt - group.startedAt, 0)
  }
})

test("duration labels pad all units, carry correctly, and never wrap hours at 24 or 100", () => {
  for (const [seconds, zh, en] of [
    [0, "00 小时 00 分钟 00 秒", "00h 00m 00s"],
    [59, "00 小时 00 分钟 59 秒", "00h 00m 59s"],
    [60, "00 小时 01 分钟 00 秒", "00h 01m 00s"],
    [3599, "00 小时 59 分钟 59 秒", "00h 59m 59s"],
    [3600, "01 小时 00 分钟 00 秒", "01h 00m 00s"],
    [86400, "24 小时 00 分钟 00 秒", "24h 00m 00s"],
    [360001, "100 小时 00 分钟 01 秒", "100h 00m 01s"],
    [1.9, "00 小时 00 分钟 01 秒", "00h 00m 01s"],
  ] as const) {
    assert.equal(formatThreadProcessDuration(seconds, "zh"), `运行了 ${zh}`)
    assert.equal(formatThreadProcessDuration(seconds, "en"), `Ran for ${en}`)
  }
})

test("group keys survive polling, appends, and preview-to-durable row ID changes", () => {
  const preview = record(-1, "response_output", { id: "rs_1", type: "reasoning", summary: [] }, 100)
  const initial = groupThreadHistory([preview])[0]
  const polled = groupThreadHistory([structuredClone(preview)])[0]
  const committed = groupThreadHistory([{ ...preview, id: 10, created_at: 105 }, record(11, "tool_output", null, 135)])[0]
  assert.equal(initial.key, polled.key)
  assert.equal(initial.key, committed.key)
  assert.notEqual(initial.key, groupThreadHistory([{ ...preview, payload: { id: "rs_2", type: "reasoning" } }])[0].key)
  assert.notEqual(threadHistoryRecordKey(preview), threadHistoryRecordKey({ ...preview, thread_id: "thread-b" }))
  assert.notEqual(threadHistoryRecordKey(record(-1, "response_output", null, 100)), threadHistoryRecordKey(record(-1, "response_output", null, 200)))
})

test("persisted and pending process items join one group and the existing response handoff removes duplicates", () => {
  const reasoning = { id: "rs_1", type: "reasoning", summary: [] }
  const call = { id: "fc_1", type: "function_call", name: "bash", arguments: "{}" }
  const view: ThreadResponseView = {
    audit_id: 1, input_record_id: 1, started_at: 100, status: "in_flight",
    response: {
      completed: false, safety_buffering: null,
      output: [{ item: reasoning, done: true, record_id: 2 }, { item: call, done: false, record_id: null }],
    },
  }
  const history = [record(1, "input"), record(2, "response_output", reasoning, 105)]
  const entries = groupThreadHistory([...history, ...pendingResponseRecords(view, history, "thread-a")])
  assert.equal(entries.length, 2)
  const group = entries[1]
  assert.equal(group.type, "process")
  if (group.type !== "process") return
  assert.deepEqual(group.records.map((item) => item.payload), [reasoning, call])
  history.push(record(3, "response_output", call, 120))
  view.response.output[1].record_id = 3
  const committed = groupThreadHistory([...history, ...pendingResponseRecords(view, history, "thread-a")])[1]
  assert.equal(committed.key, group.key)
  if (committed.type === "process") {
    assert.equal(committed.records.length, 2)
    assert.equal(committed.finishedAt - committed.startedAt, 15)
  }
})

test("the tail window loads once and later polls fetch only records after the newest loaded one", async () => {
  let windowLoads = 0
  const loadWindow = async () => {
    windowLoads += 1
    return { records: [record(3, "input"), record(5, "activity")], hasOlder: true }
  }
  const requests: number[] = []
  const fetchAfter = async (after: number) => {
    requests.push(after)
    return [record(after + 1, "tool_output")]
  }
  const initial = await pollThreadHistory(undefined, loadWindow, fetchAfter)
  assert.deepEqual(initial.records.map((item) => item.id), [3, 5])
  assert.equal(initial.hasOlder, true)
  const appended = await pollThreadHistory(initial, loadWindow, fetchAfter)
  assert.equal(windowLoads, 1)
  assert.deepEqual(requests, [5])
  assert.deepEqual(appended.records.map((item) => item.id), [3, 5, 6])
  assert.equal(appended.hasOlder, true)
  assert.deepEqual(initial.records.map((item) => item.id), [3, 5])
})

test("older pages stay oldest first and assemble in ascending record order before the live window", () => {
  const pages = [
    { records: [record(1, "input"), record(2, "activity")], hasOlder: false },
    { records: [record(5, "input"), record(6, "tool_output")], hasOlder: true },
  ]
  const window = { records: [record(9, "input")], hasOlder: true }
  assert.deepEqual(loadedThreadRecords(pages, window).map((item) => item.id), [1, 2, 5, 6, 9])
  assert.deepEqual(loadedThreadRecords([], undefined), [])
})

test("window cursors read the ascending record bounds", () => {
  assert.equal(newestRecordId([]), 0)
  assert.equal(oldestRecordId([]), null)
  const records = [record(3, "input"), record(5, "activity")]
  assert.equal(newestRecordId(records), 5)
  assert.equal(oldestRecordId(records), 3)
})

test("minimal mode keeps only the last message of each turn visible and folds earlier replies", () => {
  const records = [
    record(1, "input", { role: "user", content: "first" }),
    record(2, "response_output", { id: "rs_2", type: "reasoning" }),
    record(3, "response_output", { id: "msg_3", type: "message" }),
    record(4, "response_output", { id: "msg_4", type: "message" }),
    record(5, "input", { role: "user", content: "second" }),
    record(6, "response_output", { id: "msg_6", type: "message" }),
  ]
  const entries = groupThreadHistoryMinimal(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["message", "process", "message", "message", "message"])
  const [input, fold, reply, secondInput, secondReply] = entries
  assert.equal(input.type === "message" && input.record.id, 1)
  assert.deepEqual(fold.type === "process" && fold.records.map((item) => item.id), [2, 3])
  assert.equal(reply.type === "message" && reply.record.id, 4)
  assert.equal(secondInput.type === "message" && secondInput.record.id, 5)
  assert.equal(secondReply.type === "message" && secondReply.record.id, 6)
})

test("minimal activities fold unless they are the turn's tail candidate", () => {
  const records = [
    record(1, "input"),
    record(2, "activity", { type: "thread_control", action: "compact" }),
    record(3, "activity", { role: "system", content: "auto compaction" }),
    record(4, "response_output", { id: "msg_4", type: "message" }),
    record(5, "tool_output", { output: "late" }),
    record(6, "input"),
    record(7, "response_output", { id: "msg_7", type: "message" }),
    // A control request is controller bookkeeping: it folds instead of replacing the reply.
    record(8, "activity", { type: "thread_control", action: "cancel" }),
    // An activity the turn itself produced is still the tail item of its turn.
    record(9, "activity", { role: "system", content: "Request failed: tls" }),
  ]
  const entries = groupThreadHistoryMinimal(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["message", "process", "message", "process", "message", "process", "message"])
  assert.deepEqual(entries[1].type === "process" && entries[1].records.map((item) => item.id), [2, 3])
  assert.equal(entries[2].type === "message" && entries[2].record.id, 4)
  assert.deepEqual(entries[3].type === "process" && entries[3].records.map((item) => item.id), [5])
  assert.equal(entries[4].type === "message" && entries[4].record.id, 6)
  assert.deepEqual(entries[5].type === "process" && entries[5].records.map((item) => item.id), [7, 8])
  assert.equal(entries[6].type === "message" && entries[6].record.id, 9)
})

test("a leading partial turn without an input still resolves one tail candidate", () => {
  const records = [
    record(1, "response_output", { id: "msg_1", type: "message" }),
    record(2, "response_output", { id: "msg_2", type: "message" }),
  ]
  const entries = groupThreadHistoryMinimal(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["process", "message"])
  assert.deepEqual(entries[0].type === "process" && entries[0].records.map((item) => item.id), [1])
  assert.equal(entries[1].type === "message" && entries[1].record.id, 2)
})

test("minimal entries keep stable keys through polling and the preview handoff", () => {
  const preview = record(-1, "response_output", { id: "rs_1", type: "reasoning" }, 100)
  const message = record(-2, "response_output", { id: "msg_1", type: "message", content: [] }, 105)
  const initial = groupThreadHistoryMinimal([preview, message])
  const polled = groupThreadHistoryMinimal([structuredClone(preview), structuredClone(message)])
  assert.deepEqual(initial.map((entry) => entry.key), polled.map((entry) => entry.key))
  const committed = groupThreadHistoryMinimal([{ ...preview, id: 10, created_at: 105 }, { ...message, id: 11, created_at: 110 }])
  assert.deepEqual(initial.map((entry) => entry.key), committed.map((entry) => entry.key))
  assert.deepEqual(initial.map((entry) => entry.type), ["process", "message"])
})

const png = `iVBORw0KGgo${"A".repeat(64)}`
const generatedImage = { type: "image_generation_call", result: png, output_format: "png" }
const screenshotOutput = { type: "function_call_output", call_id: "call-1", output: JSON.stringify({ data: png }) }
const viewedOutput = { type: "function_call_output", call_id: "call-2", output: [{ type: "input_image", image_url: `data:image/png;base64,${png}` }] }

test("generated images and ledger screenshots stay outside process groups", () => {
  const records = [
    record(1, "response_output", { id: "rs_1", type: "reasoning" }),
    record(2, "tool_output", generatedImage),
    record(3, "tool_output", screenshotOutput, 3, true),
    record(4, "tool_output", { type: "function_call_output", call_id: "call-2", output: "screenshot failed" }, 4, true),
    record(5, "tool_output", { type: "image_generation_call", output_format: "png" }),
    record(6, "tool_output", { type: "image_generation_call", result: png, output_format: "gif" }),
    record(7, "tool_output", screenshotOutput),
  ]
  const entries = groupThreadHistory(records)
  assert.deepEqual(entries.map((entry) => entry.type === "message" ? entry.record.id : entry.records.map((item) => item.id)), [
    [1], 2, 3, [4, 5, 6, 7],
  ])
})

test("viewed images stay outside process groups", () => {
  const records = [
    record(1, "response_output", { id: "rs_1", type: "reasoning" }),
    record(2, "tool_output", viewedOutput),
  ]
  const entries = groupThreadHistory(records)
  assert.deepEqual(entries.map((entry) => entry.type === "message" ? entry.record.id : entry.records.map((item) => item.id)), [[1], 2])
})

test("minimal mode collects a turn's images into one image group shown with its tail candidate", () => {
  const records = [
    record(1, "input"),
    record(2, "response_output", { id: "rs_2", type: "reasoning" }),
    record(3, "tool_output", screenshotOutput, 3, true),
    record(4, "tool_output", generatedImage),
    record(5, "response_output", { id: "msg_5", type: "message" }),
    record(6, "tool_output", { output: "late" }),
  ]
  const entries = groupThreadHistoryMinimal(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["message", "process", "message", "image-group", "process"])
  assert.deepEqual(entries[1].type === "process" && entries[1].records.map((item) => item.id), [2])
  assert.equal(entries[2].type === "message" && entries[2].record.id, 5)
  assert.deepEqual(entries[3].type === "image-group" && entries[3].records.map((item) => item.id), [3, 4])
  assert.match(entries[3].key, /^images:/)
  assert.deepEqual(entries[4].type === "process" && entries[4].records.map((item) => item.id), [6])
  const polled = groupThreadHistoryMinimal(structuredClone(records))
  assert.deepEqual(polled.map((entry) => entry.key), entries.map((entry) => entry.key))
})

test("minimal mode keeps an image tail candidate visible and groups only the other images", () => {
  const records = [
    record(1, "input"),
    record(2, "tool_output", generatedImage),
    record(3, "activity", generatedImage, 3),
  ]
  const entries = groupThreadHistoryMinimal(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["message", "message", "image-group"])
  assert.equal(entries[1].type === "message" && entries[1].record.id, 3)
  assert.deepEqual(entries[2].type === "image-group" && entries[2].records.map((item) => item.id), [2])
})

test("minimal mode shows images as a group even when a turn has no tail candidate", () => {
  const records = [
    record(1, "tool_output", generatedImage),
    record(2, "tool_output", { output: "text" }),
  ]
  const entries = groupThreadHistoryMinimal(records)
  assert.deepEqual(entries.map((entry) => entry.type), ["process", "image-group"])
  assert.deepEqual(entries[0].type === "process" && entries[0].records.map((item) => item.id), [2])
  assert.deepEqual(entries[1].type === "image-group" && entries[1].records.map((item) => item.id), [1])
})

test("audio_transcription activity folds into the process group in both normal and minimal modes", () => {
  const records = [
    record(1, "input", { role: "user", content: [{ type: "input_audio", audio_ref: "a".repeat(64), media_type: "audio/webm" }] }, 10),
    record(2, "activity", { type: "audio_transcription", audio_ref: "a".repeat(64), status: "completed", text: "你好", model: "whisper-1" }, 11),
    record(3, "response_output", { type: "message", content: [{ type: "output_text", text: "收到" }] }, 12),
  ]
  const normal = groupThreadHistory(records)
  assert.deepEqual(normal.map((entry) => entry.type), ["message", "process", "message"])
  assert.deepEqual(normal[1].type === "process" && normal[1].records.map((item) => item.id), [2])

  const minimal = groupThreadHistoryMinimal(records)
  assert.deepEqual(minimal.map((entry) => entry.type), ["message", "process", "message"])
  assert.deepEqual(minimal[1].type === "process" && minimal[1].records.map((item) => item.id), [2])
})

test("reflex_assignment activity folds into the process group in both normal and minimal modes", () => {
  const records = [
    record(1, "input", { role: "user", content: "hello" }, 10),
    record(2, "activity", { type: "reflex_assignment", root_thread_id: "root-1", arm: "treatment", shadow_rate: 0.2 }, 11),
    record(3, "response_output", { type: "message", content: [{ type: "output_text", text: "hi" }] }, 12),
  ]
  const normal = groupThreadHistory(records)
  assert.deepEqual(normal.map((entry) => entry.type), ["message", "process", "message"])
  assert.deepEqual(normal[1].type === "process" && normal[1].records.map((item) => item.id), [2])

  const minimal = groupThreadHistoryMinimal(records)
  assert.deepEqual(minimal.map((entry) => entry.type), ["message", "process", "message"])
  assert.deepEqual(minimal[1].type === "process" && minimal[1].records.map((item) => item.id), [2])
})

test("stale host older pages fetched before an earlier tail are dropped instead of leaving a middle gap", () => {
  const stalePages: ThreadHistoryWindow[] = [
    { records: [record(10, "input"), record(11, "response_output", { id: "msg_11", type: "message" })], hasOlder: true, beforeId: 20 },
  ]
  // Live history cache was evicted and reloaded on a newer turn starting at #500.
  const newerTail: ThreadHistoryWindow = { records: [record(500, "input")], hasOlder: true }
  assert.deepEqual(contiguousOlderPages(stalePages, newerTail), [])
  assert.deepEqual(loadedThreadRecords(stalePages, newerTail).map((item) => item.id), [500])
  // While live window is still loading, stale older pages are not rendered ahead of it.
  assert.deepEqual(loadedThreadRecords(stalePages, undefined), [])
})

test("contiguous chained older pages with matching beforeId cursors are kept in ascending order", () => {
  const pages: ThreadHistoryWindow[] = [
    { records: [record(1, "input"), record(2, "activity")], hasOlder: false, beforeId: 5 },
    { records: [record(5, "input"), record(6, "tool_output")], hasOlder: true, beforeId: 9 },
  ]
  const live: ThreadHistoryWindow = { records: [record(9, "input"), record(12, "activity")], hasOlder: true }
  assert.equal(contiguousOlderPages(pages, live).length, 2)
  assert.deepEqual(loadedThreadRecords(pages, live).map((item) => item.id), [1, 2, 5, 6, 9, 12])

  // If the older of two pages has a broken beforeId link, only the contiguous tail page survives.
  const brokenChain: ThreadHistoryWindow[] = [
    { records: [record(1, "input")], hasOlder: false, beforeId: 3 },
    { records: [record(5, "input"), record(6, "tool_output")], hasOlder: true, beforeId: 9 },
  ]
  assert.deepEqual(loadedThreadRecords(brokenChain, live).map((item) => item.id), [5, 6, 9, 12])
})

test("prependHistoryPage prepends only when before still matches the live window oldest record", () => {
  const live: ThreadHistoryWindow = { records: [record(100, "input"), record(105, "activity")], hasOlder: true }
  const page: ThreadHistoryWindow = { records: [record(50, "input"), record(60, "activity")], hasOlder: false }
  const merged = prependHistoryPage(live, 100, page)
  assert.deepEqual(merged?.records.map((item) => item.id), [50, 60, 100, 105])
  assert.equal(merged?.hasOlder, false)

  // A duplicate or stale prepend with an outdated cursor is ignored instead of duplicating or creating a gap.
  const duplicate = prependHistoryPage(merged, 100, page)
  assert.equal(duplicate, merged)
  assert.equal(prependHistoryPage(undefined, 100, page), undefined)
})

test("pollThreadHistory preserves an older page prepended while an incremental poll is in flight", async () => {
  let cached: ThreadHistoryWindow = { records: [record(100, "input"), record(105, "activity")], hasOlder: true }
  const polled = await pollThreadHistory(
    () => cached,
    async () => { throw new Error("should not reload tail") },
    async (after) => {
      assert.equal(after, 105)
      // Simulate user clicking "Load earlier" while fetchAfter(105) is in flight.
      cached = prependHistoryPage(cached, 100, {
        records: [record(50, "input"), record(60, "activity")],
        hasOlder: false,
      })!
      return [record(105, "activity"), record(110, "tool_output")]
    },
  )
  assert.deepEqual(polled.records.map((item) => item.id), [50, 60, 100, 105, 110])
  assert.equal(polled.hasOlder, false)
})
