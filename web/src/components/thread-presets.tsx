import { useEffect, useRef, useState } from "react"
import { useNavigate, useLocation } from "react-router-dom"
import { useQueryClient } from "@tanstack/react-query"

import { useThreadPresets, useThreadPresetEditor } from "@zccz14/cybion-components/internal"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { Skeleton } from "@/components/ui/skeleton"
import { Spinner } from "@/components/ui/spinner"
import { ThreadSettingsFields, type ThreadPreset, type ThreadSettings } from "@zccz14/cybion-components/internal"
import { PlusIcon, Trash2Icon } from "lucide-react"

const copy = {
  en: {
    title: "Thread presets",
    description: "A saved snapshot of how a Thread should be built: model, reasoning effort, the Manuals it opens with, the caps it runs under. Creating a Thread copies the preset snapshot, so editing or deleting a preset never affects existing Threads (except the built-in voice preset, which also updates the live Voice Desk master Thread).",
    newPreset: "New preset",
    editPreset: "Edit preset",
    save: "Save",
    edit: "Edit",
    name: "Preset name",
    nameHint: "Letters, digits, underscore and hyphen. A model names this preset in create_thread to start a child from it.",
    nameTaken: "Another preset already uses this name.",
    nameInvalid: "Use 1-60 letters, digits, underscores or hyphens.",
    namePlaceholder: "researcher",
    useWhen: "When to use it",
    useWhenHint: "Write the condition, not a description: \"when a task needs several Manuals and the strongest reasoning\" — not \"a research Thread\". A model reads this line to choose between presets.",
    useWhenInvalid: "Say when to use it, in 1-500 characters.",
    usage: "used in {count}",
    start: "Start a Thread",
    empty: "No presets yet",
    emptyHint: "A preset turns “research children run gpt-6-astra at max” from a sentence in a Manual into a name you can point at.",
    manuals: "manuals",
    noManuals: "no Manuals",
    cancel: "Cancel",
    delete: "Delete",
    loadFailed: "Could not load presets",
    writeFailed: "Could not save the preset",
    retry: "Retry",
    builtinBadge: "Built-in",
    defaultName: "Default preset (default)",
    defaultEdit: "Edit default preset",
    voiceName: "Voice Desk preset (voice)",
    voiceEdit: "Edit voice preset",
    voiceDescription: "Controls the Voice Desk master Thread (model, reasoning effort, STT model, initial Manuals, and caps). Saving immediately syncs the live Voice Desk master Thread.",
  },
  zh: {
    title: "线程预设",
    description: "把「这条线程该怎么配」预先存好：模型、推理强度、开场要加载的手册、各项上限。普通线程创建时会拷贝快照，改预设不影响老线程；内置的 voice 预设修改后会立即同步至当前语音主线程。",
    newPreset: "新建预设",
    editPreset: "编辑预设",
    save: "保存",
    edit: "编辑",
    name: "预设名",
    nameHint: "字母、数字、下划线与短横线。模型在 create_thread 里写这个名字，子线程就按它起步。",
    nameTaken: "这个预设名已经存在。",
    nameInvalid: "用 1-60 个字母、数字、下划线或短横线。",
    namePlaceholder: "researcher",
    useWhen: "什么时候用",
    useWhenHint: "写条件，不写简介：「需要读多份手册、且要最强推理时」——而不是「研究线程」。模型读的就是这一行，它靠这句话在预设之间做选择。",
    useWhenInvalid: "写清楚什么时候用它，1-500 字。",
    usage: "用过 {count} 次",
    start: "以此起线程",
    empty: "还没有预设",
    emptyHint: "预设的作用，是把「研究子线程用 gpt-6-astra MAX」这句写在手册里的话，变成一个可以指名的设置。",
    manuals: "本手册",
    noManuals: "无手册",
    cancel: "取消",
    delete: "删除",
    loadFailed: "预设列表读不到",
    writeFailed: "预设没有保存成功",
    retry: "重试",
    builtinBadge: "内置",
    defaultName: "默认预设（default）",
    defaultEdit: "编辑默认预设",
    voiceName: "语音总控预设（voice）",
    voiceEdit: "编辑语音预设",
    voiceDescription: "控制语音总控主线程的模型、思考强度、语音识别（STT）、初始手册与上限；保存后会立即同步到当前活跃的语音主线程。",
  },
} as const

function isBuiltinPreset(preset: Pick<ThreadPreset, "name" | "builtin">): boolean {
  return Boolean(preset.builtin) || preset.name === "default" || preset.name === "voice"
}

