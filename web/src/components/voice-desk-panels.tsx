import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  CheckIcon,
  ChevronDownIcon,
  ExternalLinkIcon,
  RadioIcon,
  SearchIcon,
  SquareIcon,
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
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"
import { cn } from "@zccz14/cybion-components/internal"
import type { FillerProgress } from "@/lib/voice-fillers"
import {
  filterVoiceOptions,
  sortVoiceThreads,
  voiceCopy,
  type DeskMeterState,
  type SelectableVoiceOption,
  type VoiceLanguage,
  VOICE_REASONING_EFFORTS,
  type VoiceOption,
  type VoiceReasoningEffort,
  type VoiceSettings,
  type VoiceThreadSummary,
} from "@/lib/voice-desk"

export type VoiceSettingsDraft = {
  stt_model: string
  tts_model: string
  tts_voice: string
  router_model: string
  router_reasoning_effort: VoiceReasoningEffort
  wake_words: string[]
}

const DEFAULT_MODEL_SENTINEL = "__account_default__"

function meterBarHeights(state: DeskMeterState, levels: readonly number[]): number[] {
  const count = 24
  if (state === "listening" && levels.length === count) {
    return levels.map((v) => Math.max(14, Math.min(100, Math.round(v * 100))))
  }
  const out: number[] = []
  for (let i = 0; i < count; i += 1) {
    const distance = Math.abs(i - (count - 1) / 2) / ((count - 1) / 2)
    if (state === "muted") {
      out.push(10)
    } else if (state === "idle") {
      out.push(16 + Math.round((1 - distance) * 14))
    } else if (state === "hot_window") {
      out.push(24 + Math.round((1 - distance) * 28))
    } else if (state === "processing") {
      out.push(26 + ((i * 19) % 44))
    } else if (state === "speaking") {
      out.push(22 + Math.round((1 - distance * 0.7) * (35 + ((i * 23) % 40))))
    } else {
      out.push(18)
    }
  }
  return out
}

