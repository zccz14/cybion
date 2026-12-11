import { fireEvent, render, screen } from "@testing-library/react"
import { beforeAll, describe, expect, it } from "vitest"

import { ImagePreview } from "../src/components/image-preview"

beforeAll(() => {
  class Observer {
    observe() {} unobserve() {} disconnect() {} takeRecords() { return [] }
  }
  window.ResizeObserver = Observer as unknown as typeof window.ResizeObserver
})

const dataUrl = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl6OZ0AAAAASUVORK5CYII="

describe("ImagePreview", () => {
  it("opens a zoomable dialog and supports button and keyboard zoom controls in both languages", () => {
    const { unmount } = render(
      <ImagePreview language="zh" source={dataUrl} label="屏幕截图" openLabel="查看截图" />,
    )

    fireEvent.click(screen.getByRole("button", { name: "查看截图" }))
    expect(screen.getByRole("dialog")).toBeTruthy()
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("100%")
    const reset = screen.getByRole("button", { name: "适应窗口" }) as HTMLButtonElement
    expect(reset.disabled).toBe(true)

    fireEvent.click(screen.getByRole("button", { name: "放大" }))
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("125%")
    expect(reset.disabled).toBe(false)

    fireEvent.keyDown(window, { key: "+" })
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("150%")

    fireEvent.keyDown(window, { key: "-" })
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("125%")

    fireEvent.keyDown(window, { key: "0" })
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("100%")
    expect(reset.disabled).toBe(true)

    fireEvent.click(screen.getByRole("button", { name: "放大" }))
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("125%")

    // Closing and reopening resets zoom to 100%.
    fireEvent.click(screen.getByRole("button", { name: "关闭" }))
    expect(screen.queryByRole("dialog")).toBeNull()
    fireEvent.click(screen.getByRole("button", { name: "查看截图" }))
    expect(document.querySelector('[data-slot="image-preview-zoom"]')?.textContent).toBe("100%")
    unmount()

    render(<ImagePreview language="en" source={dataUrl} label="Screenshot" openLabel="Open screenshot" />)
    fireEvent.click(screen.getByRole("button", { name: "Open screenshot" }))
    expect(screen.getByRole("button", { name: "Zoom in" })).toBeTruthy()
    expect(screen.getByRole("button", { name: "Zoom out" })).toBeTruthy()
    expect(screen.getByRole("button", { name: "Fit to window" })).toBeTruthy()
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy()
  })
})
