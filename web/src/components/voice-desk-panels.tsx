import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  ArrowUpRightIcon,
  CheckIcon,
  ChevronDownIcon,
  SearchIcon,
  SlidersHorizontalIcon,
  Volume2Icon,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { Spinner } from "@/components/ui/spinner"
import { cn } from "@zccz14/cybion-components/internal"
import type { FillerProgress } from "@/lib/voice-fillers"
import {
  DEFAULT_FILLER_DECISION_MODEL,
  filterVoiceOptions,
  voiceCopy,
  type DeskMeterState,
  type SelectableVoiceOption,
  type VoiceLanguage,
  type VoiceOption,
  type VoiceSettings,
} from "@/lib/voice-desk"

export type VoiceSettingsDraft = {
  tts_model: string
  tts_voice: string
  wake_words: string[]
  filler_decision_model: string
}

const DECISION_OFF_SENTINEL = "__decision_off__"

function meterBarHeights(state: DeskMeterState, levels: readonly number[]): number[] {
  const count = 32
  if (state === "listening" && levels.length > 0) {
    return Array.from({ length: count }, (_, i) => {
      const srcIdx = Math.min(levels.length - 1, Math.floor((i / count) * levels.length))
      const distance = Math.abs(i - (count - 1) / 2) / ((count - 1) / 2)
      const envelope = 0.55 + (1 - distance) * 0.45
      return Math.max(10, Math.min(100, Math.round(levels[srcIdx] * 100 * envelope)))
    })
  }
  const out: number[] = []
  for (let i = 0; i < count; i += 1) {
    const distance = Math.abs(i - (count - 1) / 2) / ((count - 1) / 2)
    const bell = Math.cos((distance * Math.PI) / 2)
    if (state === "muted") {
      out.push(8)
    } else if (state === "idle") {
      out.push(10 + Math.round(bell * bell * 22))
    } else if (state === "hot_window") {
      out.push(16 + Math.round(bell * 36))
    } else if (state === "processing") {
      out.push(24 + Math.round(bell * 54))
    } else if (state === "speaking") {
      const ripple = 0.62 + 0.38 * Math.abs(Math.sin(i * 0.85))
      out.push(16 + Math.round(bell * 72 * ripple))
    } else {
      out.push(12)
    }
  }
  return out
}

