import { StrictMode, useState } from "react"
import { createRoot } from "react-dom/client"

import "../src/styles.css"
import { ImagePreview } from "@zccz14/cybion-components/internal"

function highResDetailPng() {
  const canvas = document.createElement("canvas")
  canvas.width = 2400
  canvas.height = 1600
  const ctx = canvas.getContext("2d")!
  ctx.fillStyle = "#f8fafc"
  ctx.fillRect(0, 0, 2400, 1600)

  // Draw fine coordinate grid to verify detail legibility when zoomed in.
  ctx.strokeStyle = "#cbd5e1"
  ctx.lineWidth = 2
  for (let x = 0; x <= 2400; x += 200) {
    ctx.beginPath()
    ctx.moveTo(x, 0)
    ctx.lineTo(x, 1600)
    ctx.stroke()
  }
  for (let y = 0; y <= 1600; y += 200) {
    ctx.beginPath()
    ctx.moveTo(0, y)
    ctx.lineTo(2400, y)
    ctx.stroke()
  }

  // Border frame
  ctx.strokeStyle = "#1e293b"
  ctx.lineWidth = 12
  ctx.strokeRect(24, 24, 2352, 1552)

  // Corner badges
  const corners = [
    { x: 48, y: 48, color: "#2563eb", text: "TOP-LEFT (0, 0)" },
    { x: 1900, y: 48, color: "#059669", text: "TOP-RIGHT (2400, 0)" },
    { x: 48, y: 1452, color: "#d97706", text: "BOTTOM-LEFT (0, 1600)" },
    { x: 1850, y: 1452, color: "#dc2626", text: "BOTTOM-RIGHT (2400, 1600)" },
  ]
  for (const c of corners) {
    ctx.fillStyle = c.color
    ctx.fillRect(c.x, c.y, 460, 96)
    ctx.fillStyle = "#ffffff"
    ctx.font = "bold 28px monospace"
    ctx.fillText(c.text, c.x + 24, c.y + 58)
  }

  // Center fine-print block
  ctx.fillStyle = "#0f172a"
  ctx.fillRect(720, 620, 960, 360)
  ctx.fillStyle = "#f8fafc"
  ctx.font = "bold 48px sans-serif"
  ctx.fillText("CYBION HIGH-RES DETAIL", 820, 720)
  ctx.font = "24px monospace"
  ctx.fillStyle = "#94a3b8"
  ctx.fillText("2400 x 1600 px · Zoom to 1:1 to inspect fine text", 820, 790)
  ctx.fillStyle = "#38bdf8"
  ctx.font = "16px monospace"
  ctx.fillText("checksum=9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08", 820, 860)
  ctx.fillStyle = "#facc15"
  ctx.fillText("latency_p99=12.4ms  tokens_cached=94.2%  scale=exact", 820, 910)

  return canvas.toDataURL("image/png")
}

const largePng = highResDetailPng()

function Fixture() {
  const [language, setLanguage] = useState<"zh" | "en">("zh")
  return (
    <main className="flex min-h-svh flex-col gap-4 bg-background p-5 text-foreground">
      <header className="flex items-center gap-3 text-sm">
        <button type="button" onClick={() => setLanguage(language === "zh" ? "en" : "zh")}>Language</button>
        <button type="button" onClick={() => document.documentElement.classList.toggle("dark")}>Theme</button>
      </header>
      <ImagePreview
        language={language}
        source={largePng}
        label={language === "zh" ? "屏幕截图" : "Screenshot"}
        openLabel={language === "zh" ? "查看截图" : "Open screenshot"}
      />
    </main>
  )
}

createRoot(document.getElementById("root")!).render(<StrictMode><Fixture /></StrictMode>)
