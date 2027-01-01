export function historyPayloadObject(payload: unknown): Record<string, unknown> | null {
  return payload && typeof payload === "object" && !Array.isArray(payload)
    ? payload as Record<string, unknown>
    : null
}

function textParts(value: unknown, separator: string) {
  if (!Array.isArray(value)) return ""
  return value.flatMap((part: unknown) => {
    const object = historyPayloadObject(part)
    if (typeof object?.text === "string") return [object.text]
    if (typeof object?.refusal === "string") return [object.refusal]
    return []
  }).join(separator)
}

/// The text a reasoning item shows: the summary the upstream wrote for it, and
/// when that is empty the reasoning text itself, which some upstreams keep in
/// `content` as parts typed `reasoning_text`. Both are the same thinking, so a
/// card that only read the summary showed nothing while the text sat in the payload.
export function reasoningPayloadText(payload: unknown): string {
  const object = historyPayloadObject(payload)
  if (object?.type !== "reasoning") return ""
  const summary = textParts(object.summary, "\n\n")
  if (summary.trim()) return summary
  const content = textParts(object.content, "\n\n")
  return content.trim() ? content : ""
}

export function historyPayloadText(payload: unknown): string {
  const object = historyPayloadObject(payload)
  if (object?.type === "reasoning") {
    const reasoning = reasoningPayloadText(payload)
    if (reasoning) return reasoning
  }
  if (object?.type === "audio_transcription") {
    const transcript = nonEmptyString(object.text)
    if (transcript) return transcript
    const error = nonEmptyString(object.error)
    if (error) return error
  }
  if (typeof object?.content === "string") return object.content
  if (object?.type === "message") return textParts(object.content, "")
  const content = textParts(object?.content, "")
  if (content) return content
  if (typeof object?.output === "string") return object.output
  return JSON.stringify(payload, null, 2) ?? String(payload)
}

/// One voice clip in a user input. A fresh input still carries its bytes as a
/// data URL, but the Controller externalises them on the way in: what history
/// replays is `audio_ref` plus `media_type`, and the bytes come back from
/// `GET /api/objects/{id}`. The server attaches the latest cached transcript so
/// the bar always renders the most recent transcription as its subtitle.
export type UserInputAudio = {
  audioUrl: string | null
  audioRef: string | null
  mediaType: string | null
  transcript: string | null
  transcriptModel: string | null
  transcriptUpdatedAt: number | null
  transcriptFailed: boolean
}

export type AudioTranscriptState =
  | { status: "completed"; transcript: string; model: string | null; createdAt: number }
  | { status: "failed"; error: string | null; model: string | null; createdAt: number }

export type ResolvedAudioTranscript =
  | { status: "completed"; transcript: string; model: string | null }
  | { status: "pending" }
  | { status: "failed" }
  | { status: "none" }

export type AudioTranscriptNote = { reference: string; transcript: string; model: string }

/// The Controller writes the first-pass transcript as one note. v0.6.23 keeps it
/// on the audio part (`provisional_note`); older records store the same text as
/// an `input_text` part. Either way it is bookkeeping rather than something the
/// user typed, so it only feeds the subtitle.
export function audioTranscriptNote(note: string): AudioTranscriptNote | null {
  const match = /^\[audio attachment ref=([0-9a-f]{64}) type=[^\]]+\] provisional transcript \((.+?)\):\n([\s\S]*?)\nCall normai_audio_transcription/.exec(note)
  if (!match) return null
  return { reference: match[1], model: match[2], transcript: match[3].trim() }
}

export type UserInputView = { text: string; images: string[]; audios: UserInputAudio[] }