export function VoiceLevelMeter({
  state,
  levels,
  language,
  hotWindowSeconds,
  subLabel,
  outputMuted = false,
}: {
  state: DeskMeterState
  levels: readonly number[]
  language: VoiceLanguage
  hotWindowSeconds: number
  subLabel?: string | null
  outputMuted?: boolean
}) {
  const t = voiceCopy(language)
  const bars = meterBarHeights(state, levels)
  const stateLabel =
    state === "listening"
      ? t.stateListening
      : state === "processing"
        ? t.stateProcessing
        : state === "speaking"
          ? t.stateSpeaking
          : state === "muted"
            ? t.stateMuted
            : state === "hot_window"
              ? t.hotWindowSeconds.replace("{seconds}", String(hotWindowSeconds))
              : t.stateIdle

  const isActive = state === "listening" || state === "speaking" || state === "hot_window"
  const dotClass =
    state === "listening" || state === "speaking"
      ? "bg-emerald-500"
      : state === "processing"
        ? "bg-foreground animate-pulse"
        : state === "muted"
          ? "bg-amber-500"
          : state === "hot_window"
            ? "bg-foreground"
            : "bg-muted-foreground/45"

  return (
    <div
      className="relative flex w-full flex-col items-center justify-center gap-4 overflow-hidden rounded-2xl bg-gradient-to-b from-muted/35 via-muted/15 to-transparent px-5 pt-6 pb-4"
      data-slot="voice-level-meter"
      data-state={state}
    >
      {/* Subtle monochrome acoustic radial glow */}
      <div
        aria-hidden="true"
        className={cn(
          "pointer-events-none absolute top-1/2 left-1/2 h-32 w-56 -translate-x-1/2 -translate-y-1/2 rounded-full blur-2xl transition-opacity duration-500",
          isActive
            ? "bg-foreground/[0.08] opacity-100"
            : state === "processing"
              ? "bg-foreground/[0.06] opacity-90"
              : "bg-foreground/[0.03] opacity-60",
        )}
      />

      {/* Minimal status pill */}
      <div className="relative flex flex-col items-center gap-1">
        <div className="inline-flex flex-wrap items-center justify-center gap-2 text-[11px] font-medium tracking-[0.14em] uppercase">
          <span className="inline-flex items-center gap-2">
            <span className="relative flex size-2 items-center justify-center">
              {(state === "listening" || state === "speaking") && (
                <span className="absolute inline-flex size-full animate-ping rounded-full bg-emerald-500/60" />
              )}
              <span className={cn("relative size-1.5 rounded-full", dotClass)} />
            </span>
            <span className={cn("tabular-nums", isActive || state === "processing" ? "text-foreground" : "text-muted-foreground")}>
              {stateLabel}
            </span>
          </span>
          {outputMuted && (
            <Badge
              variant="outline"
              className="h-4 border-amber-500/40 bg-amber-500/10 px-1.5 text-[10px] font-medium tracking-normal text-amber-600 normal-case dark:text-amber-400"
              data-slot="voice-output-muted-badge"
            >
              {t.outputMutedBadge}
            </Badge>
          )}
        </div>
        {subLabel && (
          <span className="max-w-[16rem] truncate font-mono text-[11px] text-muted-foreground">
            {subLabel}
          </span>
        )}
      </div>

      {/* 32-bar symmetric precision waveform */}
      <div
        className="relative flex h-20 w-full max-w-[20rem] items-center justify-center gap-[3px]"
        aria-hidden="true"
      >
        {bars.map((height, index) => {
          const distance = Math.abs(index - (bars.length - 1) / 2) / ((bars.length - 1) / 2)
          const waveStyle =
            state === "processing"
              ? {
                  height: `${height}%`,
                  animation: `voice-bar-wave 1.15s ease-in-out ${((index % 10) * 70)}ms infinite`,
                }
              : { height: `${height}%` }
          return (
            <span
              key={index}
              style={waveStyle}
              className={cn(
                "w-[3px] rounded-full transition-[height,opacity,background-color] duration-150",
                state === "muted"
                  ? "bg-muted-foreground/25"
                  : state === "listening" || state === "speaking"
                    ? distance < 0.45
                      ? "bg-foreground"
                      : "bg-foreground/65"
                    : state === "processing"
                      ? "bg-foreground/80"
                      : state === "hot_window"
                        ? "bg-foreground/80"
                        : distance < 0.5
                          ? "bg-muted-foreground/45"
                          : "bg-muted-foreground/25",
              )}
            />
          )
        })}
      </div>
    </div>
  )
}

type VoiceSearchSelectProps = {
  id: string
  value: string
  options: readonly SelectableVoiceOption[]
  placeholder: string
  searchPlaceholder: string
  emptyHint: string
  loadingLabel: string
  loading?: boolean
  error?: string | null
  allowCustom?: boolean
  customLabelTemplate: string
  searchEmptyLabel: string
  ariaLabel: string
  onChange: (value: string) => void
}

