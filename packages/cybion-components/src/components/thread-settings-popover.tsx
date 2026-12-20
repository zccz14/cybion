import { ZapIcon } from "lucide-react"

import type { ThreadPreset } from "../api"
import type { ThreadSettings } from "../lib/thread-settings"
import { copyFor } from "../copy"
import { Button } from "../ui/button"
import { Label } from "../ui/label"
import { Popover, PopoverContent, PopoverTrigger } from "../ui/popover"
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "../ui/select"
import { ThreadSettingsFields } from "./thread-settings-fields"

export type { ManualChoice, ModelCatalog } from "../lib/model-catalog"
export { imageModelOptions, modelGroups, modelSelection, parseModelSelection } from "../lib/model-catalog"
export type { ReasoningEffort } from "../lib/thread-settings"
export { REASONING_EFFORTS } from "../lib/thread-settings"

/**
 * The same settings control, folded into a popover over the composer.
 *
 * It owns only the trigger and the shell: every field comes from
 * `ThreadSettingsFields`, which preset editors and a Thread's own panel render
 * too, so the three surfaces cannot disagree about a field. Pass the value you
 * are editing and take the next one back — where it is saved stays the caller's
 * business.
 */
export function ThreadSettingsPopover({ value, onChange, language, disabled, presetPicker, workspaceControl }: {
  value: ThreadSettings
  onChange: (value: ThreadSettings) => void
  language: "en" | "zh"
  disabled?: boolean
  /** Only the new-Thread composer picks a preset; existing Threads own their snapshot. */
  presetPicker?: {
    presets: ThreadPreset[]
    /** "default", "custom", or a named preset. */
    value: string
    onSelect: (value: string) => void
  }
  /** Optional Thread-only workspace control toggle for new root Threads. */
  workspaceControl?: {
    checked: boolean
    onChange: (checked: boolean) => void
    disabled?: boolean
  }
}) {
  const settings = copyFor(language, "threadSettings")
  const selectedPreset = presetPicker?.presets.find((preset) => preset.name === presetPicker.value)
  const presetHint = presetPicker === undefined
    ? ""
    : presetPicker.value === "custom"
      ? copyFor(language, "presetCustomHint")
      : selectedPreset && selectedPreset.name !== "default"
        ? selectedPreset.use_when
        : copyFor(language, "presetDefaultHint")
  return <Popover>
    <PopoverTrigger asChild>
      <Button type="button" variant="outline" className="min-w-0 shrink gap-0" aria-label={`${settings}: ${value.model} (${value.reasoning_effort})`} title={settings} disabled={disabled}><span className="truncate">{value.model}</span><span className="whitespace-pre"> ({value.reasoning_effort})</span></Button>
    </PopoverTrigger>
    <PopoverContent side="top" align="start" className="max-h-[min(24rem,var(--radix-popover-content-available-height))] w-80 overflow-y-auto overscroll-contain">
      {presetPicker && <div className="flex shrink-0 flex-col gap-2">
        <Label htmlFor="thread-settings-preset">{copyFor(language, "threadPreset")}</Label>
        <Select value={presetPicker.value} onValueChange={presetPicker.onSelect} disabled={disabled}>
          <SelectTrigger id="thread-settings-preset" className="w-full" aria-label={copyFor(language, "threadPreset")}><SelectValue /></SelectTrigger>
          <SelectContent><SelectGroup>
            <SelectItem value="default">{copyFor(language, "presetDefault")}</SelectItem>
            {presetPicker.presets.filter((preset) => preset.name !== "default").map((preset) => <SelectItem key={preset.name} value={preset.name} title={preset.use_when}>{preset.name}</SelectItem>)}
            <SelectItem value="custom">{copyFor(language, "presetCustom")}</SelectItem>
          </SelectGroup></SelectContent>
        </Select>
        <p className="text-xs text-muted-foreground">{presetHint}</p>
      </div>}
      <ThreadSettingsFields idPrefix="thread-settings" value={value} onChange={onChange} language={language} disabled={disabled} workspaceControl={workspaceControl} />
    </PopoverContent>
  </Popover>
}

export const fastModeIcon = ZapIcon
