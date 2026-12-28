import { useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { Link } from "react-router-dom"
import { ArrowLeftIcon, RefreshCwIcon } from "lucide-react"

import { errorMessage, formattedTime } from "@zccz14/cybion-components/internal"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"
import {
  ReflexCancelIfBlock,
  ReflexConditionTree,
  ReflexDecisionGateBlock,
  type RuleStage,
} from "@/components/reflex-arc-card"
import { ReflexSankey, type BayesianSankeyFlow } from "@/components/reflex-sankey"
import {
  classifyRuleEffectiveness,
  fmtDec,
  fmtPct,
  type EffectivenessKind,
  type Language,
  type ReflexRuleDetailResponse,
  type ReflexWindow,
} from "@/components/reflex-shared"

const copy = {
  en: {
    breadcrumbRoot: "Reflex",
    backToList: "Back to reflex arcs",
    window: "Window",
    w24h: "Last 24 hours",
    w7d: "Last 7 days",
    w30d: "Last 30 days",
    refresh: "Refresh",
    loading: "Loading reflex arc details…",
    loadError: "Could not load reflex arc",
    notFoundTitle: "Reflex arc not found",
    notFoundDesc: "No reflex arc named \"{id}\" exists in this workspace.",
    retry: "Retry",
    originBuiltin: "Built-in",
    originLearned: "Learned",
    stageActive: "Active",
    stageCandidate: "Trial",
    stagePruned: "Pruned",
    createdAt: "Created {time}",
    updatedAt: "Updated {time}",
    prunedBannerTitle: "This reflex arc has been automatically pruned",
    effTitle: "Effectiveness Verdict & Two-Arm Bayesian Posterior",
    effDesc: "Starts at a 50% symmetric prior Beta(2, 2) vs Beta(2, 2), adapts continuously in [5%, 95%] from blinded post-24h evaluations, and penalizes derailment 2.5x.",
    effBadgeScaling: "Effective · Scaling up",
    effBadgeObserving: "Observing · Collecting",
    effBadgeDecaying: "Underperforming · Throttled",
    effBadgePrunedHarmful: "Harmful · Pruned",
    effBadgePrunedNoLift: "No lift · Pruned",
    verdictScaling: "Delivery significantly outperforms withholding; apply probability is scaling up automatically.",
    verdictObserving: "Collecting independent post-24h evaluations; maintaining balanced exploration near prior.",
    verdictDecaying: "Delivery is underperforming control; apply probability has been automatically throttled down.",
    verdictPrunedHarmful: "Detected elevated derailment risk; this reflex arc was automatically pruned to 0%.",
    verdictPrunedNoLift: "No measurable lift over control after sufficient evaluations; automatically pruned to 0%.",
    applyProbHeading: "Bayesian apply probability",
    applyProbPriorToNow: "{prior}% prior → {now}",
    prunedZero: "0% (Pruned)",
    scaleMin: "5% min",
    scalePrior: "50% prior",
    scaleMax: "95% max",
    pBetterLabel: "Posterior win prob P(T > C)",
    pDerailLabel: "Derail risk P(derail T > C)",
    armTreatmentTitle: "Treatment Arm (T · Delivered)",
    armControlTitle: "Control Arm (C · Withheld)",
    metricRoots: "Independent root tasks",
    metricResolvedRate: "Resolved rate",
    metricStuckRate: "Stuck rate",
    metricDerailRate: "Derail rate",
    metricBetaPosterior: "Outcome posterior",
    metricDerailPosterior: "Derail posterior",
    metricSoftCounts: "Soft counts (R / S / D)",
    pendingCooldownFooter: "24h cooldown pending: {n}",
    unobservableFooter: "Unobservable: {n}",
    sankeyTitle: "Per-Arc Evaluation Flow (Sankey)",
    sankeyDesc: "Isolated exposure flow strictly for this reflex arc: triggers → dispatch (stale / T / C) → 24h cooldown & blinded eval → two-arm Bayesian update.",
    anatomyTitle: "Reflex Arc Anatomy",
    anatomyDesc: "Receptor trigger AST, effector response prompt & guards, and provenance / offline replay gate.",
    sectionReceptor: "Receptor · Trigger Condition",
    condUnavailable: "Structured condition AST unavailable.",
    rawConditionJson: "View raw condition JSON",
    sectionEffector: "Effector · Injected Prompt & Guards",
    promptChars: "{n} chars",
    guardLag: "lag ≤ {n}",
    guardRefractory: "refractory {n} events",
    guardMaxFires: "max {n}/thread",
    sectionProvenance: "Provenance & Offline Replay Gate",
    sourceCluster: "Source pain cluster",
    offlineReplay: "Offline replay gate",
    replayTarget: "target hit rate {hits}/{tapes} ({pct})",
    replayCleanFp: "clean tape FP {fp}/{tapes} ({pct})",
    triggersTitle: "Recent Triggers (This Arc Only)",
    triggersDesc: "Latest up to 30 triggers exclusively for this reflex arc in the selected window.",
    triggersEmpty: "No triggers recorded for this reflex arc in the selected window.",
    colTime: "Time",
    colThread: "Thread",
    colStatus: "Status",
    colApplyProb: "Apply prob",
    colWatermark: "Watermark",
    colRecord: "Record",
    statusDelivered: "delivered",
    statusShadow: "shadow_withheld",
    statusStale: "dropped_stale",
    jumpConversation: "Context",
    jumpArchive: "Raw JSON",
    evolutionTitle: "Evolution History (This Arc Only)",
    evolutionDesc: "Complete lifecycle decisions recorded for this reflex arc.",
    evolutionEmpty: "No evolution events recorded for this reflex arc yet.",
    evLearned: "Trial admitted",
    evPromoted: "Promoted",
    evPrunedNoLift: "Pruned (no lift)",
    evPrunedHarmful: "Pruned (harmful)",
    evRejected: "Gate rejected",
  },
  zh: {
    breadcrumbRoot: "条件反射",
    backToList: "返回反射弧列表",
    window: "时间窗口",
    w24h: "最近 24 小时",
    w7d: "最近 7 天",
    w30d: "最近 30 天",
    refresh: "刷新",
    loading: "正在读取反射弧详情…",
    loadError: "读取反射弧详情失败",
    notFoundTitle: "未找到该反射弧",
    notFoundDesc: "当前工作区中不存在名为「{id}」的反射弧。",
    retry: "重试",
    originBuiltin: "内置",
    originLearned: "自动习得",
    stageActive: "正式生效",
    stageCandidate: "试跑中",
    stagePruned: "已淘汰",
    createdAt: "形成于 {time}",
    updatedAt: "更新于 {time}",
    prunedBannerTitle: "该反射弧已被自动淘汰",
    effTitle: "本弧有效性核心判定与双臂贝叶斯后验",
    effDesc: "以 50% 对称先验 Beta(2, 2) vs Beta(2, 2) 起步，依据 24h 冷却后的匿名盲评在 [5%, 95%] 区间连续自适应调整应用概率，并对跑偏恶化施加 2.5 倍重罚。",
    effBadgeScaling: "有效放量中",
    effBadgeObserving: "观察收集中",
    effBadgeDecaying: "衰减观察",
    effBadgePrunedHarmful: "有害已淘汰",
    effBadgePrunedNoLift: "无效已淘汰",
    verdictScaling: "送达显著优于留空，正在自动放量。",
    verdictObserving: "样本积累中，维持探索。",
    verdictDecaying: "效果不佳，已自动压低应用概率。",
    verdictPrunedHarmful: "存在跑偏风险，已自动淘汰至 0%。",
    verdictPrunedNoLift: "充分评估后未见正向增益，已自动淘汰至 0%。",
    applyProbHeading: "贝叶斯应用概率",
    applyProbPriorToNow: "{prior}% 先验 → 当前 {now}",
    prunedZero: "0%（已淘汰）",
    scaleMin: "5% 下界",
    scalePrior: "50% 先验",
    scaleMax: "95% 上界",
    pBetterLabel: "后验胜率 P(T > C)",
    pDerailLabel: "跑偏风险 P(derail T > C)",
    armTreatmentTitle: "送达臂 T（Delivered）",
    armControlTitle: "留空对照臂 C（Withheld）",
    metricRoots: "独立根任务数",
    metricResolvedRate: "破局率",
    metricStuckRate: "未解决率",
    metricDerailRate: "跑偏率",
    metricBetaPosterior: "结果 Beta 后验",
    metricDerailPosterior: "跑偏 Beta 后验",
    metricSoftCounts: "软计数 (破/卡/偏)",
    pendingCooldownFooter: "24h 冷却待评：{n}",
    unobservableFooter: "不可观测：{n}",
    sankeyTitle: "本弧专属评估流向（桑基图）",
    sankeyDesc: "仅呈现本条反射弧内部的样本流转：本弧触发 → 投递分流（过时丢弃 / 实际送达 T / 留空对照 C）→ 24h 冷却与匿名盲评 → 双臂贝叶斯更新。",
    anatomyTitle: "反射弧机制解剖",
    anatomyDesc: "感受器触发条件树、效应器注入提示词与护栏、以及形成溯源与离线回放门禁实绩。",
    sectionReceptor: "感受器 · 触发条件树",
    condUnavailable: "暂无结构化触发条件。",
    rawConditionJson: "查看原始条件 JSON",
    sectionEffector: "效应器 · 注入提示词与触发护栏",
    promptChars: "{n} 字符",
    guardLag: "lag ≤ {n}",
    guardRefractory: "refractory {n} 事件",
    guardMaxFires: "max {n}/thread",
    sectionProvenance: "形成溯源与离线回放门禁",
    sourceCluster: "来源痛点聚类",
    offlineReplay: "离线回放门禁实绩",
    replayTarget: "目标命中率 {hits}/{tapes} ({pct})",
    replayCleanFp: "干净磁带误报率 {fp}/{tapes} ({pct})",
    triggersTitle: "本弧专属触发记录",
    triggersDesc: "仅显示本条反射弧在当前窗口内最近最多 30 条触发记录。",
    triggersEmpty: "当前窗口内尚无本条反射弧的触发记录。",
    colTime: "时间",
    colThread: "线程",
    colStatus: "状态",
    colApplyProb: "当次应用概率",
    colWatermark: "水位线",
    colRecord: "定位记录",
    statusDelivered: "已送达",
    statusShadow: "阴影对照",
    statusStale: "过时丢弃",
    jumpConversation: "对话位置",
    jumpArchive: "原始 JSON",
    evolutionTitle: "本弧专属演化轨迹",
    evolutionDesc: "记录本条反射弧从诞生、试跑到晋升或淘汰的全部演化事件。",
    evolutionEmpty: "本条反射弧尚无演化日志记录。",
    evLearned: "新学入试跑",
    evPromoted: "自动晋升",
    evPrunedNoLift: "无增益自动淘汰",
    evPrunedHarmful: "有害自动淘汰",
    evRejected: "离线门禁拦截",
  },
} as const

type Props = {
  ruleId: string
  language: Language
  sessionId: string | null | undefined
  request: <T>(path: string, init?: RequestInit) => Promise<T>
}

const EMPTY_SANKEY: BayesianSankeyFlow = {
  total_triggered: 0,
  dropped_stale: 0,
  delivered_t: 0,
  withheld_c: 0,
  withheld_root_control: 0,
  withheld_bayesian: 0,
  t_pending_cooldown: 0,
  t_unobservable: 0,
  t_resolved: 0,
  t_stuck: 0,
  t_derailed: 0,
  c_pending_cooldown: 0,
  c_unobservable: 0,
  c_resolved: 0,
  c_stuck: 0,
  c_derailed: 0,
  bayesian_updated_t: 0,
  bayesian_updated_c: 0,
}

function isNotFoundError(err: unknown): boolean {
  if (!err || typeof err !== "object") return false
  const maybeStatus = (err as { status?: unknown }).status
  if (maybeStatus === 404) return true
  const msg = errorMessage(err).toLowerCase()
  return msg.includes("404") || msg.includes("not found")
}

export function ReflexRuleDetail({ ruleId, language, sessionId, request }: Props) {
  const t = copy[language]
  const [window, setWindow] = useState<ReflexWindow>("30d")
  const query = useQuery({
    queryKey: ["reflex-rule-detail", sessionId, ruleId, window],
    queryFn: ({ signal }) =>
      request<ReflexRuleDetailResponse>(
        `/api/reflex/rules/${encodeURIComponent(ruleId)}?window=${window}`,
        { signal },
      ),
    refetchInterval: 15_000,
    retry: (failureCount, err) => (isNotFoundError(err) ? false : failureCount < 1),
  })

  const breadcrumbBar = (
    <nav aria-label="Breadcrumb" className="flex items-center gap-2 text-xs text-muted-foreground">
      <Link to="/reflex" className="inline-flex items-center gap-1 font-medium text-foreground underline-offset-4 hover:underline">
        <ArrowLeftIcon className="size-3.5" aria-hidden="true" />
        {t.breadcrumbRoot}
      </Link>
      <span aria-hidden="true">/</span>
      <code className="font-mono text-xs text-foreground">{ruleId}</code>
    </nav>
  )

  if (query.error) {
    if (isNotFoundError(query.error)) {
      return (
        <div className="flex flex-col gap-4">
          {breadcrumbBar}
          <Card>
            <CardHeader>
              <CardTitle>{t.notFoundTitle}</CardTitle>
              <CardDescription>{t.notFoundDesc.replace("{id}", ruleId)}</CardDescription>
            </CardHeader>
            <CardContent>
              <Button asChild size="sm" variant="outline">
                <Link to="/reflex">
                  <ArrowLeftIcon data-icon="inline-start" />
                  {t.backToList}
                </Link>
              </Button>
            </CardContent>
          </Card>
        </div>
      )
    }
    return (
      <div className="flex flex-col gap-4">
        {breadcrumbBar}
        <Alert variant="destructive">
          <AlertTitle>{t.loadError}</AlertTitle>
          <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
            <span className="break-words">{errorMessage(query.error)}</span>
            <Button size="sm" variant="outline" onClick={() => void query.refetch()}>{t.retry}</Button>
          </AlertDescription>
        </Alert>
      </div>
    )
  }

  if (!query.data) {
    return (
      <div className="flex flex-col gap-4">
        {breadcrumbBar}
        <Card>
          <CardContent className="flex items-center gap-2 pt-6 text-sm text-muted-foreground">
            <Spinner />{t.loading}
          </CardContent>
        </Card>
      </div>
    )
  }

  const data = query.data
  const rule = data.rule
  const bRow = data.bayesian_rule ?? null
  const bSnap = rule.bayesian ?? null
  const stage: RuleStage = bRow?.stage ?? rule.stage ?? "active"
  const isPruned = stage === "pruned"
  const effectiveness = classifyRuleEffectiveness(rule, bRow)
  const applyProb = isPruned ? 0 : (bRow?.apply_prob ?? rule.apply_prob ?? 0.5)
  const priorApplyProb = bRow?.prior_apply_prob ?? 0.5
  const pBetter = bRow?.p_better ?? rule.p_better ?? 0.5
  const pDerail = bRow?.p_derail_t_gt_c ?? null

  const nT = bRow?.n_t ?? bSnap?.n_t ?? 0
  const nC = bRow?.n_c ?? bSnap?.n_c ?? 0
  const alphaT = bRow?.alpha_t ?? bSnap?.alpha_t ?? 2
  const betaT = bRow?.beta_t ?? bSnap?.beta_t ?? 2
  const alphaC = bRow?.alpha_c ?? bSnap?.alpha_c ?? 2
  const betaC = bRow?.beta_c ?? bSnap?.beta_c ?? 2
  const resolvedRateT = bRow?.resolved_rate_t ?? (bSnap && bSnap.n_t > 0 ? bSnap.resolved_sum_t / bSnap.n_t : null)
  const resolvedRateC = bRow?.resolved_rate_c ?? (bSnap && bSnap.n_c > 0 ? bSnap.resolved_sum_c / bSnap.n_c : null)
  const stuckRateT = bSnap && bSnap.n_t > 0 ? bSnap.stuck_sum_t / bSnap.n_t : null
  const stuckRateC = bSnap && bSnap.n_c > 0 ? bSnap.stuck_sum_c / bSnap.n_c : null
  const derailRateT = bRow?.derail_rate_t ?? (bSnap && bSnap.n_t > 0 ? bSnap.derailed_sum_t / bSnap.n_t : null)
  const derailRateC = bRow?.derail_rate_c ?? (bSnap && bSnap.n_c > 0 ? bSnap.derailed_sum_c / bSnap.n_c : null)
  const pendingCooldown = bRow?.window_pending_cooldown ?? bSnap?.pending_cooldown_n ?? 0
  const unobservableN = bRow?.unobservable_n ?? bSnap?.unobservable_n ?? 0
  const prunedReason = bRow?.pruned_reason ?? rule.pruned_reason ?? null
  const sankeyFlow = bRow?.sankey ?? EMPTY_SANKEY
  const promptChars = Array.from(rule.prompt).length

  const stageBadge =
    stage === "candidate" ? <Badge variant="secondary">{t.stageCandidate}</Badge>
      : stage === "pruned" ? <Badge variant="outline">{t.stagePruned}</Badge>
        : <Badge>{t.stageActive}</Badge>

  const effectivenessMeta: Record<EffectivenessKind, { badge: React.ReactNode; conclusion: string; bannerClass: string }> = {
    effective_scaling: {
      badge: <Badge className="border-emerald-500/30 bg-emerald-500/15 text-emerald-700 hover:bg-emerald-500/20 dark:text-emerald-300">{t.effBadgeScaling}</Badge>,
      conclusion: t.verdictScaling,
      bannerClass: "border-emerald-500/30 bg-emerald-500/10 text-emerald-900 dark:text-emerald-200",
    },
    observing: {
      badge: <Badge variant="outline">{t.effBadgeObserving}</Badge>,
      conclusion: t.verdictObserving,
      bannerClass: "border-border bg-muted/30 text-foreground",
    },
    decaying_watch: {
      badge: <Badge className="border-amber-500/30 bg-amber-500/15 text-amber-700 hover:bg-amber-500/20 dark:text-amber-300">{t.effBadgeDecaying}</Badge>,
      conclusion: t.verdictDecaying,
      bannerClass: "border-amber-500/30 bg-amber-500/10 text-amber-900 dark:text-amber-200",
    },
    pruned_harmful: {
      badge: <Badge variant="destructive">{t.effBadgePrunedHarmful}</Badge>,
      conclusion: t.verdictPrunedHarmful,
      bannerClass: "border-destructive/40 bg-destructive/10 text-destructive",
    },
    pruned_no_lift: {
      badge: <Badge variant="secondary">{t.effBadgePrunedNoLift}</Badge>,
      conclusion: t.verdictPrunedNoLift,
      bannerClass: "border-border bg-muted/40 text-muted-foreground",
    },
  }
  const effInfo = effectivenessMeta[effectiveness]

  const statusBadge = (status: string) => {
    if (status === "delivered") return <Badge>{t.statusDelivered}</Badge>
    if (status === "shadow_withheld") return <Badge variant="secondary">{t.statusShadow}</Badge>
    return <Badge variant="outline">{t.statusStale}</Badge>
  }

  const evolutionBadge = (kind: string) => {
    if (kind === "promoted_active") return <Badge>{t.evPromoted}</Badge>
    if (kind === "learned_candidate") return <Badge variant="secondary">{t.evLearned}</Badge>
    if (kind === "pruned_harmful") return <Badge variant="destructive">{t.evPrunedHarmful}</Badge>
    if (kind === "pruned_no_lift") return <Badge variant="secondary">{t.evPrunedNoLift}</Badge>
    return <Badge variant="outline">{t.evRejected}</Badge>
  }

  const barWidth = Math.max(0, Math.min(100, applyProb * 100))

  return (
    <div className="flex flex-col gap-6">
      <Card>
        <CardContent className="flex flex-col gap-4 pt-6">
          <div className="flex flex-wrap items-center justify-between gap-3">
            {breadcrumbBar}
            <div className="flex flex-wrap items-center gap-2">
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
            </div>
          </div>

          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-mono text-lg font-semibold text-foreground">{rule.id}</h2>
              {stageBadge}
              <Badge variant="outline">{rule.origin === "learned" ? t.originLearned : t.originBuiltin}</Badge>
              {effInfo.badge}
            </div>
            {rule.description && <p className="text-sm text-muted-foreground">{rule.description}</p>}
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground tabular-nums">
              {typeof rule.created_at === "number" && rule.created_at > 0 && (
                <span>{t.createdAt.replace("{time}", formattedTime(language, rule.created_at))}</span>
              )}
              {typeof rule.updated_at === "number" && rule.updated_at > 0 && (
                <span>· {t.updatedAt.replace("{time}", formattedTime(language, rule.updated_at))}</span>
              )}
            </div>
          </div>

          {isPruned && prunedReason && (
            <Alert variant="destructive">
              <AlertTitle>{t.prunedBannerTitle}</AlertTitle>
              <AlertDescription className="break-words">{prunedReason}</AlertDescription>
            </Alert>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.effTitle}</CardTitle>
          <CardDescription>{t.effDesc}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-5">
          <div className={`rounded-md border px-3.5 py-2.5 text-sm font-medium ${effInfo.bannerClass}`}>
            {effInfo.conclusion}
          </div>

          <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
            <div className="flex flex-col gap-2.5 rounded-md border bg-muted/15 p-4 lg:col-span-2">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <span className="text-xs font-medium text-muted-foreground">{t.applyProbHeading}</span>
                <span className="font-mono text-base font-semibold tabular-nums">
                  {isPruned
                    ? t.prunedZero
                    : t.applyProbPriorToNow
                        .replace("{prior}", String(Math.round(priorApplyProb * 100)))
                        .replace("{now}", fmtPct(applyProb))}
                </span>
              </div>
              <div className="relative h-3 w-full overflow-hidden rounded-full bg-muted">
                <div aria-hidden="true" className="absolute inset-y-0 border-x border-dashed border-muted-foreground/40" style={{ left: "5%", width: "90%" }} />
                <div aria-hidden="true" className="absolute inset-y-0 w-px bg-foreground/40" style={{ left: "50%" }} />
                <div
                  className={
                    isPruned ? "h-full bg-destructive"
                      : applyProb >= 0.65 ? "h-full bg-emerald-500"
                        : applyProb <= 0.35 ? "h-full bg-amber-500"
                          : "h-full bg-foreground/80"
                  }
                  style={{ width: `${barWidth}%` }}
                />
              </div>
              <div className="flex items-center justify-between font-mono text-[11px] text-muted-foreground tabular-nums">
                <span>{t.scaleMin}</span>
                <span>{t.scalePrior}</span>
                <span>{t.scaleMax}</span>
              </div>
            </div>

            <div className="flex flex-col justify-between gap-3 rounded-md border bg-muted/15 p-4">
              <div>
                <div className="text-xs text-muted-foreground">{t.pBetterLabel}</div>
                <div className="mt-1 font-mono text-2xl font-semibold tabular-nums">{fmtPct(pBetter)}</div>
              </div>
              {pDerail !== null && (
                <div className="border-t pt-2.5">
                  <div className="text-xs text-muted-foreground">{t.pDerailLabel}</div>
                  <div className="mt-0.5 font-mono text-sm font-medium tabular-nums">{fmtPct(pDerail)}</div>
                </div>
              )}
            </div>
          </div>

          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <div className="flex flex-col gap-3 rounded-md border bg-muted/15 p-4">
              <div className="text-xs font-semibold text-foreground">{t.armTreatmentTitle}</div>
              <dl className="grid grid-cols-2 gap-3 text-xs">
                <div><dt className="text-muted-foreground">{t.metricRoots}</dt><dd className="mt-0.5 font-mono text-base font-semibold tabular-nums">{nT}</dd></div>
                <div><dt className="text-muted-foreground">{t.metricResolvedRate}</dt><dd className="mt-0.5 font-mono text-base font-semibold tabular-nums">{fmtPct(resolvedRateT)}</dd></div>
                <div><dt className="text-muted-foreground">{t.metricStuckRate}</dt><dd className="mt-0.5 font-mono text-sm tabular-nums">{fmtPct(stuckRateT)}</dd></div>
                <div><dt className="text-muted-foreground">{t.metricDerailRate}</dt><dd className="mt-0.5 font-mono text-sm tabular-nums">{fmtPct(derailRateT)}</dd></div>
              </dl>
              <div className="flex flex-col gap-1 border-t pt-2.5 font-mono text-[11px] text-muted-foreground tabular-nums">
                <div>{t.metricBetaPosterior}: Beta({fmtDec(alphaT)}, {fmtDec(betaT)})</div>
                {bSnap && (
                  <>
                    <div>{t.metricDerailPosterior}: Beta({fmtDec(bSnap.derailed_alpha_t)}, {fmtDec(bSnap.derailed_beta_t)})</div>
                    <div>{t.metricSoftCounts}: {fmtDec(bSnap.resolved_sum_t)} / {fmtDec(bSnap.stuck_sum_t)} / {fmtDec(bSnap.derailed_sum_t)}</div>
                  </>
                )}
              </div>
            </div>

            <div className="flex flex-col gap-3 rounded-md border bg-muted/15 p-4">
              <div className="text-xs font-semibold text-foreground">{t.armControlTitle}</div>
              <dl className="grid grid-cols-2 gap-3 text-xs">
                <div><dt className="text-muted-foreground">{t.metricRoots}</dt><dd className="mt-0.5 font-mono text-base font-semibold tabular-nums">{nC}</dd></div>
                <div><dt className="text-muted-foreground">{t.metricResolvedRate}</dt><dd className="mt-0.5 font-mono text-base font-semibold tabular-nums">{fmtPct(resolvedRateC)}</dd></div>
                <div><dt className="text-muted-foreground">{t.metricStuckRate}</dt><dd className="mt-0.5 font-mono text-sm tabular-nums">{fmtPct(stuckRateC)}</dd></div>
                <div><dt className="text-muted-foreground">{t.metricDerailRate}</dt><dd className="mt-0.5 font-mono text-sm tabular-nums">{fmtPct(derailRateC)}</dd></div>
              </dl>
              <div className="flex flex-col gap-1 border-t pt-2.5 font-mono text-[11px] text-muted-foreground tabular-nums">
                <div>{t.metricBetaPosterior}: Beta({fmtDec(alphaC)}, {fmtDec(betaC)})</div>
                {bSnap && (
                  <>
                    <div>{t.metricDerailPosterior}: Beta({fmtDec(bSnap.derailed_alpha_c)}, {fmtDec(bSnap.derailed_beta_c)})</div>
                    <div>{t.metricSoftCounts}: {fmtDec(bSnap.resolved_sum_c)} / {fmtDec(bSnap.stuck_sum_c)} / {fmtDec(bSnap.derailed_sum_c)}</div>
                  </>
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 font-mono text-xs text-muted-foreground tabular-nums">
            <span>⏳ {t.pendingCooldownFooter.replace("{n}", String(pendingCooldown))}</span>
            <span>·</span>
            <span>{t.unobservableFooter.replace("{n}", String(unobservableN))}</span>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.sankeyTitle}</CardTitle>
          <CardDescription>{t.sankeyDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          <ReflexSankey language={language} flow={sankeyFlow} />
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.anatomyTitle}</CardTitle>
          <CardDescription>{t.anatomyDesc}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-5">
          <div className="flex min-w-0 flex-col gap-2 rounded-md border bg-muted/20 p-3.5">
            <div className="text-xs font-medium text-muted-foreground">{t.sectionReceptor}</div>
            {rule.condition ? (
              <>
                <ReflexConditionTree condition={rule.condition} language={language} />
                <details className="mt-1">
                  <summary className="cursor-pointer select-none text-xs text-muted-foreground hover:text-foreground">
                    {t.rawConditionJson}
                  </summary>
                  <pre className="mt-2 max-h-72 overflow-auto rounded-md border bg-background p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-all text-foreground">
                    {JSON.stringify(rule.condition, null, 2)}
                  </pre>
                </details>
              </>
            ) : (
              <p className="text-xs text-muted-foreground">{t.condUnavailable}</p>
            )}
          </div>

          {rule.cancel_if && <ReflexCancelIfBlock cancelIf={rule.cancel_if} language={language} />}

          {rule.decision_gate && <ReflexDecisionGateBlock gate={rule.decision_gate} language={language} />}

          <div className="flex min-w-0 flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-medium text-muted-foreground">{t.sectionEffector}</span>
              <span className="font-mono text-xs text-muted-foreground tabular-nums">
                {t.promptChars.replace("{n}", String(promptChars))}
              </span>
            </div>
            <div className="rounded-md border bg-muted/35 px-3.5 py-3 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words text-foreground">
              {rule.prompt}
            </div>
            <div className="flex flex-wrap items-center gap-1.5 text-xs">
              <Badge variant="outline" className="font-mono font-normal tabular-nums">{t.guardLag.replace("{n}", String(rule.max_lag))}</Badge>
              <Badge variant="outline" className="font-mono font-normal tabular-nums">{t.guardRefractory.replace("{n}", String(rule.refractory_events))}</Badge>
              <Badge variant="outline" className="font-mono font-normal tabular-nums">{t.guardMaxFires.replace("{n}", String(rule.max_fires_per_session))}</Badge>
            </div>
          </div>

          {(rule.source_cluster_id || rule.offline_replay) && (
            <div className="flex flex-col gap-2 border-t pt-4">
              <div className="text-xs font-medium text-muted-foreground">{t.sectionProvenance}</div>
              <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-md border bg-muted/20 px-3.5 py-2.5 text-xs">
                {rule.source_cluster_id && (
                  <span className="inline-flex items-center gap-1.5">
                    <span className="text-muted-foreground">{t.sourceCluster}:</span>
                    <code className="font-mono text-xs text-foreground">{rule.source_cluster_id}</code>
                  </span>
                )}
                {rule.offline_replay && (
                  <span className="inline-flex flex-wrap items-center gap-2 font-mono text-xs tabular-nums">
                    <span className="font-sans text-muted-foreground">{t.offlineReplay}:</span>
                    <span>
                      {t.replayTarget
                        .replace("{hits}", String(rule.offline_replay.target_hits))
                        .replace("{tapes}", String(rule.offline_replay.target_tapes))
                        .replace("{pct}", fmtPct(rule.offline_replay.hit_rate))}
                    </span>
                    <span className="text-muted-foreground">·</span>
                    <span>
                      {t.replayCleanFp
                        .replace("{fp}", String(rule.offline_replay.clean_fp_tapes))
                        .replace("{tapes}", String(rule.offline_replay.clean_tapes))
                        .replace("{pct}", fmtPct(rule.offline_replay.false_positive_rate))}
                    </span>
                  </span>
                )}
              </div>
            </div>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.triggersTitle}</CardTitle>
          <CardDescription>{t.triggersDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          {data.recent_events.length === 0 ? (
            <p className="py-4 text-sm text-muted-foreground">{t.triggersEmpty}</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[52rem] text-left text-sm">
                <thead className="border-b text-xs text-muted-foreground whitespace-nowrap">
                  <tr>
                    <th className="px-3 py-2 font-medium">{t.colTime}</th>
                    <th className="px-3 py-2 font-medium">{t.colThread}</th>
                    <th className="px-3 py-2 font-medium">{t.colStatus}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colApplyProb}</th>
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
                        <td className="px-3 py-2">{statusBadge(event.status)}</td>
                        <td className="whitespace-nowrap px-3 py-2 text-right font-mono text-xs tabular-nums">{fmtPct(event.apply_prob)}</td>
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
          <CardTitle>{t.evolutionTitle}</CardTitle>
          <CardDescription>{t.evolutionDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          {data.evolution_events.length === 0 ? (
            <p className="py-2 text-sm text-muted-foreground">{t.evolutionEmpty}</p>
          ) : (
            <div className="flex flex-col divide-y rounded-md border">
              {data.evolution_events.map((item, idx) => (
                <div key={`${item.timestamp}-${item.kind}-${idx}`} className="flex flex-wrap items-center gap-2 px-3 py-2 text-xs">
                  <span className="whitespace-nowrap text-muted-foreground tabular-nums">{formattedTime(language, item.timestamp)}</span>
                  {evolutionBadge(item.kind)}
                  <span className="text-muted-foreground">{item.summary}</span>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