function VoiceSearchSelect({
  id,
  value,
  options,
  placeholder,
  searchPlaceholder,
  emptyHint,
  loadingLabel,
  loading = false,
  error = null,
  allowCustom = true,
  customLabelTemplate,
  searchEmptyLabel,
  ariaLabel,
  onChange,
}: VoiceSearchSelectProps) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState("")
  const [activeIndex, setActiveIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement>(null)
  const listboxId = `voice-select-${useId().replace(/:/g, "")}`

  const normalizedOptions = useMemo(() => {
    if (!value || options.some((opt) => opt.value === value)) return [...options]
    return [{ value, label: value, note: null }, ...options]
  }, [options, value])

  const filtered = useMemo(() => filterVoiceOptions(normalizedOptions, query), [normalizedOptions, query])
  const trimmedQuery = query.trim()
  const showCustomOption =
    allowCustom &&
    trimmedQuery.length > 0 &&
    !normalizedOptions.some((opt) => opt.value.toLowerCase() === trimmedQuery.toLowerCase())

  const totalItems = filtered.length + (showCustomOption ? 1 : 0)
  const active = totalItems === 0 ? -1 : Math.min(activeIndex, totalItems - 1)
  const selectedOption = normalizedOptions.find((opt) => opt.value === value)

  useEffect(() => {
    if (!open || active < 0) return
    document.getElementById(`${listboxId}-option-${active}`)?.scrollIntoView?.({ block: "nearest" })
  }, [active, listboxId, open])

  function handleOpenChange(next: boolean) {
    setOpen(next)
    setQuery("")
    if (next) {
      const selectedIdx = normalizedOptions.findIndex((opt) => opt.value === value)
      setActiveIndex(selectedIdx >= 0 ? selectedIdx : 0)
    } else {
      setActiveIndex(0)
    }
  }

  function choose(nextValue: string) {
    onChange(nextValue)
    handleOpenChange(false)
  }

  function handleKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      event.preventDefault()
      handleOpenChange(false)
      return
    }
    if (totalItems === 0) return
    if (event.key === "ArrowDown") {
      event.preventDefault()
      setActiveIndex((active + 1) % totalItems)
    } else if (event.key === "ArrowUp") {
      event.preventDefault()
      setActiveIndex((active - 1 + totalItems) % totalItems)
    } else if (event.key === "Enter" && active >= 0) {
      event.preventDefault()
      if (active < filtered.length) {
        choose(filtered[active].value)
      } else if (showCustomOption) {
        choose(trimmedQuery)
      }
    }
  }

  const selectedDisplay = selectedOption
    ? selectedOption.note
      ? `${selectedOption.label} · ${selectedOption.note}`
      : selectedOption.label
    : null

  return (
    <div className="flex w-full min-w-0 flex-col gap-1">
      <Popover open={open} onOpenChange={handleOpenChange}>
        <PopoverTrigger asChild>
          <Button
            id={id}
            type="button"
            variant="outline"
            role="combobox"
            aria-label={ariaLabel}
            aria-expanded={open}
            aria-haspopup="listbox"
            aria-controls={open ? listboxId : undefined}
            title={selectedDisplay ?? undefined}
            className="w-full min-w-0 max-w-full justify-between overflow-hidden px-2.5 font-normal"
          >
            <span className={cn("flex min-w-0 flex-1 items-center gap-2 overflow-hidden", !selectedOption && "text-muted-foreground")}>
              {loading && !selectedOption && <Spinner className="size-3.5 shrink-0" />}
              <span className="block min-w-0 truncate">
                {selectedDisplay ?? (loading ? loadingLabel : placeholder)}
              </span>
            </span>
            <span className="ml-2 flex shrink-0 items-center gap-1.5">
              {loading && selectedOption && <Spinner className="size-3 text-muted-foreground" />}
              <ChevronDownIcon className="size-4 text-muted-foreground" />
            </span>
          </Button>
        </PopoverTrigger>
        <PopoverContent
          side="bottom"
          align="start"
          collisionPadding={8}
          className="flex max-h-[min(20rem,var(--radix-popover-content-available-height))] w-[var(--radix-popover-trigger-width)] min-w-60 max-w-[var(--radix-popover-content-available-width)] flex-col gap-0 overflow-hidden p-0"
          onOpenAutoFocus={(event) => {
            event.preventDefault()
            inputRef.current?.focus()
          }}
        >
          <div className="sticky top-0 z-10 flex items-center gap-2 border-b border-border bg-popover px-2.5 py-1.5">
            <SearchIcon className="size-4 shrink-0 text-muted-foreground" />
            <Input
              ref={inputRef}
              type="search"
              aria-label={searchPlaceholder}
              aria-controls={listboxId}
              aria-activedescendant={active >= 0 ? `${listboxId}-option-${active}` : undefined}
              placeholder={searchPlaceholder}
              autoComplete="off"
              spellCheck={false}
              value={query}
              onChange={(event) => {
                setQuery(event.target.value)
                setActiveIndex(0)
              }}
              onKeyDown={handleKeyDown}
              className="h-7 border-0 bg-transparent px-0 py-0 text-sm shadow-none focus-visible:ring-0 dark:bg-transparent"
            />
          </div>
          <div
            id={listboxId}
            role="listbox"
            aria-label={ariaLabel}
            onWheel={(event) => event.stopPropagation()}
            className="max-h-60 overflow-y-auto overscroll-contain p-1"
          >
            {loading && options.length === 0 ? (
              <div className="flex items-center gap-2 px-2 py-3 text-xs text-muted-foreground">
                <Spinner className="size-3.5" />
                <span>{loadingLabel}</span>
              </div>
            ) : (
              <>
                {filtered.map((option, index) => {
                  const selected = option.value === value
                  return (
                    <div
                      key={option.value}
                      id={`${listboxId}-option-${index}`}
                      role="option"
                      aria-selected={selected}
                      data-slot="voice-select-option"
                      tabIndex={-1}
                      title={option.note ? `${option.label} · ${option.note}` : option.label}
                      onMouseEnter={() => setActiveIndex(index)}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => choose(option.value)}
                      className={cn(
                        "relative flex w-full cursor-default flex-col rounded-md py-1.5 pr-8 pl-2 text-sm outline-hidden select-none",
                        index === active && "bg-accent text-accent-foreground",
                      )}
                    >
                      <span className="truncate">{option.label}</span>
                      {option.note && (
                        <span className="truncate text-[11px] text-muted-foreground">{option.note}</span>
                      )}
                      {selected && <CheckIcon className="pointer-events-none absolute top-2 right-2 size-4" />}
                    </div>
                  )
                })}
                {showCustomOption && (
                  <div
                    id={`${listboxId}-option-${filtered.length}`}
                    role="option"
                    aria-selected={false}
                    data-slot="voice-select-custom-option"
                    tabIndex={-1}
                    onMouseEnter={() => setActiveIndex(filtered.length)}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => choose(trimmedQuery)}
                    className={cn(
                      "relative flex w-full cursor-default items-center rounded-md py-1.5 px-2 text-xs font-medium outline-hidden select-none",
                      active === filtered.length && "bg-accent text-accent-foreground",
                    )}
                  >
                    <span className="truncate">
                      {customLabelTemplate.replace("{value}", trimmedQuery)}
                    </span>
                  </div>
                )}
                {filtered.length === 0 && !showCustomOption && (
                  <p className="px-2 py-2.5 text-xs text-muted-foreground">
                    {options.length === 0 ? emptyHint : searchEmptyLabel}
                  </p>
                )}
              </>
            )}
          </div>
        </PopoverContent>
      </Popover>
      {error && <p className="text-[11px] text-destructive">{error}</p>}
    </div>
  )
}

