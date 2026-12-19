import { useState } from "react"
import { createRoot } from "react-dom/client"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { HashRouter } from "react-router-dom"
import { VoiceDesk } from "../src/components/voice-desk"
import "../src/styles.css"

const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, init)
  if (!response.ok) throw new Error((await response.json()).error)
  return response.status === 204 ? undefined as T : response.json()
}

async function requestForm<T>(path: string, form: FormData): Promise<T> {
  const response = await fetch(path, { method: "POST", body: form })
  if (!response.ok) throw new Error((await response.json()).error)
  return response.json()
}

async function requestSpeechBlob(payload: { text: string; model?: string; voice?: string }, signal?: AbortSignal): Promise<Blob> {
  const response = await fetch("/api/voice/speak", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
    signal,
  })
  if (!response.ok) throw new Error("TTS failed")
  return response.blob()
}

function Fixture() {
  const [language, setLanguage] = useState<"en" | "zh">("zh")
  return (
    <div className="mx-auto max-w-6xl p-4">
      <div className="mb-3 flex items-center justify-between">
        <h1 className="text-lg font-semibold tracking-tight">{language === "zh" ? "语音总控台" : "Voice Desk"}</h1>
        <button
          type="button"
          className="rounded-md border border-border px-2.5 py-1 text-xs"
          onClick={() => setLanguage(language === "zh" ? "en" : "zh")}
        >
          {language === "zh" ? "EN" : "中文"}
        </button>
      </div>
      <QueryClientProvider client={client}>
        <HashRouter>
          <VoiceDesk
            language={language}
            sessionId="voice-e2e"
            request={request}
            requestForm={requestForm}
            requestSpeechBlob={requestSpeechBlob}
            getBearer={async () => "test-token"}
            disableLiveStream
            initialTimeline={[
              {
                id: "t-user-1",
                role: "user",
                priority: "P0",
                threadId: "th-1",
                threadTitle: "发布 v0.9.14 检查",
                text: "帮我看一下生产构建跑完没有",
                sentences: [],
                createdAt: Date.now() - 15_000,
              },
              {
                id: "t-router-1",
                role: "router",
                priority: "P0",
                threadId: "th-1",
                threadTitle: "发布 v0.9.14 检查",
                text: "生产构建刚刚通过，549 项后端测试全绿。",
                sentences: ["生产构建刚刚通过，549 项后端测试全绿。"],
                createdAt: Date.now() - 12_000,
              },
              {
                id: "t-alert-1",
                role: "alert",
                priority: "P1",
                threadId: "th-2",
                threadTitle: "终极机器 · 磁盘检查",
                text: "Linux US 根分区使用率已达到 88%，修复线程正在等待你确认清理旧构建缓存。",
                sentences: ["Linux US 根分区使用率已达到 88%，修复线程正在等待你确认清理旧构建缓存。"],
                createdAt: Date.now() - 5_000,
              },
            ]}
            initialAmbient={[
              {
                id: "amb-1",
                transcript: "中午大家去楼下吃拉面吧",
                reason: "旁白/环境音",
                createdAt: Date.now() - 20_000,
              },
            ]}
          />
        </HashRouter>
      </QueryClientProvider>
    </div>
  )
}

createRoot(document.getElementById("root")!).render(<Fixture />)