// A user input payload is either plain text or Responses content parts:
// `input_text` carries the typed text, `input_image` each pasted data URL and
// `input_audio` each recorded or uploaded voice clip.
export function userInputView(payload: unknown): UserInputView {
  const object = historyPayloadObject(payload)
  if (typeof object?.content === "string") return { text: object.content, images: [], audios: [] }
  const parts = Array.isArray(object?.content) ? object.content : []
  const text: string[] = []
  const images: string[] = []
  const audios: UserInputAudio[] = []
  const legacyNotes: AudioTranscriptNote[] = []
  for (const part of parts) {
    const partObject = historyPayloadObject(part)
    if (partObject?.type === "input_text" && typeof partObject.text === "string") {
      const note = audioTranscriptNote(partObject.text)
      if (note) legacyNotes.push(note)
      else text.push(partObject.text)
    }
    if (partObject?.type === "input_image" && typeof partObject.image_url === "string") images.push(partObject.image_url)
    if (partObject?.type !== "input_audio") continue
    const cachedTranscript = nonEmptyString(partObject.transcript)
    const cachedModel = nonEmptyString(partObject.transcript_model)
    const cachedUpdatedAt = integerNumber(partObject.transcript_updated_at)
    const provisional = typeof partObject.provisional_note === "string" ? partObject.provisional_note : null
    const note = cachedTranscript === null && provisional !== null ? audioTranscriptNote(provisional) : null
    audios.push({
      audioUrl: typeof partObject.audio_url === "string" ? partObject.audio_url : null,
      audioRef: typeof partObject.audio_ref === "string" ? partObject.audio_ref : null,
      mediaType: typeof partObject.media_type === "string" ? partObject.media_type : null,
      transcript: cachedTranscript ?? note?.transcript ?? null,
      transcriptModel: cachedModel ?? note?.model ?? null,
      transcriptUpdatedAt: cachedTranscript !== null ? cachedUpdatedAt : null,
      transcriptFailed: cachedTranscript === null && provisional !== null && note === null,
    })
  }
  // Older records kept the note as its own text part next to the clip.
  for (const note of legacyNotes) {
    const audio = audios.find((item) => item.audioRef === note.reference)
    if (!audio || audio.transcript !== null) continue
    audio.transcript = note.transcript
    audio.transcriptModel = note.model
  }
  return { text: text.join(""), images, audios }
}

/// Collects the latest transcription outcome per `audio_ref` from loaded
/// history records: controller first-pass `audio_transcription` activities and
/// completed `normai_audio_transcription` tool outputs. Because history polling
/// is append-only, this keeps already-rendered voice bars updated live when
/// transcription finishes or when the model re-transcribes a clip.
export function latestAudioTranscripts(
  records: readonly { kind: string; payload: unknown; created_at: number }[],
): ReadonlyMap<string, AudioTranscriptState> {
  const transcripts = new Map<string, AudioTranscriptState>()
  const callAudioRefs = new Map<string, string>()
  for (const record of records) {
    const payload = historyPayloadObject(record.payload)
    if (!payload) continue
    if (record.kind === "activity" && payload.type === "audio_transcription") {
      const reference = nonEmptyString(payload.audio_ref)
      if (!reference) continue
      if (payload.status === "completed") {
        const transcript = nonEmptyString(payload.text)
        if (!transcript) continue
        transcripts.set(reference, {
          status: "completed",
          transcript,
          model: nonEmptyString(payload.model),
          createdAt: record.created_at,
        })
      } else if (payload.status === "failed" && transcripts.get(reference)?.status !== "completed") {
        transcripts.set(reference, {
          status: "failed",
          error: nonEmptyString(payload.error),
          model: nonEmptyString(payload.model),
          createdAt: record.created_at,
        })
      }
      continue
    }
    if (record.kind === "response_output") {
      const call = audioTranscriptionFunctionCall(payload)
      const callId = nonEmptyString(payload.call_id)
      if (call && callId) callAudioRefs.set(callId, call.audioRef)
      continue
    }
    if (record.kind === "tool_output") {
      const callId = nonEmptyString(payload.call_id)
      const reference = callId ? callAudioRefs.get(callId) : undefined
      if (!reference || typeof payload.output !== "string") continue
      const output = parseFunctionArguments(payload.output)
      if (output?.status !== "completed") continue
      const transcript = nonEmptyString(output.text)
      if (!transcript) continue
      transcripts.set(reference, {
        status: "completed",
        transcript,
        model: nonEmptyString(output.model),
        createdAt: record.created_at,
      })
    }
  }
  return transcripts
}

