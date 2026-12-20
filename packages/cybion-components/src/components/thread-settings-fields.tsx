import { useState } from "react"
import { ShieldIcon, XIcon, ZapIcon } from "lucide-react"

import { imageModelOptions, modelGroups, modelSelection, parseModelSelection, splitRecentModels } from "../lib/model-catalog"
import {
  DEFAULT_SEARCH_MODEL, REASONING_EFFORTS, SEARCH_MODELS,
  budgetTooLarge, type ReasoningEffort, type ThreadSettings,
} from "../lib/thread-settings"
import { copyFor } from "../copy"
import { useManualChoices, useUpstreamModels } from "../hooks/use-thread-settings-data"
import { useRecentModels } from "../hooks/use-recent-models"
import { Input } from "../ui/input"
import { Label } from "../ui/label"
import { Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectTrigger, SelectValue } from "../ui/select"
import { Slider } from "../ui/slider"
import { Switch } from "../ui/switch"
import { ModelSelect } from "./model-select"
import { UsdBudgetInput } from "./usd-budget-input"

/**
 * Every Thread setting, as one form control: `value` in, `onChange` out.
 *
 * The value is a concrete `ThreadSettings` — the same schema every Thread preset
 * (including `default`), the new-Thread composer and every Thread row share — so
 * all three surfaces render the exact same control with no mode switches and no
 * "follow default" indirection.
 */
