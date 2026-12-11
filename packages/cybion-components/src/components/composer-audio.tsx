import type { ReactNode, RefObject } from "react"
import { MicIcon, SendIcon } from "lucide-react"

import { VoiceWaveform } from "./voice-waveform"
import { Button } from "../ui/button"
import { Spinner } from "../ui/spinner"
import { audioDurationLabel } from "../lib/composer-audio"
import type { ComposerAudioPhase } from "../hooks/use-composer-audio"

const copy = {
  en: {
    record: "Record a voice message",
    send: "Send voice message",
    cancel: "Cancel recording",
    cancelLabel: "Cancel",
    starting: "Waiting for the microphone…",
    finalizing: "Preparing the recording…",
    elapsed: (label: string) => `Recording ${label}`,
  },
  zh: {
    record: "录制语音",
    send: "发送语音",
    cancel: "取消录音",
    cancelLabel: "取消",
    starting: "正在请求麦克风…",
    finalizing: "正在处理录音…",
    elapsed: (label: string) => `正在录音 ${label}`,
  },
} as const

export function ComposerAudio({
  children,
  stream,
  language,
  recording,
  phase,
  elapsed = 0,
  disabled,
  onStart,
  onSend,
  onCancel,
}: {
  children?: ReactNode
  stream?: RefObject<MediaStream | null>
  language: "en" | "zh"
  recording: boolean
  /// Defaults to the legacy boolean so an older host still renders correctly.
  phase?: ComposerAudioPhase
  elapsed?: number
  disabled: boolean
  onStart: () => Promise<boolean>
  onSend: () => void
  onCancel: () => void
}) {
  const t = copy[language]
  const current = phase ?? (recording ? "recording" : "idle")
  if (current === "idle") {
    const mic = <Button
      type="button" size="icon" className="size-[52px] rounded-full touch-manipulation"
      aria-label={t.record} title={t.record} disabled={disabled} onClick={() => void onStart()}
    >
      <MicIcon className="size-[26px]" />
    </Button>
    if (!children) return mic
    return <div className="relative [&_textarea]:max-h-[35dvh] [&_textarea]:min-h-[78px] [&_textarea]:resize-none [&_textarea]:rounded-2xl [&_textarea]:bg-card [&_textarea]:py-3 [&_textarea]:pr-[76px] [&_textarea]:pl-3.5">
      {children}
      <div className="absolute right-[13px] bottom-[13px] flex">{mic}</div>
    </div>
  }
  return <div className="flex min-w-0 flex-col gap-2 [&_textarea]:max-h-[25dvh] [&_textarea:placeholder-shown:not(:focus)]:hidden">
    {children}
    <div className="flex min-h-[78px] items-center gap-4 rounded-2xl border border-input bg-card px-3.5">
      <span role="status" className="flex items-center gap-2 text-[15px] font-medium tabular-nums">
        {current === "recording" ? <>
          <span aria-hidden className="size-2.5 rounded-full bg-destructive motion-safe:animate-pulse" />
          {t.elapsed(audioDurationLabel(elapsed))}
        </> : <>
          <Spinner className="size-4" />
          {current === "starting" ? t.starting : t.finalizing}
        </>}
      </span>
      {current === "recording" && stream && <VoiceWaveform stream={stream} />}
    </div>
    {current === "recording" && <div className="flex items-center justify-between gap-2">
      <Button type="button" className="h-11 rounded-xl px-4 text-[15px]" variant="outline" aria-label={t.cancel} onClick={onCancel}>
        {t.cancelLabel}
      </Button>
      <Button type="button" className="h-11 gap-2 rounded-xl px-4 text-[15px]" aria-label={t.send} disabled={disabled} onClick={onSend}>
        <SendIcon className="size-[18px]" />{t.send}
      </Button>
    </div>}
  </div>
}
