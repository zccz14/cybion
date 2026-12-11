import { ImagePreview } from "./image-preview"

const copy = {
  en: { image: "Viewed image", open: "Open image" },
  zh: { image: "查看的图片", open: "查看图片" },
} as const

export function ViewedOutput({ language, source }: { language: "en" | "zh"; source: string }) {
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
