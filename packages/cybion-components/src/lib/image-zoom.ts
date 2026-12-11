export type Size = { width: number; height: number }
export type Point = { x: number; y: number }
export type ZoomState = { scale: number; x: number; y: number }

export const MIN_ZOOM = 0.5
export const BASE_MAX_ZOOM = 8
export const ABSOLUTE_MAX_ZOOM = 16
export const DEFAULT_ZOOM: ZoomState = { scale: 1, x: 0, y: 0 }

const ZOOM_STEPS = [0.5, 0.75, 1, 1.25, 1.5, 2, 2.5, 3, 4, 6, 8, 12, 16] as const

/**
 * The image's resting display size inside the preview stage (`scale === 1`).
 * Images smaller than the stage keep their natural pixel size instead of being
 * upscaled blurry; larger images scale down proportionally to fit.
 */
export function fittedImageSize(natural: Size, stage: Size): Size {
  if (natural.width <= 0 || natural.height <= 0 || stage.width <= 0 || stage.height <= 0) {
    return { width: 0, height: 0 }
  }
  const ratio = Math.min(1, stage.width / natural.width, stage.height / natural.height)
  return { width: natural.width * ratio, height: natural.height * ratio }
}

/**
 * Zoom factor that displays the image at 1:1 natural pixels relative to its
 * fitted (`scale === 1`) size. Returns `1` when the image already fits at full
 * resolution or when dimensions are not yet measured.
 */
export function actualSizeScale(natural: Size, fitted: Size): number {
  if (natural.width <= 0 || natural.height <= 0 || fitted.width <= 0 || fitted.height <= 0) {
    return 1
  }
  const scale = Math.max(natural.width / fitted.width, natural.height / fitted.height)
  return scale > 1.01 ? scale : 1
}

/**
 * Upper zoom bound: at least `BASE_MAX_ZOOM`, and high enough that very tall or
 * wide screenshots can still be zoomed past 1:1 natural pixels.
 */
export function maxZoomScale(natural: Size, fitted: Size): number {
  const actual = actualSizeScale(natural, fitted)
  return Math.min(ABSOLUTE_MAX_ZOOM, Math.max(BASE_MAX_ZOOM, Math.ceil(actual * 2 * 10) / 10))
}

export function clampZoomScale(scale: number, maxScale: number): number {
  const bound = Math.max(MIN_ZOOM, maxScale)
  if (!Number.isFinite(scale)) return 1
  return Math.min(bound, Math.max(MIN_ZOOM, scale))
}

/**
 * Keeps the zoomed image within the stage bounds so panning can inspect every
 * corner without ever losing the image off-screen. When a scaled axis fits inside
 * the stage, that axis stays centered (`0`).
 */
export function clampPanOffset(offset: Point, scale: number, fitted: Size, stage: Size): Point {
  if (fitted.width <= 0 || fitted.height <= 0 || stage.width <= 0 || stage.height <= 0) {
    return { x: 0, y: 0 }
  }
  const maxX = Math.max(0, (fitted.width * scale - stage.width) / 2)
  const maxY = Math.max(0, (fitted.height * scale - stage.height) / 2)
  const x = Math.min(maxX, Math.max(-maxX, offset.x))
  const y = Math.min(maxY, Math.max(-maxY, offset.y))
  return { x: Math.abs(x) < 0.01 ? 0 : x, y: Math.abs(y) < 0.01 ? 0 : y }
}

export function canPanImage(scale: number, fitted: Size, stage: Size): boolean {
  if (fitted.width <= 0 || fitted.height <= 0 || stage.width <= 0 || stage.height <= 0) {
    return false
  }
  return fitted.width * scale > stage.width + 1 || fitted.height * scale > stage.height + 1
}

/**
 * Zooms to `nextScale` while holding `anchor` (in stage-centered coordinates)
 * fixed under the pointer, then clamps the resulting pan offset.
 */
export function zoomAroundPoint(
  state: ZoomState,
  nextScale: number,
  anchor: Point,
  fitted: Size,
  stage: Size,
  maxScale: number,
): ZoomState {
  const scale = clampZoomScale(nextScale, maxScale)
  const ratio = scale / (state.scale > 0 ? state.scale : 1)
  const rawX = anchor.x - (anchor.x - state.x) * ratio
  const rawY = anchor.y - (anchor.y - state.y) * ratio
  const clamped = clampPanOffset({ x: rawX, y: rawY }, scale, fitted, stage)
  return { scale, x: clamped.x, y: clamped.y }
}

export function nextZoomStep(currentScale: number, direction: "in" | "out", maxScale: number): number {
  const bound = Math.max(MIN_ZOOM, maxScale)
  const stops: number[] = ZOOM_STEPS.filter((step) => step <= bound)
  if (stops[stops.length - 1] !== bound) stops.push(bound)
  if (direction === "in") {
    const next = stops.find((step) => step > currentScale * 1.02)
    return next ?? bound
  }
  for (let index = stops.length - 1; index >= 0; index -= 1) {
    if (stops[index] < currentScale / 1.02) return stops[index]
  }
  return MIN_ZOOM
}

export function wheelZoomScale(currentScale: number, deltaY: number, ctrlKey: boolean, maxScale: number): number {
  const clampedDelta = Math.max(-300, Math.min(300, deltaY))
  const sensitivity = ctrlKey ? 0.01 : 0.0022
  const factor = Math.exp(-clampedDelta * sensitivity)
  return clampZoomScale(currentScale * factor, maxScale)
}

export function doubleClickZoomTarget(currentScale: number, natural: Size, fitted: Size): number {
  if (currentScale > 1.05) return 1
  const actual = actualSizeScale(natural, fitted)
  const maxScale = maxZoomScale(natural, fitted)
  return clampZoomScale(Math.max(2, Math.min(actual, 4)), maxScale)
}

export function formatZoomPercent(scale: number): string {
  return `${Math.round(scale * 100)}%`
}
