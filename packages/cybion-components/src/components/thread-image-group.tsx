import { Carousel, CarouselContent, CarouselItem, CarouselNext, CarouselPrevious } from "../ui/carousel"
import { threadHistoryRecordKey, threadImage, type HistoryRecord } from "../lib/thread-history"
import { ImagePreview } from "./image-preview"

const copy = {
  en: { open: "Open image", generated: "Generated image", screenshot: "Screenshot", viewed: "Viewed image" },
  zh: { open: "查看图片", generated: "生成的图片", screenshot: "屏幕截图", viewed: "查看的图片" },
} as const

export function ThreadImageGroup({ language, images }: { language: "en" | "zh"; images: readonly HistoryRecord[] }) {
  const text = copy[language]
  const labels = { generated: text.generated, screenshot: text.screenshot, viewed: text.viewed } as const
  const files = images.flatMap((record) => {
    const image = threadImage(record)
    if (image === null) return []
    return [{ key: threadHistoryRecordKey(record), label: labels[image.kind], source: image.source }]
  })
  return <div data-slot="thread-image-group" className="min-w-0 max-w-xl">
    <Carousel opts={{ align: "start" }}>
      <CarouselContent>
        {files.map((file) => <CarouselItem key={file.key}>
          <ImagePreview language={language} label={file.label} openLabel={text.open} source={file.source} />
        </CarouselItem>)}
      </CarouselContent>
      {files.length > 1 && <>
        <CarouselPrevious className="left-2" />
        <CarouselNext className="right-2" />
      </>}
    </Carousel>
  </div>
}
