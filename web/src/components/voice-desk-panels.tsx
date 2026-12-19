import { useEffect, useState } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  ExternalLinkIcon,
  RadioIcon,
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"
import { cn } from "@zccz14/cybion-components/internal"
import {
  sortVoiceThreads,
  voiceCopy,
  type DeskMeterState,
  type VoiceLanguage,
  type VoiceOption,
  type VoiceSettings,
  type VoiceThreadSummary,
} from "@/lib/voice-desk"

export type VoiceSettingsDraft = {
  stt_model: string
  tts_model: string
  tts_voice: string
  router_model: string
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
}: {
  threads: readonly VoiceThreadSummary[]
  focusThreadId: string | null
  queuedCount: number
  language: VoiceLanguage
  hideHeader?: boolean
  onSelectFocus: (threadId: string | null) => void
  onStopThread: (threadId: string) => void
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
                      <Link to={`/threads/${thread.id}`}>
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

function VoiceConfigFields({
  language,
  draft,
  onChange,
  sttModels,
  ttsModels,
  chatModels,
  voices,
  loadingVoices,
  onTestVoice,
  testingVoice,
}: {
  language: VoiceLanguage
  draft: VoiceSettingsDraft
  onChange: (next: VoiceSettingsDraft) => void
  sttModels: readonly string[]
  ttsModels: readonly string[]
  chatModels: readonly string[]
  voices: readonly VoiceOption[]
  loadingVoices: boolean
  onTestVoice: () => void
  testingVoice: boolean
}) {
  const t = voiceCopy(language)
  const wakeText = draft.wake_words.join(", ")

  return (
    <div className="grid gap-4">
      <div className="grid gap-4 sm:grid-cols-2">
        <div className="grid gap-1.5">
          <Label htmlFor="voice-stt-select">{t.sttModel}</Label>
          {sttModels.length > 0 ? (
            <Select
              value={draft.stt_model || ""}
              onValueChange={(value) => onChange({ ...draft, stt_model: value })}
            >
              <SelectTrigger id="voice-stt-select">
                <SelectValue placeholder={t.pickModel} />
              </SelectTrigger>
              <SelectContent>
                {sttModels.map((model) => (
                  <SelectItem key={model} value={model}>{model}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          ) : (
            <Input
              id="voice-stt-select"
              value={draft.stt_model}
              onChange={(event) => onChange({ ...draft, stt_model: event.target.value })}
              placeholder="qwen3-asr-flash / whisper-1"
            />
          )}
        </div>

        <div className="grid gap-1.5">
          <Label htmlFor="voice-tts-select">{t.ttsModel}</Label>
          {ttsModels.length > 0 ? (
            <Select
              value={draft.tts_model || ""}
              onValueChange={(value) => onChange({ ...draft, tts_model: value, tts_voice: "" })}
            >
              <SelectTrigger id="voice-tts-select">
                <SelectValue placeholder={t.pickModel} />
              </SelectTrigger>
              <SelectContent>
                {ttsModels.map((model) => (
                  <SelectItem key={model} value={model}>{model}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          ) : (
            <Input
              id="voice-tts-select"
              value={draft.tts_model}
              onChange={(event) => onChange({ ...draft, tts_model: event.target.value })}
              placeholder="qwen3-tts-flash / tts-1"
            />
          )}
        </div>
      </div>

      <div className="grid gap-4 sm:grid-cols-2">
        <div className="grid gap-1.5">
          <div className="flex items-center justify-between">
            <Label htmlFor="voice-voice-select">{t.ttsVoice}</Label>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              className="h-6 px-2 text-xs"
              disabled={testingVoice || !draft.tts_model || !draft.tts_voice}
              onClick={onTestVoice}
            >
              {testingVoice ? <Spinner className="mr-1 size-3" /> : <Volume2Icon className="mr-1 size-3" />}
              {t.testVoice}
            </Button>
          </div>
          {loadingVoices ? (
            <div className="flex h-9 items-center gap-2 rounded-md border border-border px-3 text-xs text-muted-foreground">
              <Spinner className="size-3.5" />
              <span>{t.pickVoice}</span>
            </div>
          ) : voices.length > 0 ? (
            <Select
              value={draft.tts_voice || ""}
              onValueChange={(value) => onChange({ ...draft, tts_voice: value })}
            >
              <SelectTrigger id="voice-voice-select">
                <SelectValue placeholder={t.pickVoice} />
              </SelectTrigger>
              <SelectContent>
                {voices.map((voice) => (
                  <SelectItem key={voice.id} value={voice.id}>
                    {voice.note ? `${voice.name} · ${voice.note}` : voice.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          ) : (
            <Input
              id="voice-voice-select"
              value={draft.tts_voice}
              onChange={(event) => onChange({ ...draft, tts_voice: event.target.value })}
              placeholder="Cherry / alloy"
            />
          )}
        </div>

        <div className="grid gap-1.5">
          <Label htmlFor="voice-router-select">{t.routerModel}</Label>
          <Select
            value={draft.router_model || DEFAULT_MODEL_SENTINEL}
            onValueChange={(value) =>
              onChange({ ...draft, router_model: value === DEFAULT_MODEL_SENTINEL ? "" : value })
            }
          >
            <SelectTrigger id="voice-router-select">
              <SelectValue placeholder={t.useDefaultModel} />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={DEFAULT_MODEL_SENTINEL}>{t.useDefaultModel}</SelectItem>
              {chatModels.map((model) => (
                <SelectItem key={model} value={model}>{model}</SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      <div className="grid gap-1.5">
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
  )
}

export function VoiceSetupCard({
  language,
  settings,
  sttModels,
  ttsModels,
  chatModels,
  voices,
  loadingVoices,
  saving,
  testingVoice,
  onSave,
  onTestVoice,
  onTtsModelChange,
}: {
  language: VoiceLanguage
  settings: VoiceSettings
  sttModels: readonly string[]
  ttsModels: readonly string[]
  chatModels: readonly string[]
  voices: readonly VoiceOption[]
  loadingVoices: boolean
  saving: boolean
  testingVoice: boolean
  onSave: (draft: VoiceSettingsDraft) => void
  onTestVoice: (model: string, voice: string) => void
  onTtsModelChange: (model: string) => void
}) {
  const t = voiceCopy(language)
  const [draft, setDraft] = useState<VoiceSettingsDraft>({
    stt_model: settings.stt_model || settings.effective_stt_model,
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    router_model: settings.router_model,
    wake_words: settings.wake_words,
  })

  useEffect(() => {
    onTtsModelChange(draft.tts_model)
  }, [draft.tts_model, onTtsModelChange])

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
                <Link to="/configuration">{t.setupOpenConfig}</Link>
              </Button>
            </AlertDescription>
          </Alert>
        )}

        <VoiceConfigFields
          language={language}
          draft={draft}
          onChange={setDraft}
          sttModels={sttModels}
          ttsModels={ttsModels}
          chatModels={chatModels}
          voices={voices}
          loadingVoices={loadingVoices}
          testingVoice={testingVoice}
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

export function VoiceSettingsDialog({
  open,
  onOpenChange,
  language,
  settings,
  sttModels,
  ttsModels,
  chatModels,
  voices,
  loadingVoices,
  saving,
  testingVoice,
  onSave,
  onTestVoice,
  onTtsModelChange,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  language: VoiceLanguage
  settings: VoiceSettings
  sttModels: readonly string[]
  ttsModels: readonly string[]
  chatModels: readonly string[]
  voices: readonly VoiceOption[]
  loadingVoices: boolean
  saving: boolean
  testingVoice: boolean
  onSave: (draft: VoiceSettingsDraft) => void
  onTestVoice: (model: string, voice: string) => void
  onTtsModelChange: (model: string) => void
}) {
  const t = voiceCopy(language)
  const [draft, setDraft] = useState<VoiceSettingsDraft>({
    stt_model: settings.stt_model || settings.effective_stt_model,
    tts_model: settings.tts_model,
    tts_voice: settings.tts_voice,
    router_model: settings.router_model,
    wake_words: settings.wake_words,
  })

  useEffect(() => {
    if (open) {
      setDraft({
        stt_model: settings.stt_model || settings.effective_stt_model,
        tts_model: settings.tts_model,
        tts_voice: settings.tts_voice,
        router_model: settings.router_model,
        wake_words: settings.wake_words,
      })
    }
  }, [open, settings])

  useEffect(() => {
    if (open) onTtsModelChange(draft.tts_model)
  }, [open, draft.tts_model, onTtsModelChange])

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="bg-card sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t.settings}</DialogTitle>
          <DialogDescription>{t.setupDescription}</DialogDescription>
        </DialogHeader>
        <VoiceConfigFields
          language={language}
          draft={draft}
          onChange={setDraft}
          sttModels={sttModels}
          ttsModels={ttsModels}
          chatModels={chatModels}
          voices={voices}
          loadingVoices={loadingVoices}
          testingVoice={testingVoice}
          onTestVoice={() => onTestVoice(draft.tts_model, draft.tts_voice)}
        />
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
            {t.close}
          </Button>
          <Button type="button" disabled={saving} onClick={() => onSave(draft)}>
            {saving ? t.saving : t.saveSettings}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