export type VoiceConfigCatalogProps = {
  ttsModels: readonly string[]
  decisionModels: readonly string[]
  voices: readonly VoiceOption[]
  voicesModel: string
  loadingTts: boolean
  loadingDecision: boolean
  loadingVoices: boolean
  ttsError?: string | null
  decisionError?: string | null
  voicesError?: string | null
  fillersEnabled?: boolean
  onFillersEnabledChange?: (enabled: boolean) => void
  fillerProgress?: FillerProgress
}

function VoicePresetSummaryCard({
  language,
  settings,
  onNavigatePreset,
}: {
  language: VoiceLanguage
  settings: VoiceSettings
  onNavigatePreset?: () => void
}) {
  const t = voiceCopy(language)
  const sttMissing = !settings.effective_stt_model.trim()

  return (
    <div
      className={cn(
        "flex flex-col gap-2.5 rounded-xl border px-3.5 py-3",
        sttMissing
          ? "border-amber-500/45 bg-amber-500/5"
          : "border-border/80 bg-muted/20",
      )}
      data-slot="voice-preset-summary"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <SlidersHorizontalIcon className="size-3.5 shrink-0 text-muted-foreground" />
          <span className="truncate text-sm font-medium">{t.voicePresetTitle}</span>
        </div>
        <Button asChild size="sm" variant="outline" className="h-7 shrink-0 px-2.5 text-xs" data-slot="voice-preset-edit-link">
          <Link to="/presets?edit=voice" onClick={() => onNavigatePreset?.()}>
            <span>{t.voicePresetEdit}</span>
            <ArrowUpRightIcon className="size-3" />
          </Link>
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11px] text-muted-foreground">
        <span>
          {t.voicePresetModelLabel}: <strong className="font-medium text-foreground">{settings.effective_router_model || t.voicePresetUnset}</strong>
        </span>
        <span>
          {t.voicePresetEffortLabel}: <strong className="font-medium text-foreground">{settings.router_reasoning_effort}</strong>
        </span>
        <span>
          {t.voicePresetSttLabel}:{" "}
          <strong className={cn("font-medium", sttMissing ? "text-amber-600 dark:text-amber-400" : "text-foreground")}>
            {settings.effective_stt_model || t.voicePresetUnset}
          </strong>
        </span>
      </div>
      <p className={cn("text-xs", sttMissing ? "text-amber-700 dark:text-amber-300" : "text-muted-foreground")}>
        {sttMissing ? t.voicePresetSttMissing : t.voicePresetHint}
      </p>
    </div>
  )
}