export function resolveUserInputAudio(
  audio: UserInputAudio,
  live: AudioTranscriptState | undefined,
  threadRunning: boolean,
): ResolvedAudioTranscript {
  if (live?.status === "completed") {
    if (audio.transcript !== null && audio.transcriptUpdatedAt !== null && live.createdAt < audio.transcriptUpdatedAt) {
      return { status: "completed", transcript: audio.transcript, model: audio.transcriptModel }
    }
    return { status: "completed", transcript: live.transcript, model: live.model }
  }
  if (audio.transcript !== null) {
    return { status: "completed", transcript: audio.transcript, model: audio.transcriptModel }
  }
  if (live?.status === "failed" || audio.transcriptFailed) return { status: "failed" }
  if (audio.audioRef !== null) return threadRunning ? { status: "pending" } : { status: "failed" }
  return { status: "none" }
}

function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value.trim() !== "" ? value.trim() : null
}

function integerNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) ? value : null
}

// The `bash` call as stored in the Responses item: the Worker, the intent
// summary the model wrote for the card, the command and the two clocks the card
// can count down. `delay_seconds` waits in the controller before the call
// starts; `timeout_seconds` counts from execution start and the tool documents
// 600 when the call omits it.
export type BashFunctionCall = {
  callId: string | null
  workerId: string
  summary: string | null
  command: string
  delaySeconds: number | null
  timeoutSeconds: number | null
}

export function bashFunctionCall(payload: unknown): BashFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "bash" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  if (typeof args?.worker_id !== "string" || typeof args.command !== "string") return null
  return {
    callId: nonEmptyString(object.call_id),
    workerId: args.worker_id,
    summary: nonEmptyString(args.summary),
    command: args.command,
    delaySeconds: secondsArgument(args.delay_seconds),
    timeoutSeconds: secondsArgument(args.timeout_seconds),
  }
}

// Both clocks accept whole seconds of at least 1; anything else is no wait at all.
function secondsArgument(value: unknown): number | null {
  const seconds = integerNumber(value)
  return seconds !== null && seconds >= 1 ? seconds : null
}

// The timeout the `bash` tool applies to a call that names none.
const DEFAULT_BASH_TIMEOUT_SECONDS = 600

export type BashCallCountdown = { phase: "delayed" | "running"; seconds: number } | { phase: "expired" }

// The controller serves the delay first and the Worker's timeout clock starts where
// it ends, so both countdowns chain from the moment the call record landed.
//
// ASSUMPTION: that record's timestamp stands in for the start of the wait, because
// the browser has no other clock for a call in flight. If the countdown runs early
// the card reports the deadline shortly before the Worker kills the command; if it
// runs late the card keeps counting past the kill, which is also what a call still
// waiting for its Worker does. Only the display is wrong: the deadline is the
// controller's, the kill is the Worker's, and the output record replaces the card
// the moment the call settles.
export function bashCallCountdown(call: BashFunctionCall, startedAt: number, now: number): BashCallCountdown {
  const elapsed = Math.max(0, now - startedAt)
  const delay = call.delaySeconds ?? 0
  if (elapsed < delay) return { phase: "delayed", seconds: delay - elapsed }
  const remaining = (call.timeoutSeconds ?? DEFAULT_BASH_TIMEOUT_SECONDS) - (elapsed - delay)
  return remaining > 0 ? { phase: "running", seconds: remaining } : { phase: "expired" }
}

// The `view_image` call as stored in the Responses item: the Worker, the intent
// summary and the path of the image file it reads.
export type ViewImageFunctionCall = { workerId: string; summary: string | null; path: string }

export function viewImageFunctionCall(payload: unknown): ViewImageFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "view_image" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  if (typeof args?.worker_id !== "string" || typeof args.path !== "string") return null
  return { workerId: args.worker_id, summary: nonEmptyString(args.summary), path: args.path }
}

export type WebSearchFunctionCall = { query: string }

// The intercepted `normai_web_search` call as stored in the Responses item: one
// trimmed query. Incomplete or malformed arguments keep the generic rendering.
export function webSearchFunctionCall(payload: unknown): WebSearchFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "normai_web_search" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  if (typeof args?.query !== "string" || args.query.trim() === "") return null
  return { query: args.query.trim() }
}

export type ImageGenerationFunctionCall = { prompt: string; referenceImages: number[] }

