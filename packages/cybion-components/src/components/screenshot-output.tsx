import { ImagePreview } from "./image-preview"

const copy = {
  en: { image: "Screenshot", open: "Open screenshot" },
  zh: { image: "屏幕截图", open: "查看截图" },
} as const

export function ScreenshotOutput({ language, source }: { language: "en" | "zh"; source: string }) {
  return (
    <ImagePreview
      language={language}
      source={source}
      label={copy[language].image}
      openLabel={copy[language].open}
      triggerClassName="mt-2 block"
    />
  )
}
