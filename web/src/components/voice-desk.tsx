import type { ReactNode } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  ArrowUpRightIcon,
  MessageSquareIcon,
  MicIcon,
  MicOffIcon,
  RadioIcon,
  RotateCcwIcon,
  Settings2Icon,
  SkipForwardIcon,
  SquareIcon,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Spinner } from "@/components/ui/spinner"
import { cn, errorMessage } from "@zccz14/cybion-components/internal"
import {
  VoiceLevelMeter,
  VoiceSettingsDialog,
  VoiceSettingsPanel,
  VoiceSetupCard,
} from "@/components/voice-desk-panels"
import {
  useGlobalVoiceDesk,
  useVoiceDeskRuntime,
  VoiceDeskRuntimeProvider,
  type VoiceDeskProps,
  type VoiceDeskRuntime,
} from "@/components/voice-desk-runtime"
import { voiceCopy } from "@/lib/voice-desk"

export type { VoiceDeskProps, VoiceDeskModalTab, VoiceDeskRuntime } from "@/components/voice-desk-runtime"
export { useGlobalVoiceDesk, useOptionalGlobalVoiceDesk } from "@/components/voice-desk-runtime"

export function VoiceDeskProvider({
  children,
  ...props
}: VoiceDeskProps & { children: ReactNode }) {
  return (
    <VoiceDeskRuntimeProvider key={props.sessionId ?? "anon"} {...props}>
      {children}
      <VoiceDeskModal />
    </VoiceDeskRuntimeProvider>
  )
}

export function VoiceDeskHeaderControl() {
  const runtime = useGlobalVoiceDesk()
  const t = voiceCopy(runtime.language)
  const {
    settings,
    meterState,
    micActive,
    muted,
    speaking,
    processing,
    alwaysOn,
    sseConnected,
    unreadCount,
    openModal,
    setMuted,
    handleSkipSpeech,
  } = runtime

  const needsSetup = settings !== null && !settings.ready
  const isLive = micActive || speaking || processing || (alwaysOn && sseConnected)
  const isActiveAudio = speaking || (micActive && !muted)

  const statusText = speaking
    ? t.stateSpeaking
    : processing
      ? t.stateProcessing
      : micActive
        ? muted
          ? t.stateMuted
          : meterState === "hot_window"
            ? t.stateHotWindow
            : t.stateListening
        : needsSetup
          ? t.headerSetup
          : alwaysOn && sseConnected
            ? t.headerOnline
            : t.headerIdle

  const dotClass = isActiveAudio
    ? "bg-emerald-500"
    : processing
      ? "bg-foreground animate-pulse"
      : muted && micActive
        ? "bg-amber-500"
        : alwaysOn && sseConnected
          ? "bg-emerald-500"
          : "bg-muted-foreground/45"

  return (
    <div className="flex items-center gap-1" data-slot="voice-header-control">
      <button
        type="button"
        onClick={() => openModal(needsSetup ? "settings" : "control")}
        className={cn(
          "inline-flex h-8 items-center gap-2 rounded-full border px-3 text-xs font-medium transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          isLive
            ? "border-foreground/25 bg-accent/80 text-foreground shadow-xs hover:bg-accent"
            : "border-border/80 bg-background/80 text-muted-foreground hover:border-foreground/20 hover:bg-accent/50 hover:text-foreground",
        )}
        data-slot="voice-header-trigger"
        aria-label={t.title}
      >
        <span className="relative flex size-2 shrink-0 items-center justify-center">
          {isActiveAudio && (
            <span className="absolute inline-flex size-full animate-ping rounded-full bg-emerald-500/60" />
          )}
          <span className={cn("relative size-1.5 rounded-full", dotClass)} />
        </span>
        {micActive && muted ? (
          <MicOffIcon className="size-3.5 shrink-0" />
        ) : (
          <MicIcon className="size-3.5 shrink-0" />
        )}
        <span className="max-w-[7.5rem] truncate">{statusText}</span>
        {unreadCount > 0 && (
          <Badge
            variant="default"
            className="h-4 min-w-4 px-1 font-mono text-[10px] leading-none tabular-nums"
            data-slot="voice-header-unread"
          >
            {unreadCount}
          </Badge>
        )}
      </button>

      {speaking && (
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          className="size-7 rounded-full"
          onClick={handleSkipSpeech}
          aria-label={t.skipSpeech}
          data-slot="voice-header-skip"
        >
          <SkipForwardIcon className="size-3.5" />
        </Button>
      )}

      {micActive && (
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          className="size-7 rounded-full"
          onClick={() => setMuted((prev) => !prev)}
          aria-label={muted ? t.unmute : t.mute}
          data-slot="voice-header-mute"
        >
          {muted ? <MicOffIcon className="size-3.5" /> : <MicIcon className="size-3.5" />}
        </Button>
      )}
    </div>
  )
}

