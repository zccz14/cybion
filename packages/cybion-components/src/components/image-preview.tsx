import { useCallback, useEffect, useRef, useState } from "react"
import { RotateCcwIcon, XIcon, ZoomInIcon, ZoomOutIcon } from "lucide-react"

import { Button } from "../ui/button"
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "../ui/dialog"
import {
  actualSizeScale,
  canPanImage,
  clampPanOffset,
  DEFAULT_ZOOM,
  doubleClickZoomTarget,
  fittedImageSize,
  formatZoomPercent,
  maxZoomScale,
  MIN_ZOOM,
  nextZoomStep,
  wheelZoomScale,
  zoomAroundPoint,
  type Point,
  type Size,
  type ZoomState,
} from "../lib/image-zoom"
import { cn } from "../lib/utils"

const copy = {
  en: {
    zoomIn: "Zoom in",
    zoomOut: "Zoom out",
    resetZoom: "Fit to window",
    actualSize: "Actual size (1:1)",
    close: "Close",
    hint: "Use the scroll wheel, pinch gesture, double-click, or toolbar buttons to zoom; drag to pan while zoomed in.",
  },
  zh: {
    zoomIn: "放大",
    zoomOut: "缩小",
    resetZoom: "适应窗口",
    actualSize: "原始尺寸 (1:1)",
    close: "关闭",
    hint: "支持滚轮、双指捏合、双击或工具栏按钮缩放，放大后可拖动查看细节。",
  },
} as const

type PinchState = {
  distance: number
  center: Point
  zoom: ZoomState
}

type DragState = {
  pointerId: number
  start: Point
  origin: Point
}

export type ImagePreviewProps = {
  language: "en" | "zh"
  source: string
  label: string
  openLabel: string
  triggerClassName?: string
  imageClassName?: string
}