// The intercepted `normai_image_generation` call as stored in the Responses
// item: one trimmed prompt plus the one-based positions of the pictures
// attached to the turn's input that the call references.
export function imageGenerationFunctionCall(payload: unknown): ImageGenerationFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "normai_image_generation" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  if (typeof args?.prompt !== "string" || args.prompt.trim() === "") return null
  return { prompt: args.prompt.trim(), referenceImages: referenceImagePositions(args.reference_images) }
}

export type AudioTranscriptionFunctionCall = { audioRef: string; prompt: string | null; keywords: string[]; language: string | null; model: string | null }

// The intercepted `normai_audio_transcription` call as stored in the Responses
// item: the attachment it re-reads plus the hints the model wanted.
export function audioTranscriptionFunctionCall(payload: unknown): AudioTranscriptionFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "normai_audio_transcription" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  if (typeof args?.audio_ref !== "string" || args.audio_ref.trim() === "") return null
  const keywords = Array.isArray(args.keywords) ? args.keywords.filter((keyword): keyword is string => typeof keyword === "string" && keyword.trim() !== "") : []
  return {
    audioRef: args.audio_ref.trim(),
    prompt: typeof args.prompt === "string" && args.prompt.trim() !== "" ? args.prompt.trim() : null,
    keywords,
    language: typeof args.language === "string" && args.language.trim() !== "" ? args.language.trim() : null,
    model: typeof args.model === "string" && args.model.trim() !== "" ? args.model.trim() : null,
  }
}

// Positions that cannot name an attached picture are left out of the display
// line; the raw payload disclosure keeps the full attempted argument.
function referenceImagePositions(value: unknown): number[] {
  if (!Array.isArray(value)) return []
  return value.filter((position): position is number => typeof position === "number" && Number.isInteger(position) && position >= 1)
}

function parseFunctionArguments(value: string): Record<string, unknown> | null {
  try {
    return historyPayloadObject(JSON.parse(value))
  } catch {
    // RECOVERY: Streamed arguments may be incomplete; keep the raw protocol event visible.
    return null
  }
}

// The Worker writes screenshots as PNG files; its `data` field is that file's base64.
const PNG_BASE64_PREFIX = "iVBORw0KGgo"

// A ledger-marked screenshot output carries the Worker result as a JSON string
// in `output`; a successful capture becomes an openable PNG data URL and a
// failed capture keeps the ordinary tool output rendering.
export function screenshotImageSource(payload: unknown): string | null {
  const output = historyPayloadObject(payload)?.output
  if (typeof output !== "string") return null
  let result: unknown
  try {
    result = JSON.parse(output)
  } catch {
    // RECOVERY: a result that is not JSON stays visible as the ordinary tool output.
    return null
  }
  const data = historyPayloadObject(result)?.data
  return typeof data === "string" && data.startsWith(PNG_BASE64_PREFIX)
    ? `data:image/png;base64,${data}`
    : null
}

// A view_image output carries its file as an input_image part; the server
// resolves the stored object reference into the data URL before the browser
// sees it, so the part's image_url opens directly.
export function viewedImageSource(payload: unknown): string | null {
  const output = historyPayloadObject(payload)?.output
  if (!Array.isArray(output)) return null
  for (const part of output) {
    const object = historyPayloadObject(part)
    if (object?.type === "input_image" && typeof object.image_url === "string" && object.image_url !== "") return object.image_url
  }
  return null
}

// The `browser_control` call as stored in the Responses item: the intent
// summary the model wrote for the card, the action plus the argument fields
// that action carries. An unknown action or a missing field keeps the generic
// protocol rendering.
export type BrowserControlFunctionCall = { summary: string | null } & (
  | { action: "navigate" | "open"; url: string }
  | { action: "evaluate"; text: string }
  | { action: "click"; selector: string }
  | { action: "type"; selector: string; text: string }
  | { action: "screenshot" }
)

