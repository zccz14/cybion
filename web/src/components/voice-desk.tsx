import type { ReactNode } from "react"
import { Link } from "react-router-dom"
import {
  AlertCircleIcon,
  ChevronDownIcon,
  ChevronUpIcon,
  ExternalLinkIcon,
  ListTreeIcon,
  MicIcon,
  MessageSquareIcon,
  MicOffIcon,
  RadioIcon,
  RotateCcwIcon,
  SendIcon,
  Settings2Icon,
  SkipForwardIcon,
  Volume2Icon,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card"
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Spinner } from "@/components/ui/spinner"
import { cn, errorMessage } from "@zccz14/cybion-components/internal"
import {
  VoiceLevelMeter,
  VoiceSettingsDialog,
  VoiceSettingsPanel,
  VoiceSetupCard,
  VoiceThreadBoard,
} from "@/components/voice-desk-panels"
import {
  useGlobalVoiceDesk,
  useVoiceDeskRuntime,
  VoiceDeskRuntimeProvider,
  type VoiceDeskProps,
  type VoiceDeskRuntime,
} from "@/components/voice-desk-runtime"
import {
  FOCUS_GOLDEN_WINDOW_MS,
  voiceCopy,
} from "@/lib/voice-desk"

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
      <Button
        type="button"
        variant={isLive ? "secondary" : "outline"}
        size="sm"
        className={cn(
          "h-8 gap-2 rounded-full px-2.5 text-xs font-medium shadow-none",
          isLive && "border border-border bg-secondary text-secondary-foreground",
        )}
        onClick={() => openModal("control")}
        aria-label={t.title}
        data-slot="voice-header-trigger"
      >
        <span className={cn("size-2 shrink-0 rounded-full", dotClass)} aria-hidden="true" />
        {micActive && muted ? (
          <MicOffIcon className="size-3.5 shrink-0" />
        ) : speaking ? (
          <Volume2Icon className="size-3.5 shrink-0" />
        ) : (
          <MicIcon className="size-3.5 shrink-0" />
        )}
        <span className="hidden sm:inline">{statusText}</span>
        {unreadCount > 0 && (
          <Badge variant="default" className="h-4 min-w-4 rounded-full px-1 font-mono text-[10px] leading-none">
            {unreadCount}
          </Badge>
        )}
      </Button>
      {speaking && (
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="size-8 rounded-full"
          onClick={handleSkipSpeech}
          aria-label={t.skipSpeech}
          title={t.skipSpeech}
          data-slot="voice-header-skip"
        >
          <SkipForwardIcon className="size-3.5" />
        </Button>
      )}
      {micActive && !speaking && (
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="size-8 rounded-full"
          onClick={() => setMuted((prev) => !prev)}
          aria-label={muted ? t.unmute : t.mute}
          title={muted ? t.unmute : t.mute}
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
    modalOpen,
    setModalOpen,
    modalTab,
    setModalTab,
    alwaysOn,
    setAlwaysOn,
    sseConnected,
    settings,
    stateQuery,
    sttModels,
    ttsModels,
    chatModels,
    voices,
    voicesModel,
    sttCatalog,
    ttsCatalog,
    chatCatalog,
    voicesCatalog,
    sttError,
    ttsError,
    chatError,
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
        className="fixed left-2 right-2 top-[max(0.5rem,env(safe-area-inset-top))] bottom-[max(0.5rem,env(safe-area-inset-bottom))] flex h-auto max-h-none w-auto max-w-none translate-x-0 translate-y-0 flex-col gap-0 overflow-hidden p-0 sm:right-auto sm:bottom-auto sm:top-1/2 sm:left-1/2 sm:h-auto sm:max-h-[88dvh] sm:w-[min(96vw,56rem)] sm:max-w-4xl sm:-translate-x-1/2 sm:-translate-y-1/2"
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
            <Button
              type="button"
              size="sm"
              variant={alwaysOn ? "secondary" : "outline"}
              className="h-7 gap-1.5 px-2.5 text-xs"
              onClick={() => setAlwaysOn(!alwaysOn)}
              title={t.alwaysOnHint}
              aria-pressed={alwaysOn}
              data-slot="voice-always-on-toggle"
            >
              <RadioIcon className={cn("size-3.5", alwaysOn && "text-emerald-500")} />
              <span>{t.alwaysOnLabel}</span>
            </Button>
          </div>
          <div className="inline-flex rounded-md border border-border p-0.5" role="tablist" aria-label={t.title}>
            <Button
              type="button"
              role="tab"
              aria-selected={modalTab === "control"}
              size="sm"
              variant={modalTab === "control" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => setModalTab("control")}
              data-slot="voice-tab-control"
            >
              {t.tabControl}
            </Button>
            <Button
              type="button"
              role="tab"
              aria-selected={modalTab === "settings"}
              size="sm"
              variant={modalTab === "settings" ? "secondary" : "ghost"}
              className="h-7 gap-1 px-2.5 text-xs"
              onClick={() => setModalTab("settings")}
              data-slot="voice-tab-settings"
            >
              <Settings2Icon className="size-3.5" />
              <span>{t.tabSettings}</span>
            </Button>
          </div>
        </DialogHeader>

        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-3 sm:px-5 sm:py-4">
          {stateQuery.isPending ? (
            <div className="flex items-center gap-2 py-8 text-sm text-muted-foreground">
              <Spinner />
              <span>{t.title}</span>
            </div>
          ) : modalTab === "settings" && settings ? (
            <VoiceSettingsPanel
              active={modalOpen && modalTab === "settings"}
              language={runtime.language}
              settings={settings}
              sttModels={sttModels}
              ttsModels={ttsModels}
              chatModels={chatModels}
              voices={voices}
              voicesModel={voicesModel}
              loadingStt={sttCatalog.isFetching}
              loadingTts={ttsCatalog.isFetching}
              loadingChat={chatCatalog.isFetching}
              loadingVoices={voicesCatalog.isFetching}
              sttError={sttError}
              ttsError={ttsError}
              chatError={chatError}
              voicesError={voicesError}
              fillersEnabled={fillersEnabled}
              onFillersEnabledChange={setFillersEnabled}
              fillerProgress={fillerProgress}
              saving={saveSettingsMutation.isPending}
              testingVoice={testingVoice}
              onSave={handleSaveSettings}
              onCancel={() => setModalTab("control")}
              onNavigateConfig={() => setModalOpen(false)}
              onTestVoice={handleTestVoice}
              onTtsModelChange={setSelectedTtsModelForVoices}
            />
          ) : (
            <VoiceDeskControlBody
              runtime={runtime}
              inModal
              onNavigateThread={() => setModalOpen(false)}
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

  if (runtime.stateQuery.isPending) {
    return (
      <Card>
        <CardContent className="flex items-center gap-2 pt-6 text-sm text-muted-foreground">
          <Spinner />
          <span>{t.title}</span>
        </CardContent>
      </Card>
    )
  }

  return (
    <>
      <VoiceDeskControlBody runtime={runtime} inModal={false} />
      {runtime.settings && (
        <VoiceSettingsDialog
          open={runtime.settingsOpen}
          onOpenChange={runtime.setSettingsOpen}
          language={runtime.language}
          settings={runtime.settings}
          sttModels={runtime.sttModels}
          ttsModels={runtime.ttsModels}
          chatModels={runtime.chatModels}
          voices={runtime.voices}
          voicesModel={runtime.voicesModel}
          loadingStt={runtime.sttCatalog.isFetching}
          loadingTts={runtime.ttsCatalog.isFetching}
          loadingChat={runtime.chatCatalog.isFetching}
          loadingVoices={runtime.voicesCatalog.isFetching}
          sttError={runtime.sttError}
          ttsError={runtime.ttsError}
          chatError={runtime.chatError}
          voicesError={runtime.voicesError}
          fillersEnabled={runtime.fillersEnabled}
          onFillersEnabledChange={runtime.setFillersEnabled}
          fillerProgress={runtime.fillerProgress}
          saving={runtime.saveSettingsMutation.isPending}
          testingVoice={runtime.testingVoice}
          onSave={runtime.handleSaveSettings}
          onTestVoice={runtime.handleTestVoice}
          onTtsModelChange={runtime.setSelectedTtsModelForVoices}
        />
      )}
    </>
  )
}

function VoiceDeskControlBody({
  runtime,
  inModal,
  onNavigateThread,
}: {
  runtime: VoiceDeskRuntime
  inModal: boolean
  onNavigateThread?: () => void
}) {
  const t = voiceCopy(runtime.language)
  const {
    language,
    settings,
    masterThread,
    masterRunning,
    masterToolStatus,
    resetMasterThreadMutation,
    threads,
    presenceMode,
    inputMode,
    focusThreadId,
    setFocusThreadId,
    setFocusUntil,
    focusedThread,
    micActive,
    muted,
    setMuted,
    pttHolding,
    processing,
    speaking,
    sseConnected,
    levels,
    errorBanner,
    setErrorBanner,
    timeline,
    ambient,
    setAmbient,
    ambientExpanded,
    setAmbientExpanded,
    pending,
    setPending,
    pendingCountdown,
    briefingQueue,
    hotWindowSeconds,
    meterState,
    setSettingsOpen,
    setModalTab,
    drawerOpen,
    setDrawerOpen,
    quickText,
    setQuickText,
    testingVoice,
    setSelectedTtsModelForVoices,
    sttModels,
    ttsModels,
    chatModels,
    voices,
    voicesModel,
    sttCatalog,
    ttsCatalog,
    chatCatalog,
    voicesCatalog,
    sttError,
    ttsError,
    chatError,
    voicesError,
    saveSettingsMutation,
    dispatchMutation,
    speakNow,
    commitPending,
    submitUtterance,
    toggleMic,
    handleSkipSpeech,
    handlePttDown,
    handlePttUp,
    handleSaveSettings,
    handleTestVoice,
    stateQuery,
  } = runtime

  return (
    <div className="flex flex-col gap-4" data-slot="voice-desk">
      {(errorBanner || stateQuery.error) && (
        <Alert variant="destructive" data-slot="voice-error-banner">
          <AlertCircleIcon className="size-4" />
          <AlertTitle>{t.title}</AlertTitle>
          <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
            <span className="break-words">{errorBanner ?? errorMessage(stateQuery.error)}</span>
            {errorBanner && (
              <Button type="button" size="sm" variant="outline" onClick={() => setErrorBanner(null)}>
                {t.close}
              </Button>
            )}
          </AlertDescription>
        </Alert>
      )}

      {/* Top control strip */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-card px-3 py-2.5">
        <div className="flex flex-wrap items-center gap-2">
          {!inModal && (
            <Badge variant={sseConnected ? "default" : "outline"} className="gap-1.5 font-mono text-xs">
              <span className={cn("size-1.5 rounded-full", sseConnected ? "bg-background" : "bg-muted-foreground")} />
              {sseConnected ? t.connected : t.disconnected}
            </Badge>
          )}
          {presenceMode === "shared" && hotWindowSeconds > 0 && (
            <Badge variant="secondary" className="font-mono text-xs tabular-nums">
              {t.hotWindowSeconds.replace("{seconds}", String(hotWindowSeconds))}
            </Badge>
          )}
          <div className="inline-flex rounded-md border border-border p-0.5" role="group" aria-label="Presence mode">
            <Button
              type="button"
              size="sm"
              variant={presenceMode === "solo" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ presence_mode: "solo" })}
            >
              {t.modeSolo}
            </Button>
            <Button
              type="button"
              size="sm"
              variant={presenceMode === "shared" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ presence_mode: "shared" })}
            >
              {t.modeShared}
            </Button>
          </div>
          <div className="inline-flex rounded-md border border-border p-0.5" role="group" aria-label="Input mode">
            <Button
              type="button"
              size="sm"
              variant={inputMode === "vad" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ input_mode: "vad" })}
            >
              {t.inputVad}
            </Button>
            <Button
              type="button"
              size="sm"
              variant={inputMode === "ptt" ? "secondary" : "ghost"}
              className="h-7 px-2.5 text-xs"
              onClick={() => saveSettingsMutation.mutate({ input_mode: "ptt" })}
            >
              {t.inputPtt}
            </Button>
          </div>
        </div>
        <div className="flex items-center gap-2">
          {briefingQueue.length > 0 && (
            <Badge variant="secondary" className="font-mono text-xs">
              {t.queuedBriefings.replace("{count}", String(briefingQueue.length))}
            </Badge>
          )}
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-8 gap-1.5 text-xs lg:hidden"
            onClick={() => setDrawerOpen(true)}
          >
            <ListTreeIcon className="size-3.5" />
            <span>{t.monitorDrawer}</span>
            <Badge variant="secondary" className="px-1.5 font-mono text-[10px]">
              {threads.length}
            </Badge>
          </Button>
          {!inModal && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-8 gap-1.5 text-xs"
              onClick={() => setSettingsOpen(true)}
              data-slot="voice-settings-trigger"
            >
              <Settings2Icon className="size-3.5" />
              <span className="hidden sm:inline">{t.settings}</span>
            </Button>
          )}
          {inModal && settings?.ready && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-8 gap-1.5 text-xs text-muted-foreground"
              onClick={() => setModalTab("settings")}
            >
              <Settings2Icon className="size-3.5" />
              <span className="hidden sm:inline">{settings.router_reasoning_effort}</span>
            </Button>
          )}
        </div>
      </div>

      {/* Onboarding setup card when STT or TTS is not configured */}
      {settings && !settings.ready ? (
        <VoiceSetupCard
          language={language}
          settings={settings}
          sttModels={sttModels}
          ttsModels={ttsModels}
          chatModels={chatModels}
          voices={voices}
          voicesModel={voicesModel}
          loadingStt={sttCatalog.isFetching}
          loadingTts={ttsCatalog.isFetching}
          loadingChat={chatCatalog.isFetching}
          loadingVoices={voicesCatalog.isFetching}
          sttError={sttError}
          ttsError={ttsError}
          chatError={chatError}
          voicesError={voicesError}
          saving={saveSettingsMutation.isPending}
          testingVoice={testingVoice}
          onSave={handleSaveSettings}
          onNavigateConfig={onNavigateThread}
          onTestVoice={handleTestVoice}
          onTtsModelChange={setSelectedTtsModelForVoices}
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1fr)_280px]">
          <div className="flex flex-col gap-4">
            <Card>
              <CardContent className="flex flex-col gap-4 pt-5">
                <div className="flex flex-col items-center gap-4 py-1">
                  <VoiceLevelMeter levels={levels} state={meterState} language={language} hotWindowSeconds={hotWindowSeconds} />

                  <div className="flex flex-wrap items-center justify-center gap-2">
                    {inputMode === "vad" ? (
                      <Button
                        type="button"
                        size="lg"
                        variant={micActive ? "destructive" : "default"}
                        className="min-w-44 gap-2"
                        onClick={() => void toggleMic()}
                        data-slot="voice-mic-toggle"
                      >
                        {micActive ? <MicOffIcon className="size-4" /> : <MicIcon className="size-4" />}
                        <span>{micActive ? t.stopVad : t.startVad}</span>
                      </Button>
                    ) : (
                      <Button
                        type="button"
                        size="lg"
                        variant={pttHolding ? "destructive" : "default"}
                        className="min-w-44 gap-2 select-none"
                        onPointerDown={() => void handlePttDown()}
                        onPointerUp={handlePttUp}
                        onPointerLeave={handlePttUp}
                        data-slot="voice-ptt-button"
                      >
                        <MicIcon className="size-4" />
                        <span>{pttHolding ? t.releaseToSend : t.holdToTalk}</span>
                      </Button>
                    )}

                    {micActive && (
                      <Button
                        type="button"
                        variant={muted ? "secondary" : "outline"}
                        size="lg"
                        className="gap-1.5"
                        onClick={() => setMuted((prev) => !prev)}
                      >
                        {muted ? <MicOffIcon className="size-4" /> : <MicIcon className="size-4" />}
                        <span>{muted ? t.unmute : t.mute}</span>
                      </Button>
                    )}

                    {speaking && (
                      <Button
                        type="button"
                        variant="outline"
                        size="lg"
                        className="gap-1.5"
                        onClick={handleSkipSpeech}
                      >
                        <SkipForwardIcon className="size-4" />
                        <span>{t.skipSpeech}</span>
                      </Button>
                    )}
                  </div>

                  <p className="text-center text-xs text-muted-foreground">{t.shortcutsHint}</p>
                </div>

                {/* Pending dispatch countdown / confirmation */}
                {pending && (
                  <div
                    className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-foreground/30 bg-muted/40 px-3 py-2.5 text-sm"
                    data-slot="voice-pending-bar"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="font-medium">
                        {pending.confirmRequired
                          ? t.pendingConfirmTitle.replace("{target}", pending.targetLabel)
                          : t.pendingDispatchTitle
                              .replace("{target}", pending.targetLabel)
                              .replace("{seconds}", String(pendingCountdown))}
                      </div>
                      <div className="truncate text-xs text-muted-foreground">{pending.prompt}</div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      {pending.confirmRequired ? (
                        <>
                          <Button type="button" size="sm" variant="destructive" onClick={() => commitPending(pending)}>
                            {t.confirmRun}
                          </Button>
                          <Button type="button" size="sm" variant="outline" onClick={() => setPending(null)}>
                            {t.cancelRun}
                          </Button>
                        </>
                      ) : (
                        <>
                          <Button type="button" size="sm" variant="outline" onClick={() => setPending(null)}>
                            {t.undo}
                          </Button>
                          <Button type="button" size="sm" onClick={() => commitPending(pending)}>
                            {t.sendNow}
                          </Button>
                        </>
                      )}
                    </div>
                  </div>
                )}

                {/* Persistent Voice Master Thread bar */}
                <div
                  className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-muted/20 px-3 py-2 text-xs"
                  data-slot="voice-master-thread-bar"
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <MessageSquareIcon className="size-3.5 shrink-0 text-muted-foreground" />
                    <span className="shrink-0 text-muted-foreground">{t.masterThreadLabel}:</span>
                    <span className="truncate font-medium">
                      {masterThread ? masterThread.title : t.masterThreadEmpty}
                    </span>
                    {(masterRunning || masterThread?.display_status === "running") && (
                      <Badge variant="secondary" className="gap-1 px-1.5 font-mono text-[10px]">
                        <Spinner className="size-2.5" />
                        <span>
                          {masterToolStatus
                            ? t.masterThreadTool.replace("{tool}", masterToolStatus)
                            : t.masterThreadThinking}
                        </span>
                      </Badge>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {masterThread && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-6 px-2 text-xs"
                        asChild
                        onClick={onNavigateThread}
                      >
                        <Link to={`/threads/${masterThread.id}`}>
                          <ExternalLinkIcon className="mr-1 size-3" />
                          {t.masterThreadOpen}
                        </Link>
                      </Button>
                    )}
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-6 gap-1 px-2 text-xs"
                      disabled={resetMasterThreadMutation.isPending}
                      onClick={() => resetMasterThreadMutation.mutate()}
                      data-slot="voice-master-reset"
                    >
                      <RotateCcwIcon className="size-3" />
                      <span>
                        {resetMasterThreadMutation.isPending
                          ? t.masterThreadResetting
                          : t.masterThreadReset}
                      </span>
                    </Button>
                  </div>
                </div>

                {/* Active focus pill */}
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border px-3 py-2 text-xs">
                  <div className="flex min-w-0 items-center gap-2">
                    <span className="text-muted-foreground">{t.focusLabel}:</span>
                    <span className="truncate font-medium">
                      {focusedThread ? focusedThread.title : t.noFocus}
                    </span>
                  </div>
                  {focusedThread && (
                    <div className="flex items-center gap-2">
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="h-6 px-2 text-xs"
                        onClick={() => setFocusThreadId(null)}
                      >
                        {t.noFocus}
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-6 px-2 text-xs"
                        asChild
                        onClick={onNavigateThread}
                      >
                        <Link to={`/threads/${focusedThread.id}`}>
                          <ExternalLinkIcon className="mr-1 size-3" />
                          {t.openThread}
                        </Link>
                      </Button>
                    </div>
                  )}
                </div>

                {/* Silent quick-command text input */}
                <form
                  className="flex items-center gap-2"
                  onSubmit={(event) => {
                    event.preventDefault()
                    const trimmed = quickText.trim()
                    if (!trimmed || processing) return
                    setQuickText("")
                    void submitUtterance({ text: trimmed, forceSolo: true })
                  }}
                >
                  <Input
                    value={quickText}
                    onChange={(event) => setQuickText(event.target.value)}
                    placeholder={t.quickInputPlaceholder}
                    disabled={processing}
                    aria-label={t.quickInputPlaceholder}
                    data-slot="voice-quick-input"
                  />
                  <Button type="submit" size="sm" disabled={processing || !quickText.trim()} className="gap-1.5">
                    <SendIcon className="size-3.5" />
                    <span>{t.quickSend}</span>
                  </Button>
                </form>
              </CardContent>
            </Card>

            {/* Spoken timeline */}
            <Card>
              <CardHeader className="flex flex-row items-center justify-between pb-3">
                <CardTitle className="text-sm">{t.timelineTitle}</CardTitle>
                <span className="font-mono text-xs text-muted-foreground">{timeline.length}</span>
              </CardHeader>
              <CardContent className="flex flex-col gap-2">
                {timeline.length === 0 ? (
                  <p className="py-4 text-center text-sm text-muted-foreground">{t.timelineEmpty}</p>
                ) : (
                  timeline.map((entry) => {
                    const roleLabel =
                      entry.role === "user"
                        ? t.roleUser
                        : entry.role === "router"
                          ? t.roleRouter
                          : entry.role === "alert"
                            ? t.roleAlert
                            : t.roleBriefing
                    return (
                      <div
                        key={entry.id}
                        className={cn(
                          "flex flex-col gap-1.5 rounded-md border px-3 py-2 text-sm",
                          entry.role === "alert"
                            ? "border-destructive/50 bg-destructive/5"
                            : entry.role === "user"
                              ? "border-border bg-muted/30"
                              : "border-border bg-card",
                        )}
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                          <div className="flex items-center gap-1.5">
                            <Badge variant={entry.role === "alert" ? "destructive" : "outline"} className="text-[10px]">
                              {roleLabel}
                            </Badge>
                            {entry.threadTitle && <span className="truncate font-medium text-foreground">{entry.threadTitle}</span>}
                          </div>
                          <div className="flex items-center gap-1.5">
                            {entry.sentences.length > 0 && (
                              <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                className="h-6 gap-1 px-1.5 text-xs"
                                onClick={() => void speakNow(entry.sentences)}
                              >
                                <Volume2Icon className="size-3" />
                                <span>{t.replay}</span>
                              </Button>
                            )}
                            {entry.threadId && (
                              <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                className="h-6 px-1.5 text-xs"
                                asChild
                                onClick={onNavigateThread}
                              >
                                <Link to={`/threads/${entry.threadId}`}>{t.openThread}</Link>
                              </Button>
                            )}
                          </div>
                        </div>
                        {entry.text ? (
                          <p className="whitespace-pre-wrap break-words leading-relaxed">
                            {entry.text}
                            {entry.streaming && (
                              <span className="ml-1 inline-block h-3 w-1.5 animate-pulse rounded-xs bg-foreground/60 align-middle" />
                            )}
                          </p>
                        ) : entry.streaming ? (
                          <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
                            <Spinner className="size-3" />
                            <span>
                              {masterToolStatus
                                ? t.masterThreadTool.replace("{tool}", masterToolStatus)
                                : t.masterThreadThinking}
                            </span>
                          </p>
                        ) : null}
                      </div>
                    )
                  })
                )}

                {ambient.length > 0 && (
                  <div className="mt-2 rounded-md border border-border/70" data-slot="voice-ambient-bar">
                    <button
                      type="button"
                      className="flex w-full items-center justify-between px-3 py-2 text-xs text-muted-foreground hover:text-foreground"
                      onClick={() => setAmbientExpanded((prev) => !prev)}
                      data-slot="voice-ambient-toggle"
                    >
                      <span>{t.ambientToggle.replace("{count}", String(ambient.length))}</span>
                      {ambientExpanded ? <ChevronUpIcon className="size-3.5" /> : <ChevronDownIcon className="size-3.5" />}
                    </button>
                    {ambientExpanded && (
                      <div className="flex flex-col gap-1.5 border-t border-border/70 px-3 py-2">
                        {ambient.map((item) => (
                          <div key={item.id} className="flex flex-wrap items-center justify-between gap-2 text-xs">
                            <div className="min-w-0 flex-1">
                              <span className="text-foreground">{item.transcript}</span>
                              <span className="ml-2 text-muted-foreground">({item.reason})</span>
                            </div>
                            <Button
                              type="button"
                              variant="outline"
                              size="sm"
                              className="h-6 px-2 text-xs"
                              onClick={() => {
                                setAmbient((prev) => prev.filter((a) => a.id !== item.id))
                                void submitUtterance({ text: item.transcript, forceSolo: true })
                              }}
                            >
                              {t.ambientRescue}
                            </Button>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </CardContent>
            </Card>
          </div>

          {/* Desktop thread board */}
          <Card className="hidden h-fit lg:block">
            <CardHeader className="pb-3">
              <CardTitle className="flex items-center justify-between text-sm">
                <span>{t.globalBoard}</span>
                <span className="font-mono text-xs text-muted-foreground">{threads.length}</span>
              </CardTitle>
            </CardHeader>
            <CardContent>
              <VoiceThreadBoard
                language={language}
                threads={threads}
                focusThreadId={focusThreadId}
                queuedCount={briefingQueue.length}
                hideHeader
                onSelectFocus={(id) => {
                  setFocusThreadId(id)
                  setFocusUntil(id ? Date.now() + FOCUS_GOLDEN_WINDOW_MS : 0)
                }}
                onStopThread={(id) => dispatchMutation.mutate({ action: "cancel", thread_id: id })}
                onOpenThread={onNavigateThread}
              />
            </CardContent>
          </Card>
        </div>
      )}

      {/* Mobile thread board sheet */}
      <Dialog open={drawerOpen} onOpenChange={setDrawerOpen}>
        <DialogContent className="max-h-[85dvh] max-w-md overflow-y-auto overscroll-contain">
          <DialogHeader>
            <DialogTitle>{t.globalBoard}</DialogTitle>
          </DialogHeader>
          <VoiceThreadBoard
            language={language}
            threads={threads}
            focusThreadId={focusThreadId}
            queuedCount={briefingQueue.length}
            hideHeader
            onSelectFocus={(id) => {
              setFocusThreadId(id)
              setFocusUntil(id ? Date.now() + FOCUS_GOLDEN_WINDOW_MS : 0)
              setDrawerOpen(false)
            }}
            onStopThread={(id) => dispatchMutation.mutate({ action: "cancel", thread_id: id })}
            onOpenThread={() => {
              setDrawerOpen(false)
              onNavigateThread?.()
            }}
          />
        </DialogContent>
      </Dialog>
    </div>
  )
}
