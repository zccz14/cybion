import { useEffect } from "react"
import {
  AlertCircleIcon,
  MicIcon,
  MicOffIcon,
  PhoneIcon,
  PhoneOffIcon,
  Volume2Icon,
  VolumeXIcon,
} from "lucide-react"
import { Alert, AlertDescription } from "../ui/alert"
import { Badge } from "../ui/badge"
import { Button } from "../ui/button"
import { useCybion } from "../provider"
import { useCybionVoice, type UseCybionVoiceOptions } from "../hooks/use-cybion-voice"
import type { VoiceAssistantState } from "../lib/voice-session"
import { cn } from "../lib/utils"

export type CybionVoiceAssistantProps = UseCybionVoiceOptions & {
  className?: string
}

const COPY = {
  zh: {
    idle: "待机",
    connecting: "连接中",
    listening: "聆听中",
    thinking: "思考中",
    working: "处理中",
    speaking: "播报中",
    muted: "已闭麦",
    outputMuted: "输出静音",
    live: "在线",
    startCall: "接通通话",
    endCall: "挂断通话",
    muteMic: "闭麦",
    unmuteMic: "开麦",
    muteOutput: "静音助手输出",
    unmuteOutput: "开启助手输出",
    emptyHint: "点击接通，直接开始语音对话",
    you: "你",
    assistant: "助手",
  },
  en: {
    idle: "Standby",
    connecting: "Connecting",
    listening: "Listening",
    thinking: "Thinking",
    working: "Working",
    speaking: "Speaking",
    muted: "Mic muted",
    outputMuted: "Audio muted",
    live: "Live",
    startCall: "Start call",
    endCall: "Hang up",
    muteMic: "Mute mic",
    unmuteMic: "Unmute mic",
    muteOutput: "Mute assistant audio",
    unmuteOutput: "Unmute assistant audio",
    emptyHint: "Tap to call and start speaking",
    you: "You",
    assistant: "Assistant",
  },
} as const

function barHeights(state: VoiceAssistantState, levels: readonly number[]): number[] {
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
    } else if (state === "connecting" || state === "thinking" || state === "working") {
      out.push(24 + Math.round(bell * 54))
    } else if (state === "speaking") {
      const ripple = 0.62 + 0.38 * Math.abs(Math.sin(i * 0.85))
      out.push(16 + Math.round(bell * 72 * ripple))
    } else {
      out.push(14 + Math.round(bell * 30))
    }
  }
  return out
}

/**
 * Drop-in monochrome full-duplex Cybion voice assistant.
 *
 * Render inside `CybionThreadProvider`. Optionally pass an existing `threadId`
 * or omit it so the first call creates a voice-preset Thread automatically.
 */