function VoiceConfigFields({
  language,
  settings,
  draft,
  onChange,
  ttsModels,
  decisionModels,
  voices,
  loadingTts,
  loadingDecision,
  loadingVoices,
  ttsError,
  decisionError,
  voicesError,
  fillersEnabled,
  onFillersEnabledChange,
  fillerProgress,
  onTestVoice,
  testingVoice,
  onNavigatePreset,
}: VoiceConfigCatalogProps & {
  language: VoiceLanguage
  settings: VoiceSettings
  draft: VoiceSettingsDraft
  onChange: (next: VoiceSettingsDraft) => void
  onTestVoice: () => void
  testingVoice: boolean
  onNavigatePreset?: () => void
}) {
  const t = voiceCopy(language)
  const wakeText = draft.wake_words.join(", ")

  const ttsOptions = useMemo<SelectableVoiceOption[]>(
    () => ttsModels.map((model) => ({ value: model, label: model })),
    [ttsModels],
  )
  const voiceOptions = useMemo<SelectableVoiceOption[]>(
    () => voices.map((voice) => ({ value: voice.id, label: voice.name, note: voice.note })),
    [voices],
  )
  const decisionOptions = useMemo<SelectableVoiceOption[]>(() => {
    const merged = decisionModels.includes(DEFAULT_FILLER_DECISION_MODEL)
      ? [...decisionModels]
      : [DEFAULT_FILLER_DECISION_MODEL, ...decisionModels]
    return [
      { value: DECISION_OFF_SENTINEL, label: t.fillerDecisionOff },
      ...merged.map((model) => ({ value: model, label: model })),
    ]
  }, [decisionModels, t.fillerDecisionOff])

  return (
    <div className="grid gap-4">
      <VoicePresetSummaryCard
        language={language}
        settings={settings}
        onNavigatePreset={onNavigatePreset}
      />

      <div className="grid gap-3.5">
        <p className="text-[11px] font-medium tracking-[0.12em] text-muted-foreground/80 uppercase">
          {t.sectionChannels}
        </p>
        <div className="grid gap-3.5 sm:grid-cols-2">
          <div className="flex min-w-0 flex-col gap-1.5">
            <div className="flex min-h-6 min-w-0 items-center">
              <Label htmlFor="voice-tts-select">{t.ttsModel}</Label>
            </div>
            <VoiceSearchSelect
              id="voice-tts-select"
              ariaLabel={t.ttsModel}
              value={draft.tts_model}
              options={ttsOptions}
              placeholder={t.pickModel}
              searchPlaceholder={t.searchModelPlaceholder}
              emptyHint={t.noModelsAvailable}
              loadingLabel={t.loadingModels}
              loading={loadingTts}
              error={ttsError ? `${t.catalogLoadFailed}: ${ttsError}` : null}
              customLabelTemplate={t.useCustomValue}
              searchEmptyLabel={t.searchEmpty}
              onChange={(value) =>
                onChange({
                  ...draft,
                  tts_model: value,
                  tts_voice: value === draft.tts_model ? draft.tts_voice : "",
                })
              }
            />
          </div>

          <div className="flex min-w-0 flex-col gap-1.5">
            <div className="flex min-h-6 min-w-0 items-center justify-between gap-2">
              <Label htmlFor="voice-voice-select" className="min-w-0 truncate">{t.ttsVoice}</Label>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                className="h-6 shrink-0 px-2 text-xs"
                disabled={testingVoice || loadingVoices || !draft.tts_model || !draft.tts_voice}
                onClick={onTestVoice}
              >
                {testingVoice ? <Spinner className="mr-1 size-3" /> : <Volume2Icon className="mr-1 size-3" />}
                {t.testVoice}
              </Button>
            </div>
            <VoiceSearchSelect
              id="voice-voice-select"
              ariaLabel={t.ttsVoice}
              value={draft.tts_voice}
              options={voiceOptions}
              placeholder={t.pickVoice}
              searchPlaceholder={t.searchVoicePlaceholder}
              emptyHint={t.noVoicesAvailable}
              loadingLabel={t.loadingVoices}
              loading={loadingVoices}
              error={voicesError ? `${t.voicesLoadFailed}: ${voicesError}` : null}
              customLabelTemplate={t.useCustomValue}
              searchEmptyLabel={t.searchEmpty}
              onChange={(value) => onChange({ ...draft, tts_voice: value })}
            />
          </div>
        </div>
      </div>

      <div className="grid gap-3.5 border-t border-border/60 pt-4">
        <p className="text-[11px] font-medium tracking-[0.12em] text-muted-foreground/80 uppercase">
          {t.sectionBehavior}
        </p>

        <div className="flex min-w-0 flex-col gap-1.5">
          <Label htmlFor="voice-wake-words">{t.wakeWords}</Label>
          <Input
            id="voice-wake-words"
            value={wakeText}
            onChange={(event) =>
              onChange({
                ...draft,
                wake_words: event.target.value
                  .split(/[,，]/)
                  .map((s) => s.trim())
                  .filter((s) => s.length > 0),
              })
            }
            placeholder="Cybion, 赛比翁"
          />
          <p className="text-xs text-muted-foreground">{t.wakeWordsHint}</p>
        </div>

        <div
          className="flex flex-col gap-3 rounded-xl border border-border/80 bg-muted/20 px-3.5 py-3"
          data-slot="voice-fillers-setting"
        >
          {onFillersEnabledChange && (
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-medium">{t.fillersLabel}</span>
                  <Badge variant={fillersEnabled ? "secondary" : "outline"} className="font-mono text-[10px]">
                    {!fillersEnabled
                      ? t.fillersDisabled
                      : fillerProgress?.warming
                        ? t.fillersWarming
                            .replace("{ready}", String(fillerProgress.ready))
                            .replace("{total}", String(fillerProgress.total))
                        : t.fillersCached
                            .replace("{ready}", String(fillerProgress?.ready ?? 0))
                            .replace("{total}", String(fillerProgress?.total ?? 0))}
                  </Badge>
                </div>
                <p className="mt-0.5 text-xs text-muted-foreground">{t.fillersHint}</p>
              </div>
              <Button
                type="button"
                size="sm"
                variant={fillersEnabled ? "secondary" : "outline"}
                aria-pressed={Boolean(fillersEnabled)}
                onClick={() => onFillersEnabledChange(!fillersEnabled)}
                data-slot="voice-fillers-toggle"
              >
                {fillersEnabled ? "ON" : "OFF"}
              </Button>
            </div>
          )}

          <div className="flex min-w-0 flex-col gap-1.5">
            <Label htmlFor="voice-filler-decision-select">{t.fillerDecisionModel}</Label>
            <VoiceSearchSelect
              id="voice-filler-decision-select"
              ariaLabel={t.fillerDecisionModel}
              value={draft.filler_decision_model || DECISION_OFF_SENTINEL}
              options={decisionOptions}
              placeholder={t.fillerDecisionOff}
              searchPlaceholder={t.searchModelPlaceholder}
              emptyHint={t.noModelsAvailable}
              loadingLabel={t.loadingModels}
              loading={loadingDecision}
              error={decisionError ? `${t.catalogLoadFailed}: ${decisionError}` : null}
              customLabelTemplate={t.useCustomValue}
              searchEmptyLabel={t.searchEmpty}
              onChange={(value) =>
                onChange({
                  ...draft,
                  filler_decision_model: value === DECISION_OFF_SENTINEL ? "" : value,
                })
              }
            />
            <p className="text-xs text-muted-foreground">{t.fillerDecisionModelHint}</p>
          </div>
        </div>
      </div>
    </div>
  )
}

