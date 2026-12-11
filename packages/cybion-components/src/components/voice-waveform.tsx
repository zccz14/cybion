import { useEffect, useRef, type RefObject } from "react"

// Meter the recorder's own stream. Never request another microphone or send it
// to the speakers. A missing analyser must not prevent recording or sending.
export function VoiceWaveform({ stream }: { stream: RefObject<MediaStream | null> }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  useEffect(() => {
    const element = canvas.current
    const media = stream.current
    const pen = element?.getContext("2d")
    if (!element || !pen || !window.AudioContext || !media?.getAudioTracks?.().length) return
    let context: AudioContext | undefined
    let timer: number | undefined
    try {
      context = new AudioContext()
      const source = context.createMediaStreamSource(media)
      const analyser = context.createAnalyser()
      analyser.fftSize = 2048
      source.connect(analyser)
      const samples = new Float32Array(analyser.fftSize)
      const levels = new Float32Array(160)
      const draw = () => {
        analyser.getFloatTimeDomainData(samples)
        let peak = 0
        for (const sample of samples) peak = Math.max(peak, Math.abs(sample))
        levels.copyWithin(0, 1)
        levels[levels.length - 1] = Math.sqrt(peak)
        const width = element.clientWidth
        if (element.width !== width * 2) element.width = width * 2
        pen.clearRect(0, 0, element.width, element.height)
        pen.fillStyle = getComputedStyle(element).color
        for (let i = 0; i < levels.length && i * 10 < element.width; i++) {
          const height = Math.max(5, levels[levels.length - 1 - i] * 64)
          pen.beginPath()
          pen.roundRect(element.width - 5 - i * 10, (64 - height) / 2, 5, height, 2.5)
          pen.fill()
        }
      }
      draw()
      timer = window.setInterval(draw, 50)
    } catch (error) {
      console.warn("[cybion] Audio meter unavailable", error)
    }
    return () => {
      window.clearInterval(timer)
      void context?.close()
    }
  }, [stream])
  return <canvas aria-hidden ref={canvas} height={64} className="h-8 min-w-0 flex-1 text-primary" />
}
