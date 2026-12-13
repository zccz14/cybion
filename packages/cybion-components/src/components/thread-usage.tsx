import { ChevronDownIcon } from "lucide-react"
import { compactTokenCount, sameThreadUsage, threadCacheRate, threadCost, type ThreadUsage } from "../lib/thread-usage"

type SummaryProps = { usage: ThreadUsage; language: "en" | "zh" }
type ScopedProps = { usage: ThreadUsage; subtreeUsage?: ThreadUsage; language: "en" | "zh" }
const copy = {
  zh: {
    self: "本线程", subtree: "含子树",
    total: "累计 Token", input: "输入 Token", output: "输出 Token", cached: "缓存 Token", cache: "缓存率", shortCache: "缓存", cost: "开销",
    scope: "累计本线程审计记录中的输入与输出用量，包含推理、压缩和标题生成。缓存 Token 属于输入，不重复计入总量；缓存率按缓存输入 ÷ 输入总量计算。开销是上游按请求回报的实际扣费，只覆盖已回报的调用。",
    subtreeScope: "「本线程」仅统计当前线程自身的审计记录；「含子树」汇总本线程及全部子孙线程，包含推理、压缩和标题生成。缓存 Token 属于输入，不重复计入总量；缓存率按缓存输入 ÷ 输入总量计算。开销是上游按请求回报的实际扣费，只覆盖已回报的调用。",
    context: "上下文", contextOff: "自动压缩关闭",
    contextScope: "最近一次推理请求实际送出的输入 Token，与自动压缩预算（超过后压缩为 checkpoint）。",
  },
  en: {
    self: "Self", subtree: "Subtree",
    total: "Total tokens", input: "Input tokens", output: "Output tokens", cached: "Cached tokens", cache: "Cache rate", shortCache: "Cache", cost: "Cost",
    scope: "Adds input and output usage from this thread's audit records, including inference, compaction and title generation. Cached tokens are part of input, not added again. Cache rate = cached input ÷ total input. Cost is what the upstream reported per request; only calls with a report are covered.",
    subtreeScope: "Self counts this thread's own audit records; Subtree rolls up this thread and every descendant thread, including inference, compaction and title generation. Cached tokens are part of input, not added again. Cache rate = cached input ÷ total input. Cost is what the upstream reported per request; only calls with a report are covered.",
    context: "Context", contextOff: "auto-compaction off",
    contextScope: "Input tokens of the most recent inference request, against the automatic compaction budget (compacts into a checkpoint once exceeded).",
  },
} as const

function formatCount(value: number, language: "en" | "zh") {
  return value.toLocaleString(language === "zh" ? "zh-CN" : "en")
}

function formatMetrics(usage: ThreadUsage, language: "en" | "zh") {
  return [
    formatCount(usage.total_tokens, language),
    formatCount(usage.input_tokens, language),
    formatCount(usage.output_tokens, language),
    formatCount(usage.cached_tokens, language),
    threadCacheRate(usage.cache_hit_rate, language),
    threadCost(usage, language) ?? "—",
  ] as const
}

function SummaryMetricValue({ self, subtree, split }: { self: string; subtree: string | null; split: boolean }) {
  if (!split || subtree === null) return <strong className="font-medium tabular-nums text-foreground">{self}</strong>
  return <span className="tabular-nums">
    <strong className="font-medium text-foreground">{self}</strong>
    <span className="px-1 text-muted-foreground">/</span>
    <strong className="font-medium text-foreground">{subtree}</strong>
  </span>
}

export function ThreadUsageSummary({ usage, language }: SummaryProps) {
  const t = copy[language]
  const cost = threadCost(usage, language)
  return <span data-slot="thread-usage-summary" className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs tabular-nums text-muted-foreground" aria-label={`${t.total}: ${formatCount(usage.total_tokens, language)}; ${t.cache}: ${threadCacheRate(usage.cache_hit_rate, language)}${cost === null ? "" : `; ${t.cost}: ${cost}`}`}>
    <span className="whitespace-nowrap">{compactTokenCount(usage.total_tokens)} tokens</span>
    <span className="whitespace-nowrap">{t.shortCache} {threadCacheRate(usage.cache_hit_rate, language)}</span>
    {cost === null ? null : <span className="whitespace-nowrap">{cost}</span>}
  </span>
}