export function browserControlFunctionCall(payload: unknown): BrowserControlFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "browser_control" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  const action = nonEmptyString(args?.action)
  if (action === null) return null
  const summary = nonEmptyString(args?.summary)
  switch (action) {
    case "navigate":
    case "open": {
      const url = nonEmptyString(args?.url)
      return url === null ? null : { summary, action, url }
    }
    case "evaluate": {
      const script = nonEmptyString(args?.text)
      return script === null ? null : { summary, action, text: script }
    }
    case "click": {
      const selector = nonEmptyString(args?.selector)
      return selector === null ? null : { summary, action, selector }
    }
    case "type": {
      const selector = nonEmptyString(args?.selector)
      const text = nonEmptyString(args?.text)
      return selector === null || text === null ? null : { summary, action, selector, text }
    }
    case "screenshot":
      return { summary, action }
    default:
      return null
  }
}

// The `computer_use` call as stored in the Responses item: the intent summary
// the model wrote for the card plus the action and its coordinates or text. An
// unknown action or a missing field keeps the generic protocol rendering.
export type ComputerUseFunctionCall = { summary: string | null } & (
  | { action: "move"; x: number; y: number }
  | { action: "click"; x: number; y: number }
  | { action: "type"; text: string }
  | { action: "screenshot" }
)

export function computerUseFunctionCall(payload: unknown): ComputerUseFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || object.name !== "computer_use" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  const action = nonEmptyString(args?.action)
  if (action === null) return null
  const summary = nonEmptyString(args?.summary)
  switch (action) {
    case "move":
    case "click": {
      const x = integerNumber(args?.x)
      const y = integerNumber(args?.y)
      return x === null || y === null ? null : { summary, action, x, y }
    }
    case "type": {
      const text = nonEmptyString(args?.text)
      return text === null ? null : { summary, action, text }
    }
    case "screenshot":
      return { summary, action }
    default:
      return null
  }
}

// The controller-side Cybion tools as stored in the Responses item. The
// list tools carry no displayable arguments; a machine update is a call that
// names its machine, and a manual write names its manual or, when creating,
// its title. A create shows whichever fields it provides; missing identifiers
// keep the generic protocol rendering.
export type CybionToolFunctionCall =
  | { tool: "load_manual"; manualId: string }
  | { tool: "unload_manual"; manualId: string }
  | { tool: "write_manual"; manualId: string | null; trashed: boolean; name: string | null; parentId: string | null }
  | { tool: "list_manuals" }
  | { tool: "cybion_list_workers" }
  | { tool: "cybion_list_thread_presets" }
  | { tool: "cybion_list_ultimate_machines" }
  | { tool: "cybion_get_ultimate_machine"; machineId: string }
  | { tool: "cybion_set_ultimate_machine"; machineId: string | null; name: string | null; workerId: string | null; intervalSeconds: number | null; enabled: boolean | null; command: string | null; intent: string | null }
  | { tool: "cybion_delete_ultimate_machine"; machineId: string }
  | { tool: "add_notes"; texts: string[] }
  | { tool: "cross_out_notes"; noteIds: string[] }
  | { tool: "block_thread" }
  | { tool: "create_thread_token" }
  | { tool: "compact_context" }
  | { tool: "read_history_record"; recordId: number }
  | { tool: "create_thread"; title: string | null; budgetUsd: number | null }
  | { tool: "list_thread_tree" }
  | { tool: "wait_for_thread"; threadIds: string[] }
  | { tool: "control_thread"; threadId: string; action: string }
  | { tool: "list_workspace_threads" }
  | { tool: "read_thread"; threadId: string }