function builtinDisplayName(name: string, t: (typeof copy)["en"] | (typeof copy)["zh"]): string {
  if (name === "default") return t.defaultName
  if (name === "voice") return t.voiceName
  return name
}

function builtinEditLabel(name: string, t: (typeof copy)["en"] | (typeof copy)["zh"]): string | undefined {
  if (name === "default") return t.defaultEdit
  if (name === "voice") return t.voiceEdit
  return undefined
}

/// 一个预设会带来什么：模型、强度、开场手册数。扫一眼就能选。
function summary(preset: ThreadPreset, manualsLabel: string, noManualsLabel: string) {
  const manuals = preset.settings.initial_manual_ids.length
  const parts = [
    preset.settings.model,
    preset.settings.reasoning_effort.toUpperCase(),
  ]
  if (preset.name === "voice" && preset.settings.audio_transcription_model) {
    parts.push(`STT ${preset.settings.audio_transcription_model}`)
  }
  parts.push(manuals > 0 ? `${manuals} ${manualsLabel}` : noManualsLabel)
  return parts.join(" · ")
}

/**
 * 预设管理：内置的 `default` 与 `voice` 预设和具名预设共用同一张表、同一套设置与同一份表单。
 */
export function ThreadPresets({ language, sessionId }: { language: "en" | "zh"; sessionId: string | null | undefined }) {
  const t = copy[language]
  const navigate = useNavigate()
  const location = useLocation()
  const queryClient = useQueryClient()
  const queryKey = ["thread-presets", sessionId] as const
  const list = useThreadPresets({ queryKey })
  const editor = useThreadPresetEditor({ presets: list.presets, queryKey })
  const [confirming, setConfirming] = useState<string | null>(null)

  // When saving the built-in `voice` preset completes, invalidate Voice Desk state so
  // its summary card and readiness update immediately.
  const prevDraftOriginalRef = useRef<string | null>(null)
  useEffect(() => {
    const prev = prevDraftOriginalRef.current
    const cur = editor.draft?.original ?? null
    prevDraftOriginalRef.current = cur
    if (prev === "voice" && cur === null) {
      void queryClient.invalidateQueries({ queryKey: ["voice-desk-state"] })
    }
  }, [editor.draft, queryClient])

  // 近路：配置页带着刚调好的默认值过来，落地就替用户把对话框开好。
  const seed = location.state?.presetSeed as ThreadSettings | undefined
  const opened = useRef(false)
  useEffect(() => {
    if (opened.current || seed === undefined || !editor.ready) return
    opened.current = true
    editor.openWith(seed)
    navigate({ pathname: location.pathname }, { replace: true, state: null })
  }, [seed, editor, navigate, location.pathname])

  // Deep link: `/presets?edit=voice` opens that preset's editor immediately once loaded.
  const editParam = new URLSearchParams(location.search).get("edit")
  const openedEditRef = useRef<string | null>(null)
  useEffect(() => {
    if (!editParam || openedEditRef.current === editParam || list.presets.length === 0) return
    const target = list.presets.find((preset) => preset.name === editParam)
    if (!target) return
    openedEditRef.current = editParam
    editor.openEdit(target)
    navigate({ pathname: location.pathname }, { replace: true })
  }, [editParam, list.presets, editor, navigate, location.pathname])

  const editingBuiltin = editor.draft?.original === "default" || editor.draft?.original === "voice"

  return <>
    <Card>
      <CardHeader>
        <CardTitle>{t.title}</CardTitle>
        <CardDescription>{t.description}</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        {list.error && <Alert>
          <AlertTitle>{t.loadFailed}</AlertTitle>
          <AlertDescription className="flex items-center gap-3">
            <span className="min-w-0 break-words">{list.error.message}</span>
            <Button size="sm" variant="outline" onClick={list.retry}>{t.retry}</Button>
          </AlertDescription>
        </Alert>}
        {list.loading && <div className="flex flex-col gap-3"><Skeleton className="h-12" /><Skeleton className="h-12" /></div>}
        {!list.loading && list.presets.length === 0 && <div className="rounded-md border border-dashed p-6">
          <p className="text-sm font-medium">{t.empty}</p>
          <p className="mt-1 text-sm leading-6 text-muted-foreground">{t.emptyHint}</p>
        </div>}
        {list.presets.length > 0 && <ul className="divide-y rounded-md border">
          {list.presets.map((preset) => {
            const builtin = isBuiltinPreset(preset)
            return <li key={preset.name} className="flex flex-col gap-3 p-3 sm:flex-row sm:items-center" data-preset={preset.name}>
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <p className="truncate font-mono text-sm font-medium">
                  {builtin ? builtinDisplayName(preset.name, t) : preset.name}
                </p>
                {builtin && (
                  <Badge variant="secondary" className="h-5 px-1.5 text-[10px] font-medium" data-slot="preset-builtin-badge">
                    {t.builtinBadge}
                  </Badge>
                )}
              </div>
              <p className="mt-1 line-clamp-2 text-xs text-muted-foreground">
                {preset.use_when} · {summary(preset, t.manuals, t.noManuals)} · {t.usage.replace("{count}", String(preset.thread_count))}
              </p>
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-2">
              {builtin ? null : confirming === preset.name
                ? <>
                    <Button size="sm" variant="destructive" disabled={editor.removing} onClick={() => { editor.remove(preset.name); setConfirming(null) }}>
                      {editor.removing ? <Spinner /> : <Trash2Icon data-icon="inline-start" />}{t.delete}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>{t.cancel}</Button>
                  </>
                : <Button size="sm" variant="ghost" aria-label={`${t.delete} ${preset.name}`} onClick={() => setConfirming(preset.name)}><Trash2Icon /></Button>}
              {builtin ? null : <Button size="sm" variant="outline" onClick={() => navigate("/threads/new", { state: { preset: preset.name } })}>{t.start}</Button>}
              <Button size="sm" variant="outline" onClick={() => editor.openEdit(preset)} aria-label={builtin ? builtinEditLabel(preset.name, t) : undefined}>{t.edit}</Button>
            </div>
          </li>})}
        </ul>}
        {editor.failure && <Alert>
          <AlertTitle>{t.writeFailed}</AlertTitle>
          <AlertDescription className="flex items-center gap-3">
            <span className="min-w-0 break-words">{editor.failure.message}</span>
            <Button size="sm" variant="outline" onClick={editor.close}>{t.retry}</Button>
          </AlertDescription>
        </Alert>}
        <div><Button onClick={editor.openNew} disabled={!editor.ready}><PlusIcon data-icon="inline-start" />{t.newPreset}</Button></div>
      </CardContent>
    </Card>
    <Dialog open={editor.draft !== null} onOpenChange={(open) => { if (!open) editor.close() }}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>
            {editor.draft && editingBuiltin
              ? builtinDisplayName(editor.draft.original, t)
              : editor.draft?.created === false
                ? t.editPreset
                : t.newPreset}
          </DialogTitle>
          <DialogDescription>
            {editor.draft?.original === "voice" ? t.voiceDescription : t.description}
          </DialogDescription>
        </DialogHeader>
        {editor.draft && <div className="flex max-h-[60vh] flex-col gap-5 overflow-y-auto pr-1">
          {editingBuiltin ? null : <FieldGroup>
            <Field>
              <FieldLabel htmlFor="thread-preset-name">{t.name}</FieldLabel>
              <Input
                id="thread-preset-name"
                value={editor.draft.name}
                disabled={editor.pending}
                placeholder={t.namePlaceholder}
                onChange={(event) => editor.setName(event.target.value)}
              />
              <FieldDescription>{editor.nameTaken ? t.nameTaken : editor.nameInvalid ? t.nameInvalid : t.nameHint}</FieldDescription>
            </Field>
            <Field>
              <FieldLabel htmlFor="thread-preset-use-when">{t.useWhen}</FieldLabel>
              <Textarea
                id="thread-preset-use-when"
                rows={3}
                value={editor.draft.use_when}
                disabled={editor.pending}
                onChange={(event) => editor.setUseWhen(event.target.value)}
              />
              <FieldDescription>{editor.useWhenInvalid ? t.useWhenInvalid : t.useWhenHint}</FieldDescription>
            </Field>
          </FieldGroup>}
          <FieldGroup>
            <ThreadSettingsFields
              idPrefix="thread-preset"
              value={editor.draft.value}
              onChange={editor.setValue}
              language={language}
              disabled={editor.pending}
            />
          </FieldGroup>
        </div>}
        <DialogFooter>
          <Button variant="outline" onClick={editor.close}>{t.cancel}</Button>
          <Button disabled={!editor.canSave} onClick={editor.save}>
            {editor.pending ? <Spinner /> : null}{t.save}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </>
}
