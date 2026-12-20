import { useState } from "react"
import { createRoot } from "react-dom/client"
import { CybionThreadProvider, CybionVoiceAssistant } from "@zccz14/cybion-components"
import "../src/styles.css"

function Fixture() {
  const [language, setLanguage] = useState<"en" | "zh">("zh")
  const [threadId, setThreadId] = useState<string | null>(null)
  return (
    <div className="mx-auto flex min-h-screen max-w-lg flex-col items-center justify-center gap-4 p-6">
      <div className="flex w-full max-w-[24rem] items-center justify-between">
        <div className="flex flex-col">
          <h1 className="text-sm font-semibold tracking-tight">
            {language === "zh" ? "第三方语音助手嵌入" : "Embedded Voice Assistant"}
          </h1>
          <span className="font-mono text-[11px] text-muted-foreground" data-testid="bound-thread">
            {threadId ?? (language === "zh" ? "自动建线程" : "Auto thread")}
          </span>
        </div>
        <button
          type="button"
          className="rounded-md border border-border px-2.5 py-1 text-xs"
          onClick={() => setLanguage(language === "zh" ? "en" : "zh")}
        >
          {language === "zh" ? "EN" : "中文"}
        </button>
      </div>
      <CybionThreadProvider
        baseUrl={window.location.origin}
        getToken={() => "test-token"}
        language={language}
      >
        <CybionVoiceAssistant onThreadCreated={(thread) => setThreadId(thread.id)} />
      </CybionThreadProvider>
    </div>
  )
}

createRoot(document.getElementById("root")!).render(<Fixture />)