export function VoiceLevelMeter({
  state,
  levels,
  language,
  hotWindowSeconds,
}: {
  state: DeskMeterState
  levels: readonly number[]
  language: VoiceLanguage
  hotWindowSeconds: number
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

  return (
    <div
      className="flex flex-col items-center gap-3 rounded-lg border border-border bg-card/70 px-4 py-5"
      data-slot="voice-level-meter"
      data-state={state}
    >
      <div className="flex h-16 w-full max-w-md items-center justify-center gap-1" aria-hidden="true">
        {bars.map((height, index) => (
          <span
            key={index}
            style={{ height: `${height}%` }}
            className={cn(
              "w-1.5 rounded-xs transition-[height,opacity] duration-150",
              state === "muted"
                ? "bg-muted-foreground/30"
                : state === "listening" || state === "speaking"
                  ? "bg-foreground"
                  : state === "processing"
                    ? "bg-foreground/75 animate-pulse"
                    : state === "hot_window"
                      ? "bg-foreground/85"
                      : "bg-muted-foreground/45",
            )}
          />
        ))}
      </div>
      <div className="flex items-center gap-2 text-xs font-medium tracking-wide text-muted-foreground uppercase">
        <RadioIcon className={cn("size-3.5", state === "listening" || state === "speaking" ? "text-foreground" : "text-muted-foreground")} />
        <span className="tabular-nums text-foreground">{stateLabel}</span>
      </div>
    </div>
  )
}

export function VoiceThreadBoard({
  threads,
  focusThreadId,
  queuedCount,
  language,
  hideHeader = false,
  onSelectFocus,
  onStopThread,
  onOpenThread,
}: {
  threads: readonly VoiceThreadSummary[]
  focusThreadId: string | null
  queuedCount: number
  language: VoiceLanguage
  hideHeader?: boolean
  onSelectFocus: (threadId: string | null) => void
  onStopThread: (threadId: string) => void
  onOpenThread?: (threadId: string) => void
}) {
  const t = voiceCopy(language)
  const ordered = sortVoiceThreads(threads)

  const statusText = (thread: VoiceThreadSummary) => {
    if (thread.display_status === "blocked" || thread.blocked) return t.statusBlocked
    if (thread.display_status === "running" || thread.status === "running") return t.statusRunning
    if (thread.display_status === "failed" || thread.status === "failed") return t.statusFailed
    return t.statusIdle
  }

  return (
    <div className="flex flex-col gap-3" data-slot="voice-thread-board">
      {!hideHeader && (
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-medium tracking-wide text-muted-foreground uppercase">
            {t.globalBoard}
          </span>
          <div className="flex items-center gap-1.5">
            {queuedCount > 0 && (
              <Badge variant="outline" className="font-mono text-[11px] tabular-nums">
                {t.queuedBriefings.replace("{count}", String(queuedCount))}
              </Badge>
            )}
            <Badge variant="secondary" className="font-mono text-[11px] tabular-nums">
              {ordered.length}
            </Badge>
          </div>
        </div>
      )}

      <button
        type="button"
        onClick={() => onSelectFocus(null)}
        className={cn(
          "flex items-center justify-between rounded-md border px-3 py-2 text-left text-xs transition-colors",
          focusThreadId === null
            ? "border-foreground bg-accent text-foreground"
            : "border-border bg-card text-muted-foreground hover:bg-accent/50 hover:text-foreground",
        )}
      >
        <span className="truncate font-medium">{t.noFocus}</span>
        {focusThreadId === null && (
          <Badge variant="outline" className="shrink-0 text-[10px]">{t.focusLabel}</Badge>
        )}
      </button>

      {ordered.length === 0 ? (
        <p className="rounded-md border border-dashed border-border px-3 py-6 text-center text-xs text-muted-foreground">
          {t.globalBoardEmpty}
        </p>
      ) : (
        <div className="flex max-h-[28rem] flex-col gap-1.5 overflow-y-auto pr-0.5">
          {ordered.map((thread, idx) => {
            const focused = thread.id === focusThreadId
            const blocked = thread.display_status === "blocked" || thread.blocked
            const running = thread.display_status === "running" || thread.status === "running"
            return (
              <div
                key={thread.id}
                className={cn(
                  "group relative flex flex-col gap-1.5 rounded-md border p-2.5 transition-colors",
                  focused
                    ? "border-foreground bg-accent/80"
                    : "border-border bg-card hover:bg-accent/40",
                )}
              >
                <button
                  type="button"
                  onClick={() => onSelectFocus(thread.id)}
                  className="flex flex-col gap-1 text-left focus-visible:outline-none"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate text-sm font-medium text-foreground">
                      <span className="mr-1.5 font-mono text-[11px] text-muted-foreground tabular-nums">
                        {idx < 9 ? `${idx + 1}` : "·"}
                      </span>
                      {thread.title}
                    </span>
                    <Badge
                      variant={blocked ? "destructive" : running ? "default" : "outline"}
                      className="shrink-0 text-[10px]"
                    >
                      {statusText(thread)}
                    </Badge>
                  </div>
                  {thread.latest_preview && (
                    <p className="line-clamp-2 text-xs text-muted-foreground">
                      {thread.latest_preview}
                    </p>
                  )}
                </button>
                <div className="flex items-center justify-between gap-2 pt-0.5">
                  <span className="text-[11px] text-muted-foreground">
                    {focused ? t.focusLabel : thread.running_summary ?? ""}
                  </span>
                  <div className="flex items-center gap-1">
                    {running && (
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        className="h-6 px-2 text-[11px]"
                        onClick={() => onStopThread(thread.id)}
                      >
                        <SquareIcon className="mr-1 size-3" />
                        {t.stopThread}
                      </Button>
                    )}
                    <Button
                      asChild
                      size="sm"
                      variant="ghost"
                      className="h-6 px-2 text-[11px]"
                    >
                      <Link to={`/threads/${thread.id}`} onClick={() => onOpenThread?.(thread.id)}>
                        {t.openThread}
                        <ExternalLinkIcon className="ml-1 size-3" />
                      </Link>
                    </Button>
                  </div>
                </div>
              </div>
            )
          })}
        </div>
      )}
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

  return (
    <div className="flex flex-col gap-1">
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
            className="w-full justify-between px-2.5 font-normal"
          >
            <span className={cn("flex min-w-0 items-center gap-2 truncate", !selectedOption && "text-muted-foreground")}>
              {loading && !selectedOption && <Spinner className="size-3.5 shrink-0" />}
              <span className="truncate">
                {selectedOption
                  ? selectedOption.note
                    ? `${selectedOption.label} · ${selectedOption.note}`
                    : selectedOption.label
                  : loading
                    ? loadingLabel
                    : placeholder}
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

type VoiceConfigCatalogProps = {
  sttModels: readonly string[]
  ttsModels: readonly string[]
  chatModels: readonly string[]
  voices: readonly VoiceOption[]
  voicesModel: string
  loadingStt: boolean
  loadingTts: boolean
  loadingChat: boolean
  loadingVoices: boolean
  sttError?: string | null
  ttsError?: string | null
  chatError?: string | null
  voicesError?: string | null
  fillersEnabled?: boolean
  onFillersEnabledChange?: (enabled: boolean) => void
  fillerProgress?: FillerProgress
}

function VoiceConfigFields({
  language,
  draft,
  onChange,
  sttModels,
  ttsModels,
  chatModels,
  voices,
  loadingStt,
  loadingTts,
  loadingChat,
  loadingVoices,
  sttError,
  ttsError,
  chatError,
  voicesError,
  fillersEnabled,
  onFillersEnabledChange,
  fillerProgress,
  onTestVoice,
  testingVoice,
}: VoiceConfigCatalogProps & {
  language: VoiceLanguage
  draft: VoiceSettingsDraft
  onChange: (next: VoiceSettingsDraft) => void
  onTestVoice: () => void
  testingVoice: boolean
}) {
  const t = voiceCopy(language)
  const wakeText = draft.wake_words.join(", ")

  const sttOptions = useMemo<SelectableVoiceOption[]>(
    () => sttModels.map((model) => ({ value: model, label: model })),
    [sttModels],
  )
  const ttsOptions = useMemo<SelectableVoiceOption[]>(
    () => ttsModels.map((model) => ({ value: model, label: model })),
    [ttsModels],
  )
  const voiceOptions = useMemo<SelectableVoiceOption[]>(
    () => voices.map((voice) => ({ value: voice.id, label: voice.name, note: voice.note })),
    [voices],
  )
  const routerOptions = useMemo<SelectableVoiceOption[]>(
    () => [
      { value: DEFAULT_MODEL_SENTINEL, label: t.useDefaultModel },
      ...chatModels.map((model) => ({ value: model, label: model })),
    ],
    [chatModels, t.useDefaultModel],
  )

  return (
    <div className="grid gap-4">
      <div className="grid gap-4 sm:grid-cols-2">
        <div className="grid min-w-0 gap-1.5">
          <Label htmlFor="voice-stt-select">{t.sttModel}</Label>
          <VoiceSearchSelect
            id="voice-stt-select"
            ariaLabel={t.sttModel}
            value={draft.stt_model}
            options={sttOptions}
            placeholder={t.pickModel}
            searchPlaceholder={t.searchModelPlaceholder}
            emptyHint={t.noModelsAvailable}
            loadingLabel={t.loadingModels}
            loading={loadingStt}
            error={sttError ? `${t.catalogLoadFailed}: ${sttError}` : null}
            customLabelTemplate={t.useCustomValue}
            searchEmptyLabel={t.searchEmpty}
            onChange={(value) => onChange({ ...draft, stt_model: value })}
          />
        </div>

        <div className="grid min-w-0 gap-1.5">
          <Label htmlFor="voice-tts-select">{t.ttsModel}</Label>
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
      </div>

      <div className="grid gap-4 sm:grid-cols-2">
        <div className="grid min-w-0 gap-1.5">
          <div className="flex min-h-6 items-center justify-between">
            <Label htmlFor="voice-voice-select">{t.ttsVoice}</Label>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              className="h-6 px-2 text-xs"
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

        <div className="grid min-w-0 gap-1.5">
          <div className="flex min-h-6 items-center"><Label htmlFor="voice-router-select">{t.routerModel}</Label></div>
          <VoiceSearchSelect
            id="voice-router-select"
            ariaLabel={t.routerModel}
            value={draft.router_model || DEFAULT_MODEL_SENTINEL}
            options={routerOptions}
            placeholder={t.useDefaultModel}
            searchPlaceholder={t.searchModelPlaceholder}
            emptyHint={t.noModelsAvailable}
            loadingLabel={t.loadingModels}
            loading={loadingChat}
            error={chatError ? `${t.catalogLoadFailed}: ${chatError}` : null}
            customLabelTemplate={t.useCustomValue}
            searchEmptyLabel={t.searchEmpty}
            onChange={(value) =>
              onChange({ ...draft, router_model: value === DEFAULT_MODEL_SENTINEL ? "" : value })
            }
          />
        </div>
      </div>

      <div className="grid gap-4 sm:grid-cols-2">
        <div className="grid min-w-0 gap-1.5">
          <Label htmlFor="voice-effort-select">{t.routerReasoningEffort}</Label>
          <Select
            value={draft.router_reasoning_effort}
            onValueChange={(value) => onChange({ ...draft, router_reasoning_effort: value as VoiceReasoningEffort })}
          >
            <SelectTrigger id="voice-effort-select" aria-label={t.routerReasoningEffort} className="w-full min-w-0 [&_[data-slot=select-value]]:truncate">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {VOICE_REASONING_EFFORTS.map((effort) => (
                <SelectItem key={effort} value={effort}>
                  {effort === "none"
                    ? t.effortNone
                    : effort === "low"
                      ? t.effortLow
                      : effort === "medium"
                        ? t.effortMedium
                        : effort === "high"
                          ? t.effortHigh
                          : effort === "xhigh"
                            ? t.effortXhigh
                            : t.effortMax}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <p className="text-xs text-muted-foreground">{t.routerReasoningEffortHint}</p>
        </div>

        <div className="grid min-w-0 gap-1.5">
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
      </div>

      {onFillersEnabledChange && (
        <div
          className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-border bg-muted/20 px-3 py-2.5"
          data-slot="voice-fillers-setting"
        >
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
    sttModels,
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
    stt_model: settings.stt_model || settings.effective_stt_model,
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    router_model: settings.router_model,
    router_reasoning_effort: settings.router_reasoning_effort ?? "none",
    wake_words: settings.wake_words,
  })

  useEffect(() => {
    onTtsModelChange(draft.tts_model)
  }, [draft.tts_model, onTtsModelChange])

  // Auto-fill first available STT/TTS model during initial setup when still blank.
  useEffect(() => {
    setDraft((prev) => {
      const nextStt = prev.stt_model || sttModels[0] || ""
      const nextTts = prev.tts_model || ttsModels[0] || ""
      if (nextStt === prev.stt_model && nextTts === prev.tts_model) return prev
      return { ...prev, stt_model: nextStt, tts_model: nextTts }
    })
  }, [sttModels, ttsModels])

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
        />

        <div className="flex justify-end">
          <Button
            type="button"
            disabled={saving || !settings.norm_configured || !draft.stt_model || !draft.tts_model || !draft.tts_voice}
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
    stt_model: settings.stt_model || settings.effective_stt_model,
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    router_model: settings.router_model,
    router_reasoning_effort: settings.router_reasoning_effort ?? "none",
    wake_words: settings.wake_words,
  })

  // Only initialize draft when the dialog opens (false -> true), so background
  // 8s /api/voice/state polling never wipes unsaved model/voice edits.
  useEffect(() => {
    if (open && !wasOpenRef.current) {
      setDraft({
        stt_model: settings.stt_model || settings.effective_stt_model,
        tts_model: settings.tts_model,
        tts_voice: settings.tts_voice,
        router_model: settings.router_model,
        router_reasoning_effort: settings.router_reasoning_effort ?? "none",
        wake_words: settings.wake_words,
      })
    }
    wasOpenRef.current = open
  }, [open, settings])

  useEffect(() => {
    if (open) onTtsModelChange(draft.tts_model)
  }, [open, draft.tts_model, onTtsModelChange])

  // Auto-select the first valid voice when switching TTS models and voices finish loading.
  useEffect(() => {
    if (!open || loadingVoices || !draft.tts_model || voicesModel !== draft.tts_model || voices.length === 0) return
    setDraft((prev) => {
      if (prev.tts_model !== voicesModel) return prev
      if (prev.tts_voice && voices.some((v) => v.id === prev.tts_voice)) return prev
      return { ...prev, tts_voice: voices[0].id }
    })
  }, [open, draft.tts_model, loadingVoices, voices, voicesModel])

  const canSave = Boolean(draft.stt_model.trim() && draft.tts_model.trim() && draft.tts_voice.trim())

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
    stt_model: settings.stt_model || settings.effective_stt_model,
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    router_model: settings.router_model,
    router_reasoning_effort: settings.router_reasoning_effort ?? "none",
    wake_words: settings.wake_words,
  })

  useEffect(() => {
    if (active && !wasActiveRef.current) {
      setDraft({
        stt_model: settings.stt_model || settings.effective_stt_model,
        tts_model: settings.tts_model,
        tts_voice: settings.tts_voice,
        router_model: settings.router_model,
        router_reasoning_effort: settings.router_reasoning_effort ?? "none",
        wake_words: settings.wake_words,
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

  const canSave = Boolean(draft.stt_model.trim() && draft.tts_model.trim() && draft.tts_voice.trim())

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
