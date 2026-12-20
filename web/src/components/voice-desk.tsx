import type { ReactNode } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  ExternalLinkIcon,
  MessageSquareIcon,
  MicIcon,
  MicOffIcon,
  RadioIcon,
  RotateCcwIcon,
  Settings2Icon,
  SkipForwardIcon,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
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

  const dotClass = speaking || (micActive && !muted)
    ? "bg-emerald-500 animate-pulse"
    : processing
      ? "bg-foreground animate-pulse"
      : muted && micActive
        ? "bg-amber-500"
        : alwaysOn && sseConnected
          ? "bg-emerald-500"
          : "bg-muted-foreground/50"

  return (
    <div className="flex items-center gap-1" data-slot="voice-header-control">
      <button
        type="button"
        onClick={() => openModal(needsSetup ? "settings" : "control")}
        className={cn(
          "inline-flex h-8 items-center gap-2 rounded-full border px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          isLive
            ? "border-foreground/30 bg-accent/80 text-foreground hover:bg-accent"
            : "border-border bg-background/80 text-muted-foreground hover:bg-accent/60 hover:text-foreground",
        )}
        data-slot="voice-header-trigger"
        aria-label={t.title}
      >
        <span className={cn("size-2 shrink-0 rounded-full", dotClass)} />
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

  return (
    <Dialog open={modalOpen} onOpenChange={setModalOpen}>
      <DialogContent
        className="fixed left-2 right-2 top-[max(0.5rem,env(safe-area-inset-top))] bottom-[max(0.5rem,env(safe-area-inset-bottom))] flex h-auto max-h-none w-auto max-w-none translate-x-0 translate-y-0 flex-col gap-0 overflow-hidden p-0 sm:right-auto sm:bottom-auto sm:top-1/2 sm:left-1/2 sm:h-auto sm:max-h-[88dvh] sm:w-[min(92vw,34rem)] sm:max-w-xl sm:-translate-x-1/2 sm:-translate-y-1/2"
        data-slot="voice-desk-modal"
      >
        <DialogHeader className="flex shrink-0 flex-row flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-3 pr-12 sm:px-5 sm:py-3.5 sm:pr-14">
          <div className="flex flex-wrap items-center gap-2">
            <DialogTitle className="flex items-center gap-2 text-base">
              <MicIcon className="size-4" />
              <span>{t.title}</span>
            </DialogTitle>
            <Badge variant={sseConnected ? "default" : "outline"} className="gap-1.5 font-mono text-[11px]">
              <span
                className={cn(
                  "size-1.5 rounded-full",
                  sseConnected ? "bg-background" : "bg-muted-foreground",
                )}
              />
              {sseConnected ? t.connected : t.disconnected}
            </Badge>
            <button
              type="button"
              onClick={() => setAlwaysOn(!alwaysOn)}
              title={t.alwaysOnHint}
              aria-pressed={alwaysOn}
              className={cn(
                "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors",
                alwaysOn
                  ? "border-foreground bg-foreground text-background"
                  : "border-border bg-background text-muted-foreground hover:text-foreground",
              )}
              data-slot="voice-always-on-toggle"
            >
              <RadioIcon className="size-3" />
              <span>{t.alwaysOnLabel}</span>
            </button>
          </div>

          <div className="inline-flex items-center rounded-md border border-border bg-card p-0.5">
            <button
              type="button"
              onClick={() => setModalTab("control")}
              className={cn(
                "rounded-sm px-2.5 py-1 text-xs font-medium transition-colors",
                modalTab === "control" ? "bg-foreground text-background" : "text-muted-foreground hover:text-foreground",
              )}
              data-slot="voice-tab-control"
            >
              {t.tabControl}
            </button>
            <button
              type="button"
              onClick={() => setModalTab("settings")}
              className={cn(
                "inline-flex items-center gap-1 rounded-sm px-2.5 py-1 text-xs font-medium transition-colors",
                modalTab === "settings" ? "bg-foreground text-background" : "text-muted-foreground hover:text-foreground",
              )}
              data-slot="voice-tab-settings"
            >
              <Settings2Icon className="size-3.5" />
              <span>{t.tabSettings}</span>
            </button>
          </div>
        </DialogHeader>

        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-4 sm:p-5">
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
    <div className="mx-auto w-full max-w-xl">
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
    setModalTab,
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

  return (
    <div className="flex flex-col gap-4" data-slot="voice-desk">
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

      {/* Compact mode strip */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-card/60 px-3 py-2">
        <div className="flex flex-wrap items-center gap-2">
          {!inModal && (
            <Badge variant={sseConnected ? "default" : "outline"} className="gap-1.5 font-mono text-[11px]">
              <span
                className={cn(
                  "size-1.5 rounded-full",
                  sseConnected ? "bg-background" : "bg-muted-foreground",
                )}
              />
              {sseConnected ? t.connected : t.disconnected}
            </Badge>
          )}

          <div className="inline-flex items-center rounded-md border border-border bg-background p-0.5">
            <button
              type="button"
              onClick={() => saveSettingsMutation.mutate({ presence_mode: "solo" })}
              className={cn(
                "rounded-sm px-2.5 py-1 text-xs font-medium transition-colors",
                presenceMode === "solo" ? "bg-foreground text-background" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {t.modeSolo}
            </button>
            <button
              type="button"
              onClick={() => saveSettingsMutation.mutate({ presence_mode: "shared" })}
              className={cn(
                "rounded-sm px-2.5 py-1 text-xs font-medium transition-colors",
                presenceMode === "shared" ? "bg-foreground text-background" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {t.modeShared}
            </button>
          </div>

          <div className="inline-flex items-center rounded-md border border-border bg-background p-0.5">
            <button
              type="button"
              onClick={() => saveSettingsMutation.mutate({ input_mode: "vad" })}
              className={cn(
                "rounded-sm px-2.5 py-1 text-xs font-medium transition-colors",
                inputMode === "vad" ? "bg-foreground text-background" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {t.inputVad}
            </button>
            <button
              type="button"
              onClick={() => saveSettingsMutation.mutate({ input_mode: "ptt" })}
              className={cn(
                "rounded-sm px-2.5 py-1 text-xs font-medium transition-colors",
                inputMode === "ptt" ? "bg-foreground text-background" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {t.inputPtt}
            </button>
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          {!inModal && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => setSettingsOpen(true)}
              aria-label={t.settings}
              data-slot="voice-settings-trigger"
            >
              <Settings2Icon className="size-3.5" />
              <span className="hidden sm:inline">{t.settings}</span>
            </Button>
          )}
          {inModal && settings && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => setModalTab("settings")}
              aria-label={t.settings}
            >
              <Settings2Icon className="size-3.5" />
              <span className="hidden font-mono text-[11px] text-muted-foreground sm:inline">
                {settings.router_reasoning_effort}
              </span>
            </Button>
          )}
        </div>
      </div>

      {/* Walkie-talkie core card */}
      <Card>
        <CardContent className="flex flex-col gap-4 pt-5">
          <VoiceLevelMeter
            state={meterState}
            levels={levels}
            language={language}
            hotWindowSeconds={hotWindowSeconds}
          />

          <div className="flex flex-wrap items-center justify-center gap-2.5">
            {inputMode === "vad" ? (
              <Button
                size="lg"
                variant={micActive ? "destructive" : "default"}
                onClick={() => void toggleMic()}
                className="min-w-44"
                data-slot="voice-mic-toggle"
              >
                {micActive ? <MicOffIcon className="size-4" /> : <MicIcon className="size-4" />}
                <span>{micActive ? t.stopVad : t.startVad}</span>
              </Button>
            ) : micActive ? (
              <Button
                size="lg"
                variant={pttHolding ? "default" : "secondary"}
                onPointerDown={startPttHold}
                onPointerUp={stopPttHold}
                onPointerLeave={stopPttHold}
                onPointerCancel={stopPttHold}
                className="min-w-44 select-none touch-none"
                data-slot="voice-ptt-button"
              >
                <MicIcon className="size-4" />
                <span>{pttHolding ? t.releaseToSend : t.holdToTalk}</span>
              </Button>
            ) : (
              <Button
                size="lg"
                onClick={() => void toggleMic()}
                className="min-w-44"
                data-slot="voice-mic-toggle"
              >
                <MicIcon className="size-4" />
                <span>{t.startVad}</span>
              </Button>
            )}

            {micActive && (
              <Button
                size="lg"
                variant={muted ? "secondary" : "outline"}
                onClick={() => setMuted((prev) => !prev)}
                data-slot="voice-mute-toggle"
              >
                {muted ? <MicOffIcon className="size-4" /> : <MicIcon className="size-4" />}
                <span>{muted ? t.unmute : t.mute}</span>
              </Button>
            )}

            {speaking && (
              <Button size="lg" variant="outline" onClick={handleSkipSpeech} data-slot="voice-skip-speech">
                <SkipForwardIcon className="size-4" />
                <span>{t.skipSpeech}</span>
              </Button>
            )}
          </div>

          <p className="text-center text-[11px] text-muted-foreground">{t.shortcutsHint}</p>

          {/* Voice Master Thread bar: open real Thread for full history or text input, or reset session */}
          <div
            className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border/80 bg-muted/25 px-3 py-2 text-xs"
            data-slot="voice-master-thread-bar"
          >
            <div className="flex min-w-0 items-center gap-2">
              <MessageSquareIcon className="size-3.5 shrink-0 text-muted-foreground" />
              <span className="text-muted-foreground">{t.masterThreadLabel}:</span>
              <span className="truncate font-medium text-foreground">
                {masterThread ? masterThread.title : t.masterThreadEmpty}
              </span>
              {masterRunning && (
                <Badge variant="outline" className="gap-1 font-mono text-[10px]">
                  <Spinner className="size-2.5" />
                  <span>
                    {masterToolStatus
                      ? t.masterThreadTool.replace("{tool}", masterToolStatus)
                      : t.masterThreadThinking}
                  </span>
                </Badge>
              )}
            </div>
            <div className="flex items-center gap-1.5">
              {masterThread && (
                <Button
                  size="sm"
                  variant="outline"
                  asChild
                  className="h-7 px-2 text-xs"
                  data-slot="voice-master-open"
                >
                  <Link
                    to={`/threads/${masterThread.id}`}
                    onClick={() => onNavigateToThread?.()}
                  >
                    <ExternalLinkIcon className="size-3" />
                    <span>{t.masterThreadOpen}</span>
                  </Link>
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                className="h-7 px-2 text-xs"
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
        </CardContent>
      </Card>
    </div>
  )
}