export function ThreadSettingsFields({
  value, onChange, idPrefix = "thread-settings", language, disabled, workspaceControl,
}: {
  value: ThreadSettings
  onChange: (value: ThreadSettings) => void
  /** Prefix of the field ids; two panels on one page must not share them. */
  idPrefix?: string
  language: "en" | "zh"
  disabled?: boolean
  /** Thread-only workspace control toggle; omitted for presets and sub-threads. */
  workspaceControl?: {
    checked: boolean
    onChange: (checked: boolean) => void
    disabled?: boolean
  }
}) {
  const models = useUpstreamModels()
  const imageModels = useUpstreamModels("image")
  const audioModels = useUpstreamModels("sst")
  const manualChoices = useManualChoices()
  const recent = useRecentModels()
  const [budgetDraft, setBudgetDraft] = useState<string | null>(null)
  const [capDraft, setCapDraft] = useState<string | null>(null)
  const set = <K extends keyof ThreadSettings>(field: K, next: ThreadSettings[K]) => onChange({ ...value, [field]: next })
  const stop = Math.max(0, REASONING_EFFORTS.indexOf(value.reasoning_effort))
  const effort: ReasoningEffort = value.reasoning_effort
  const manuals = value.initial_manual_ids
  const chosenManuals = new Set(manuals)
  const manualNames = new Map((manualChoices.data?.manuals ?? []).map((manual) => [manual.manual_id, manual.name]))
  const availableManuals = (manualChoices.data?.manuals ?? []).filter((manual) => !chosenManuals.has(manual.manual_id))
  const usdBudget = value.budget_usd_nanos
  const searchModel = value.search_model || DEFAULT_SEARCH_MODEL
  const modelCatalogs = modelGroups(models.data?.upstreams, value.model)
  const recentModels = splitRecentModels(modelCatalogs, recent.models)
  const modelPickerGroups = [
    ...(recentModels.recent.length > 0 ? [{ name: copyFor(language, "recentModels"), models: recentModels.recent, error: null }] : []),
    ...recentModels.groups,
  ]
  return <>
    <div className="flex shrink-0 flex-col gap-2">
      <Label htmlFor={`${idPrefix}-model`}>{copyFor(language, "model")}</Label>
      <ModelSelect
        id={`${idPrefix}-model`}
        value={modelSelection(value.model)}
        groups={modelPickerGroups}
        language={language}
        disabled={disabled}
        onChange={(selection) => { const model = parseModelSelection(selection).model; recent.record(model); onChange({ ...value, model }) }}
      />
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <div className="flex shrink-0 items-center justify-between gap-2">
        <Label>{copyFor(language, "reasoningEffort")}</Label>
        <span data-slot="reasoning-effort-value" className="text-xs text-muted-foreground">{effort}</span>
      </div>
      <Slider aria-label={copyFor(language, "reasoningEffort")} min={0} max={REASONING_EFFORTS.length - 1} step={1} disabled={disabled} value={[stop]} onValueChange={([next]) => set("reasoning_effort", REASONING_EFFORTS[next])} />
      <div data-slot="reasoning-effort-scale" className="flex justify-between text-xs text-muted-foreground">{REASONING_EFFORTS.map((item) => <span key={item}>{item}</span>)}</div>
    </div>
    <div className="flex shrink-0 items-center justify-between gap-2">
      <Label className="flex items-center gap-1.5"><ZapIcon className="size-4" />{copyFor(language, "fastMode")}</Label>
      <Switch aria-label={copyFor(language, "fastMode")} checked={value.service_tier_fast} disabled={disabled} onCheckedChange={(fast) => set("service_tier_fast", fast)} />
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label htmlFor={`${idPrefix}-manual-budget`}>{copyFor(language, "contextBudget")}</Label>
      <Input
        id={`${idPrefix}-manual-budget`}
        type="number"
        min={0}
        max={10000000}
        step={1000}
        inputMode="numeric"
        disabled={disabled}
        value={budgetDraft ?? String(value.context_budget_tokens)}
        onChange={(event) => {
          const raw = event.target.value
          setBudgetDraft(raw)
          const trimmed = raw.trim()
          const parsed = Number(trimmed)
          if (trimmed !== "" && Number.isFinite(parsed)) {
            set("context_budget_tokens", Math.min(10000000, Math.max(0, Math.trunc(parsed))))
          }
        }}
        onBlur={() => setBudgetDraft(null)}
      />
      <p className="text-xs text-muted-foreground">{copyFor(language, "contextBudgetHint")}</p>
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label htmlFor={`${idPrefix}-usd-budget`}>{copyFor(language, "usdBudget")}</Label>
      <UsdBudgetInput id={`${idPrefix}-usd-budget`} value={usdBudget} fallback={0} disabled={disabled} invalid={budgetTooLarge(usdBudget)} onChange={(next) => set("budget_usd_nanos", next ?? 0)} />
      <p className="text-xs text-muted-foreground">{copyFor(language, "usdBudgetHint")}</p>
      {budgetTooLarge(usdBudget) && <p role="alert" className="text-xs text-destructive">{copyFor(language, "usdBudgetTooLarge")}</p>}
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label htmlFor={`${idPrefix}-loaded-manual-cap`}>{copyFor(language, "loadedManualCap")}</Label>
      <Input
        id={`${idPrefix}-loaded-manual-cap`}
        type="number"
        min={1}
        max={64}
        step={1}
        inputMode="numeric"
        disabled={disabled}
        value={capDraft ?? String(value.max_loaded_manuals)}
        onChange={(event) => {
          const raw = event.target.value
          setCapDraft(raw)
          const trimmed = raw.trim()
          const parsed = Number(trimmed)
          if (trimmed !== "" && Number.isFinite(parsed)) {
            // The controller refuses a cap outside 1–64 and keeps the previous value,
            // so clamp rather than send a value it cannot store.
            set("max_loaded_manuals", Math.min(64, Math.max(1, Math.trunc(parsed))))
          }
        }}
        onBlur={() => setCapDraft(null)}
      />
      <p className="text-xs text-muted-foreground">{copyFor(language, "loadedManualCapHint")}</p>
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label>{copyFor(language, "initialManuals")}</Label>
      <div data-slot="initial-manuals" className="flex max-h-32 flex-wrap gap-1 overflow-y-auto">
        {manuals.length === 0 && <p className="text-xs text-muted-foreground">{copyFor(language, "initialManualsEmpty")}</p>}
        {manuals.map((id) => <span key={id} title={id} className="flex min-w-0 max-w-full items-center gap-1 rounded-full border bg-card px-2 py-0.5 text-xs">
          <span className="truncate">{manualNames.get(id) ?? copyFor(language, "initialManualsUnknown")}</span>
          <button type="button" aria-label={`${copyFor(language, "initialManualsRemove")}: ${manualNames.get(id) ?? id}`} title={copyFor(language, "initialManualsRemove")} disabled={disabled} className="shrink-0 rounded-full text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring" onClick={() => set("initial_manual_ids", manuals.filter((item) => item !== id))}><XIcon className="size-3" /></button>
        </span>)}
      </div>
      {availableManuals.length > 0 && <Select value="" onValueChange={(id) => { if (id && !chosenManuals.has(id)) set("initial_manual_ids", [...manuals, id]) }} disabled={disabled}>
        <SelectTrigger className="w-full" aria-label={copyFor(language, "initialManualsAdd")}><SelectValue placeholder={copyFor(language, "initialManualsAdd")} /></SelectTrigger>
        <SelectContent><SelectGroup>{availableManuals.map((manual) => <SelectItem key={manual.manual_id} value={manual.manual_id}>{manual.name}</SelectItem>)}</SelectGroup></SelectContent>
      </Select>}
      <p className="text-xs text-muted-foreground">{copyFor(language, "initialManualsHint")}</p>
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label>{copyFor(language, "minimalMode")}</Label>
      <Select value={value.minimal_mode ? "on" : "off"} onValueChange={(next) => set("minimal_mode", next === "on")} disabled={disabled}>
        <SelectTrigger className="w-full" aria-label={copyFor(language, "minimalMode")}><SelectValue /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="on">{copyFor(language, "minimalModeOn")}</SelectItem>
          <SelectItem value="off">{copyFor(language, "minimalModeOff")}</SelectItem>
        </SelectGroup></SelectContent>
      </Select>
      <p className="text-xs text-muted-foreground">{copyFor(language, "minimalModeHint")}</p>
    </div>
    {workspaceControl && <div className="flex shrink-0 flex-col gap-1.5">
      <div className="flex shrink-0 items-center justify-between gap-2">
        <Label htmlFor={`${idPrefix}-workspace-control`} className="flex items-center gap-1.5"><ShieldIcon className="size-4" />{copyFor(language, "workspaceControl")}</Label>
        <Switch id={`${idPrefix}-workspace-control`} aria-label={copyFor(language, "workspaceControl")} checked={workspaceControl.checked} disabled={disabled || workspaceControl.disabled} onCheckedChange={workspaceControl.onChange} />
      </div>
      <p className="text-xs text-muted-foreground">{copyFor(language, "workspaceControlHint")}</p>
    </div>}
    <div className="flex shrink-0 flex-col gap-2">
      <Label>{copyFor(language, "searchModel")}</Label>
      {/* The options are the two search models the controller accepts: nothing
          is asked of the channel. The only upstream family we talk to does not
          report a list, and offering what the controller would refuse is worse
          than a short list. */}
      <Select value={searchModel} onValueChange={(next) => set("search_model", next)} disabled={disabled}>
        <SelectTrigger className="w-full" aria-label={copyFor(language, "searchModel")}><SelectValue /></SelectTrigger>
        <SelectContent><SelectGroup>
          {searchModelOptions([searchModel]).map((item) => <SelectItem key={item} value={item}>{item}</SelectItem>)}
        </SelectGroup></SelectContent>
      </Select>
      <p className="text-xs text-muted-foreground">{copyFor(language, "searchModelHint")}</p>
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label>{copyFor(language, "audioTranscription")}</Label>
      <Select value={value.audio_transcription_model === null || value.audio_transcription_model === "" ? "off" : value.audio_transcription_model} onValueChange={(next) => set("audio_transcription_model", next === "off" ? null : next)} disabled={disabled}>
        <SelectTrigger className="w-full" aria-label={copyFor(language, "audioTranscription")}><SelectValue /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="off">{copyFor(language, "audioTranscriptionDisabled")}</SelectItem>
          {imageModelOptions(audioModels.data?.upstreams, [value.audio_transcription_model]).map((item) => <SelectItem key={item} value={item}>{item}</SelectItem>)}
        </SelectGroup></SelectContent>
      </Select>
      <p className="text-xs text-muted-foreground">{copyFor(language, "audioTranscriptionHint")}</p>
    </div>
    <div className="flex shrink-0 flex-col gap-2">
      <Label>{copyFor(language, "imageGeneration")}</Label>
      <Select value={value.image_generation_model === "" ? "off" : value.image_generation_model} onValueChange={(next) => set("image_generation_model", next === "off" ? "" : next)} disabled={disabled}>
        <SelectTrigger className="w-full" aria-label={copyFor(language, "imageGeneration")}><SelectValue /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="off">{copyFor(language, "imageGenerationDisabled")}</SelectItem>
          {imageModelOptions(imageModels.data?.upstreams, [value.image_generation_model]).map((item) => <SelectItem key={item} value={item}>{item}</SelectItem>)}
        </SelectGroup></SelectContent>
      </Select>
      <p className="text-xs text-muted-foreground">{copyFor(language, "imageGenerationHint")}</p>
    </div>
  </>
}

export { REASONING_EFFORTS }
export type { ReasoningEffort }

/// The two search models the controller accepts, plus any value already saved —
/// a Thread holding an older name stays readable instead of silently blank.
function searchModelOptions(selected: (string | null)[]) {
  const named = selected.filter((value): value is string => Boolean(value))
  return Array.from(new Set<string>([...SEARCH_MODELS, ...named])).sort()
}
