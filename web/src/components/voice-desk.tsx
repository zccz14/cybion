import type { ReactNode } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  ArrowUpRightIcon,
  AudioLinesIcon,
  MessageSquareIcon,
  MicIcon,
  MicOffIcon,
  RotateCcwIcon,
  Settings2Icon,
  Volume2Icon,
  VolumeXIcon,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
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
    outputMuted,
    speaking,
    processing,
    masterRunning,
    openModal,
    toggleMic,
    setOutputMuted,
  } = runtime

  const needsSetup = settings !== null && !settings.ready
  const speakerOn = !outputMuted
  const speakerActive = speakerOn && speaking
  const thinking = processing || masterRunning
  const isActiveAudio = micActive || speakerActive

  const statusText = needsSetup
    ? t.headerSetup
    : speakerActive
      ? t.stateSpeaking
      : thinking
        ? t.stateProcessing
        : micActive
          ? meterState === "hot_window"
            ? t.stateHotWindow
            : t.stateListening
          : t.headerIdle

  const dotClass = needsSetup
    ? "bg-amber-500"
    : isActiveAudio
      ? "bg-emerald-500"
      : thinking
        ? "bg-foreground animate-pulse"
        : "bg-muted-foreground/45"

  return (
    <div
      className={cn(
        "inline-flex h-8 items-center rounded-full border transition-colors",
        isActiveAudio
          ? "border-emerald-500/35 bg-accent/60 shadow-xs"
          : "border-border/80 bg-background/80",
      )}
      data-slot="voice-header-control"
    >
      <button
        type="button"
        onClick={() => openModal(needsSetup ? "settings" : "control")}
        className={cn(
          "inline-flex h-full items-center gap-1.5 rounded-l-full pl-2.5 pr-2 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          isActiveAudio || thinking
            ? "text-foreground hover:bg-accent/50"
            : "text-muted-foreground hover:bg-accent/50 hover:text-foreground",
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
        {!needsSetup && <AudioLinesIcon className="size-3.5 shrink-0 sm:hidden" />}
        <span className={cn("max-w-[6.5rem] truncate", !needsSetup && "hidden sm:inline")}>{statusText}</span>
      </button>

      <span aria-hidden="true" className="h-3.5 w-px shrink-0 bg-border/70" />

      <button
        type="button"
        onClick={() => {
          if (needsSetup) {
            openModal("settings")
            return
          }
          void toggleMic()
        }}
        aria-label={micActive ? t.turnOffMic : t.turnOnMic}
        aria-pressed={micActive}
        title={micActive ? t.turnOffMic : t.turnOnMic}
        data-slot="voice-header-mic"
        data-state={micActive ? "on" : "off"}
        className={cn(
          "relative inline-flex h-full w-8 items-center justify-center transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          micActive
            ? "bg-emerald-500/20 text-emerald-600 ring-1 ring-inset ring-emerald-500/40 hover:bg-emerald-500/30 dark:text-emerald-400"
            : "text-muted-foreground/65 hover:bg-accent/60 hover:text-foreground",
        )}
      >
        {micActive ? <MicIcon className="size-3.5" /> : <MicOffIcon className="size-3.5" />}
      </button>

      <button
        type="button"
        onClick={() => setOutputMuted((prev) => !prev)}
        aria-label={speakerOn ? t.turnOffSpeaker : t.turnOnSpeaker}
        aria-pressed={speakerOn}
        title={
          outputMuted
            ? t.turnOnSpeaker
            : speakerActive
              ? t.speakerSpeakingHint
              : t.turnOffSpeaker
        }
        data-slot="voice-header-speaker"
        data-state={outputMuted ? "off" : speakerActive ? "speaking" : "on"}
        className={cn(
          "relative inline-flex h-full w-8 items-center justify-center rounded-r-full transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          outputMuted
            ? "text-muted-foreground/65 hover:bg-accent/60 hover:text-foreground"
            : speakerActive
              ? "bg-emerald-500/20 text-emerald-600 ring-1 ring-inset ring-emerald-500/45 hover:bg-emerald-500/30 dark:text-emerald-400"
              : "bg-foreground/[0.08] text-foreground hover:bg-foreground/[0.14]",
        )}
      >
        {speakerActive && (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute top-1.5 right-1.5 flex size-1.5 items-center justify-center"
          >
            <span className="absolute inline-flex size-full animate-ping rounded-full bg-emerald-500/75" />
            <span className="relative size-1 rounded-full bg-emerald-500" />
          </span>
        )}
        {outputMuted ? (
          <VolumeXIcon className="size-3.5" />
        ) : (
          <Volume2Icon className={cn("size-3.5", speakerActive && "animate-pulse")} />
        )}
      </button>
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
    sseConnected,
    ttsModels,
    ttsLoading,
    ttsError,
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
              ttsModels={ttsModels}
              loadingTts={ttsLoading}
              ttsError={ttsError}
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
          ttsModels={runtime.ttsModels}
          loadingTts={runtime.ttsLoading}
          ttsError={runtime.ttsError}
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
    micActive,
    outputMuted,
    setOutputMuted,
    speaking,
    sseConnected,
    levels,
    errorBanner,
    setErrorBanner,
    setSettingsOpen,
    testingVoice,
    masterRunning,
    masterToolStatus,
    ttsModels,
    ttsLoading,
    ttsError,
    voices,
    voicesModel,
    voicesLoading,
    voicesError,
    hotWindowSeconds,
    meterState,
    saveSettingsMutation,
    resetMasterThreadMutation,
    toggleMic,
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
        ttsModels={ttsModels}
        loadingTts={ttsLoading}
        ttsError={ttsError}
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

  const speakerOn = !outputMuted
  const speakerActive = speakerOn && speaking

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
          outputMuted={outputMuted}
        />

        {/* Simplified 2-key symmetric control deck: Microphone · Speaker */}
        <div className="flex flex-col items-center gap-3.5">
          <div className="flex items-center justify-center gap-10">
            {/* Microphone toggle: opening mic starts the voice call */}
            <div className="flex flex-col items-center gap-2">
              <div className="relative flex items-center justify-center">
                {micActive && (
                  <span
                    aria-hidden="true"
                    style={{ animation: "voice-ring-breathe 2.4s ease-in-out infinite" }}
                    className="pointer-events-none absolute -inset-2 rounded-full border border-emerald-500/40"
                  />
                )}
                <button
                  type="button"
                  onClick={() => void toggleMic()}
                  aria-label={micActive ? t.turnOffMic : t.turnOnMic}
                  aria-pressed={micActive}
                  title={micActive ? t.turnOffMic : t.turnOnMic}
                  data-slot="voice-mic-toggle"
                  data-state={micActive ? "on" : "off"}
                  className={cn(
                    "relative inline-flex size-16 items-center justify-center rounded-full border shadow-sm transition-all active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card",
                    micActive
                      ? "border-emerald-500/50 bg-emerald-600 text-white shadow-md hover:bg-emerald-600/90 dark:bg-emerald-500 dark:text-zinc-950"
                      : "border-border/80 bg-background/80 text-muted-foreground hover:border-foreground/30 hover:text-foreground",
                  )}
                >
                  {micActive ? <MicIcon className="size-6" /> : <MicOffIcon className="size-6" />}
                </button>
              </div>
              <span
                className={cn(
                  "text-xs font-medium tracking-tight",
                  micActive ? "text-emerald-600 dark:text-emerald-400" : "text-muted-foreground",
                )}
              >
                {micActive ? t.micOn : t.micOff}
              </span>
            </div>

            {/* Speaker toggle: highlights prominently while broadcasting */}
            <div className="flex flex-col items-center gap-2">
              <div className="relative flex items-center justify-center">
                {speakerActive && (
                  <span
                    aria-hidden="true"
                    style={{ animation: "voice-ring-breathe 1.8s ease-in-out infinite" }}
                    className="pointer-events-none absolute -inset-2 rounded-full border border-emerald-500/45"
                  />
                )}
                <button
                  type="button"
                  onClick={() => setOutputMuted((prev) => !prev)}
                  aria-label={speakerOn ? t.turnOffSpeaker : t.turnOnSpeaker}
                  aria-pressed={speakerOn}
                  title={
                    outputMuted
                      ? t.turnOnSpeaker
                      : speakerActive
                        ? t.speakerSpeakingHint
                        : t.turnOffSpeaker
                  }
                  data-slot="voice-output-mute-toggle"
                  data-state={outputMuted ? "off" : speakerActive ? "speaking" : "on"}
                  className={cn(
                    "relative inline-flex size-16 items-center justify-center rounded-full border shadow-sm transition-all active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card",
                    outputMuted
                      ? "border-border/80 bg-background/80 text-muted-foreground hover:border-foreground/30 hover:text-foreground"
                      : speakerActive
                        ? "border-emerald-500/50 bg-emerald-600 text-white shadow-md hover:bg-emerald-600/90 dark:bg-emerald-500 dark:text-zinc-950"
                        : "border-foreground/80 bg-foreground text-background shadow-md hover:bg-foreground/90",
                  )}
                >
                  {outputMuted ? (
                    <VolumeXIcon className="size-6" />
                  ) : (
                    <Volume2Icon className={cn("size-6", speakerActive && "animate-pulse")} />
                  )}
                </button>
              </div>
              <span
                className={cn(
                  "text-xs font-medium tracking-tight",
                  outputMuted
                    ? "text-muted-foreground"
                    : speakerActive
                      ? "text-emerald-600 dark:text-emerald-400"
                      : "text-foreground",
                )}
              >
                {outputMuted ? t.speakerOff : speakerActive ? t.speakerSpeaking : t.speakerOn}
              </span>
            </div>
          </div>

          {/* Crisp keycap shortcut row */}
          <div className="hidden flex-wrap items-center justify-center gap-x-4 gap-y-1 text-[11px] text-muted-foreground/80 sm:flex">
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border/80 bg-muted/40 px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground/80">
                M
              </kbd>
              <span>/</span>
              <kbd className="rounded border border-border/80 bg-muted/40 px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground/80">
                Space
              </kbd>
              <span>{t.shortcutMic}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border/80 bg-muted/40 px-1.5 py-0.5 font-mono text-[10px] leading-none text-foreground/80">
                S
              </kbd>
              <span>{t.shortcutSpeaker}</span>
            </span>
          </div>
        </div>
      </div>

      {/* Centered presence mode pill (Solo / Shared room) */}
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
