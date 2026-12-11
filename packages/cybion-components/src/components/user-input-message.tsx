import { CopyReplyButton } from "./copy-reply-button"
import { AudioMessage } from "./audio-message"
import { ImagePreview } from "./image-preview"
import { MessageGroup } from "../ui/message"
import { userInputView, type AudioTranscriptState } from "../lib/history-payload"

const copy = {
  en: { image: "Pasted image", open: "Open image" },
  zh: { image: "粘贴的图片", open: "查看图片" },
} as const

export function UserInputMessage({ language, payload, footer, loadAudio, audioTranscripts, threadRunning = false }: {
  language: "en" | "zh"
  payload: unknown
  footer: string
  loadAudio?: (reference: string, mediaType: string | null) => Promise<string>
  audioTranscripts?: ReadonlyMap<string, AudioTranscriptState>
  threadRunning?: boolean
}) {
  const { text, images, audios } = userInputView(payload)
  return <MessageGroup>
    {images.length > 0 && <div className="flex flex-wrap justify-end gap-2">
      {images.map((dataUrl, index) => (
        <ImagePreview
          key={index}
          language={language}
          source={dataUrl}
          label={copy[language].image}
          openLabel={copy[language].open}
        />
      ))}
    </div>}
    <div className="flex flex-col items-end gap-1.5">
      {text !== "" && <div className="max-w-[75ch] whitespace-pre-wrap wrap-anywhere rounded-lg bg-user-message px-3 py-2 text-sm leading-6 text-user-message-foreground">{text}</div>}
      {audios.length > 0 && <div className="flex flex-col items-end gap-2">
        {audios.map((audio, index) => (
          <AudioMessage
            key={index}
            language={language}
            audio={audio}
            loadAudio={loadAudio}
            liveTranscript={audio.audioRef ? audioTranscripts?.get(audio.audioRef) : undefined}
            threadRunning={threadRunning}
          />
        ))}
      </div>}
      <div data-slot="user-footer" className="flex flex-wrap items-center gap-2 px-1">
        {text !== "" && <CopyReplyButton text={text} language={language} />}
        <span data-slot="user-meta" className="text-xs text-muted-foreground">{footer}</span>
      </div>
    </div>
  </MessageGroup>
}