export function VoiceSetupCard(props: VoiceConfigCatalogProps & {
  language: VoiceLanguage
  settings: VoiceSettings
  saving: boolean
  testingVoice: boolean
  onSave: (draft: VoiceSettingsDraft) => void
  onTestVoice: (model: string, voice: string) => void
  onTtsModelChange: (model: string) => void
  onNavigateConfig?: () => void
}) {
  const {
    language,
    settings,
    ttsModels,
    voices,
    voicesModel,
    loadingVoices,
    saving,
    onSave,
    onTestVoice,
    onTtsModelChange,
  } = props
  const t = voiceCopy(language)
  const [draft, setDraft] = useState<VoiceSettingsDraft>({
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    wake_words: settings.wake_words,
    filler_decision_model: settings.filler_decision_model ?? DEFAULT_FILLER_DECISION_MODEL,
  })

  useEffect(() => {
    onTtsModelChange(draft.tts_model)
  }, [draft.tts_model, onTtsModelChange])

  // Auto-fill first available TTS model during initial setup when still blank.
  useEffect(() => {
    setDraft((prev) => {
      const nextTts = prev.tts_model || ttsModels[0] || ""
      if (nextTts === prev.tts_model) return prev
      return { ...prev, tts_model: nextTts }
    })
  }, [ttsModels])

  // Auto-select the first valid voice once the selected TTS model's voices finish loading.
  useEffect(() => {
    if (loadingVoices || !draft.tts_model || voicesModel !== draft.tts_model || voices.length === 0) return
    setDraft((prev) => {
      if (prev.tts_model !== voicesModel) return prev
      if (prev.tts_voice && voices.some((v) => v.id === prev.tts_voice)) return prev
      return { ...prev, tts_voice: voices[0].id }
    })
  }, [draft.tts_model, loadingVoices, voices, voicesModel])

  return (
    <Card data-slot="voice-setup-card">
      <CardHeader>
        <CardTitle>{t.setupTitle}</CardTitle>
        <CardDescription>{t.setupDescription}</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        {!settings.norm_configured && (
          <Alert variant="destructive">
            <AlertCircleIcon className="size-4" />
            <AlertTitle>{t.setupTitle}</AlertTitle>
            <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
              <span>{t.setupNormMissing}</span>
              <Button asChild size="sm" variant="outline">
                <Link to="/configuration" onClick={() => props.onNavigateConfig?.()}>{t.setupOpenConfig}</Link>
              </Button>
            </AlertDescription>
          </Alert>
        )}

        <VoiceConfigFields
          {...props}
          draft={draft}
          onChange={setDraft}
          onTestVoice={() => onTestVoice(draft.tts_model, draft.tts_voice)}
          onNavigatePreset={props.onNavigateConfig}
        />

        <div className="flex justify-end">
          <Button
            type="button"
            disabled={saving || !settings.norm_configured || !draft.tts_model || !draft.tts_voice}
            onClick={() => onSave(draft)}
          >
            {saving ? t.saving : t.saveSettings}
          </Button>
        </div>
      </CardContent>
    </Card>
  )
}