export function ThreadUsageDetails({ usage, subtreeUsage, language }: ScopedProps) {
  const t = copy[language]
  const labels = [t.total, t.input, t.output, t.cached, t.cache, t.cost] as const
  const selfValues = formatMetrics(usage, language)
  if (!subtreeUsage) {
    return <div data-slot="thread-usage-details" className="flex min-w-0 flex-col gap-2 text-xs">
      <dl className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-3 gap-y-1">{labels.map((label, index) => <div key={label} className="contents"><dt>{label}</dt><dd className="text-right tabular-nums">{selfValues[index]}</dd></div>)}</dl>
      <p className="leading-5">{t.scope}</p>
    </div>
  }
  const subtreeValues = formatMetrics(subtreeUsage, language)
  return <div data-slot="thread-usage-details" className="flex min-w-0 flex-col gap-2 text-xs">
    <table className="w-full border-collapse">
      <thead>
        <tr className="border-b border-current/15">
          <th scope="col" className="pb-1 pr-3 text-left font-normal" />
          <th scope="col" className="whitespace-nowrap pb-1 pl-3 text-right font-medium">{t.self}</th>
          <th scope="col" className="whitespace-nowrap pb-1 pl-3 text-right font-medium">{t.subtree}</th>
        </tr>
      </thead>
      <tbody className="[&_tr:first-child>*]:pt-1.5">
        {labels.map((label, index) => <tr key={label}>
          <th scope="row" className="py-0.5 pr-3 text-left font-normal">{label}</th>
          <td className="whitespace-nowrap py-0.5 pl-3 text-right tabular-nums">{selfValues[index]}</td>
          <td className="whitespace-nowrap py-0.5 pl-3 text-right tabular-nums">{subtreeValues[index]}</td>
        </tr>)}
      </tbody>
    </table>
    <p className="leading-5">{t.subtreeScope}</p>
  </div>
}

export function ThreadUsagePanel({ usage, subtreeUsage, language }: ScopedProps) {
  const t = copy[language]
  const split = subtreeUsage !== undefined && !sameThreadUsage(usage, subtreeUsage)
  const selfCost = threadCost(usage, language)
  const subtreeCost = subtreeUsage ? threadCost(subtreeUsage, language) : null
  const showCost = selfCost !== null || subtreeCost !== null
  return <details data-slot="thread-usage-panel" className="group border-b px-4 py-2 text-xs text-muted-foreground">
    <summary className="flex w-fit max-w-full cursor-pointer list-none flex-wrap items-center gap-x-4 gap-y-1 rounded-sm focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
      <span>{t.total} <SummaryMetricValue self={formatCount(usage.total_tokens, language)} subtree={subtreeUsage ? formatCount(subtreeUsage.total_tokens, language) : null} split={split} /></span>
      <span>{t.cache} <SummaryMetricValue self={threadCacheRate(usage.cache_hit_rate, language)} subtree={subtreeUsage ? threadCacheRate(subtreeUsage.cache_hit_rate, language) : null} split={split} /></span>
      {showCost ? <span>{t.cost} <SummaryMetricValue self={selfCost ?? "—"} subtree={subtreeUsage ? subtreeCost ?? "—" : null} split={split} /></span> : null}
      {split ? <span data-slot="thread-usage-scope" className="text-muted-foreground/80">({t.self} / {t.subtree})</span> : null}
      <ChevronDownIcon aria-hidden="true" className="size-3.5 transition-transform group-open:rotate-180 motion-reduce:transition-none" />
    </summary>
    <div className="mt-3 max-w-xl"><ThreadUsageDetails usage={usage} subtreeUsage={subtreeUsage} language={language} /></div>
  </details>
}

export function ThreadContextUsage({ context, language }: { context: { tokens: number | null; budget: number }; language: "en" | "zh" }) {
  const t = copy[language]
  const tokens = context.tokens === null ? "—" : compactTokenCount(context.tokens)
  const budget = context.budget > 0 ? compactTokenCount(context.budget) : t.contextOff
  const over = context.tokens !== null && context.budget > 0 && context.tokens >= context.budget
  return <span data-slot="thread-context-usage" title={t.contextScope} className={`whitespace-nowrap text-xs tabular-nums ${over ? "text-destructive" : "text-muted-foreground"}`}>
    {t.context} <strong className="font-medium">{tokens}</strong> / {budget}
  </span>
}