function VoiceDeskModal() {
  const runtime = useGlobalVoiceDesk()
  const t = voiceCopy(runtime.language)
  const {
    language,
    stateQuery,
    settings,
    modalOpen,
    setModalOpen,
    modalTab,
    setModalTab,
    alwaysOn,
    setAlwaysOn,
    sseConnected,
    sttModels,
    ttsModels,
    chatModels,
    decisionModels,
    sttLoading,
    ttsLoading,
    chatLoading,
    decisionLoading,
    sttError,
    ttsError,
    chatError,
    decisionError,
    voices,
    voicesModel,
    voicesLoading,
    voicesError,
    saveSettingsMutation,
    testingVoice,
    fillersEnabled,
    setFillersEnabled,
    fillerProgress,
    handleSaveSettings,
    handleTestVoice,
    setSelectedTtsModelForVoices,
  } = runtime

  const isWide = modalTab === "settings" || (settings !== null && !settings.ready)

  return (
    <Dialog open={modalOpen} onOpenChange={setModalOpen}>
      <DialogContent
        className={cn(
          "fixed left-2 right-2 top-[max(0.5rem,env(safe-area-inset-top))] bottom-[max(0.5rem,env(safe-area-inset-bottom))] flex h-auto max-h-none w-auto max-w-none translate-x-0 translate-y-0 flex-col gap-0 overflow-hidden rounded-2xl border-border/80 bg-card p-0 shadow-2xl transition-[max-width,width] duration-200 sm:right-auto sm:bottom-auto sm:top-1/2 sm:left-1/2 sm:h-auto sm:max-h-[88dvh] sm:-translate-x-1/2 sm:-translate-y-1/2",
          isWide
            ? "sm:w-[min(92vw,34rem)] sm:max-w-[34rem]"
            : "sm:w-[min(92vw,27rem)] sm:max-w-[27rem]",
        )}
        data-slot="voice-desk-modal"
      >
        <DialogHeader className="flex shrink-0 flex-row items-center justify-between gap-2 border-b border-border/60 px-4 py-3 pr-11 sm:px-5 sm:pr-12">
          <div className="flex min-w-0 items-center gap-2.5">
            <span
              title={sseConnected ? t.connected : t.disconnected}
              className="relative flex size-2 shrink-0 items-center justify-center"
            >
              {sseConnected && (
                <span className="absolute inline-flex size-full animate-ping rounded-full bg-emerald-500/45" />
              )}
              <span
                className={cn(
                  "relative size-1.5 rounded-full",
                  sseConnected ? "bg-emerald-500" : "bg-muted-foreground/45",
                )}
              />
            </span>
            <DialogTitle className="truncate text-sm font-semibold tracking-tight">
              {t.title}
            </DialogTitle>
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              onClick={() => setAlwaysOn(!alwaysOn)}
              title={t.alwaysOnHint}
              aria-pressed={alwaysOn}
              className={cn(
                "inline-flex h-7 items-center gap-1 rounded-full border px-2.5 text-[11px] font-medium transition-colors",
                alwaysOn
                  ? "border-foreground bg-foreground text-background"
                  : "border-border/80 bg-transparent text-muted-foreground hover:border-foreground/25 hover:text-foreground",
              )}
              data-slot="voice-always-on-toggle"
            >
              <RadioIcon className="size-3" />
              <span className="hidden xs:inline sm:inline">{t.alwaysOnLabel}</span>
            </button>

            <div className="inline-flex h-7 items-center rounded-full border border-border/80 bg-muted/40 p-0.5">
              <button
                type="button"
                onClick={() => setModalTab("control")}
                className={cn(
                  "h-full rounded-full px-2.5 text-[11px] font-medium transition-colors",
                  modalTab === "control"
                    ? "bg-foreground text-background shadow-xs"
                    : "text-muted-foreground hover:text-foreground",
                )}
                data-slot="voice-tab-control"
              >
                {t.tabControl}
              </button>
              <button
                type="button"
                onClick={() => setModalTab("settings")}
                className={cn(
                  "inline-flex h-full items-center gap-1 rounded-full px-2.5 text-[11px] font-medium transition-colors",
                  modalTab === "settings"
                    ? "bg-foreground text-background shadow-xs"
                    : "text-muted-foreground hover:text-foreground",
                )}
                data-slot="voice-tab-settings"
              >
                <Settings2Icon className="size-3" />
                <span>{t.tabSettings}</span>
              </button>
            </div>
          </div>
        </DialogHeader>

        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-4 sm:px-5 sm:py-5">
          {modalTab === "settings" && settings ? (
            <VoiceSettingsPanel
              active={modalTab === "settings"}
              language={language}
              settings={settings}
              sttModels={sttModels}
              ttsModels={ttsModels}
              chatModels={chatModels}
              decisionModels={decisionModels}
              loadingStt={sttLoading}
              loadingTts={ttsLoading}
              loadingChat={chatLoading}
              loadingDecision={decisionLoading}
              sttError={sttError}
              ttsError={ttsError}
              chatError={chatError}
              decisionError={decisionError}
              voices={voices}
              voicesModel={voicesModel}
              loadingVoices={voicesLoading}
              voicesError={voicesError}
              saving={saveSettingsMutation.isPending}
              testingVoice={testingVoice}
              fillersEnabled={fillersEnabled}
              fillerProgress={fillerProgress}
              onFillersEnabledChange={setFillersEnabled}
              onTtsModelChange={setSelectedTtsModelForVoices}
              onTestVoice={handleTestVoice}
              onSave={handleSaveSettings}
              onCancel={() => setModalTab("control")}
              onNavigateConfig={() => setModalOpen(false)}
            />
          ) : stateQuery.isLoading && !settings ? (
            <div className="flex min-h-[16rem] items-center justify-center">
              <Spinner className="size-5" />
            </div>
          ) : (
            <VoiceDeskControlBody
              runtime={runtime}
              inModal
              onNavigateToThread={() => setModalOpen(false)}
            />
          )}
        </div>
      </DialogContent>
    </Dialog>
  )
}

