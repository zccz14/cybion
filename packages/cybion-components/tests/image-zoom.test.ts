import { describe, expect, it } from "vitest"

import {
  actualSizeScale,
  canPanImage,
  clampPanOffset,
  clampZoomScale,
  doubleClickZoomTarget,
  fittedImageSize,
  formatZoomPercent,
  maxZoomScale,
  MIN_ZOOM,
  nextZoomStep,
  wheelZoomScale,
  zoomAroundPoint,
} from "../src/lib/image-zoom"

describe("image zoom geometry", () => {
  it("fits large images proportionally and keeps small images at natural size", () => {
    expect(fittedImageSize({ width: 2400, height: 1200 }, { width: 1200, height: 800 })).toEqual({ width: 1200, height: 600 })
    expect(fittedImageSize({ width: 800, height: 4000 }, { width: 1000, height: 800 })).toEqual({ width: 160, height: 800 })
    expect(fittedImageSize({ width: 300, height: 200 }, { width: 1200, height: 800 })).toEqual({ width: 300, height: 200 })
    expect(fittedImageSize({ width: 0, height: 100 }, { width: 1200, height: 800 })).toEqual({ width: 0, height: 0 })
  })

  it("computes 1:1 actual pixel scale and raises the zoom ceiling for tall screenshots", () => {
    const fitted = fittedImageSize({ width: 800, height: 4000 }, { width: 1000, height: 800 })
    expect(actualSizeScale({ width: 800, height: 4000 }, fitted)).toBeCloseTo(5, 5)
    expect(maxZoomScale({ width: 800, height: 4000 }, fitted)).toBe(10)
    // Ultra-tall images cap cleanly at 16x.
    const ultraFitted = fittedImageSize({ width: 800, height: 10000 }, { width: 1000, height: 800 })
    expect(maxZoomScale({ width: 800, height: 10000 }, ultraFitted)).toBe(16)
    // Small images do not need a 1:1 scale above 1.
    expect(actualSizeScale({ width: 300, height: 200 }, { width: 300, height: 200 })).toBe(1)
  })

  it("clamps pan offset within stage bounds and centers axes that fit", () => {
    const stage = { width: 1000, height: 800 }
    const fitted = { width: 1000, height: 500 }
    expect(canPanImage(1, fitted, stage)).toBe(false)
    expect(clampPanOffset({ x: 120, y: -80 }, 1, fitted, stage)).toEqual({ x: 0, y: 0 })

    // At 1.5x: width = 1500 (maxX = 250), height = 750 <= 800 (maxY = 0).
    expect(canPanImage(1.5, fitted, stage)).toBe(true)
    expect(clampPanOffset({ x: 400, y: 100 }, 1.5, fitted, stage)).toEqual({ x: 250, y: 0 })

    // At 2x: width = 2000 (maxX = 500), height = 1000 (maxY = 100).
    expect(clampPanOffset({ x: -700, y: 180 }, 2, fitted, stage)).toEqual({ x: -500, y: 100 })
  })

  it("keeps the anchor point fixed when zooming in and recenters when returning to 1x", () => {
    const stage = { width: 1000, height: 800 }
    const fitted = { width: 1000, height: 800 }
    const zoomed = zoomAroundPoint({ scale: 1, x: 0, y: 0 }, 2, { x: 200, y: -150 }, fitted, stage, 8)
    expect(zoomed).toEqual({ scale: 2, x: -200, y: 150 })
    const back = zoomAroundPoint(zoomed, 1, { x: 200, y: -150 }, fitted, stage, 8)
    expect(back).toEqual({ scale: 1, x: 0, y: 0 })
  })

  it("steps cleanly through zoom stops and wheel deltas", () => {
    expect(nextZoomStep(1, "in", 8)).toBe(1.25)
    expect(nextZoomStep(1.25, "in", 8)).toBe(1.5)
    expect(nextZoomStep(1, "out", 8)).toBe(0.75)
    expect(nextZoomStep(MIN_ZOOM, "out", 8)).toBe(MIN_ZOOM)
    expect(nextZoomStep(8, "in", 8)).toBe(8)

    expect(wheelZoomScale(1, -100, false, 8)).toBeGreaterThan(1)
    expect(wheelZoomScale(1, 100, false, 8)).toBeLessThan(1)
    expect(wheelZoomScale(1, -50, true, 8)).toBeGreaterThan(wheelZoomScale(1, -50, false, 8))
    expect(clampZoomScale(Number.NaN, 8)).toBe(1)
  })

  it("picks sensible double-click targets and formats percentages", () => {
    expect(doubleClickZoomTarget(1, { width: 2400, height: 1600 }, { width: 800, height: 533 })).toBeCloseTo(3, 1)
    expect(doubleClickZoomTarget(1, { width: 400, height: 300 }, { width: 400, height: 300 })).toBe(2)
    expect(doubleClickZoomTarget(2, { width: 2400, height: 1600 }, { width: 800, height: 533 })).toBe(1)
    expect(formatZoomPercent(1.254)).toBe("125%")
  })
})
