import type { HistoryRecord, ThreadHistoryWindow } from "./lib/thread-history"
import type { ThreadResponseView } from "./lib/thread-response"
import type { ThreadUsage } from "./lib/thread-usage"
import type { ThreadDisplayStatus } from "./lib/thread-status"
import type { ThreadSettings } from "./lib/thread-settings"

export type Language = "en" | "zh"

export type Thread = {
  id: string
  title: string
  status: "idle" | "running" | "failed"
  display_status: ThreadDisplayStatus
  running_summary: string | null
  created_by: "web" | "api"
  external_ref: string | null
  model: string
  reasoning_effort: "none" | "low" | "medium" | "high" | "xhigh" | "max"
  service_tier_fast: boolean
  context_budget_tokens: number
  parent_thread_id?: string | null
  minimal_mode: boolean
  /** When true, this Thread may inspect, create, and steer other Threads across the workspace. */
  workspace_control?: boolean
  /** Empty string keeps image generation disabled. */
  image_generation_model: string
  /** `null` keeps speech-to-text audio input disabled. */
  audio_transcription_model: string | null
  /** Web-search model (`deepseek-search` / `openai-search`). */
  search_model: string
  max_loaded_manuals: number
  /** Settled USD the Thread may reach, in nanodollars; `0` means no limit. */
  budget_usd_nanos: number
  /** The Manuals this Thread starts with. */
  initial_manual_ids: string[]
  archived_at: number | null
  /** True when a root Thread settled (completed or blocked) and has not been read yet. */
  unread?: boolean
  context_tokens: number | null
  usage: ThreadUsage
  /** Usage of this Thread and every Thread below it; equals `usage` for a leaf Thread. */
  subtree_usage?: ThreadUsage
  created_at: number
  updated_at: number
}

export type ThreadPreset = {
  name: string
  /** When to reach for this preset: a condition, not a bio. */
  use_when: string
  settings: ThreadSettings
  /** How many Threads were created from this preset. */
  thread_count: number
  /** True only for the built-in `default` preset. */
  builtin: boolean
}

export type UpstreamCatalog = { name: string; models: string[]; error: string | null }
export type UpstreamModels = { upstreams: UpstreamCatalog[] }

export type ThreadPatch = Partial<Pick<Thread,
  "title" | "model" | "reasoning_effort" | "service_tier_fast" |
  "context_budget_tokens" | "minimal_mode" | "image_generation_model" |
  "audio_transcription_model" | "search_model" | "max_loaded_manuals" |
  "initial_manual_ids" | "budget_usd_nanos" | "workspace_control">> & { archived?: boolean; unread?: boolean }

export type ThreadVoiceUtteranceResult = {
  accepted: boolean
  resumed_playback: boolean
  ignored: boolean
  transcript: string
  thread_id: string
  turn_id?: string | null
}

export type ThreadVoiceInterruptResult = {
  ok: boolean
  cancelled: boolean
  thread_id: string
}

export type RequestAck = { thread_id: string; record_idx: number; status: "accepted" }

export type HistoryWindow = ThreadHistoryWindow

/** The browser token the host hands over: an Auth Mini JWT whose audience includes Cybion. */
export type CybionTokenProvider = () => string | Promise<string>

export type CybionClientOptions = {
  /** Origin that serves the Cybion browser API, e.g. `https://cybion.ntnl.io`. */
  baseUrl: string
  getToken: CybionTokenProvider
  /** Swap the transport (tests, a proxy, a private gateway). Defaults to `globalThis.fetch`. */
  fetch?: typeof fetch
}

export class CybionApiError extends Error {
  readonly status: number
  constructor(message: string, status: number) {
    super(message)
    this.name = "CybionApiError"
    this.status = status
  }
}

/**
 * The Cybion browser API, addressed by a base URL and an Auth Mini JWT.
 *
 * Every call sends `Authorization: Bearer <jwt>`; a 401 is retried once with a
 * freshly minted token, because Auth Mini hands out short-lived access tokens and
 * a thread can stay open long enough for one to expire mid-conversation.
 */
export class CybionThreadClient {
  readonly baseUrl: string
  private readonly getToken: CybionTokenProvider
  private readonly fetchImpl: typeof fetch

  constructor(options: CybionClientOptions) {
    this.baseUrl = options.baseUrl.replace(/\/+$/, "")
    this.getToken = options.getToken
    this.fetchImpl = options.fetch ?? globalThis.fetch.bind(globalThis)
  }

  private readonly audioObjectUrls = new Map<string, Promise<string>>()
  audioObjectUrl = (reference: string, mediaType: string | null): Promise<string> => {
    const key = `${reference}:${mediaType ?? ""}`
    const cached = this.audioObjectUrls.get(key)
    if (cached) return cached
    const pending = this.object(reference, mediaType).then((blob) => URL.createObjectURL(blob))
    this.audioObjectUrls.set(key, pending)
    pending.catch(() => this.audioObjectUrls.delete(key))
    return pending
  }

  private url(path: string) {
    return `${this.baseUrl}${path}`
  }

  private async send(path: string, init: RequestInit, token: string) {
    return this.fetchImpl(this.url(path), {
      ...init,
      headers: {
        Authorization: `Bearer ${token}`,
        "Content-Type": "application/json",
        ...init.headers,
      },
    })
  }