export function ImagePreview({
  language,
  source,
  label,
  openLabel,
  triggerClassName,
  imageClassName,
}: ImagePreviewProps) {
  const [open, setOpen] = useState(false)
  const [zoom, setZoom] = useState<ZoomState>(DEFAULT_ZOOM)
  const [animate, setAnimate] = useState(false)
  const [dragging, setDragging] = useState(false)
  const [natural, setNatural] = useState<Size>({ width: 0, height: 0 })
  const [stageSize, setStageSize] = useState<Size>({ width: 0, height: 0 })
  const [fittedSize, setFittedSize] = useState<Size>({ width: 0, height: 0 })
  const [stageEl, setStageEl] = useState<HTMLDivElement | null>(null)

  const stageRef = useRef<HTMLDivElement | null>(null)
  const imgRef = useRef<HTMLImageElement | null>(null)
  const zoomRef = useRef<ZoomState>(zoom)
  zoomRef.current = zoom

  const pointersRef = useRef<Map<number, Point>>(new Map())
  const dragRef = useRef<DragState | null>(null)
  const pinchRef = useRef<PinchState | null>(null)

  const t = copy[language]

  const bindStageRef = useCallback((node: HTMLDivElement | null) => {
    stageRef.current = node
    setStageEl(node)
  }, [])

  const measureGeometry = useCallback(() => {
    const stageNode = stageRef.current
    const imgEl = imgRef.current
    const stage: Size = stageNode ? { width: stageNode.clientWidth, height: stageNode.clientHeight } : { width: 0, height: 0 }
    const nat: Size = imgEl && imgEl.naturalWidth > 0 && imgEl.naturalHeight > 0
      ? { width: imgEl.naturalWidth, height: imgEl.naturalHeight }
      : natural
    const fitted: Size = imgEl && imgEl.offsetWidth > 0 && imgEl.offsetHeight > 0
      ? { width: imgEl.offsetWidth, height: imgEl.offsetHeight }
      : fittedImageSize(nat, stage)
    return { stage, natural: nat, fitted }
  }, [natural])

  const syncGeometry = useCallback(() => {
    const { stage, natural: nat, fitted } = measureGeometry()
    setStageSize((current) => (current.width === stage.width && current.height === stage.height ? current : stage))
    setFittedSize((current) => (current.width === fitted.width && current.height === fitted.height ? current : fitted))
    if (nat.width > 0 && nat.height > 0) {
      setNatural((current) => (current.width === nat.width && current.height === nat.height ? current : nat))
    }
    setZoom((current) => {
      const clamped = clampPanOffset({ x: current.x, y: current.y }, current.scale, fitted, stage)
      if (clamped.x === current.x && clamped.y === current.y) return current
      return { ...current, x: clamped.x, y: clamped.y }
    })
  }, [measureGeometry])

  const handleOpenChange = useCallback((nextOpen: boolean) => {
    setOpen(nextOpen)
    setZoom(DEFAULT_ZOOM)
    setAnimate(false)
    setDragging(false)
    pointersRef.current.clear()
    dragRef.current = null
    pinchRef.current = null
  }, [])

  useEffect(() => {
    setZoom(DEFAULT_ZOOM)
    setNatural({ width: 0, height: 0 })
    setFittedSize({ width: 0, height: 0 })
  }, [source])

  const actualScale = actualSizeScale(natural, fittedSize)
  const maxScale = maxZoomScale(natural, fittedSize)
  const canPan = canPanImage(zoom.scale, fittedSize, stageSize)
  const isDefault = Math.abs(zoom.scale - 1) < 0.005 && Math.abs(zoom.x) < 0.5 && Math.abs(zoom.y) < 0.5
  const isActualSize = actualScale > 1.05 && Math.abs(zoom.scale - actualScale) < 0.03

  const applyZoom = useCallback((nextScale: number, anchor: Point, smooth: boolean) => {
    const { stage, natural: nat, fitted } = measureGeometry()
    const upper = maxZoomScale(nat, fitted)
    setAnimate(smooth)
    setZoom((current) => zoomAroundPoint(current, nextScale, anchor, fitted, stage, upper))
  }, [measureGeometry])

  const stepZoom = useCallback((direction: "in" | "out") => {
    const { natural: nat, fitted } = measureGeometry()
    const upper = maxZoomScale(nat, fitted)
    const next = nextZoomStep(zoomRef.current.scale, direction, upper)
    applyZoom(next, { x: 0, y: 0 }, true)
  }, [applyZoom, measureGeometry])

  const resetZoom = useCallback(() => {
    setAnimate(true)
    setZoom(DEFAULT_ZOOM)
  }, [])

  const toggleActualSize = useCallback(() => {
    const { natural: nat, fitted } = measureGeometry()
    const actual = actualSizeScale(nat, fitted)
    if (actual <= 1.05) return
    if (Math.abs(zoomRef.current.scale - actual) < 0.03) {
      resetZoom()
    } else {
      applyZoom(actual, { x: 0, y: 0 }, true)
    }
  }, [applyZoom, measureGeometry, resetZoom])

  const anchorFromClient = useCallback((clientX: number, clientY: number): Point => {
    const stageNode = stageRef.current
    if (!stageNode) return { x: 0, y: 0 }
    const rect = stageNode.getBoundingClientRect()
    return {
      x: clientX - (rect.left + rect.width / 2),
      y: clientY - (rect.top + rect.height / 2),
    }
  }, [])

  // Bind ResizeObserver and non-passive wheel zoom as soon as the portaled stage mounts.
  useEffect(() => {
    if (!open || !stageEl) return
    const raf = requestAnimationFrame(() => syncGeometry())

    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => syncGeometry()) : null
    observer?.observe(stageEl)

    const onWheel = (event: WheelEvent) => {
      event.preventDefault()
      const { stage, natural: nat, fitted } = measureGeometry()
      const upper = maxZoomScale(nat, fitted)
      const anchor = anchorFromClient(event.clientX, event.clientY)
      setAnimate(false)
      setZoom((current) => {
        const nextScale = wheelZoomScale(current.scale, event.deltaY, event.ctrlKey, upper)
        return zoomAroundPoint(current, nextScale, anchor, fitted, stage, upper)
      })
    }

    stageEl.addEventListener("wheel", onWheel, { passive: false })
    return () => {
      cancelAnimationFrame(raf)
      observer?.disconnect()
      stageEl.removeEventListener("wheel", onWheel)
    }
  }, [open, stageEl, anchorFromClient, measureGeometry, syncGeometry])

  // Keyboard shortcuts while the preview dialog is open.
  useEffect(() => {
    if (!open) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return
      if (event.key === "+" || event.key === "=") {
        event.preventDefault()
        stepZoom("in")
      } else if (event.key === "-" || event.key === "_") {
        event.preventDefault()
        stepZoom("out")
      } else if (event.key === "0") {
        event.preventDefault()
        resetZoom()
      } else if (event.key === "1") {
        event.preventDefault()
        toggleActualSize()
      } else if (
        event.key === "ArrowUp"
        || event.key === "ArrowDown"
        || event.key === "ArrowLeft"
        || event.key === "ArrowRight"
      ) {
        const { stage, fitted } = measureGeometry()
        if (!canPanImage(zoomRef.current.scale, fitted, stage)) return
        event.preventDefault()
        const step = 64
        const dx = event.key === "ArrowLeft" ? step : event.key === "ArrowRight" ? -step : 0
        const dy = event.key === "ArrowUp" ? step : event.key === "ArrowDown" ? -step : 0
        setAnimate(true)
        setZoom((current) => {
          const clamped = clampPanOffset({ x: current.x + dx, y: current.y + dy }, current.scale, fitted, stage)
          return { ...current, x: clamped.x, y: clamped.y }
        })
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [open, measureGeometry, resetZoom, stepZoom, toggleActualSize])

  const handleDoubleClick = useCallback((event: React.MouseEvent<HTMLDivElement>) => {
    const { natural: nat, fitted } = measureGeometry()
    const target = doubleClickZoomTarget(zoomRef.current.scale, nat, fitted)
    const anchor = target <= 1.01 ? { x: 0, y: 0 } : anchorFromClient(event.clientX, event.clientY)
    applyZoom(target, anchor, true)
  }, [anchorFromClient, applyZoom, measureGeometry])

  const handlePointerDown = useCallback((event: React.PointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "mouse" && event.button !== 0) return
    event.currentTarget.setPointerCapture?.(event.pointerId)
    pointersRef.current.set(event.pointerId, { x: event.clientX, y: event.clientY })

    if (pointersRef.current.size === 2) {
      const [first, second] = [...pointersRef.current.values()]
      const distance = Math.hypot(second.x - first.x, second.y - first.y)
      if (distance > 0) {
        pinchRef.current = {
          distance,
          center: anchorFromClient((first.x + second.x) / 2, (first.y + second.y) / 2),
          zoom: zoomRef.current,
        }
        dragRef.current = null
        setDragging(true)
        setAnimate(false)
      }
      return
    }

    const { stage, fitted } = measureGeometry()
    if (pointersRef.current.size === 1 && canPanImage(zoomRef.current.scale, fitted, stage)) {
      dragRef.current = {
        pointerId: event.pointerId,
        start: { x: event.clientX, y: event.clientY },
        origin: { x: zoomRef.current.x, y: zoomRef.current.y },
      }
      setDragging(true)
      setAnimate(false)
    }
  }, [anchorFromClient, measureGeometry])

  const handlePointerMove = useCallback((event: React.PointerEvent<HTMLDivElement>) => {
    if (!pointersRef.current.has(event.pointerId)) return
    pointersRef.current.set(event.pointerId, { x: event.clientX, y: event.clientY })

    if (pointersRef.current.size >= 2 && pinchRef.current) {
      const [first, second] = [...pointersRef.current.values()]
      const distance = Math.hypot(second.x - first.x, second.y - first.y)
      if (distance <= 0) return
      const currentCenter = anchorFromClient((first.x + second.x) / 2, (first.y + second.y) / 2)
      const { stage, natural: nat, fitted } = measureGeometry()
      const upper = maxZoomScale(nat, fitted)
      const base = pinchRef.current
      const nextScale = base.zoom.scale * (distance / base.distance)
      const zoomed = zoomAroundPoint(base.zoom, nextScale, base.center, fitted, stage, upper)
      const shifted = clampPanOffset(
        { x: zoomed.x + (currentCenter.x - base.center.x), y: zoomed.y + (currentCenter.y - base.center.y) },
        zoomed.scale,
        fitted,
        stage,
      )
      setZoom({ scale: zoomed.scale, x: shifted.x, y: shifted.y })
      return
    }

    const activeDrag = dragRef.current
    if (activeDrag && activeDrag.pointerId === event.pointerId) {
      const { stage, fitted } = measureGeometry()
      const dx = event.clientX - activeDrag.start.x
      const dy = event.clientY - activeDrag.start.y
      setZoom((current) => {
        const clamped = clampPanOffset(
          { x: activeDrag.origin.x + dx, y: activeDrag.origin.y + dy },
          current.scale,
          fitted,
          stage,
        )
        return { ...current, x: clamped.x, y: clamped.y }
      })
    }
  }, [anchorFromClient, measureGeometry])

  const endPointer = useCallback((event: React.PointerEvent<HTMLDivElement>) => {
    pointersRef.current.delete(event.pointerId)
    if (pointersRef.current.size < 2) {
      pinchRef.current = null
    }
    if (dragRef.current?.pointerId === event.pointerId) {
      dragRef.current = null
    }
    if (pointersRef.current.size === 0) {
      setDragging(false)
    }
  }, [])

  return <>
    <button
      type="button"
      aria-label={openLabel}
      className={cn(
        "cursor-zoom-in rounded-lg focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
        triggerClassName,
      )}
      onClick={() => handleOpenChange(true)}
    >
      <img
        src={source}
        alt={label}
        loading="lazy"
        decoding="async"
        className={cn("block max-h-72 w-auto max-w-full rounded-lg border bg-muted", imageClassName)}
      />
    </button>
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        showCloseButton={false}
        className="flex h-[calc(100svh-2rem)] w-[calc(100%-2rem)] max-w-[calc(100%-2rem)] flex-col gap-0 overflow-hidden p-0 sm:max-w-[calc(100%-2rem)]"
      >
        <DialogHeader className="shrink-0 flex-row items-center justify-between gap-2 border-b bg-popover px-3 py-2 text-left">
          <div className="flex min-w-0 items-center gap-2">
            <DialogTitle className="truncate text-sm font-medium">{label}</DialogTitle>
            {natural.width > 0 && natural.height > 0 && (
              <span
                data-slot="image-preview-dimensions"
                className="hidden shrink-0 font-mono text-xs text-muted-foreground tabular-nums sm:inline"
              >
                {natural.width} × {natural.height}
              </span>
            )}
            <DialogDescription className="sr-only">{t.hint}</DialogDescription>
          </div>
          <div data-slot="image-preview-toolbar" className="flex shrink-0 items-center gap-1">
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label={t.zoomOut}
              title={t.zoomOut}
              disabled={zoom.scale <= MIN_ZOOM + 0.001}
              onClick={() => stepZoom("out")}
            >
              <ZoomOutIcon />
            </Button>
            <span
              data-slot="image-preview-zoom"
              aria-live="polite"
              className="min-w-11 text-center font-mono text-xs text-muted-foreground tabular-nums select-none"
            >
              {formatZoomPercent(zoom.scale)}
            </span>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label={t.zoomIn}
              title={t.zoomIn}
              disabled={zoom.scale >= maxScale - 0.001}
              onClick={() => stepZoom("in")}
            >
              <ZoomInIcon />
            </Button>
            {actualScale > 1.05 && (
              <Button
                type="button"
                variant={isActualSize ? "secondary" : "ghost"}
                size="xs"
                aria-label={t.actualSize}
                aria-pressed={isActualSize}
                title={t.actualSize}
                onClick={toggleActualSize}
                className="font-mono"
              >
                1:1
              </Button>
            )}
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label={t.resetZoom}
              title={t.resetZoom}
              disabled={isDefault}
              onClick={resetZoom}
            >
              <RotateCcwIcon />
            </Button>
            <div aria-hidden="true" className="mx-0.5 h-4 w-px bg-border" />
            <DialogClose asChild>
              <Button type="button" variant="ghost" size="icon-sm" aria-label={t.close} title={t.close}>
                <XIcon />
              </Button>
            </DialogClose>
          </div>
        </DialogHeader>
        <div
          ref={bindStageRef}
          data-slot="image-preview-stage"
          onDoubleClick={handleDoubleClick}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={endPointer}
          onPointerCancel={endPointer}
          className={cn(
            "relative flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-muted/40 select-none touch-none",
            dragging ? "cursor-grabbing" : canPan ? "cursor-grab" : "cursor-zoom-in",
          )}
        >
          <img
            ref={imgRef}
            src={source}
            alt={label}
            draggable={false}
            onLoad={syncGeometry}
            data-slot="image-preview-img"
            style={{
              transform: `translate3d(${zoom.x}px, ${zoom.y}px, 0) scale(${zoom.scale})`,
              transformOrigin: "center center",
            }}
            className={cn(
              "max-h-full max-w-full object-contain will-change-transform",
              animate && !dragging ? "transition-transform duration-150 ease-out" : "transition-none",
            )}
          />
        </div>
      </DialogContent>
    </Dialog>
  </>
}
