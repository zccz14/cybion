import { useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"

import type { ThreadPreset } from "../api"
import { useCybion } from "../provider"
import { budgetTooLarge, type ThreadSettings } from "../lib/thread-settings"

export type { ThreadPreset }

/// 请求失败一律给宿主一个 `Error`，它自己的错误渲染器就能直接用。
function asError(error: unknown): Error | null {
  if (error === null || error === undefined) return null
  return error instanceof Error ? error : new Error(String(error))
}

/// 预设名要能进 URL，也要能被模型写进 `create_thread`，所以它是 slug。
const PRESET_NAME = /^[A-Za-z0-9_-]{1,60}$/

export type ThreadPresetList = {
  presets: ThreadPreset[]
  /** 内置的 `default` 预设，不指名 preset 创建线程时从它拷贝快照。 */
  defaultPreset: ThreadPreset | null
  loading: boolean
  error: Error | null
  retry: () => void
  /** 读取预设里保存的设置快照。 */
  settingsOf: (preset: ThreadPreset) => ThreadSettings
}

/// 预设列表（内置 `default` 排在首位，后面是具名预设）。新建页与配置页读同一份缓存。
export function useThreadPresets({
  queryKey = ["thread-presets"],
  enabled = true,
}: { queryKey?: readonly unknown[]; enabled?: boolean } = {}): ThreadPresetList {
  const { client } = useCybion()
  const query = useQuery({
    queryKey: [...queryKey],
    queryFn: ({ signal }) => client.request<ThreadPreset[]>("/api/thread-presets", { signal }),
    enabled,
  })
  const presets = query.data ?? []
  return {
    presets,
    defaultPreset: presets.find((preset) => preset.name === "default") ?? null,
    loading: query.isLoading,
    error: asError(query.error),
    retry: () => { void query.refetch() },
    settingsOf: (preset) => preset.settings,
  }
}

/** 正在编辑的预设：名字、适用条件、草稿值。 */
export type ThreadPresetDraft = {
  name: string
  /** 打开时它叫什么；PUT 打到这个名字上，`name` 与它不同就是改名。 */
  original: string
  use_when: string
  value: ThreadSettings
  /** 新建还是编辑。两者都能改名字（内置 `default` 除外），区别只在 PUT 的目标。 */
  created: boolean
}

export type ThreadPresetEditor = {
  draft: ThreadPresetDraft | null
  /** 默认预设已到，可以开新草稿。 */
  ready: boolean
  openNew: () => void
  openEdit: (preset: ThreadPreset) => void
  /** 带着一份现成的设置开新草稿。 */
  openWith: (value: ThreadSettings) => void
  close: () => void
  setName: (name: string) => void
  setUseWhen: (useWhen: string) => void
  setValue: (value: ThreadSettings) => void
  nameInvalid: boolean
  nameTaken: boolean
  useWhenInvalid: boolean
  canSave: boolean
  save: () => void
  remove: (name: string) => void
  pending: boolean
  removing: boolean
  failure: Error | null
}

/// 预设的读取、草稿、校验、PUT/DELETE 负载都在这里，页面只负责排版。
export function useThreadPresetEditor({
  presets,
  queryKey = ["thread-presets"],
}: { presets: ThreadPreset[]; queryKey?: readonly unknown[] }): ThreadPresetEditor {
  const { client } = useCybion()
  const cache = useQueryClient()
  const [draft, setDraft] = useState<ThreadPresetDraft | null>(null)
  const base = presets.find((preset) => preset.name === "default")?.settings ?? null
  const publish = useMutation({
    mutationFn: (input: ThreadPresetDraft) =>
      client.request<ThreadPreset>(
        `/api/thread-presets/${encodeURIComponent(input.original === "" ? input.name : input.original)}`,
        {
          method: "PUT",
          body: JSON.stringify({
            name: input.name,
            use_when: input.use_when,
            settings: input.value,
          }),
        },
      ),
    onSuccess: () => {
      setDraft(null)
      void cache.invalidateQueries({ queryKey: [...queryKey] })
    },
  })
  const destroy = useMutation({
    mutationFn: (name: string) =>
      client.request<{ deleted: boolean }>(`/api/thread-presets/${encodeURIComponent(name)}`, {
        method: "DELETE",
      }),
    onSuccess: () => { void cache.invalidateQueries({ queryKey: [...queryKey] }) },
  })
  const name = draft?.name.trim() ?? ""
  const nameTaken = draft !== null && presets.some((preset) => preset.name === name && preset.name !== draft.original)
  const nameInvalid = draft !== null && !PRESET_NAME.test(name)
  const useWhenInvalid = draft !== null && (draft.use_when.trim() === "" || draft.use_when.trim().length > 500)
  const canSave = draft !== null && !nameInvalid && !nameTaken && !useWhenInvalid && !budgetTooLarge(draft.value.budget_usd_nanos) && !publish.isPending
  return {
    draft,
    ready: base !== null,
    openNew: () => { if (base) setDraft({ name: "", original: "", use_when: "", value: base, created: true }) },
    openEdit: (preset) => {
      setDraft({ name: preset.name, original: preset.name, use_when: preset.use_when, value: preset.settings, created: false })
    },
    openWith: (value) => { if (base) setDraft({ name: "", original: "", use_when: "", value, created: true }) },
    close: () => { setDraft(null); publish.reset() },
    setName: (next) => { setDraft((current) => current && { ...current, name: next }); publish.reset() },
    setUseWhen: (next) => { setDraft((current) => current && { ...current, use_when: next }); publish.reset() },
    setValue: (value) => { setDraft((current) => current && { ...current, value }) },
    nameInvalid: nameInvalid && name !== "",
    nameTaken,
    useWhenInvalid,
    canSave,
    save: () => { if (draft !== null && canSave) publish.mutate({ ...draft, name }) },
    remove: (target) => { destroy.mutate(target) },
    pending: publish.isPending,
    removing: destroy.isPending,
    failure: asError(publish.error) ?? asError(destroy.error),
  }
}