export function cybionToolFunctionCall(payload: unknown): CybionToolFunctionCall | null {
  const object = historyPayloadObject(payload)
  if (object?.type !== "function_call" || typeof object.name !== "string" || typeof object.arguments !== "string") return null
  const args = parseFunctionArguments(object.arguments)
  if (args === null) return null
  switch (object.name) {
    // A load or unload names a Manual, so the card shows the Manual's title and
    // its Use When description.
    case "load_manual": {
      const manualId = nonEmptyString(args.manual_id)
      return manualId === null ? null : { tool: "load_manual", manualId }
    }
    case "unload_manual": {
      const manualId = nonEmptyString(args.manual_id)
      return manualId === null ? null : { tool: "unload_manual", manualId }
    }
    case "write_manual": {
      const manualId = nonEmptyString(args.manual_id)
      const name = nonEmptyString(args.name)
      return manualId === null && name === null
        ? null
        : {
            tool: "write_manual",
            manualId,
            trashed: args.action === "trash" || args.parent_id === "TRASH",
            name,
            parentId: nonEmptyString(args.parent_id),
          }
    }
    case "add_notes": {
      const items = Array.isArray(args.items) ? args.items : []
      const texts = items.flatMap((item: unknown) => {
        const object = historyPayloadObject(item)
        return typeof object?.text === "string" && object.text.trim() !== "" ? [object.text.trim()] : []
      })
      return texts.length === 0 ? null : { tool: "add_notes", texts }
    }
    case "cross_out_notes": {
      const noteIds = (Array.isArray(args.note_ids) ? args.note_ids : [])
        .filter((id): id is string => typeof id === "string" && id.trim() !== "")
      return noteIds.length === 0 ? null : { tool: "cross_out_notes", noteIds }
    }
    case "block_thread":
      return { tool: "block_thread" }
    case "create_thread_token":
      return { tool: "create_thread_token" }
    case "compact_context":
      return { tool: "compact_context" }
    case "read_history_record": {
      const recordId = typeof args.record_id === "number" && Number.isSafeInteger(args.record_id) && args.record_id >= 1 ? args.record_id : null
      return recordId === null ? null : { tool: "read_history_record", recordId }
    }
    case "create_thread":
      return {
        tool: "create_thread",
        title: nonEmptyString(args.title),
        budgetUsd: typeof args.budget_usd === "number" ? args.budget_usd : null,
      }
    case "list_thread_tree":
      return { tool: "list_thread_tree" }
    case "wait_for_thread": {
      const threadIds = (Array.isArray(args.thread_ids) ? args.thread_ids : [])
        .map((id) => nonEmptyString(id))
        .filter((id): id is string => id !== null)
      if (threadIds.length > 0) return { tool: "wait_for_thread", threadIds }
      // COMPATIBILITY: historical records before v0.9.33 stored single `thread_id`.
      // Remove once no displayed Thread history predates v0.9.33.
      const threadId = nonEmptyString(args.thread_id)
      return threadId === null ? null : { tool: "wait_for_thread", threadIds: [threadId] }
    }
    case "control_thread": {
      const threadId = nonEmptyString(args.thread_id)
      const action = nonEmptyString(args.action)
      return threadId === null || action === null ? null : { tool: "control_thread", threadId, action }
    }
    case "list_workspace_threads":
      return { tool: "list_workspace_threads" }
    case "read_thread": {
      const threadId = nonEmptyString(args.thread_id)
      return threadId === null ? null : { tool: "read_thread", threadId }
    }
    case "list_manuals":
      return { tool: "list_manuals" }
    case "cybion_list_workers":
      return { tool: "cybion_list_workers" }
    case "cybion_list_thread_presets":
      return { tool: "cybion_list_thread_presets" }
    case "cybion_list_ultimate_machines":
      return { tool: "cybion_list_ultimate_machines" }
    case "cybion_get_ultimate_machine": {
      const machineId = nonEmptyString(args.machine_id)
      return machineId === null ? null : { tool: "cybion_get_ultimate_machine", machineId }
    }
    case "cybion_delete_ultimate_machine": {
      const machineId = nonEmptyString(args.machine_id)
      return machineId === null ? null : { tool: "cybion_delete_ultimate_machine", machineId }
    }
    case "cybion_set_ultimate_machine": {
      const call: CybionToolFunctionCall = {
        tool: "cybion_set_ultimate_machine",
        machineId: nonEmptyString(args.machine_id),
        name: nonEmptyString(args.name),
        workerId: nonEmptyString(args.worker_id),
        intervalSeconds: integerNumber(args.interval_seconds),
        enabled: typeof args.enabled === "boolean" ? args.enabled : null,
        command: nonEmptyString(args.command),
        intent: nonEmptyString(args.intent),
      }
      const provided = call.machineId !== null || call.name !== null || call.workerId !== null
        || call.intervalSeconds !== null || call.enabled !== null || call.command !== null || call.intent !== null
      return provided ? call : null
    }
    default:
      return null
  }
}
