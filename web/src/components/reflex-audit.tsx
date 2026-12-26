import { useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { Link } from "react-router-dom"
import { RefreshCwIcon } from "lucide-react"

import { errorMessage, formattedTime } from "@zccz14/cybion-components/internal"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"

type Language = "en" | "zh"
type ReflexWindow = "24h" | "7d" | "30d"

type ReceiptCounts = {
  break_out: number
  ignored: number
  backfire: number
  inconclusive: number
}

type RuleVerdict = "keep_proven" | "prune_no_lift" | "prune_harmful" | "collecting"

type RuleAudit = {
  rule_id: string
  delivered_n: number
  shadow_n: number
  dropped_stale_n: number
  treatment_repeat_rate: number | null
  shadow_repeat_rate: number | null
  causal_lift: number | null
  z_score: number | null
  estimated_prevented_repeats: number
  receipts: ReceiptCounts
  verdict: RuleVerdict
}

type AuditReport = {
  pack_id: string
  pack_hash: string
  tapes_analyzed: number
  total_delivered: number
  total_shadow_withheld: number
  total_dropped_stale: number
  treatment_repeat_rate: number | null
  shadow_repeat_rate: number | null
  repeat_rate_reduction: number | null
  estimated_prevented_repeats: number
  receipts: ReceiptCounts
  rules: RuleAudit[]
}

type ReflexRuleSummary = {
  id: string
  description: string
  prompt: string
  max_lag: number
  refractory_events: number
  max_fires_per_session: number
}

type RecentReflexEvent = {
  record_id: number
  thread_id: string
  thread_title: string
  created_at: number
  reflex_id: string
  hint_id: string
  status: string
  based_on_seq: number
  current_seq: number
}

type ReflexAuditResponse = {
  enabled: boolean
  shadow_rate: number
  window: ReflexWindow
  generated_at: number
  pack_id: string
  pack_hash: string
  pack_source: string
  rules: ReflexRuleSummary[]
  audit: AuditReport
  recent_events: RecentReflexEvent[]
}

const copy = {
  en: {
    window: "Window",
    w24h: "Last 24 hours",
    w7d: "Last 7 days",
    w30d: "Last 30 days",
    refresh: "Refresh",
    loading: "Loading Reflex causal audit…",
    loadError: "Could not read Reflex audit",
    retry: "Retry",
    active: "Active",
    disabled: "Paused",
    packSourceBuiltin: "Built-in",
    packSourceCustom: "Custom",
    shadowRate: "Shadow RCT",
    delivered: "Delivered",
    shadow: "Shadow withheld",
    stale: "Dropped stale",
    tapes: "Threads audited",
    repeatReduction: "Repeat reduction",
    prevented: "Prevented repeats",
    receiptsTitle: "Honest 4-way receipts",
    receiptsDesc: "Every delivered or shadow-withheld exposure is classified by the subsequent event window without claiming credit for noise.",
    breakOut: "Break out",
    ignored: "Ignored",
    backfire: "Backfire",
    inconclusive: "Inconclusive",
    rulesTableTitle: "Rule causal P&L",
    rulesTableDesc: "Treatment vs. Shadow Holdout comparison per rule. Verdicts settle once both arms reach minimum sample size.",
    colRule: "Rule",
    colDelivered: "Delivered",
    colShadow: "Shadow",
    colTreatRepeat: "Treat repeat",
    colShadowRepeat: "Shadow repeat",
    colLift: "Causal lift",
    colVerdict: "Verdict",
    recentTitle: "Recent reflex firings",
    recentDesc: "Latest delivered, shadow-withheld, and stale-dropped events across your Threads.",
    recentEmpty: "No Reflex events recorded in this window yet. Reflexes trigger automatically when Threads hit matching failure patterns.",
    colTime: "Time",
    colThread: "Thread",
    colStatus: "Status",
    colWatermark: "Watermark",
    colRecord: "Record",
    jumpConversation: "Context",
    jumpArchive: "Raw JSON",
    activeRulesTitle: "Loaded reflex rules",
    activeRulesDesc: "Zero-LLM incremental rules running off-path on every Thread.",
    verdictKeep: "KEEP PROVEN",
    verdictPruneNoLift: "PRUNE NO LIFT",
    verdictPruneHarmful: "PRUNE HARMFUL",
    verdictCollecting: "COLLECTING",
    statusDelivered: "delivered",
    statusShadow: "shadow_withheld",
    statusStale: "dropped_stale",
    generated: "Updated {time}",
  },
  zh: {
    window: "时间窗口",
    w24h: "最近 24 小时",
    w7d: "最近 7 天",
    w30d: "最近 30 天",
    refresh: "刷新",
    loading: "正在读取条件反射因果审计…",
    loadError: "读取条件反射审计失败",
    retry: "重试",
    active: "运行中",
    disabled: "已关闭",
    packSourceBuiltin: "内置规则包",
    packSourceCustom: "自定义规则包",
    shadowRate: "阴影对照比例",
    delivered: "实际送达",
    shadow: "阴影对照憋住",
    stale: "过时丢弃",
    tapes: "审计线程数",
    repeatReduction: "复犯率下降",
    prevented: "估计止损复犯",
    receiptsTitle: "诚实四分类收据",
    receiptsDesc: "对每次触发后的真实事件窗口进行客观归类，不把噪音或无效提醒算作功劳。",
    breakOut: "成功破局",
    ignored: "无视继续",
    backfire: "反效果",
    inconclusive: "样本不足",
    rulesTableTitle: "规则级因果损益表（Treatment vs. Shadow）",
    rulesTableDesc: "每条规则对比实际送达组与阴影对照组（憋住不发但施加对称不应期）的后续复犯率，样本达标后自动给出留存/淘汰建议。",
    colRule: "规则",
    colDelivered: "送达",
    colShadow: "对照",
    colTreatRepeat: "送达复犯率",
    colShadowRepeat: "对照复犯率",
    colLift: "因果净增益",
    colVerdict: "裁决",
    recentTitle: "最近条件反射记录",
    recentDesc: "近期在各 Thread 中发生的实际送达、阴影对照与过时丢弃记录。",
    recentEmpty: "当前窗口内尚无条件反射触发记录。条件反射已在后台默认开启，命中特定失败模式时会自动触发。",
    colTime: "时间",
    colThread: "线程",
    colStatus: "状态",
    colWatermark: "水位线",
    colRecord: "定位记录",
    jumpConversation: "对话位置",
    jumpArchive: "原始记录",
    activeRulesTitle: "当前加载规则",
    activeRulesDesc: "零 LLM、非阻塞并行运行在每条 Thread 上的增量隐状态条件反射。",
    verdictKeep: "有效保留",
    verdictPruneNoLift: "无增益建议淘汰",
    verdictPruneHarmful: "有害建议淘汰",
    verdictCollecting: "收集中",
    statusDelivered: "已送达",
    statusShadow: "阴影对照",
    statusStale: "过时丢弃",
    generated: "读取于 {time}",
  },
} as const

type Props = {
  language: Language
  sessionId: string | null | undefined
  request: <T>(path: string, init?: RequestInit) => Promise<T>
}

function fmtPct(value: number | null) {
  if (value === null || Number.isNaN(value)) return "—"
  return `${(value * 100).toFixed(1)}%`
}

function fmtSignedPp(value: number | null) {
  if (value === null || Number.isNaN(value)) return "—"
  const pp = value * 100
  return `${pp >= 0 ? "+" : ""}${pp.toFixed(1)} pp`
}

export function ReflexAudit({ language, sessionId, request }: Props) {
  const t = copy[language]
  const [window, setWindow] = useState<ReflexWindow>("30d")
  const query = useQuery({
    queryKey: ["reflex-audit", sessionId, window],
    queryFn: ({ signal }) => request<ReflexAuditResponse>(`/api/reflex/audit?window=${window}`, { signal }),
    refetchInterval: 15_000,
  })

  if (query.error) {
    return (
      <Alert variant="destructive">
        <AlertTitle>{t.loadError}</AlertTitle>
        <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
          <span className="break-words">{errorMessage(query.error)}</span>
          <Button size="sm" variant="outline" onClick={() => void query.refetch()}>{t.retry}</Button>
        </AlertDescription>
      </Alert>
    )
  }

  if (!query.data) {
    return (
      <Card>
        <CardContent className="flex items-center gap-2 pt-6 text-sm text-muted-foreground">
          <Spinner />{t.loading}
        </CardContent>
      </Card>
    )
  }

  const data = query.data
  const audit = data.audit

  const verdictBadge = (verdict: RuleVerdict) => {
    if (verdict === "keep_proven") return <Badge>{t.verdictKeep}</Badge>
    if (verdict === "prune_harmful") return <Badge variant="destructive">{t.verdictPruneHarmful}</Badge>
    if (verdict === "prune_no_lift") return <Badge variant="secondary">{t.verdictPruneNoLift}</Badge>
    return <Badge variant="outline">{t.verdictCollecting}</Badge>
  }

  const statusBadge = (status: string) => {
    if (status === "delivered") return <Badge>{t.statusDelivered}</Badge>
    if (status === "shadow_withheld") return <Badge variant="secondary">{t.statusShadow}</Badge>
    return <Badge variant="outline">{t.statusStale}</Badge>
  }

  return (
    <div className="flex flex-col gap-6">
      <Card>
        <CardContent className="flex flex-wrap items-center gap-2 pt-6">
          <Select value={window} onValueChange={(v) => setWindow(v as ReflexWindow)}>
            <SelectTrigger aria-label={t.window} size="sm"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="24h">{t.w24h}</SelectItem>
              <SelectItem value="7d">{t.w7d}</SelectItem>
              <SelectItem value="30d">{t.w30d}</SelectItem>
            </SelectContent>
          </Select>
          <Button type="button" size="sm" variant="outline" onClick={() => void query.refetch()}>
            <RefreshCwIcon data-icon="inline-start" />{t.refresh}
          </Button>
          <Badge variant={data.enabled ? "default" : "secondary"}>{data.enabled ? t.active : t.disabled}</Badge>
          <Badge variant="outline">{data.pack_id} · {data.pack_source === "custom" ? t.packSourceCustom : t.packSourceBuiltin}</Badge>
          <Badge variant="outline">{t.shadowRate}: {Math.round(data.shadow_rate * 100)}%</Badge>
          <span className="ml-auto text-xs text-muted-foreground tabular-nums">
            {t.generated.replace("{time}", formattedTime(language, data.generated_at))}
          </span>
        </CardContent>
      </Card>

      <Card>
        <CardContent className="pt-6">
          <dl className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3 lg:grid-cols-6">
            <div><dt className="text-xs text-muted-foreground">{t.tapes}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.tapes_analyzed}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.delivered}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.total_delivered}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.shadow}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.total_shadow_withheld}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.stale}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.total_dropped_stale}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.repeatReduction}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{fmtSignedPp(audit.repeat_rate_reduction)}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.prevented}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.estimated_prevented_repeats.toFixed(1)}</dd></div>
          </dl>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.receiptsTitle}</CardTitle>
          <CardDescription>{t.receiptsDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          <dl className="grid grid-cols-2 gap-4 sm:grid-cols-4">
            <div><dt className="text-xs text-muted-foreground">{t.breakOut}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.break_out}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.ignored}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.ignored}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.backfire}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.backfire}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.inconclusive}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.inconclusive}</dd></div>
          </dl>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.rulesTableTitle}</CardTitle>
          <CardDescription>{t.rulesTableDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          <div className="overflow-x-auto">
            <table className="w-full min-w-[48rem] text-left text-sm">
              <thead className="border-b text-xs text-muted-foreground">
                <tr>
                  <th className="px-3 py-2 font-medium">{t.colRule}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colDelivered}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colShadow}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colTreatRepeat}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colShadowRepeat}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colLift}</th>
                  <th className="px-3 py-2 font-medium">{t.colVerdict}</th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {audit.rules.map((rule) => (
                  <tr key={rule.rule_id}>
                    <td className="px-3 py-2 font-mono text-xs">{rule.rule_id}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{rule.delivered_n}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{rule.shadow_n}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(rule.treatment_repeat_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(rule.shadow_repeat_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSignedPp(rule.causal_lift)}</td>
                    <td className="px-3 py-2">{verdictBadge(rule.verdict)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.recentTitle}</CardTitle>
          <CardDescription>{t.recentDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          {data.recent_events.length === 0 ? (
            <p className="py-4 text-sm text-muted-foreground">{t.recentEmpty}</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[54rem] text-left text-sm">
                <thead className="border-b text-xs text-muted-foreground">
                  <tr>
                    <th className="px-3 py-2 font-medium">{t.colTime}</th>
                    <th className="px-3 py-2 font-medium">{t.colThread}</th>
                    <th className="px-3 py-2 font-medium">{t.colRule}</th>
                    <th className="px-3 py-2 font-medium">{t.colStatus}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colWatermark}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colRecord}</th>
                  </tr>
                </thead>
                <tbody className="divide-y">
                  {data.recent_events.map((event) => {
                    const threadRecordHref = `/threads/${encodeURIComponent(event.thread_id)}?record=${event.record_id}`
                    const archiveHref = `/archive?id=${event.record_id}`
                    return (
                      <tr key={`${event.thread_id}-${event.record_id}-${event.hint_id}`}>
                        <td className="whitespace-nowrap px-3 py-2 text-xs text-muted-foreground tabular-nums">{formattedTime(language, event.created_at)}</td>
                        <td className="max-w-56 truncate px-3 py-2"><Link className="hover:underline" to={threadRecordHref}>{event.thread_title || event.thread_id}</Link></td>
                        <td className="px-3 py-2 font-mono text-xs">{event.reflex_id}</td>
                        <td className="px-3 py-2">{statusBadge(event.status)}</td>
                        <td className="whitespace-nowrap px-3 py-2 text-right font-mono text-xs tabular-nums">seq {event.based_on_seq} → {event.current_seq}</td>
                        <td className="whitespace-nowrap px-3 py-2 text-right">
                          <span className="inline-flex items-center gap-2 text-xs">
                            <Link className="font-mono underline-offset-4 hover:underline" to={threadRecordHref} title={t.jumpConversation}>#{event.record_id} · {t.jumpConversation}</Link>
                            <span aria-hidden="true" className="text-muted-foreground">·</span>
                            <Link className="text-muted-foreground underline-offset-4 hover:text-foreground hover:underline" to={archiveHref}>{t.jumpArchive}</Link>
                          </span>
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.activeRulesTitle}</CardTitle>
          <CardDescription>{t.activeRulesDesc}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          {data.rules.map((rule) => (
            <div key={rule.id} className="rounded-md border p-3 text-sm">
              <div className="flex flex-wrap items-center gap-2">
                <code className="text-xs font-medium">{rule.id}</code>
                <Badge variant="outline">lag ≤ {rule.max_lag}</Badge>
                <Badge variant="outline">refractory {rule.refractory_events}</Badge>
                <Badge variant="outline">max {rule.max_fires_per_session}/thread</Badge>
              </div>
              {rule.description && <p className="mt-1 text-xs text-muted-foreground">{rule.description}</p>}
              <p className="mt-2 font-mono text-xs">{rule.prompt}</p>
            </div>
          ))}
        </CardContent>
      </Card>
    </div>
  )
}
