import { readFileSync } from "node:fs"
import { describe, expect, it } from "vitest"

/**
 * The published surface, frozen.
 *
 * Every entry is either a component or a hook that owns its own data flow.
 * The settings surface ships two hooks (`useNewThreadSettings`,
 * `useThreadSettingsPanel`) and no writer functions: a host passes a concrete
 * `ThreadSettings` value around and never assembles a payload.
 */
const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8")

function exported(source: string) {
  return [...source.matchAll(/export (type )?\{([\s\S]*?)\} from/g)].flatMap(([, isType, names]) =>
    names.split(",").map((part) => part.trim()).filter(Boolean).map((part) => ({ name: part.split(/\s+as\s+/).pop()!.trim(), isType: Boolean(isType) })),
  )
}

const surface = exported(read("../src/index.ts"))
const values = surface.filter((entry) => !entry.isType).map((entry) => entry.name).sort()
const types = surface.filter((entry) => entry.isType).map((entry) => entry.name).sort()

describe("the published surface", () => {
  it("exports components and hooks, in a list short enough to read", () => {
    expect(values).toEqual([
      "ComposerAttach", "ComposerAttachments", "ComposerAudio", "ComposerAudioNotice",
      "ComposerDraftNotice", "ComposerFileNotice", "ComposerLengthNotice", "CybionThreadProvider",
      "CybionThreadView", "CybionVoiceAssistant", "HistoryMessage", "REASONING_EFFORTS", "ThreadHistory",
      "ThreadSettingsButton", "ThreadSettingsFields", "ThreadSettingsPopover", "ThreadStatusBadge",
      "ThreadUsageDetails", "ThreadUsagePanel", "ThreadUsageSummary", "attachComposerAudio",
      "attachComposerImages", "audioDraftScope", "cn", "composeComposerInput", "composerAction",
      "composerDraftKey", "emptyThreadUsage", "errorMessage", "formatBytes", "formatRelativeTime",
      "formatStatsDuration", "formattedTime", "handleChatInputKeyDown", "historyPayloadObject",
      "historyPayloadText", "manualLoadNotice", "maxInputChars", "newestRecordId", "oldestRecordId",
      "pendingResponseRecords", "threadStatusLabel", "threadStatusText", "useComposerAttach",
      "useComposerDraft", "useComposerFiles", "useComposerImages", "useCybionVoice", "useNewThreadSettings",
      "useNowSeconds", "useThreadSettingsPanel",
    ])
  })

  it("carries only the types those components and hooks take or return", () => {
    expect(types).toEqual([
      "AudioTranscriptionFunctionCall", "ComposerFile", "CybionLink", "CybionLinkProps",
      "CybionThreadProviderProps", "CybionThreadSource", "CybionThreadSummary", "CybionThreadViewProps", "CybionVoiceAssistantProps", "CybionVoiceSession",
      "HistoryRecord", "Language",
      "ManualSummary", "NewThreadSettings", "ReasoningEffort", "SkippedFile", "SkippedFileReason",
      "Thread", "ThreadDisplayStatus", "ThreadHistoryWindow",
      "ThreadManualLoadsView", "ThreadPreset", "ThreadResponseView", "ThreadSettings", "ThreadSettingsPanel",
      "ThreadUsage", "UseCybionVoiceOptions", "VoiceAssistantState", "VoiceAssistantTranscript", "Worker",
    ])
  })

  it("does not publish the algorithm behind a surface", () => {
    for (const internal of [
      "threadSettingsFromThread", "threadSettingsPatch",
      "sameThreadSettings", "budgetTooLarge", "THREAD_SETTINGS_FIELDS",
      "AssistantMessage", "BashCommand", "CybionToolCall", "UserInputMessage", "CybionThreadClient",
      "CybionApiError", "copyFor", "fillCopy", "CopyKey", "useCybion", "groupThreadHistory",
      "pollThreadHistory", "MessageScroller", "UsdBudgetInput", "EmbeddedVoiceCapture", "EmbeddedVoicePlayer", "consumeThreadVoiceResponse", "decodeAudioBase64",
    ]) {
      expect(values, `${internal} must not be published`).not.toContain(internal)
    }
  })

  it("gives each published surface an owner of its data flow", () => {
    const hooks = read("../src/hooks/use-thread-settings-form.ts")
    for (const hook of ["useNewThreadSettings", "useThreadSettingsPanel"]) {
      expect(hooks).toContain(`export function ${hook}(`)
      expect(values).toContain(hook)
    }
    expect(read("../src/internal.ts")).toContain("不是包的公开面")
  })
})