export function VoiceDesk(props: VoiceDeskProps) {
  return <VoiceDeskStandalone key={props.sessionId ?? "anon"} {...props} />
}

function VoiceDeskStandalone(props: VoiceDeskProps) {
  const runtime = useVoiceDeskRuntime({ ...props, globalMode: false })
  const t = voiceCopy(runtime.language)
  const { settings, settingsOpen, setSettingsOpen } = runtime

  if (runtime.stateQuery.isLoading && !settings) {
    return (
      <div className="flex min-h-[18rem] items-center justify-center">
        <Spinner className="size-5" />
      </div>
    )
  }

  return (
    <div className="mx-auto w-full max-w-md rounded-2xl border border-border/80 bg-card p-5 shadow-sm">
      <VoiceDeskControlBody runtime={runtime} inModal={false} />
      {settings && (
        <VoiceSettingsDialog
          open={settingsOpen}
          onOpenChange={setSettingsOpen}
          language={runtime.language}
          settings={settings}
          sttModels={runtime.sttModels}
          ttsModels={runtime.ttsModels}
          chatModels={runtime.chatModels}
          decisionModels={runtime.decisionModels}
          loadingStt={runtime.sttLoading}
          loadingTts={runtime.ttsLoading}
          loadingChat={runtime.chatLoading}
          loadingDecision={runtime.decisionLoading}
          sttError={runtime.sttError}
          ttsError={runtime.ttsError}
          chatError={runtime.chatError}
          decisionError={runtime.decisionError}
          voices={runtime.voices}
          voicesModel={runtime.voicesModel}
          loadingVoices={runtime.voicesLoading}
          voicesError={runtime.voicesError}
          saving={runtime.saveSettingsMutation.isPending}
          testingVoice={runtime.testingVoice}
          fillersEnabled={runtime.fillersEnabled}
          fillerProgress={runtime.fillerProgress}
          onFillersEnabledChange={runtime.setFillersEnabled}
          onTtsModelChange={runtime.setSelectedTtsModelForVoices}
          onTestVoice={runtime.handleTestVoice}
          onSave={runtime.handleSaveSettings}
        />
      )}
      {!settings && runtime.stateQuery.isError && (
        <Alert variant="destructive" className="mt-4">
          <AlertCircleIcon className="size-4" />
          <AlertTitle>{t.title}</AlertTitle>
          <AlertDescription>{errorMessage(runtime.stateQuery.error)}</AlertDescription>
        </Alert>
      )}
    </div>
  )
}

