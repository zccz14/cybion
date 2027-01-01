import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { readPackageSource } from "./package-source.ts"
import test from "node:test"
import { audioTranscriptionFunctionCall, bashFunctionCall, browserControlFunctionCall, computerUseFunctionCall, cybionToolFunctionCall, imageGenerationFunctionCall, viewImageFunctionCall, webSearchFunctionCall } from "@zccz14/cybion-components/logic"

const families = [bashFunctionCall, browserControlFunctionCall, computerUseFunctionCall, viewImageFunctionCall, cybionToolFunctionCall, webSearchFunctionCall, imageGenerationFunctionCall, audioTranscriptionFunctionCall]

const samples: Record<string, unknown> = {
  bash: { type: "function_call", name: "bash", arguments: '{"worker_id":"worker-1","command":"pwd"}' },
  view_image: { type: "function_call", name: "view_image", arguments: '{"worker_id":"worker-1","path":"/tmp/photo.png"}' },
  load_manual: { type: "function_call", name: "load_manual", arguments: '{"manual_id":"ctx-1"}' },
  unload_manual: { type: "function_call", name: "unload_manual", arguments: '{"manual_id":"ctx-1"}' },
  write_manual: { type: "function_call", name: "write_manual", arguments: '{"name":"Notes","parent_id":"ctx-1"}' },
  list_manuals: { type: "function_call", name: "list_manuals", arguments: "{}" },
  cybion_list_workers: { type: "function_call", name: "cybion_list_workers", arguments: "{}" },
  cybion_list_thread_presets: { type: "function_call", name: "cybion_list_thread_presets", arguments: "{}" },
  cybion_list_ultimate_machines: { type: "function_call", name: "cybion_list_ultimate_machines", arguments: "{}" },
  cybion_get_ultimate_machine: { type: "function_call", name: "cybion_get_ultimate_machine", arguments: '{"machine_id":"machine-1"}' },
  cybion_set_ultimate_machine: { type: "function_call", name: "cybion_set_ultimate_machine", arguments: '{"name":"磁盘检查","worker_id":"worker-1","command":"df -h","interval_seconds":600}' },
  cybion_delete_ultimate_machine: { type: "function_call", name: "cybion_delete_ultimate_machine", arguments: '{"machine_id":"machine-1"}' },
  add_notes: { type: "function_call", name: "add_notes", arguments: '{"items":[{"text":"pay the rent"}]}' },
  cross_out_notes: { type: "function_call", name: "cross_out_notes", arguments: '{"note_ids":["a1b2c3d4"]}' },
  create_thread_token: { type: "function_call", name: "create_thread_token", arguments: "{}" },
  block_thread: { type: "function_call", name: "block_thread", arguments: "{}" },
  compact_context: { type: "function_call", name: "compact_context", arguments: "{}" },
  read_history_record: { type: "function_call", name: "read_history_record", arguments: '{"record_id":42}' },
  create_thread: { type: "function_call", name: "create_thread", arguments: '{"task":"read three filings","budget_usd":0.5}' },
  list_thread_tree: { type: "function_call", name: "list_thread_tree", arguments: "{}" },
  wait_for_thread: { type: "function_call", name: "wait_for_thread", arguments: '{"thread_ids":["0190a2e4-0000-7000-8000-000000000000"]}' },
  control_thread: { type: "function_call", name: "control_thread", arguments: '{"thread_id":"0190a2e4-0000-7000-8000-000000000000","action":"stop"}' },
  list_workspace_threads: { type: "function_call", name: "list_workspace_threads", arguments: "{}" },
  read_thread: { type: "function_call", name: "read_thread", arguments: '{"thread_id":"0190a2e4-0000-7000-8000-000000000000"}' },
  normai_web_search: { type: "function_call", name: "normai_web_search", arguments: '{"query":"rust release"}' },
  normai_image_generation: { type: "function_call", name: "normai_image_generation", arguments: '{"prompt":"a dog"}' },
  normai_audio_transcription: { type: "function_call", name: "normai_audio_transcription", arguments: '{"audio_ref":"0000000000000000000000000000000000000000000000000000000000000000","prompt":"quarterly review","keywords":["CZON"]}' },
}

// INVARIANT: every built-in tool in tools.json needs its own renderer matcher;
// this test fails when a tool is added or a matcher is dropped.
test("every built-in tool in the catalog has exactly one renderer matcher", () => {
  const catalog = JSON.parse(readFileSync(new URL("../../tools.json", import.meta.url), "utf8"))
  const names = [
    ...catalog.kernel.map((tool: { name: string }) => tool.name),
    ...catalog.note.map((tool: { name: string }) => tool.name),
    ...catalog.thread.map((tool: { name: string }) => tool.name),
    ...catalog.workspace.map((tool: { name: string }) => tool.name),
    ...catalog.worker.map((tool: { name: string }) => tool.name),
    ...Object.keys(catalog.native),
  ]
  for (const name of names) {
    assert.ok(name in samples, `no renderer sample for ${name}`)
    const accepting = families.filter((matcher) => matcher(samples[name]) !== null)
    assert.equal(accepting.length, 1, `expected exactly one renderer matcher for ${name}`)
  }
  for (const name of Object.keys(samples)) {
    assert.ok(names.includes(name), `stale renderer sample for ${name}`)
  }
})

test("thread view dispatches every tool renderer before the generic protocol fallback", () => {
  const source = readPackageSource("components/history-message.tsx")
  const generic = source.indexOf('if (typeof payload?.type === "string" &&')
  assert.ok(generic > 0)
  for (const matcher of ["bashFunctionCall(payload)", "webSearchFunctionCall(payload)", "imageGenerationFunctionCall(payload)", "browserControlFunctionCall(payload)", "computerUseFunctionCall(payload)", "viewImageFunctionCall(payload)", "cybionToolFunctionCall(payload)"]) {
    const at = source.indexOf(matcher)
    assert.ok(at !== -1, `missing dispatch for ${matcher}`)
    assert.ok(at < generic, `${matcher} must run before the generic fallback`)
  }
  for (const component of ["<BashCommand ", "<WebSearchCall ", "<ImageGenerationCall ", "<BrowserControlCall ", "<ComputerUseCall ", "<ViewImageCall ", "<CybionToolCall "]) {
    const at = source.indexOf(component)
    assert.ok(at !== -1, `missing component dispatch for ${component}`)
    assert.ok(at < generic, `${component} must render before the generic fallback`)
  }
})

// COMPATIBILITY: browser_control and computer_use were retired from tools.json
// in favor of agent-browser / agent-desktop over bash, but archived Threads
// still contain historical calls that must keep rendering through their cards.
test("retired browser_control and computer_use calls keep their historical renderer matchers", () => {
  const legacySamples = {
    browser_control: { type: "function_call", name: "browser_control", arguments: '{"action":"screenshot"}' },
    computer_use: { type: "function_call", name: "computer_use", arguments: '{"action":"screenshot"}' },
  }
  for (const [name, sample] of Object.entries(legacySamples)) {
    const accepting = families.filter((matcher) => matcher(sample) !== null)
    assert.equal(accepting.length, 1, `expected exactly one renderer matcher for historical ${name}`)
  }
})