export function CybionVoiceAssistant({ className, ...options }: CybionVoiceAssistantProps) {
  const { language } = useCybion()
  const copy = COPY[language]
  const voice = useCybionVoice(options)

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null
      if (
        target &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)
      ) {
        return
      }
      if (event.code === "Space" && !event.repeat) {
        event.preventDefault()
        if (voice.state === "speaking") {
          voice.interrupt()
        } else {
          void voice.toggleCall()
        }
      } else if (event.key.toLowerCase() === "m" && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault()
        voice.toggleMute()
      } else if (event.key.toLowerCase() === "s" && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault()
        voice.toggleOutputMute()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [voice])

  const bars = barHeights(voice.state, voice.levels)
  const isLive = voice.state === "listening" || voice.state === "speaking"
  const isBusy =
    voice.state === "connecting" || voice.state === "thinking" || voice.state === "working"
  const dotClass = isLive
    ? "bg-emerald-500"
    : isBusy
      ? "bg-foreground animate-pulse"
      : voice.state === "muted"
        ? "bg-amber-500"
        : "bg-muted-foreground/45"

  const stateLabel = copy[voice.state]

  return (
    <div
      data-slot="cybion-voice-assistant"
      data-state={voice.state}
      className={cn(
        "flex w-full max-w-[24rem] flex-col items-center gap-5 rounded-2xl border border-border/70 bg-card p-5 text-card-foreground shadow-sm",
        className,
      )}
    >
      {/* Acoustic meter stage */}
      <div
        data-slot="voice-assistant-meter"
        className="relative flex w-full flex-col items-center justify-center gap-4 overflow-hidden rounded-xl bg-gradient-to-b from-muted/40 via-muted/15 to-transparent px-4 pt-5 pb-4"
      >
        <div
          aria-hidden="true"
          className={cn(
            "pointer-events-none absolute top-1/2 left-1/2 h-28 w-48 -translate-x-1/2 -translate-y-1/2 rounded-full blur-2xl transition-opacity duration-500",
            isLive
              ? "bg-foreground/[0.08] opacity-100"
              : isBusy
                ? "bg-foreground/[0.06] opacity-90"
                : "bg-foreground/[0.03] opacity-60",
          )}
        />

        <div className="relative flex flex-wrap items-center justify-center gap-2 text-[11px] font-medium tracking-[0.14em] uppercase">
          <span className="inline-flex items-center gap-2">
            <span className="relative flex size-2 items-center justify-center">
              {isLive && (
                <span className="absolute inline-flex size-full animate-ping rounded-full bg-emerald-500/60" />
              )}
              <span className={cn("relative size-1.5 rounded-full", dotClass)} />
            </span>
            <span className={cn("tabular-nums", isLive || isBusy ? "text-foreground" : "text-muted-foreground")}>
              {stateLabel}
            </span>
          </span>
          {voice.connected && (
            <Badge
              variant="outline"
              className="h-4 border-emerald-500/35 bg-emerald-500/10 px-1.5 text-[10px] font-medium tracking-normal text-emerald-600 normal-case dark:text-emerald-400"
            >
              {copy.live}
            </Badge>
          )}
          {voice.outputMuted && (
            <Badge
              variant="outline"
              data-slot="voice-assistant-output-muted"
              className="h-4 border-amber-500/40 bg-amber-500/10 px-1.5 text-[10px] font-medium tracking-normal text-amber-600 normal-case dark:text-amber-400"
            >
              {copy.outputMuted}
            </Badge>
          )}
        </div>

        <div
          aria-hidden="true"
          className="relative flex h-16 w-full max-w-[18rem] items-center justify-center gap-[3px]"
        >
          {bars.map((height, index) => {
            const distance = Math.abs(index - (bars.length - 1) / 2) / ((bars.length - 1) / 2)
            return (
              <span
                key={index}
                style={{ height: `${height}%` }}
                className={cn(
                  "w-[3px] rounded-full transition-[height,opacity,background-color] duration-150",
                  voice.state === "muted"
                    ? "bg-muted-foreground/25"
                    : isLive
                      ? distance < 0.45
                        ? "bg-foreground"
                        : "bg-foreground/65"
                      : isBusy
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

      {/* Compact live caption */}
      <div
        data-slot="voice-assistant-caption"
        className="flex min-h-[2.75rem] w-full items-center justify-center rounded-xl border border-border/50 bg-muted/25 px-3.5 py-2 text-center"
      >
        {voice.lastTranscript ? (
          <p className="line-clamp-2 text-xs leading-relaxed text-foreground">
            <span className="mr-1.5 font-medium text-muted-foreground">
              {voice.lastTranscript.role === "user" ? copy.you : copy.assistant}:
            </span>
            {voice.lastTranscript.text}
          </p>
        ) : (
          <p className="text-xs text-muted-foreground">{copy.emptyHint}</p>
        )}
      </div>

      {/* Symmetric telephone 3-key dock: Mute Mic | Call / Hang Up | Mute Output */}
      <div
        data-slot="voice-assistant-controls"
        className="flex items-center justify-center gap-5"
      >
        <Button
          type="button"
          variant={voice.muted ? "destructive" : "outline"}
          size="icon"
          aria-label={voice.muted ? copy.unmuteMic : copy.muteMic}
          aria-pressed={voice.muted}
          title={voice.muted ? copy.unmuteMic : copy.muteMic}
          onClick={voice.toggleMute}
          className="size-11 rounded-full"
        >
          {voice.muted ? <MicOffIcon className="size-4" /> : <MicIcon className="size-4" />}
        </Button>

        <Button
          type="button"
          variant={voice.active ? "destructive" : "default"}
          size="icon"
          aria-label={voice.active ? copy.endCall : copy.startCall}
          aria-pressed={voice.active}
          title={voice.active ? copy.endCall : copy.startCall}
          disabled={voice.state === "connecting"}
          onClick={() => void voice.toggleCall()}
          className="size-14 rounded-full shadow-sm"
        >
          {voice.active ? <PhoneOffIcon className="size-5" /> : <PhoneIcon className="size-5" />}
        </Button>

        <Button
          type="button"
          variant={voice.outputMuted ? "secondary" : "outline"}
          size="icon"
          aria-label={voice.outputMuted ? copy.unmuteOutput : copy.muteOutput}
          aria-pressed={voice.outputMuted}
          title={voice.outputMuted ? copy.unmuteOutput : copy.muteOutput}
          onClick={voice.toggleOutputMute}
          className="size-11 rounded-full"
        >
          {voice.outputMuted ? (
            <VolumeXIcon className="size-4" />
          ) : (
            <Volume2Icon className="size-4" />
          )}
        </Button>
      </div>

      {voice.error && (
        <Alert variant="destructive" className="w-full py-2.5 text-left">
          <AlertCircleIcon className="size-4" />
          <AlertDescription className="text-xs">{voice.error}</AlertDescription>
        </Alert>
      )}
    </div>
  )
}