function VoiceDeskControlBody({
  runtime,
  inModal,
  onNavigateToThread,
}: {
  runtime: VoiceDeskRuntime
  inModal: boolean
  onNavigateToThread?: () => void
}) {
  const t = voiceCopy(runtime.language)
  const {
    language,
    stateQuery,
    settings,
    masterThread,
    presenceMode,
    inputMode,
    micActive,
    muted,
    setMuted,
    pttHolding,
    speaking,
    sseConnected,
    levels,
    errorBanner,
    setErrorBanner,
    setSettingsOpen,
    testingVoice,
    masterRunning,
    masterToolStatus,
    sttModels,
    ttsModels,
    chatModels,
    decisionModels,
    sttLoading,
    ttsLoading,
    chatLoading,
    decisionLoading,
    sttError,
    ttsError,
    chatError,
    decisionError,
    voices,
    voicesModel,
    voicesLoading,
    voicesError,
    hotWindowSeconds,
    meterState,
    saveSettingsMutation,
    resetMasterThreadMutation,
    toggleMic,
    handleSkipSpeech,
    startPttHold,
    stopPttHold,
    handleSaveSettings,
    handleTestVoice,
    setSelectedTtsModelForVoices,
  } = runtime

  if (stateQuery.isError && !settings) {
    return (
      <Alert variant="destructive">
        <AlertCircleIcon className="size-4" />
        <AlertTitle>{t.title}</AlertTitle>
        <AlertDescription>{errorMessage(stateQuery.error)}</AlertDescription>
      </Alert>
    )
  }

  if (settings && !settings.ready) {
    return (
      <VoiceSetupCard
        language={language}
        settings={settings}
        sttModels={sttModels}
        ttsModels={ttsModels}
        chatModels={chatModels}
        decisionModels={decisionModels}
        loadingStt={sttLoading}
        loadingTts={ttsLoading}
        loadingChat={chatLoading}
        loadingDecision={decisionLoading}
        sttError={sttError}
        ttsError={ttsError}
        chatError={chatError}
        decisionError={decisionError}
        voices={voices}
        voicesModel={voicesModel}
        loadingVoices={voicesLoading}
        voicesError={voicesError}
        saving={saveSettingsMutation.isPending}
        testingVoice={testingVoice}
        onTtsModelChange={setSelectedTtsModelForVoices}
        onTestVoice={handleTestVoice}
        onSave={handleSaveSettings}
        onNavigateConfig={onNavigateToThread}
      />
    )
  }

  const runningSubLabel = masterRunning
    ? masterToolStatus
      ? t.masterThreadTool.replace("{tool}", masterToolStatus)
      : t.masterThreadThinking
    : null

  const primaryLabel =
    inputMode === "ptt" && micActive
      ? pttHolding
        ? t.releaseToSend
        : t.holdToTalk
      : micActive
        ? t.stopVad
        : t.startVad

  const showLiveHalo = (micActive && !muted) || speaking

  return (
    <div className={cn("flex flex-col gap-5", inModal && "min-h-full justify-between")} data-slot="voice-desk">
      {errorBanner && (
        <Alert variant="destructive" data-slot="voice-error-banner">
          <AlertCircleIcon className="size-4" />
          <AlertTitle>{t.title}</AlertTitle>
          <AlertDescription className="flex items-center justify-between gap-2">
            <span>{errorBanner}</span>
            <Button size="sm" variant="outline" onClick={() => setErrorBanner(null)}>
              {t.close}
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {/* Standalone-only compact header row */}
      {!inModal && (
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-sm font-semibold tracking-tight">
            <span
              className={cn(
                "size-2 rounded-full",
                sseConnected ? "bg-emerald-500" : "bg-muted-foreground/45",
              )}
            />
            <span>{t.title}</span>
          </div>
          <Button
            size="sm"
            variant="ghost"
            className="h-7 rounded-full px-2.5 text-xs"
            onClick={() => setSettingsOpen(true)}
            aria-label={t.settings}
            data-slot="voice-settings-trigger"
          >
            <Settings2Icon className="size-3.5" />
            <span>{t.settings}</span>
          </Button>
        </div>
      )}

      {/* Minimalist acoustic hero stage */}
      <div className={cn("flex flex-col items-center gap-5", inModal && "my-auto py-2 sm:my-0 sm:py-0")}>
        <VoiceLevelMeter
          state={meterState}
          levels={levels}
          language={language}
          hotWindowSeconds={hotWindowSeconds}
          subLabel={runningSubLabel}
        />

        {/* Tactile symmetric walkie-talkie control deck */}
        <div className="flex flex-col items-center gap-3">
          <div className="flex items-center justify-center gap-5">
            {/* Left symmetric auxiliary button: Mute */}
            <div className="flex w-11 justify-center">
              {micActive && (
                <button
                  type="button"
                  onClick={() => setMuted((prev) => !prev)}
                  aria-label={muted ? t.unmute : t.mute}
                  title={muted ? t.unmute : t.mute}
                  data-slot="voice-mute-toggle"
                  className={cn(
                    "inline-flex size-11 items-center justify-center rounded-full border transition-all active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    muted
                      ? "border-amber-500/40 bg-amber-500/15 text-amber-500"
                      : "border-border/80 bg-background/70 text-muted-foreground hover:border-foreground/30 hover:text-foreground",
                  )}
                >
                  {muted ? <MicOffIcon className="size-4" /> : <MicIcon className="size-4" />}
                </button>
              )}
            </div>

            {/* Center hero tactile circular trigger */}
            <div className="relative flex items-center justify-center">
              {showLiveHalo && (
                <span
                  aria-hidden="true"
                  style={{ animation: "voice-ring-breathe 2.4s ease-in-out infinite" }}
                  className="pointer-events-none absolute -inset-2 rounded-full border border-foreground/30"
                />
              )}
              {inputMode === "vad" ? (
                <button
                  type="button"
                  onClick={() => void toggleMic()}
                  aria-label={micActive ? t.stopVad : t.startVad}
                  data-slot="voice-mic-toggle"
                  className={cn(
                    "relative inline-flex size-[4.5rem] items-center justify-center rounded-full shadow-md transition-all active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card",
                    micActive
                      ? "bg-destructive text-white hover:bg-destructive/90"
                      : "bg-foreground text-background hover:bg-foreground/90",
                  )}
                >
                  {micActive ? <SquareIcon className="size-5 fill-current" /> : <MicIcon className="size-6" />}
                </button>
              ) : micActive ? (
                <button
                  type="button"
                  onPointerDown={startPttHold}
                  onPointerUp={stopPttHold}
                  onPointerLeave={stopPttHold}
                  onPointerCancel={stopPttHold}
                  aria-label={pttHolding ? t.releaseToSend : t.holdToTalk}
                  data-slot="voice-ptt-button"
                  className={cn(
                    "relative inline-flex size-[4.5rem] select-none touch-none items-center justify-center rounded-full shadow-md transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card",
                    pttHolding
                      ? "scale-95 bg-foreground text-background ring-4 ring-foreground/20"
                      : "border border-border bg-secondary text-secondary-foreground hover:bg-accent",
                  )}
                >
                  <MicIcon className="size-6" />
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => void toggleMic()}
                  aria-label={t.startVad}
                  data-slot="voice-mic-toggle"
                  className="relative inline-flex size-[4.5rem] items-center justify-center rounded-full bg-foreground text-background shadow-md transition-all hover:bg-foreground/90 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card"
                >
                  <MicIcon className="size-6" />
                </button>
              )}
            </div>

            {/* Right symmetric auxiliary button: Skip speech (or disconnect in PTT) */}
            <div className="flex w-11 justify-center">
              {speaking ? (
                <button
                  type="button"
                  onClick={handleSkipSpeech}
                  aria-label={t.skipSpeech}
                  title={t.skipSpeech}
                  data-slot="voice-skip-speech"
                  className="inline-flex size-11 items-center justify-center rounded-full border border-border/80 bg-background/70 text-muted-foreground transition-all hover:border-foreground/30 hover:text-foreground active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <SkipForwardIcon className="size-4" />
                </button>
              ) : micActive && inputMode === "ptt" ? (
                <button
                  type="button"
                  onClick={() => void toggleMic()}
                  aria-label={t.stopVad}
                  title={t.stopVad}
                  data-slot="voice-mic-toggle"
                  className="inline-flex size-11 items-center justify-center rounded-full border border-border/80 bg-background/70 text-muted-foreground transition-all hover:border-destructive/50 hover:text-destructive active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <SquareIcon className="size-3.5 fill-current" />
                </button>
              ) : null}
            </div>
          </div>

          <span className="text-xs font-medium tracking-tight text-foreground">
            {primaryLabel}
          </span>

          {/* Crisp keycap shortcut row */}
          <div className="hidden flex-wrap items-center justify-center gap-x-3 gap-y-1 text-[11px] text-muted-foreground/80 sm:flex">
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border/80 bg-muted/40 px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground/80">
                Space
              </kbd>
              <span>{t.shortcutTalk}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border/80 bg-muted/40 px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground/80">
                M
              </kbd>
              <span>{t.shortcutMute}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border/80 bg-muted/40 px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground/80">
                Esc
              </kbd>
              <span>{t.shortcutSkip}</span>
            </span>
          </div>
        </div>
      </div>

      {/* Frameless centered mode pills */}
      <div className="flex flex-wrap items-center justify-center gap-2">
        <div className="inline-flex items-center rounded-full border border-border/70 bg-muted/35 p-0.5">
          <button
            type="button"
            onClick={() => saveSettingsMutation.mutate({ presence_mode: "solo" })}
            className={cn(
              "rounded-full px-3 py-1 text-[11px] font-medium transition-colors",
              presenceMode === "solo"
                ? "bg-foreground text-background shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t.modeSolo}
          </button>
          <button
            type="button"
            onClick={() => saveSettingsMutation.mutate({ presence_mode: "shared" })}
            className={cn(
              "rounded-full px-3 py-1 text-[11px] font-medium transition-colors",
              presenceMode === "shared"
                ? "bg-foreground text-background shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t.modeShared}
          </button>
        </div>

        <span aria-hidden="true" className="hidden h-3.5 w-px bg-border/70 sm:inline-block" />

        <div className="inline-flex items-center rounded-full border border-border/70 bg-muted/35 p-0.5">
          <button
            type="button"
            onClick={() => saveSettingsMutation.mutate({ input_mode: "vad" })}
            className={cn(
              "rounded-full px-3 py-1 text-[11px] font-medium transition-colors",
              inputMode === "vad"
                ? "bg-foreground text-background shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t.inputVad}
          </button>
          <button
            type="button"
            onClick={() => saveSettingsMutation.mutate({ input_mode: "ptt" })}
            className={cn(
              "rounded-full px-3 py-1 text-[11px] font-medium transition-colors",
              inputMode === "ptt"
                ? "bg-foreground text-background shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {t.inputPtt}
          </button>
        </div>
      </div>

      {/* Subtle footer bar for persistent Voice Master Thread */}
      <div
        className="flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-3 text-xs"
        data-slot="voice-master-thread-bar"
      >
        <div className="flex min-w-0 items-center gap-2">
          <MessageSquareIcon className="size-3.5 shrink-0 text-muted-foreground/80" />
          <span className="truncate font-medium text-foreground">
            {masterThread ? masterThread.title : t.masterThreadEmpty}
          </span>
          {masterRunning && (
            <Spinner className="size-3 shrink-0 text-muted-foreground" />
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {masterThread && (
            <Button
              size="sm"
              variant="ghost"
              asChild
              className="h-7 rounded-full px-2.5 text-xs text-muted-foreground hover:text-foreground"
              data-slot="voice-master-open"
            >
              <Link
                to={`/threads/${masterThread.id}`}
                onClick={() => onNavigateToThread?.()}
              >
                <span>{t.masterThreadOpen}</span>
                <ArrowUpRightIcon className="size-3" />
              </Link>
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            className="h-7 rounded-full px-2.5 text-xs text-muted-foreground hover:text-foreground"
            disabled={resetMasterThreadMutation.isPending}
            onClick={() => resetMasterThreadMutation.mutate()}
            data-slot="voice-master-reset"
          >
            {resetMasterThreadMutation.isPending ? (
              <Spinner className="size-3" />
            ) : (
              <RotateCcwIcon className="size-3" />
            )}
            <span>
              {resetMasterThreadMutation.isPending ? t.masterThreadResetting : t.masterThreadReset}
            </span>
          </Button>
        </div>
      </div>
    </div>
  )
}
