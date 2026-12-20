import { useCallback, useEffect, useRef, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"

import type { Thread, ThreadPreset } from "../api"
import { useCybion } from "../provider"
import { threadSettingsFromThread, threadSettingsPatch, type ThreadSettings } from "../lib/thread-settings"

/// 请求失败一律给宿主一个 `Error`，它自己的错误渲染器就能直接用。
function asError(error: unknown): Error | null {
  if (error === null || error === undefined) return null
  return error instanceof Error ? error : new Error(String(error))
}

const EMPTY_PRESETS: ThreadPreset[] = []

/// 一个还不存在的 Thread：直接从内置 `default` 预设拷贝一份具体设置快照，
/// 直到 composer 选中别的预设或手动微调。`payload` 就是 `POST /api/threads/start` 要的那几项。
export type NewThreadSettings = {
  value: ThreadSettings | null
  /** 手动改任一字段后，预设选择回到 `custom`。 */
  onChange: (next: ThreadSettings) => void
  /** 账户的线程预设（含内置 `default`），直接供新建页的预设选择器使用。 */
  presets: ThreadPreset[]
  /** `default`、`custom`（手动改过），或刚套用的具名预设。 */
  preset: string
  /** 套用一份预设快照；`custom` 只摘下预设标签，不改当前字段。 */
  selectPreset: (name: string) => void
  /** 是否为新建的顶层 Thread 启用工作区总控权限（默认关闭，不随预设自动开启）。 */
  workspaceControl: boolean
  setWorkspaceControl: (checked: boolean) => void
  /** 第一条消息创建 Thread 时带上的设置。 */
  payload: (Omit<ThreadSettings, "model" | "reasoning_effort" | "service_tier_fast"> & { workspace_control?: boolean }) | null
  /** 模型与推理强度也要随消息发出。 */
  model: Pick<ThreadSettings, "model" | "reasoning_effort" | "service_tier_fast"> | null
  loading: boolean
  error: Error | null
  retry: () => void
}

export function useNewThreadSettings({ queryKey = ["thread-presets"], initialPreset = null }: { queryKey?: readonly unknown[]; initialPreset?: string | null } = {}): NewThreadSettings {
  const { client } = useCybion()
  const [draft, setDraft] = useState<ThreadSettings | null>(null)
  const [preset, setPreset] = useState("default")
  const [workspaceControl, setWorkspaceControl] = useState(false)
  const presets = useQuery({
    queryKey: [...queryKey],
    queryFn: ({ signal }) => client.request<ThreadPreset[]>("/api/thread-presets", { signal }),
  })
  const list = presets.data ?? EMPTY_PRESETS
  const selectPreset = useCallback((name: string) => {
    if (name === "custom") { setPreset("custom"); return }
    const chosen = list.find((entry) => entry.name === name)
    if (!chosen) return
    setDraft(chosen.settings)
    setPreset(name)
  }, [list])
  const appliedInitial = useRef<string | null>(null)
  useEffect(() => {
    if (initialPreset === null || appliedInitial.current === initialPreset) return
    if (!list.some((entry) => entry.name === initialPreset)) return
    appliedInitial.current = initialPreset
    selectPreset(initialPreset)
  }, [initialPreset, list, selectPreset])
  const defaultSettings = list.find((entry) => entry.name === "default")?.settings ?? null
  const value = draft ?? defaultSettings
  const onChange = useCallback((next: ThreadSettings) => {
    setDraft(next)
    setPreset("custom")
  }, [])
  return {
    value,
    onChange,
    presets: list,
    preset,
    selectPreset,
    workspaceControl,
    setWorkspaceControl,
    payload: value && {
      context_budget_tokens: value.context_budget_tokens,
      workspace_control: workspaceControl,
      minimal_mode: value.minimal_mode,
      image_generation_model: value.image_generation_model,
      audio_transcription_model: value.audio_transcription_model,
      search_model: value.search_model,
      max_loaded_manuals: value.max_loaded_manuals,
      initial_manual_ids: value.initial_manual_ids,
      budget_usd_nanos: value.budget_usd_nanos,
    },
    model: value && {
      model: value.model,
      reasoning_effort: value.reasoning_effort,
      service_tier_fast: value.service_tier_fast,
    },
    loading: presets.isLoading,
    error: asError(presets.error),
    retry: () => { void presets.refetch() },
  }
}

/// 一个 Thread 的设置面板：读行、只 PATCH 真正变化的字段。宿主给个 id，
/// 拿回来的 `value`/`onChange` 直接交给 `ThreadSettingsFields`。
export type ThreadSettingsPanel = {
  value: ThreadSettings | null
  onChange: (next: ThreadSettings) => void
  pending: boolean
  /** 宿主已经渲染过的 Thread，面板据此不必等读取。 */
  thread: Thread | undefined
}

export function useThreadSettingsPanel(threadId: string, options: { value?: Thread; enabled?: boolean } = {}): ThreadSettingsPanel {
  const { client: transport } = useCybion()
  const cache = useQueryClient()
  const thread = useQuery({
    queryKey: ["thread", threadId],
    queryFn: () => transport.request<Thread>(`/api/threads/${encodeURIComponent(threadId)}`),
    enabled: options.enabled ?? Boolean(threadId),
  })
  const mutation = useMutation({
    mutationFn: (patch: object) => transport.request<Thread>(`/api/threads/${encodeURIComponent(threadId)}`, { method: "PATCH", body: JSON.stringify(patch) }),
    onSuccess: () => {
      void cache.invalidateQueries({ queryKey: ["thread", threadId] })
      void cache.invalidateQueries({ queryKey: ["threads"] })
    },
  })
  const current = options.value ?? thread.data
  const saved = current ? threadSettingsFromThread(current) : null
  return {
    value: saved,
    onChange: (next) => {
      if (!saved) return
      const patch = threadSettingsPatch(next, saved)
      if (patch) mutation.mutate(patch)
    },
    pending: mutation.isPending,
    thread: current,
  }
}
