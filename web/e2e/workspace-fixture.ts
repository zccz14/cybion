import { generateKeyPairSync, sign } from "node:crypto"
import { readFileSync } from "node:fs"
import type { Page } from "@playwright/test"
import { emptyThreadUsage } from "@zccz14/cybion-components/logic"

type ThreadSettingsFixture = {
  model: string
  reasoning_effort: "none" | "low" | "medium" | "high" | "xhigh" | "max"
  service_tier_fast: boolean
  context_budget_tokens: number
  minimal_mode: boolean
  image_generation_model: string
  audio_transcription_model: string | null
  search_model: string
  max_loaded_manuals: number
  initial_manual_ids: string[]
  budget_usd_nanos: number
}

// Exercise the real app, including Auth Mini verification, with a test-only

// signing key and intercepted HTTP. No production credentials or calls escape.
export async function stubWorkspace(page: Page, options: {
  language?: "zh" | "en"; theme?: "light" | "dark"; activeTotal?: number; webTotal?: number; archivedTotal?: number; unreadTotal?: number; threadUnread?: boolean;
  countFails?: boolean; startFails?: boolean; normConfigured?: boolean;
  manuals?: { id: string; name: string; parent_id?: string | null; trashed_at?: number; locked?: boolean }[];
  /** Reads the shell as the root administrator, which reveals every nav group. */
  admin?: boolean;
  /** Additional models the account's upstream reports, on top of the default one. */
  models?: string[];
  /** Extra named presets the account can start a Thread from. */
  presets?: { name: string; use_when: string; settings?: Partial<ThreadSettingsFixture> }[];
  notes?: { id: string; thread_id: string; thread_title: string | null; text: string; created_at: number; done_at: number | null }[];
} = {}) {
  const language = options.language ?? "zh", theme = options.theme ?? "light"
  const { publicKey, privateKey } = generateKeyPairSync("ed25519")
  const jwk = { ...publicKey.export({ format: "jwk" }), kid: "workspace-fixture", alg: "EdDSA", use: "sig" }
  const now = Math.floor(Date.now() / 1000)
  const encode = (value: unknown) => Buffer.from(JSON.stringify(value)).toString("base64url")
  const unsigned = `${encode({ alg: "EdDSA", kid: jwk.kid })}.${encode({ iss: "https://auth.ntnl.io", sub: "onboarding-user", sid: "onboarding-session", aud: ["cybion.ntnl.io", "linkit.ntnl.io", "openai.ntnl.io", "ctx.ntnl.io", "normai.ntnl.io", "127.0.0.1"], iat: now, exp: now + 3600 })}`
  const token = `${unsigned}.${sign(null, Buffer.from(unsigned), privateKey).toString("base64url")}`
  await page.addInitScript(({ token, language, theme }) => {
    localStorage.setItem("auth-mini.sdk:https://auth.ntnl.io/", JSON.stringify({ sessionId: "onboarding-session", accessToken: token, refreshToken: "fixture-refresh", receivedAt: new Date().toISOString(), expiresAt: new Date(Date.now() + 3600000).toISOString() }))
    localStorage.setItem("cybion.language", language)
    localStorage.setItem("linkit.theme", theme)
  }, { token, language, theme })
  const references: { id: string; name: string; description: string; content: string; parent_id: string | null; sort_key: string; locked: boolean; trashed_at?: number }[] = []
  const writes: { path: string; body: Record<string, unknown> }[] = []
  const requests: string[] = [], unexpected: string[] = []
  page.on("pageerror", (error) => unexpected.push(`Page error: ${error.message}`))
  // Copy every note: the fixture mutates state across tests in one spec file.
  let notes = (options.notes ?? []).map((note) => ({ ...note }))
  const profile = { user_id: "onboarding-user", username: "onboarding", intro: "", lang: language, theme, avatar_url: null }
  const release = JSON.parse(readFileSync(new URL("../../worker-release.json", import.meta.url), "utf8"))
  const exeRelease = JSON.parse(readFileSync(new URL("../../exe-release.json", import.meta.url), "utf8"))
  const upstream = { name: "Norm", base_url: "https://norm.ntnl.io/v1", api_key_configured: true }
  // Concrete ThreadSettings shared by presets and Threads.
  const defaults: ThreadSettingsFixture = { model: "deepseek-flash", reasoning_effort: "medium", service_tier_fast: false, context_budget_tokens: 200000, minimal_mode: false, image_generation_model: "", audio_transcription_model: null, search_model: "deepseek-search", max_loaded_manuals: 12, initial_manual_ids: [], budget_usd_nanos: 0 }
  const presets: { name: string; use_when: string; settings: ThreadSettingsFixture; thread_count: number; builtin: boolean }[] = [
    { name: "default", use_when: "The default preset: every Thread that names no preset copies this snapshot.", settings: { ...defaults }, thread_count: 0, builtin: true },
    ...(options.presets ?? []).map((preset) => ({
      name: preset.name,
      use_when: preset.use_when,
      settings: { ...defaults, ...preset.settings },
      thread_count: 0,
      builtin: false,
    })),
  ]
  const thread = { ...defaults, id: "created-thread", title: "Fixture conversation", status: "idle", display_status: options.threadUnread ? "completed" : "ready", usage: emptyThreadUsage, context_tokens: 0, archived_at: null, unread: Boolean(options.threadUnread), parent_thread_id: null, created_at: now, updated_at: now, created_by: "web", external_ref: null }
  const notifications = { enabled: true, configured: true, bot_id: "fixture-bot", recipient_username: "onboarding", last_attempt_at: null, last_success_at: null, last_error: null, conversation_id: null, message_id: null }
  // Mirror the controller: every group keeps fractional-style keys in array order.
  const renumberManualSortKeys = () => {
    const groups = new Map<string | null, typeof references>()
    for (const reference of references) {
      const key = reference.parent_id ?? null
      groups.set(key, [...(groups.get(key) ?? []), reference])
    }
    for (const group of groups.values()) group.forEach((reference, index) => { reference.sort_key = String(index).padStart(2, "0") })
  }
  for (const manual of options.manuals ?? []) {
    references.push({ id: manual.id, name: manual.name, description: `Metadata for ${manual.name}`, content: `${manual.name} content`, parent_id: manual.parent_id ?? null, sort_key: "", locked: manual.locked === true, trashed_at: manual.trashed_at })
  }
  renumberManualSortKeys()
  await page.route("**/*", async (route) => {
    const request = route.request(), url = new URL(request.url()), path = url.pathname
    const headers = { "Access-Control-Allow-Origin": "*", "Access-Control-Allow-Methods": "GET,POST,PUT,DELETE,OPTIONS", "Access-Control-Allow-Headers": "authorization,content-type" }
    const json = (body: unknown, status = 200) => route.fulfill({ json: body, status, headers })
    if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers })
    if (url.hostname === "auth.ntnl.io") {
      if (path === "/jwks") return json({ keys: [jwk] })
      if (path === "/time") return json({ now_ms: Date.now() })
    }
    if (url.hostname === "linkit.ntnl.io") {
      if (path === "/api/me") return json({ id: profile.user_id, profile })
      if (path.startsWith("/api/public/profiles/")) return json(profile)
      if (path === "/api/unread-count") return json({ total: 0 })
      if (path === "/api/events") return route.fulfill({ contentType: "text/event-stream", body: "", headers })
    }
    if (url.hostname === "127.0.0.1" && path.startsWith("/api/")) {
      requests.push(path + url.search)
      if (!["GET", "HEAD"].includes(request.method())) writes.push({ path, body: request.postDataJSON() ?? {} })
      if (path === "/api/me") return json({ user_id: profile.user_id, hosted: true, is_admin: options.admin ?? false })
      if (path === "/api/voice/state") {
        return json({
          settings: {
            effective_stt_model: "",
            tts_model: "",
            tts_voice: "",
            effective_router_model: defaults.model,
            router_reasoning_effort: defaults.reasoning_effort,
            presence_mode: "solo",
            wake_words: ["Cybion", "赛比翁"],
            master_thread_id: null,
            norm_configured: options.normConfigured !== false,
            ready: false,
            updated_at: now,
          },
          master_thread: null,
        })
      }
      if (path === "/api/voice/events") return route.fulfill({ contentType: "text/event-stream", body: "", headers })
      if (path === "/api/thread-presets") return json(presets)
      if (path === "/api/thread-presets/default" && request.method() === "GET") return json(presets[0])
      if (path === "/api/thread-presets/default" && request.method() === "PUT") {
        Object.assign(defaults, (request.postDataJSON() as { settings: typeof defaults }).settings)
        presets[0].settings = { ...defaults }
        return json(presets[0])
      }
      // The Norm card and the composer notice read this: an account either has
      // an endpoint or it has not pasted a key yet.
      if (path === "/api/integrations/norm") return json({ configured: options.normConfigured !== false, base_url: "https://norm.ntnl.io/v1" })
      if (path === "/api/integrations/upstreams/models") return json({ upstreams: options.normConfigured === false ? [] : [{ ...upstream, models: options.models ?? [defaults.model], error: null }] })
      if (path === "/api/integrations/upstreams/search-sources") return json({ upstreams: options.normConfigured === false ? [] : [{ ...upstream, sources: ["deepseek"], error: null }] })
      if (path === "/api/integrations/linkit") return json(notifications)
      if (path === "/api/workers") return json([])
      if (path === "/api/exe") return json({ address: "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9", created_at: 1, devices: [] })
      if (path === "/api/worker-release") return json(release)
      if (path === "/api/exe-release") return json(exeRelease)
      if (path === "/api/threads") {
        if (url.searchParams.get("limit") === "1" && options.countFails) return json({ error: "Fixture: count unavailable" }, 503)
        const archived = url.searchParams.has("archived")
        const unreadOnly = url.searchParams.has("unread")
        const blockedOnly = url.searchParams.has("blocked")
        const total = unreadOnly
          ? (options.unreadTotal !== undefined ? options.unreadTotal : (thread.unread ? 1 : 0))
          : blockedOnly
            ? 0
            : archived
              ? options.archivedTotal ?? 0
              : url.searchParams.has("q") || url.searchParams.has("status")
                ? 0
                : url.searchParams.get("origin") === "web"
                  ? options.webTotal ?? options.activeTotal ?? 0
                  : options.activeTotal ?? 0
        return json({ items: total ? [{ ...thread, archived_at: archived ? now : null }] : [], total, next_cursor: null })
      }
      if (path === "/api/threads/start" && options.startFails) return json({ error: "Fixture: model access denied" }, 403)
      if (path === "/api/threads/start") return json({ thread_id: thread.id, record_idx: 1, status: "accepted" })
      if (path === `/api/threads/${thread.id}`) {
        if (request.method() === "PATCH") {
          const patch = (request.postDataJSON() ?? {}) as { unread?: boolean; archived?: boolean; title?: string }
          if (typeof patch.unread === "boolean") thread.unread = patch.unread
          if (typeof patch.archived === "boolean") {
            thread.archived_at = patch.archived ? now : null
            if (patch.archived) thread.unread = false
          }
          if (typeof patch.title === "string") thread.title = patch.title
        }
        return json(thread)
      }
      if (path === `/api/threads/${thread.id}/history`) return json([])
      if (path === `/api/threads/${thread.id}/history/window`) return json({ records: [], has_older: false })
      if (path === `/api/threads/${thread.id}/history/loaded`) return json({ head: null, tail: null, loaded: [] })
      if (path === `/api/threads/${thread.id}/response`) return json(null)
      if (path === `/api/threads/${thread.id}/grants`) return json([])
      if (path === "/api/manual-summaries") return json({ manuals: references.filter((reference) => reference.trashed_at === undefined).map((reference) => ({ manual_id: reference.id, name: reference.name, description: reference.description, source: "local" })) })
      if (path === "/api/manuals") {
        if (request.method() === "POST") {
          const reference = { locked: false, ...request.postDataJSON(), id: references.length === 0 ? "saved-reference" : `saved-reference-${references.length + 1}`, sort_key: "" }
          references.push(reference)
          renumberManualSortKeys()
          return json(reference)
        }
        return json(references)
      }
      if (/^\/api\/manuals\/[^/]+\/move$/.test(path)) {
        const reference = references.find((item) => item.id === path.split("/").at(-2))!
        const body = request.postDataJSON() as { parent_id: string | null; after_id: string | null }
        references.splice(references.indexOf(reference), 1)
        reference.parent_id = body.parent_id ?? null
        if (body.after_id) {
          const afterIndex = references.findIndex((item) => item.id === body.after_id)
          references.splice(afterIndex + 1, 0, reference)
        } else {
          const firstIndex = references.findIndex((item) => (item.parent_id ?? null) === (body.parent_id ?? null))
          references.splice(firstIndex === -1 ? references.length : firstIndex, 0, reference)
        }
        renumberManualSortKeys()
        return json(reference)
      }
      if (/^\/api\/manuals\/[^/]+\/restore$/.test(path)) {
        const reference = references.find((item) => item.id === path.split("/").at(-2))!
        reference.trashed_at = undefined
        return json(reference)
      }
      if (path.startsWith("/api/manuals/")) {
        const reference = references.find((item) => item.id === path.split("/").at(-1))!
        Object.assign(reference, request.postDataJSON())
        return json(reference)
      }
      // A fixture Thread has no branch and no ceiling of its own, which is what
      // an empty branch view says; the row stays out of the transcript.
      if (/^\/api\/threads\/[^/]+\/branches$/.test(path)) {
        return json({
          pool: { thread_id: path.split("/").at(-2), budget_usd: null, subtree_spent_usd: 0, allotted_usd: 0, remaining_usd: null },
          nodes: [],
          truncated: false,
        })
      }
      if (path === "/api/notes") {
        return json({ open: notes.filter((note) => note.done_at === null), done: notes.filter((note) => note.done_at !== null) })
      }
      if (/^\/api\/notes\/[^/]+\/done$/.test(path)) {
        const note = notes.find((item) => item.id === path.split("/").at(-2))!
        note.done_at = now
        return json(note)
      }
      if (/^\/api\/notes\/[^/]+$/.test(path) && request.method() === "DELETE") {
        notes = notes.filter((item) => item.id !== path.split("/").at(-1))
        return route.fulfill({ status: 204, headers })
      }
      if (path === "/api/common-manuals") return json({
        revision: 16,
        roots: url.searchParams.get("lang") === "zh" ? [
          {
            id: "common-root",
            name: "Cybion 用户帮助手册",
            description: "随 Cybion 源码编译发布、所有用户共享、只读",
            content: "# Cybion 用户帮助手册\n\n夹具内容。",
            children: [],
          },
          {
            id: "common-voice",
            name: "语音交互手册",
            description: "在语音总控台（Voice Desk）或任何面向听觉播报的语音对话场景中必须查看。随源码发布、所有用户共享、只读。",
            content: "# 语音交互手册\n\n对讲机模型口语化播报夹具内容。",
            children: [],
          },
        ] : [
          {
            id: "common-root",
            name: "Cybion User Help Manual",
            description: "Compiled into Cybion from its source tree, shared by every user, read-only",
            content: "# Cybion User Help Manual\n\nFixture content.",
            children: [],
          },
          {
            id: "common-voice",
            name: "Voice Interaction Manual",
            description: "Read in Voice Desk or any spoken interaction. Ships with the source, shared by every user, read-only.",
            content: "# Voice Interaction Manual\n\nWalkie-talkie spoken fixture content.",
            children: [],
          },
        ],
      })
    }
    if (url.hostname === "127.0.0.1" && !path.startsWith("/api/")) return route.continue()
    unexpected.push(request.url())
    return json({ error: "Unstubbed fixture request" }, 404)
  })
  return { writes, requests, references, unexpected }
}