export function VoiceSettingsDialog(props: VoiceConfigCatalogProps & {
  open: boolean
  onOpenChange: (open: boolean) => void
  language: VoiceLanguage
  settings: VoiceSettings
  saving: boolean
  testingVoice: boolean
  onSave: (draft: VoiceSettingsDraft) => void
  onTestVoice: (model: string, voice: string) => void
  onTtsModelChange: (model: string) => void
}) {
  const {
    open,
    onOpenChange,
    language,
    settings,
    voices,
    voicesModel,
    loadingVoices,
    saving,
    onSave,
    onTestVoice,
    onTtsModelChange,
  } = props
  const t = voiceCopy(language)
  const wasOpenRef = useRef(false)
  const [draft, setDraft] = useState<VoiceSettingsDraft>({
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    wake_words: settings.wake_words,
    filler_decision_model: settings.filler_decision_model ?? DEFAULT_FILLER_DECISION_MODEL,
  })

  useEffect(() => {
    if (open && !wasOpenRef.current) {
      setDraft({
        tts_model: settings.tts_model,
        tts_voice: settings.tts_voice,
        wake_words: settings.wake_words,
        filler_decision_model: settings.filler_decision_model ?? DEFAULT_FILLER_DECISION_MODEL,
      })
    }
    wasOpenRef.current = open
  }, [open, settings])

  useEffect(() => {
    if (open) onTtsModelChange(draft.tts_model)
  }, [open, draft.tts_model, onTtsModelChange])

  useEffect(() => {
    if (!open || loadingVoices || !draft.tts_model || voicesModel !== draft.tts_model || voices.length === 0) return
    setDraft((prev) => {
      if (prev.tts_model !== voicesModel) return prev
      if (prev.tts_voice && voices.some((v) => v.id === prev.tts_voice)) return prev
      return { ...prev, tts_voice: voices[0].id }
    })
  }, [open, draft.tts_model, loadingVoices, voices, voicesModel])

  const canSave = Boolean(draft.tts_model.trim() && draft.tts_voice.trim())

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="bg-card sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t.settings}</DialogTitle>
          <DialogDescription>{t.setupDescription}</DialogDescription>
        </DialogHeader>
        <VoiceConfigFields
          {...props}
          draft={draft}
          onChange={setDraft}
          onTestVoice={() => onTestVoice(draft.tts_model, draft.tts_voice)}
          onNavigatePreset={() => onOpenChange(false)}
        />
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
            {t.close}
          </Button>
          <Button type="button" disabled={saving || !canSave} onClick={() => onSave(draft)}>
            {saving ? t.saving : t.saveSettings}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

export function VoiceSettingsPanel(props: VoiceConfigCatalogProps & {
  active: boolean
  language: VoiceLanguage
  settings: VoiceSettings
  saving: boolean
  testingVoice: boolean
  onSave: (draft: VoiceSettingsDraft) => void
  onCancel?: () => void
  onNavigateConfig?: () => void
  onTestVoice: (model: string, voice: string) => void
  onTtsModelChange: (model: string) => void
}) {
  const {
    active,
    language,
    settings,
    voices,
    voicesModel,
    loadingVoices,
    saving,
    onSave,
    onCancel,
    onTestVoice,
    onTtsModelChange,
  } = props
  const t = voiceCopy(language)
  const wasActiveRef = useRef(false)
  const [draft, setDraft] = useState<VoiceSettingsDraft>({
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    wake_words: settings.wake_words,
    filler_decision_model: settings.filler_decision_model ?? DEFAULT_FILLER_DECISION_MODEL,
  })

  useEffect(() => {
    if (active && !wasActiveRef.current) {
      setDraft({
        tts_model: settings.tts_model,
        tts_voice: settings.tts_voice,
        wake_words: settings.wake_words,
        filler_decision_model: settings.filler_decision_model ?? DEFAULT_FILLER_DECISION_MODEL,
      })
    }
    wasActiveRef.current = active
  }, [active, settings])

  useEffect(() => {
    if (active) onTtsModelChange(draft.tts_model)
  }, [active, draft.tts_model, onTtsModelChange])

  useEffect(() => {
    if (!active || loadingVoices || !draft.tts_model || voicesModel !== draft.tts_model || voices.length === 0) return
    setDraft((prev) => {
      if (prev.tts_model !== voicesModel) return prev
      if (prev.tts_voice && voices.some((v) => v.id === prev.tts_voice)) return prev
      return { ...prev, tts_voice: voices[0].id }
    })
  }, [active, draft.tts_model, loadingVoices, voices, voicesModel])

  const canSave = Boolean(draft.tts_model.trim() && draft.tts_voice.trim())

  return (
    <div className="flex flex-col gap-4" data-slot="voice-settings-panel">
      {!settings.norm_configured && (
        <Alert variant="destructive">
          <AlertCircleIcon className="size-4" />
          <AlertTitle>{t.setupTitle}</AlertTitle>
          <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
            <span>{t.setupNormMissing}</span>
            <Button asChild size="sm" variant="outline">
              <Link to="/configuration" onClick={() => props.onNavigateConfig?.()}>{t.setupOpenConfig}</Link>
            </Button>
          </AlertDescription>
        </Alert>
      )}
      <VoiceConfigFields
        {...props}
        draft={draft}
        onChange={setDraft}
        onTestVoice={() => onTestVoice(draft.tts_model, draft.tts_voice)}
        onNavigatePreset={props.onNavigateConfig}
      />
      <div className="flex justify-end gap-2 border-t border-border pt-3">
        {onCancel && (
          <Button type="button" variant="outline" onClick={onCancel}>
            {t.close}
          </Button>
        )}
        <Button type="button" disabled={saving || !canSave} onClick={() => onSave(draft)}>
          {saving ? t.saving : t.saveSettings}
        </Button>
      </div>
    </div>
  )
}
