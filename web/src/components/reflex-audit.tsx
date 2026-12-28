import { useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { Link } from "react-router-dom"
import { ArrowRightIcon, RefreshCwIcon } from "lucide-react"

import { errorMessage, formattedTime } from "@zccz14/cybion-components/internal"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"
import type { ReflexRuleSummary, RuleOrigin, RuleStage } from "@/components/reflex-arc-card"
import {
  classifyRuleEffectiveness,
  fmtNum,
  fmtPct,
  fmtSecs,
  fmtSignedPp,
  fmtSignedSecs,
  fmtSignedUsd,
  fmtUsd,
  reflexRuleHref,
  type BayesianRuleAuditRow,
  type EffectivenessKind,
  type Language,
  type ReflexAuditResponse,
  type ReflexWindow,
} from "@/components/reflex-shared"

type StageFilter = "all" | RuleStage

type MergedArcItem = {
  id: string
  description: string
  stage: RuleStage
  origin: RuleOrigin
  applyProb: number
  priorApplyProb: number
  pBetter: number
  nT: number
  nC: number
  resolvedRateT: number | null
  resolvedRateC: number | null
  pendingCooldown: number
  effectiveness: EffectivenessKind
}

const copy = {
  en: {
    window: "Window",
    w24h: "Last 24 hours",
    w7d: "Last 7 days",
    w30d: "Last 30 days",
    refresh: "Refresh",
    loading: "Loading Reflex overview…",
    loadError: "Could not read Reflex audit",
    retry: "Retry",
    active: "Active",
    disabled: "Paused",
    autoTrainOn: "Auto-learning on",
    autoTrainOff: "Auto-learning paused",
    packSourceBuiltin: "Built-in",
    packSourceEvolved: "Self-evolved",
    packSourceCustom: "Custom",
    generated: "Updated {time}",
    engineBadge: "Eval engine: {model}",
    engineNoNorm: "Norm key not configured",
    engineCost: "{calls} evals · {cost}",
    cooldownPill: "{hours}h cooldown",
    kpiActiveArcs: "Active reflex arcs",
    kpiTrialArcs: "In trial",
    kpiPrunedArcs: "Pruned",
    kpiDelivered: "Delivered in window",
    kpiCooldownPending: "24h cooldown pending",
    arcsTitle: "Reflex arcs",
    arcsDesc: "Each reflex arc is an isolated closed loop with its own trigger condition, prompt, Sankey flow, and two-arm Bayesian posterior. Select an arc to inspect its evidence.",
    filterAll: "All",
    filterActive: "Active",
    filterCandidate: "Trial",
    filterPruned: "Pruned",
    arcsEmpty: "No reflex arcs match this filter.",
    originBuiltin: "Built-in",
    originLearned: "Learned",
    stageActive: "Active",
    stageCandidate: "Trial",
    stagePruned: "Pruned",
    effScaling: "Effective · Scaling up",
    effObserving: "Observing · Collecting",
    effDecaying: "Underperforming · Watch",
    effPrunedHarmful: "Harmful · Pruned",
    effPrunedNoLift: "No lift · Pruned",
    colArc: "Reflex arc",
    colApplyProb: "Apply prob (50% → now)",
    colPBetter: "P(T > C)",
    colEffectiveness: "Effectiveness",
    colRoots: "Roots (T / C)",
    colResolved: "Resolved (T / C)",
    colCooldown: "Cooldown",
    viewDetails: "Inspect",
    prunedZero: "0% (Pruned)",
    h2Title: "H2 Root-Task End-to-End ITT Comparison",
    h2Desc: "Global product-level economics: compares hint injection vs. shadow withhold across pre-assigned root tasks (including subthreads and unexposed roots).",
    h2StatusCollecting: "Collecting (need ≥ {n} settled/arm)",
    h2StatusExploratory: "Exploratory root-task ITT comparison",
    h2StatusMixedCohorts: "Mixed assignment rates (deltas suppressed)",
    h2ColMetric: "Metric",
    h2ColTreatment: "Treatment",
    h2ColShadow: "Shadow Control",
    h2ColDelta: "Delta (T − C)",
    h2RowRootTasks: "ITT root tasks (total / settled / exposed / delivered)",
    h2RowMeanCost: "Mean cost (settled complete-billing ITT)",
    h2RowMedianCost: "Median cost (settled complete-billing ITT)",
    h2RowP90Cost: "P90 cost (settled complete-billing ITT)",
    h2RowCostCoverage: "Settled billing coverage (incomplete roots)",
    h2RowSettledIdle: "Settled-idle rate (execution proxy, not human QA)",
    h2RowBlocked: "Blocked rate",
    h2RowStopped: "User-stopped rate (in ITT denominator)",
    h2RowRunning: "In-flight / running (right-censored)",
    h2RowFailed: "Failed rate",
    h2RowMeanRequests: "Mean inference requests",
    h2RowMeanInferenceSecs: "Mean cumulative inference secs (incl. compaction/title, not wall-clock)",
    h2RowMeanSubthreads: "Mean subthreads",
    h2RowWorkerFailure: "Local Worker call failure rate (excludes shared devices)",
    h2RowCacheHit: "Prompt cache hit rate (complete settled reporting)",
    h2NoteOfflineAmortization: "Compares hint injection vs. withhold (sidecar runs on both arms). Offline synthesis/maintenance costs are not amortized, and hard-deleted threads are not included in retained snapshots.",
    h2NoteMixedCohorts: "This window mixes root tasks assigned under different frozen shadow_rate probabilities. Naive pooled deltas are suppressed to prevent Simpson's paradox; compare homogeneous cohorts instead.",
    h2NoteTruncated: "Window truncated: showing latest {shown} of {total} eligible root tasks.",
    h2NoteLegacyIneligible: "{n} legacy root tasks with pre-existing execution history were marked ineligible and excluded from ITT.",
    h2NoteUnassigned: "{n} legacy root tasks in this window had no pre-trigger assignment and are excluded from ITT.",
    evolutionTitle: "Autonomous learning & uncovered pain points",
    evolutionDesc: "Background conditioning mines uncovered repeating failures, gates candidates via offline replay, and automatically promotes or prunes reflex arcs.",
    metricLearned: "Auto-learned",
    lastTrainRun: "Last patrol",
    lastConsolidate: "Last consolidation",
    never: "Pending",
    painPointsHeading: "Uncovered repeating pain points",
    painPointsEmpty: "No uncovered repeating pain points detected in recent tapes.",
    colTool: "Tool",
    colError: "Normalized error",
    colAffectedTapes: "Threads",
    colUncoveredRepeats: "Uncovered repeats",
    evolutionLogHeading: "Recent global evolution decisions",
    evolutionEmpty: "No automatic promotions, prunings, or newly synthesized rules yet. The trainer runs silently in the background.",
    evLearned: "Trial admitted",
    evPromoted: "Promoted",
    evPrunedNoLift: "Pruned (no lift)",
    evPrunedHarmful: "Pruned (harmful)",
    evRejected: "Gate rejected",
  },
  zh: {
    window: "时间窗口",
    w24h: "最近 24 小时",
    w7d: "最近 7 天",
    w30d: "最近 30 天",
    refresh: "刷新",
    loading: "正在读取条件反射总览…",
    loadError: "读取条件反射审计失败",
    retry: "重试",
    active: "运行中",
    disabled: "已关闭",
    autoTrainOn: "自动学习运行中",
    autoTrainOff: "自动学习已暂停",
    packSourceBuiltin: "内置规则包",
    packSourceEvolved: "自演化规则包",
    packSourceCustom: "自定义规则包",
    generated: "读取于 {time}",
    engineBadge: "决策模型：{model}",
    engineNoNorm: "未配置 Norm 密钥",
    engineCost: "{calls} 次盲评 · {cost}",
    cooldownPill: "{hours}h 冷却",
    kpiActiveArcs: "活跃反射弧",
    kpiTrialArcs: "试跑中",
    kpiPrunedArcs: "已淘汰",
    kpiDelivered: "窗口内总送达",
    kpiCooldownPending: "24h 冷却待评",
    arcsTitle: "反射弧列表",
    arcsDesc: "每条反射弧都是逻辑隔离的独立闭环，拥有专属的触发条件、提示词、桑基图流向与双臂贝叶斯后验。点击任意一条进入详情页解剖。",
    filterAll: "全部",
    filterActive: "正式生效",
    filterCandidate: "试跑中",
    filterPruned: "已淘汰",
    arcsEmpty: "当前筛选条件下暂无反射弧。",
    originBuiltin: "内置",
    originLearned: "自动习得",
    stageActive: "正式生效",
    stageCandidate: "试跑中",
    stagePruned: "已淘汰",
    effScaling: "有效放量中",
    effObserving: "观察收集中",
    effDecaying: "衰减观察",
    effPrunedHarmful: "有害已淘汰",
    effPrunedNoLift: "无效已淘汰",
    colArc: "反射弧",
    colApplyProb: "贝叶斯应用概率",
    colPBetter: "P(T > C)",
    colEffectiveness: "有效性判定",
    colRoots: "独立根任务 (T / C)",
    colResolved: "破局率 (T / C)",
    colCooldown: "待评",
    viewDetails: "查看详情",
    prunedZero: "0%（已淘汰）",
    h2Title: "H2 根任务级端到端 ITT 对比",
    h2Desc: "产品级全局经济账本：按触发前预分配的根任务（含整棵子线程树与未触发根任务）评估开启整套条件反射是否节省成本、Token 与耗时。",
    h2StatusCollecting: "样本收集中（每臂需 ≥ {n} 已结算根任务）",
    h2StatusExploratory: "根任务级 ITT 观察对比",
    h2StatusMixedCohorts: "混合分配率队列（已隐藏净差）",
    h2ColMetric: "指标",
    h2ColTreatment: "实验臂 (Treatment)",
    h2ColShadow: "阴影对照臂 (Shadow)",
    h2ColDelta: "净差 (实验 − 对照)",
    h2RowRootTasks: "ITT 根任务数（总 / 已结算 / 曾触发 / 实际送达）",
    h2RowMeanCost: "均值成本（已结算完整账单 ITT）",
    h2RowMedianCost: "中位数成本（已结算完整账单 ITT）",
    h2RowP90Cost: "P90 成本（已结算完整账单 ITT）",
    h2RowCostCoverage: "已结算账单覆盖率（缺费根任务数）",
    h2RowSettledIdle: "已完成未受阻率（执行态代理，非人工验收率）",
    h2RowBlocked: "受阻率",
    h2RowStopped: "用户取消率（保留在 ITT 分母中）",
    h2RowRunning: "运行中右删失根任务数",
    h2RowFailed: "失败率",
    h2RowMeanRequests: "平均推理请求数",
    h2RowMeanInferenceSecs: "平均累计推理请求耗时（含压缩/标题等，非墙钟时间）",
    h2RowMeanSubthreads: "平均子线程数",
    h2RowWorkerFailure: "本地 Worker 调用失败率（不含共享设备）",
    h2RowCacheHit: "缓存命中率（仅完整上报已结算请求）",
    h2NoteOfflineAmortization: "注：比较的是均运行 sidecar 时的提示注入 vs 留空边际差异；未含离线合成与维护摊销；基于仍保留的根任务快照（已硬删除线程不计入）。",
    h2NoteMixedCohorts: "注意：当前窗口混合了不同冻结分配率（shadow_rate）下入组的根任务，为避免辛普森悖论已隐藏直接汇总净差，请按单一分配率队列分别对照。",
    h2NoteTruncated: "窗口已截断：仅统计最近 {shown} / {total} 个合格根任务。",
    h2NoteLegacyIneligible: "窗口内有 {n} 个存在既有执行历史的旧根任务已标记为不入组（legacy_ineligible），未混入 ITT。",
    h2NoteUnassigned: "窗口内另有 {n} 个尚未写入触发前分配账本的旧根任务，未混入 ITT 统计。",
    evolutionTitle: "自动学习与未覆盖痛点",
    evolutionDesc: "后台持续挖掘未被覆盖的复犯痛点、经历史磁带离线回放门禁合成候选反射弧，并基于双臂贝叶斯后验自动晋升或淘汰。",
    metricLearned: "自动习得反射弧",
    lastTrainRun: "上次巡检",
    lastConsolidate: "上次巩固",
    never: "等待首轮巡检",
    painPointsHeading: "当前挖掘到的未覆盖痛点",
    painPointsEmpty: "近期运行记录中未发现未覆盖的重复痛点。",
    colTool: "工具",
    colError: "归一化报错",
    colAffectedTapes: "涉及线程",
    colUncoveredRepeats: "未覆盖复犯",
    evolutionLogHeading: "最近全局演化决策",
    evolutionEmpty: "尚无自动晋升、自动淘汰或新学规则记录。后台学习器正静默巡检中。",
    evLearned: "新学入试跑",
    evPromoted: "自动晋升",
    evPrunedNoLift: "无增益自动淘汰",
    evPrunedHarmful: "有害自动淘汰",
    evRejected: "离线门禁拦截",
  },
} as const

type Props = {
  language: Language
  sessionId: string | null | undefined
  request: <T>(path: string, init?: RequestInit) => Promise<T>
}

function mergeArcs(
  rules: ReflexRuleSummary[],
  bayesianRows: BayesianRuleAuditRow[] | undefined,
): MergedArcItem[] {
  const bayesMap = new Map<string, BayesianRuleAuditRow>()
  for (const row of bayesianRows ?? []) {
    bayesMap.set(row.rule_id, row)
  }

  const seen = new Set<string>()
  const merged: MergedArcItem[] = []

  for (const rule of rules) {
    seen.add(rule.id)
    const row = bayesMap.get(rule.id)
    const stage: RuleStage = row?.stage ?? rule.stage ?? "active"
    const origin: RuleOrigin = row?.origin ?? rule.origin ?? "builtin"
    const applyProb = stage === "pruned" ? 0 : (row?.apply_prob ?? rule.apply_prob ?? 0.5)
    const priorApplyProb = row?.prior_apply_prob ?? 0.5
    const pBetter = row?.p_better ?? rule.p_better ?? 0.5
    const nT = row?.n_t ?? rule.bayesian?.n_t ?? 0
    const nC = row?.n_c ?? rule.bayesian?.n_c ?? 0
    const resolvedRateT =
      row?.resolved_rate_t ??
      (rule.bayesian && rule.bayesian.n_t > 0
        ? rule.bayesian.resolved_sum_t / rule.bayesian.n_t
        : null)
    const resolvedRateC =
      row?.resolved_rate_c ??
      (rule.bayesian && rule.bayesian.n_c > 0
        ? rule.bayesian.resolved_sum_c / rule.bayesian.n_c
        : null)
    const pendingCooldown =
      row?.window_pending_cooldown ?? rule.bayesian?.pending_cooldown_n ?? 0

    merged.push({
      id: rule.id,
      description: rule.description,
      stage,
      origin,
      applyProb,
      priorApplyProb,
      pBetter,
      nT,
      nC,
      resolvedRateT,
      resolvedRateC,
      pendingCooldown,
      effectiveness: classifyRuleEffectiveness(rule, row),
    })
  }

  for (const row of bayesianRows ?? []) {
    if (seen.has(row.rule_id)) continue
    merged.push({
      id: row.rule_id,
      description: "",
      stage: row.stage,
      origin: row.origin,
      applyProb: row.stage === "pruned" ? 0 : row.apply_prob,
      priorApplyProb: row.prior_apply_prob,
      pBetter: row.p_better,
      nT: row.n_t,
      nC: row.n_c,
      resolvedRateT: row.resolved_rate_t,
      resolvedRateC: row.resolved_rate_c,
      pendingCooldown: row.window_pending_cooldown,
      effectiveness: classifyRuleEffectiveness({ stage: row.stage, pruned_reason: row.pruned_reason }, row),
    })
  }

  return merged
}

export function ReflexAudit({ language, sessionId, request }: Props) {
  const t = copy[language]
  const [window, setWindow] = useState<ReflexWindow>("30d")
  const [stageFilter, setStageFilter] = useState<StageFilter>("all")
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
  const h2 = data.h2
  const evolution = data.evolution
  const bayesian = data.bayesian_audit
  const allArcs = mergeArcs(data.rules, bayesian?.rules)

  const activeCount = evolution?.active_rules ?? allArcs.filter((a) => a.stage === "active").length
  const candidateCount = evolution?.candidate_rules ?? allArcs.filter((a) => a.stage === "candidate").length
  const prunedCount = evolution?.pruned_rules ?? allArcs.filter((a) => a.stage === "pruned").length
  const totalDelivered = bayesian?.sankey.delivered_t ?? data.audit?.total_delivered ?? 0
  const totalPendingCooldown = bayesian
    ? bayesian.sankey.t_pending_cooldown + bayesian.sankey.c_pending_cooldown
    : allArcs.reduce((sum, arc) => sum + arc.pendingCooldown, 0)

  const filteredArcs =
    stageFilter === "all" ? allArcs : allArcs.filter((arc) => arc.stage === stageFilter)

  const packSourceLabel =
    data.pack_source === "evolved"
      ? t.packSourceEvolved
      : data.pack_source === "custom"
        ? t.packSourceCustom
        : t.packSourceBuiltin

  const stageBadge = (stage: RuleStage) => {
    if (stage === "candidate") return <Badge variant="secondary">{t.stageCandidate}</Badge>
    if (stage === "pruned") return <Badge variant="outline">{t.stagePruned}</Badge>
    return <Badge>{t.stageActive}</Badge>
  }

  const effectivenessBadge = (kind: EffectivenessKind) => {
    switch (kind) {
      case "effective_scaling":
        return <Badge className="border-emerald-500/30 bg-emerald-500/15 text-emerald-700 hover:bg-emerald-500/20 dark:text-emerald-300">{t.effScaling}</Badge>
      case "decaying_watch":
        return <Badge className="border-amber-500/30 bg-amber-500/15 text-amber-700 hover:bg-amber-500/20 dark:text-amber-300">{t.effDecaying}</Badge>
      case "pruned_harmful":
        return <Badge variant="destructive">{t.effPrunedHarmful}</Badge>
      case "pruned_no_lift":
        return <Badge variant="secondary">{t.effPrunedNoLift}</Badge>
      case "observing":
      default:
        return <Badge variant="outline">{t.effObserving}</Badge>
    }
  }

  const evolutionBadge = (kind: string) => {
    if (kind === "promoted_active") return <Badge>{t.evPromoted}</Badge>
    if (kind === "learned_candidate") return <Badge variant="secondary">{t.evLearned}</Badge>
    if (kind === "pruned_harmful") return <Badge variant="destructive">{t.evPrunedHarmful}</Badge>
    if (kind === "pruned_no_lift") return <Badge variant="secondary">{t.evPrunedNoLift}</Badge>
    return <Badge variant="outline">{t.evRejected}</Badge>
  }

  const filterOptions: Array<{ key: StageFilter; label: string; count: number }> = [
    { key: "all", label: t.filterAll, count: allArcs.length },
    { key: "active", label: t.filterActive, count: allArcs.filter((a) => a.stage === "active").length },
    { key: "candidate", label: t.filterCandidate, count: allArcs.filter((a) => a.stage === "candidate").length },
    { key: "pruned", label: t.filterPruned, count: allArcs.filter((a) => a.stage === "pruned").length },
  ]

  return (
    <div className="flex flex-col gap-6">
      <Card>
        <CardContent className="flex flex-col gap-5 pt-6">
          <div className="flex flex-wrap items-center gap-2">
            <Badge variant={data.enabled ? "default" : "secondary"}>
              {data.enabled ? t.active : t.disabled}
            </Badge>
            <Badge variant="outline">{data.pack_id} · {packSourceLabel}</Badge>
            {bayesian && (
              <>
                <Badge variant={bayesian.engine.norm_configured ? "outline" : "secondary"}>
                  {bayesian.engine.norm_configured
                    ? t.engineBadge.replace("{model}", bayesian.engine.last_model_used || bayesian.engine.configured_model)
                    : t.engineNoNorm}
                </Badge>
                <Badge variant="outline" className="font-mono tabular-nums">
                  {t.engineCost
                    .replace("{calls}", String(bayesian.engine.total_decision_calls))
                    .replace("{cost}", fmtUsd(bayesian.engine.total_cost_usd))}
                </Badge>
                <Badge variant="outline">
                  {t.cooldownPill.replace("{hours}", String(Math.round(bayesian.engine.cooldown_secs / 3600)))}
                </Badge>
              </>
            )}
            <div className="ml-auto flex flex-wrap items-center gap-2">
              <span className="text-xs text-muted-foreground tabular-nums">
                {t.generated.replace("{time}", formattedTime(language, data.generated_at))}
              </span>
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

          <dl className="grid grid-cols-2 gap-x-6 gap-y-4 border-t pt-4 sm:grid-cols-3 lg:grid-cols-5">
            <div><dt className="text-xs text-muted-foreground">{t.kpiActiveArcs}</dt><dd className="mt-1 font-mono text-xl font-semibold tabular-nums">{activeCount}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.kpiTrialArcs}</dt><dd className="mt-1 font-mono text-xl font-semibold tabular-nums">{candidateCount}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.kpiPrunedArcs}</dt><dd className="mt-1 font-mono text-xl font-semibold tabular-nums">{prunedCount}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.kpiDelivered}</dt><dd className="mt-1 font-mono text-xl font-semibold tabular-nums">{totalDelivered}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.kpiCooldownPending}</dt><dd className="mt-1 font-mono text-xl font-semibold tabular-nums">{totalPendingCooldown}</dd></div>
          </dl>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div>
              <CardTitle>{t.arcsTitle}</CardTitle>
              <CardDescription className="mt-1">{t.arcsDesc}</CardDescription>
            </div>
            <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label={t.arcsTitle}>
              {filterOptions.map((opt) => (
                <Button
                  key={opt.key}
                  type="button"
                  size="sm"
                  variant={stageFilter === opt.key ? "default" : "outline"}
                  onClick={() => setStageFilter(opt.key)}
                  className="h-7 px-2.5 text-xs tabular-nums"
                >
                  {opt.label} ({opt.count})
                </Button>
              ))}
            </div>
          </div>
        </CardHeader>
        <CardContent>
          {filteredArcs.length === 0 ? (
            <p className="py-6 text-center text-sm text-muted-foreground">{t.arcsEmpty}</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[58rem] text-left text-sm">
                <thead className="border-b text-xs text-muted-foreground whitespace-nowrap">
                  <tr>
                    <th className="px-3 py-2 font-medium">{t.colArc}</th>
                    <th className="px-3 py-2 font-medium">{t.colApplyProb}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colPBetter}</th>
                    <th className="px-3 py-2 font-medium">{t.colEffectiveness}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colRoots}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colResolved}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colCooldown}</th>
                    <th className="px-3 py-2 text-right font-medium"><span className="sr-only">{t.viewDetails}</span></th>
                  </tr>
                </thead>
                <tbody className="divide-y">
                  {filteredArcs.map((arc) => {
                    const isPruned = arc.stage === "pruned"
                    const pct = Math.round(arc.applyProb * 1000) / 10
                    const priorPct = Math.round(arc.priorApplyProb * 100)
                    const barWidth = Math.max(0, Math.min(100, arc.applyProb * 100))
                    const href = reflexRuleHref(arc.id)
                    return (
                      <tr key={arc.id} className="group transition-colors hover:bg-muted/40">
                        <td className="px-3 py-3 align-top">
                          <Link to={href} className="flex flex-col gap-1 focus:outline-none">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <code className="font-mono text-xs font-semibold text-foreground group-hover:underline">{arc.id}</code>
                              {stageBadge(arc.stage)}
                              <Badge variant="outline" className="text-[11px]">
                                {arc.origin === "learned" ? t.originLearned : t.originBuiltin}
                              </Badge>
                            </div>
                            {arc.description && (
                              <p className="max-w-md text-xs text-muted-foreground line-clamp-1">{arc.description}</p>
                            )}
                          </Link>
                        </td>
                        <td className="px-3 py-3 align-middle">
                          <div className="flex min-w-[8.5rem] flex-col gap-1">
                            <div className="flex items-center justify-between gap-2 font-mono text-xs tabular-nums">
                              {isPruned ? <span className="text-destructive">{t.prunedZero}</span> : <span>{priorPct}% → {pct.toFixed(1)}%</span>}
                            </div>
                            <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                              <div
                                className={
                                  isPruned ? "h-full bg-destructive"
                                    : arc.applyProb >= 0.65 ? "h-full bg-emerald-500"
                                      : arc.applyProb <= 0.35 ? "h-full bg-amber-500"
                                        : "h-full bg-foreground/70"
                                }
                                style={{ width: `${barWidth}%` }}
                              />
                            </div>
                          </div>
                        </td>
                        <td className="px-3 py-3 text-right align-middle font-mono text-xs tabular-nums">{fmtPct(arc.pBetter)}</td>
                        <td className="px-3 py-3 align-middle">{effectivenessBadge(arc.effectiveness)}</td>
                        <td className="whitespace-nowrap px-3 py-3 text-right align-middle font-mono text-xs tabular-nums">{arc.nT} / {arc.nC}</td>
                        <td className="whitespace-nowrap px-3 py-3 text-right align-middle font-mono text-xs tabular-nums">{fmtPct(arc.resolvedRateT)} / {fmtPct(arc.resolvedRateC)}</td>
                        <td className="whitespace-nowrap px-3 py-3 text-right align-middle font-mono text-xs text-muted-foreground tabular-nums">{arc.pendingCooldown > 0 ? `⏳ ${arc.pendingCooldown}` : "0"}</td>
                        <td className="whitespace-nowrap px-3 py-3 text-right align-middle">
                          <Link to={href} className="inline-flex items-center gap-1 text-xs font-medium text-foreground underline-offset-4 hover:underline">
                            {t.viewDetails}
                            <ArrowRightIcon className="size-3.5" aria-hidden="true" />
                          </Link>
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

      {h2 && (
        <Card>
          <CardHeader>
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle>{t.h2Title}</CardTitle>
              <Badge
                variant={
                  h2.status === "mixed_cohorts" || h2.mixed_shadow_rates
                    ? "destructive"
                    : h2.status === "collecting"
                      ? "outline"
                      : "secondary"
                }
              >
                {h2.status === "mixed_cohorts" || h2.mixed_shadow_rates
                  ? t.h2StatusMixedCohorts
                  : h2.status === "collecting"
                    ? t.h2StatusCollecting.replace("{n}", String(h2.min_settled_per_arm))
                    : t.h2StatusExploratory}
              </Badge>
            </div>
            <CardDescription>{t.h2Desc}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <div className="overflow-x-auto">
              <table className="w-full min-w-[44rem] text-left text-sm">
                <thead className="border-b text-xs text-muted-foreground whitespace-nowrap">
                  <tr>
                    <th className="px-3 py-2 font-medium">{t.h2ColMetric}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.h2ColTreatment}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.h2ColShadow}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.h2ColDelta}</th>
                  </tr>
                </thead>
                <tbody className="divide-y">
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowRootTasks}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{h2.treatment.root_tasks} / {h2.treatment.settled_root_tasks} / {h2.treatment.exposed_root_tasks} / {h2.treatment.delivered_root_tasks ?? 0}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{h2.shadow_control.root_tasks} / {h2.shadow_control.settled_root_tasks} / {h2.shadow_control.exposed_root_tasks} / {h2.shadow_control.delivered_root_tasks ?? 0}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowMeanCost}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtUsd(h2.treatment.mean_cost_usd)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtUsd(h2.shadow_control.mean_cost_usd)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSignedUsd(h2.mean_cost_delta_usd, h2.mean_cost_delta_pct)}</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowMedianCost}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtUsd(h2.treatment.median_cost_usd)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtUsd(h2.shadow_control.median_cost_usd)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSignedUsd(h2.median_cost_delta_usd)}</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowP90Cost}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtUsd(h2.treatment.p90_cost_usd)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtUsd(h2.shadow_control.p90_cost_usd)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowCostCoverage}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.cost_coverage_rate)} ({h2.treatment.cost_incomplete_settled_root_tasks ?? 0})</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.cost_coverage_rate)} ({h2.shadow_control.cost_incomplete_settled_root_tasks ?? 0})</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowSettledIdle}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.settled_idle_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.settled_idle_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSignedPp(h2.settled_idle_rate_delta)}</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowBlocked}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.blocked_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.blocked_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowStopped}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.stopped_rate)} ({h2.treatment.stopped_n ?? 0})</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.stopped_rate)} ({h2.shadow_control.stopped_n ?? 0})</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowFailed}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.failed_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.failed_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowRunning}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{h2.treatment.running_n}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{h2.shadow_control.running_n}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowMeanRequests}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtNum(h2.treatment.mean_requests, 1)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtNum(h2.shadow_control.mean_requests, 1)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowMeanInferenceSecs}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSecs(h2.treatment.mean_inference_secs)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSecs(h2.shadow_control.mean_inference_secs)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSignedSecs(h2.mean_inference_secs_delta)}</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowMeanSubthreads}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtNum(h2.treatment.mean_subthreads, 2)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtNum(h2.shadow_control.mean_subthreads, 2)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowWorkerFailure}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.worker_call_failure_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.worker_call_failure_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                  <tr>
                    <td className="px-3 py-2 text-xs">{t.h2RowCacheHit}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.treatment.cache_hit_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(h2.shadow_control.cache_hit_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono text-muted-foreground">—</td>
                  </tr>
                </tbody>
              </table>
            </div>
            <div className="flex flex-col gap-1 text-xs text-muted-foreground">
              {(h2.status === "mixed_cohorts" || h2.mixed_shadow_rates) && (
                <p className="text-destructive">{t.h2NoteMixedCohorts}</p>
              )}
              {!h2.includes_offline_amortization && <p>{t.h2NoteOfflineAmortization}</p>}
              {h2.truncated && (
                <p>
                  {t.h2NoteTruncated
                    .replace("{shown}", String(h2.treatment.root_tasks + h2.shadow_control.root_tasks))
                    .replace("{total}", String(h2.total_eligible_root_tasks_in_window ?? 0))}
                </p>
              )}
              {(h2.legacy_ineligible_root_tasks_in_window ?? 0) > 0 && (
                <p>{t.h2NoteLegacyIneligible.replace("{n}", String(h2.legacy_ineligible_root_tasks_in_window))}</p>
              )}
              {h2.unassigned_root_tasks_in_window > 0 && (
                <p>{t.h2NoteUnassigned.replace("{n}", String(h2.unassigned_root_tasks_in_window))}</p>
              )}
            </div>
          </CardContent>
        </Card>
      )}

      {evolution && (
        <Card>
          <CardHeader>
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle>{t.evolutionTitle}</CardTitle>
              <Badge variant={evolution.auto_train_enabled ? "outline" : "secondary"}>
                {evolution.auto_train_enabled ? t.autoTrainOn : t.autoTrainOff}
              </Badge>
            </div>
            <CardDescription>{t.evolutionDesc}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-5">
            <dl className="grid grid-cols-1 gap-x-6 gap-y-3 sm:grid-cols-3">
              <div><dt className="text-xs text-muted-foreground">{t.metricLearned}</dt><dd className="mt-1 font-mono text-base font-medium tabular-nums">{evolution.learned_rules}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.lastTrainRun}</dt><dd className="mt-1 text-xs font-medium tabular-nums">{evolution.last_run_at ? formattedTime(language, evolution.last_run_at) : t.never}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.lastConsolidate}</dt><dd className="mt-1 text-xs font-medium tabular-nums">{evolution.last_consolidate_at ? formattedTime(language, evolution.last_consolidate_at) : t.never}</dd></div>
            </dl>

            {evolution.last_error && (
              <Alert variant="destructive">
                <AlertDescription className="break-words text-xs">{evolution.last_error}</AlertDescription>
              </Alert>
            )}

            <div className="flex flex-col gap-2">
              <h4 className="text-xs font-medium text-muted-foreground">{t.painPointsHeading}</h4>
              {evolution.uncovered_pain_points.length === 0 ? (
                <p className="text-xs text-muted-foreground">{t.painPointsEmpty}</p>
              ) : (
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[40rem] text-left text-sm">
                    <thead className="border-b text-xs text-muted-foreground whitespace-nowrap">
                      <tr>
                        <th className="px-3 py-2 font-medium">{t.colTool}</th>
                        <th className="px-3 py-2 font-medium">{t.colError}</th>
                        <th className="px-3 py-2 text-right font-medium">{t.colAffectedTapes}</th>
                        <th className="px-3 py-2 text-right font-medium">{t.colUncoveredRepeats}</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y">
                      {evolution.uncovered_pain_points.map((point) => (
                        <tr key={point.cluster_id}>
                          <td className="whitespace-nowrap px-3 py-2 font-mono text-xs">{point.tool} (exit {point.exit_code})</td>
                          <td className="max-w-lg truncate px-3 py-2 font-mono text-xs">{point.normalized_error}</td>
                          <td className="px-3 py-2 text-right font-mono tabular-nums">{point.affected_tapes}</td>
                          <td className="px-3 py-2 text-right font-mono tabular-nums">{point.uncovered_repeats}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>

            <div className="flex flex-col gap-2">
              <h4 className="text-xs font-medium text-muted-foreground">{t.evolutionLogHeading}</h4>
              {evolution.recent_evolution.length === 0 ? (
                <p className="text-xs text-muted-foreground">{t.evolutionEmpty}</p>
              ) : (
                <div className="flex flex-col divide-y rounded-md border">
                  {evolution.recent_evolution.slice(0, 10).map((item, idx) => (
                    <div key={`${item.timestamp}-${item.rule_id}-${idx}`} className="flex flex-wrap items-center gap-2 px-3 py-2 text-xs">
                      <span className="whitespace-nowrap text-muted-foreground tabular-nums">{formattedTime(language, item.timestamp)}</span>
                      {evolutionBadge(item.kind)}
                      <Link to={reflexRuleHref(item.rule_id)} className="font-mono font-medium text-foreground underline-offset-4 hover:underline">
                        {item.rule_id}
                      </Link>
                      <span className="text-muted-foreground">{item.summary}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  )
}