  async request<T>(path: string, init: RequestInit = {}): Promise<T> {
    const first = await this.send(path, init, await this.getToken())
    const response = first.status === 401 ? await this.send(path, init, await this.getToken()) : first
    if (!response.ok) {
      const body = (await response.json().catch(() => ({ error: response.statusText }))) as { error?: string }
      throw new CybionApiError(body.error ?? response.statusText, response.status)
    }
    if (response.status === 204) return undefined as T
    return (await response.json()) as T
  }

  thread(id: string) {
    return this.request<Thread>(`/api/threads/${encodeURIComponent(id)}`)
  }

  history(id: string, after: number) {
    return this.request<HistoryRecord[]>(`/api/threads/${encodeURIComponent(id)}/history?after=${after}`)
  }

  /** One page of the transcript, oldest first. The wire field is `has_older`. */
  async historyWindow(id: string, before?: number, record?: number): Promise<HistoryWindow> {
    const params = new URLSearchParams()
    if (before !== undefined) params.set("before", String(before))
    if (record !== undefined) params.set("record", String(record))
    const qs = params.toString()
    const query = qs ? `?${qs}` : ""
    const page = await this.request<{ records: HistoryRecord[]; has_older: boolean }>(`/api/threads/${encodeURIComponent(id)}/history/window${query}`)
    return { records: page.records, hasOlder: page.has_older }
  }

  response(id: string) {
    return this.request<ThreadResponseView | null>(`/api/threads/${encodeURIComponent(id)}/response`)
  }

  sendInput(id: string, input: { input: string; images: string[]; audios: string[] }) {
    return this.request<RequestAck>(`/api/threads/${encodeURIComponent(id)}/inputs`, {
      method: "POST",
      body: JSON.stringify({ input: input.input.trim(), images: input.images, audios: input.audios }),
    })
  }

  control(id: string, action: "cancel" | "continue" | "compact") {
    return this.request<unknown>(`/api/threads/${encodeURIComponent(id)}/${action}`, { method: "POST" })
  }

  update(id: string, patch: ThreadPatch) {
    return this.request<Thread>(`/api/threads/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(patch),
    })
  }

  generateTitle(id: string) {
    return this.request<Thread>(`/api/threads/${encodeURIComponent(id)}/title`, { method: "POST" })
  }

  deleteThread(id: string) {
    return this.request<void>(`/api/threads/${encodeURIComponent(id)}`, { method: "DELETE" })
  }

  modelCatalog(kind?: "image" | "sst") {
    const query = kind === undefined ? "" : `?kind=${kind}`
    return this.request<UpstreamModels>(`/api/integrations/upstreams/models${query}`)
  }

  presets() {
    return this.request<ThreadPreset[]>("/api/thread-presets")
  }

  preset(name: string) {
    return this.request<ThreadPreset>(`/api/thread-presets/${encodeURIComponent(name)}`)
  }

  /** Audio and images the thread produced are served from the object store behind the same bearer token. */
  async object(reference: string, mediaType?: string | null): Promise<Blob> {
    const query = mediaType ? `?media_type=${encodeURIComponent(mediaType)}` : ""
    const path = `/api/objects/${encodeURIComponent(reference)}${query}`
    const first = await this.fetchImpl(this.url(path), {
      headers: { Authorization: `Bearer ${await this.getToken()}` },
    })
    const response = first.status === 401
      ? await this.fetchImpl(this.url(path), { headers: { Authorization: `Bearer ${await this.getToken()}` } })
      : first
    if (!response.ok) throw new CybionApiError(response.statusText, response.status)
    return response.blob()
  }

  createThread(input: { title?: string; preset?: string } = {}) {
    return this.request<Thread>("/api/threads", {
      method: "POST",
      body: JSON.stringify(input),
    })
  }

  async threadVoiceUtterance(threadId: string, form: FormData): Promise<ThreadVoiceUtteranceResult> {
    const path = `/api/threads/${encodeURIComponent(threadId)}/voice/utterance`
    const sendForm = async (token: string) =>
      this.fetchImpl(this.url(path), {
        method: "POST",
        headers: { Authorization: `Bearer ${token}` },
        body: form,
      })
    const first = await sendForm(await this.getToken())
    const response = first.status === 401 ? await sendForm(await this.getToken()) : first
    if (!response.ok) {
      const body = (await response.json().catch(() => ({ error: response.statusText }))) as { error?: string }
      throw new CybionApiError(body.error ?? response.statusText, response.status)
    }
    return (await response.json()) as ThreadVoiceUtteranceResult
  }

  threadVoiceInterrupt(threadId: string) {
    return this.request<ThreadVoiceInterruptResult>(
      `/api/threads/${encodeURIComponent(threadId)}/voice/interrupt`,
      { method: "POST" },
    )
  }

  async openThreadVoiceStream(
    threadId: string,
    language: Language,
    signal: AbortSignal,
  ): Promise<Response> {
    const path = `/api/threads/${encodeURIComponent(threadId)}/voice/events?language=${encodeURIComponent(language)}`
    const open = async (token: string) =>
      this.fetchImpl(this.url(path), {
        headers: {
          Authorization: `Bearer ${token}`,
          Accept: "text/event-stream",
        },
        signal,
      })
    const first = await open(await this.getToken())
    const response = first.status === 401 ? await open(await this.getToken()) : first
    if (!response.ok || !response.body) {
      const body = (await response.json().catch(() => ({ error: response.statusText }))) as { error?: string }
      throw new CybionApiError(body.error ?? response.statusText, response.status)
    }
    return response
  }
}
