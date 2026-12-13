import { render } from "@testing-library/react"
import { describe, expect, it } from "vitest"
import { ThreadUsageDetails, ThreadUsagePanel } from "../src/components/thread-usage"
import { emptyThreadUsage, type ThreadUsage } from "../src/lib/thread-usage"

const selfUsage: ThreadUsage = {
  input_tokens: 10_000_000,
  output_tokens: 234_567,
  total_tokens: 10_234_567,
  cached_tokens: 7_920_000,
  cache_hit_rate: 0.792,
  cost_usd_nanos: 8_123_400_000,
  cost_settled_requests: 12,
}

const subtreeUsage: ThreadUsage = {
  input_tokens: 511_726_107,
  output_tokens: 8_758_031,
  total_tokens: 520_484_138,
  cached_tokens: 411_698_345,
  cache_hit_rate: 411_698_345 / 511_726_107,
  cost_usd_nanos: 428_594_600_000,
  cost_settled_requests: 95,
}

describe("ThreadUsagePanel and ThreadUsageDetails", () => {
  it("renders a single-column definition list when subtreeUsage is omitted", () => {
    const { container, unmount } = render(<ThreadUsageDetails usage={selfUsage} language="zh" />)
    expect(container.querySelector("table")).toBeNull()
    expect(container.querySelectorAll("dt")).toHaveLength(6)
    expect(container.querySelectorAll("dd")).toHaveLength(6)
    expect(container.textContent).toContain("10,234,567")
    unmount()
  })

  it("renders both Self and Subtree columns for every metric when subtreeUsage is provided", () => {
    for (const [language, selfHeader, subtreeHeader] of [
      ["zh", "本线程", "含子树"],
      ["en", "Self", "Subtree"],
    ] as const) {
      const { container, unmount } = render(
        <ThreadUsagePanel usage={selfUsage} subtreeUsage={subtreeUsage} language={language} />,
      )
      const summary = container.querySelector("summary")!
      expect(summary.textContent).toContain("10,234,567")
      expect(summary.textContent).toContain("520,484,138")
      expect(summary.textContent).toContain("79.2%")
      expect(summary.textContent).toContain("80.5%")
      expect(summary.textContent).toContain("$8.1234")
      expect(summary.textContent).toContain("$428.5946")
      expect(summary.querySelector('[data-slot="thread-usage-scope"]')?.textContent).toBe(`(${selfHeader} / ${subtreeHeader})`)

      const headers = [...container.querySelectorAll("thead th")].map((el) => el.textContent?.trim())
      expect(headers).toEqual(["", selfHeader, subtreeHeader])

      const rows = [...container.querySelectorAll("tbody tr")].map((row) =>
        [...row.querySelectorAll("th, td")].map((cell) => cell.textContent?.trim()),
      )
      expect(rows).toHaveLength(6)
      expect(rows[0].slice(1)).toEqual(["10,234,567", "520,484,138"])
      expect(rows[1].slice(1)).toEqual(["10,000,000", "511,726,107"])
      expect(rows[2].slice(1)).toEqual(["234,567", "8,758,031"])
      expect(rows[3].slice(1)).toEqual(["7,920,000", "411,698,345"])
      expect(rows[4].slice(1)).toEqual(["79.2%", "80.5%"])
      expect(rows[5].slice(1)).toEqual(["$8.1234", "$428.5946"])
      unmount()
    }
  })

  it("keeps the summary concise for leaf threads while still distinguishing Self and Subtree in details", () => {
    const { container, unmount } = render(
      <ThreadUsagePanel usage={selfUsage} subtreeUsage={{ ...selfUsage }} language="en" />,
    )
    const summary = container.querySelector("summary")!
    expect(summary.querySelector('[data-slot="thread-usage-scope"]')).toBeNull()
    expect(summary.textContent).not.toContain("/")
    expect(container.querySelectorAll("tbody tr")).toHaveLength(6)
    expect([...container.querySelectorAll("thead th")].map((el) => el.textContent?.trim())).toEqual(["", "Self", "Subtree"])
    unmount()
  })

  it("renders a dash for self cost when only descendants have reported cost", () => {
    const { container, unmount } = render(
      <ThreadUsagePanel usage={emptyThreadUsage} subtreeUsage={subtreeUsage} language="en" />,
    )
    const summary = container.querySelector("summary")!
    expect(summary.textContent).toContain("—")
    expect(summary.textContent).toContain("$428.5946")
    unmount()
  })
})
