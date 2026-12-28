import { formattedTime } from "@zccz14/cybion-components/internal"
import { Badge } from "@/components/ui/badge"

export type Language = "en" | "zh"
export type RuleOrigin = "builtin" | "learned"
export type RuleStage = "active" | "candidate" | "pruned"
export type LexicalScope = "event" | "window" | "goal"

export type WeightedTerm = {
  term: string
  weight: number
}

export type ReflexMetricField =
  | "duration_ms"
  | "args_bytes"
  | "subthread_count"
  | "compaction_count"
  | "turn_cost_usd"
  | { preset_count: { preset: string } }

export type ReflexDecisionGate = {
  question: string
  threshold?: number
}

export type ReflexCondition =
  | { type: "event_kind"; kind: string }
  | { type: "tool_name"; tool: string }
  | { type: "exit_code"; code: number }
  | { type: "exit_non_zero" }
  | { type: "args_regex"; pattern: string }
  | { type: "stdout_regex"; pattern: string }
  | { type: "stderr_regex"; pattern: string }
  | { type: "text_regex"; pattern: string }
  | { type: "cwd_regex"; pattern: string }
  | { type: "goal_regex"; pattern: string }
  | { type: "consecutive_failures"; min_count: number; tool?: string | null }
  | { type: "repeated_error_signature"; min_count: number; window_events: number }
  | { type: "target_churn"; min_touches: number; window_events: number }
  | { type: "min_steps"; min_events: number }
  | { type: "lexical_score"; terms: WeightedTerm[]; threshold: number; scope: LexicalScope }
  | { type: "count"; condition: ReflexCondition; min_count: number; within_events: number }
  | {
      type: "sequence"
      steps: ReflexCondition[]
      within_events: number
      unless?: ReflexCondition | null
    }
  | { type: "metric_gte"; field: ReflexMetricField; value: number }
  | { type: "pre_compaction_error_repeat" }
  | { type: "all"; conditions: ReflexCondition[] }
  | { type: "any"; conditions: ReflexCondition[] }
  | { type: "not"; condition: ReflexCondition }

export type CandidateReplaySummary = {
  target_tapes: number
  target_hits: number
  hit_rate: number
  clean_tapes: number
  clean_fp_tapes: number
  false_positive_rate: number
}

export type BayesianRuleSnapshot = {
  alpha_t: number
  beta_t: number
  alpha_c: number
  beta_c: number
  derailed_alpha_t: number
  derailed_beta_t: number
  derailed_alpha_c: number
  derailed_beta_c: number
  n_t: number
  n_c: number
  resolved_sum_t: number
  stuck_sum_t: number
  derailed_sum_t: number
  resolved_sum_c: number
  stuck_sum_c: number
  derailed_sum_c: number
  unobservable_n: number
  pending_cooldown_n: number
}

export type ReflexRuleSummary = {
  id: string
  description: string
  condition?: ReflexCondition
  prompt: string
  max_lag: number
  refractory_events: number
  max_fires_per_session: number
  cancel_if?: ReflexCondition | null
  decision_gate?: ReflexDecisionGate | null
  origin?: RuleOrigin
  stage?: RuleStage
  shadow_rate?: number
  apply_prob?: number
  p_better?: number
  created_at?: number
  updated_at?: number
  source_cluster_id?: string | null
  pruned_reason?: string | null
  offline_replay?: CandidateReplaySummary | null
  bayesian?: BayesianRuleSnapshot | null
}

const arcCopy = {
  en: {
    originBuiltin: "Built-in",
    originLearned: "Learned",
    stageActive: "Active",
    stageCandidate: "Trial",
    stagePruned: "Pruned",
    applyProbTag: "apply {pct}",
    prunedZero: "0% (Pruned)",
    pBetterTag: "P(T > C) {pct}",
    createdAt: "Created {time}",
    updatedAt: "Updated {time}",
    sectionReceptor: "Receptor · Trigger Condition",
    sectionEffector: "Effector · Response Prompt & Guards",
    sectionPosterior: "Origin, Replay Gate & Posterior",
    condAllLabel: "AND",
    condAllHint: "All must match",
    condAnyLabel: "OR",
    condAnyHint: "Any matches",
    condNotLabel: "NOT",
    condNotHint: "Negated",
    condEvent: "Event",
    condTool: "Tool",
    condExit: "Exit",
    condArgsRegex: "Args",
    condStdoutRegex: "Stdout",
    condStderrRegex: "Stderr",
    condTextRegex: "Text",
    condCwdRegex: "Cwd",
    condGoalRegex: "Goal",
    condDetector: "Detector",
    condConsecutiveFailures: "Consecutive failures ≥ {n}",
    condConsecutiveFailuresTool: "Consecutive failures ≥ {n} ({tool})",
    condRepeatedError: "Same error signature ≥ {n} in {w}-step window",
    condTargetChurn: "Same target touched ≥ {n} in {w} steps",
    condMinSteps: "Steps ≥ {n}",
    condLexicalScore: "Lexical score ≥ {threshold} ({scope})",
    condCountLabel: "COUNT",
    condCountHint: "≥ {n} matches within {w} events",
    condSequenceLabel: "SEQUENCE",
    condSequenceHint: "{n} steps in order within {w} events",
    condSequenceStep: "Step {i}",
    condUnlessLabel: "UNLESS",
    condUnlessHint: "Reset if intervened by",
    condMetric: "Metric",
    condMetricDuration: "Duration ≥ {v}",
    condMetricArgsBytes: "Args size ≥ {v}",
    condMetricSubthreads: "Subthreads ≥ {v}",
    condMetricCompactions: "Compactions ≥ {v}",
    condMetricTurnCost: "Turn spend ≥ ${v}",
    condMetricPresetCount: "Preset \"{preset}\" subthreads ≥ {v}",
    condPreCompactionErrorRepeat: "Repeats an error signature already seen before compaction",
    sectionCancelIf: "Auto-Cancel Condition · cancel_if",
    cancelIfHint: "Silently withdraws pending undelivered hints if a later event matches",
    sectionDecisionGate: "Async Decision Gate · Norm jev-1.16",
    decisionGateThreshold: "threshold ≥ {pct}",
    decisionGateHint: "Non-blocking background confirmation (2s timeout) after deterministic trigger",
    condEmptyGroup: "Empty condition group",
    condUnavailable: "Condition AST unavailable",
    rawConditionJson: "View raw condition JSON",
    promptChars: "{n} chars",
    guardLag: "Freshness lag ≤ {n}",
    guardRefractory: "Refractory {n} events",
    guardMaxFires: "Max {n}/thread",
    sourceCluster: "Pain cluster",
    offlineReplay: "Offline replay gate",
    replayTarget: "target hits {hits}/{tapes} ({pct})",
    replayCleanFp: "clean FP {fp}/{tapes} ({pct})",
    prunedLabel: "Pruned reason",
    armTreatment: "Treatment (T)",
    armControl: "Control (C)",
    softCounts: "Resolved {r} · Stuck {s} · Derailed {d}",
    derailBeta: "Derail Beta({a}, {b})",
    unobservableLabel: "Unobservable {n}",
    pendingCooldownLabel: "Pending cooldown {n}",
    scopeEvent: "event",
    scopeWindow: "window",
    scopeGoal: "goal",
  },
  zh: {
    originBuiltin: "内置",
    originLearned: "自动习得",
    stageActive: "正式生效",
    stageCandidate: "试跑中",
    stagePruned: "已淘汰",
    applyProbTag: "应用概率 {pct}",
    prunedZero: "0%（已淘汰）",
    pBetterTag: "P(T > C) {pct}",
    createdAt: "形成于 {time}",
    updatedAt: "更新于 {time}",
    sectionReceptor: "感受器 · 触发条件",
    sectionEffector: "效应器 · 注入提示与护栏",
    sectionPosterior: "形成溯源、门禁与后验解剖",
    condAllLabel: "AND",
    condAllHint: "全部满足",
    condAnyLabel: "OR",
    condAnyHint: "任一满足",
    condNotLabel: "NOT",
    condNotHint: "取反",
    condEvent: "事件",
    condTool: "工具",
    condExit: "退出码",
    condArgsRegex: "参数正则",
    condStdoutRegex: "标准输出",
    condStderrRegex: "标准错误",
    condTextRegex: "文本正则",
    condCwdRegex: "工作目录",
    condGoalRegex: "目标正则",
    condDetector: "状态检测",
    condConsecutiveFailures: "连续失败 ≥ {n} 次",
    condConsecutiveFailuresTool: "连续失败 ≥ {n} 次（{tool}）",
    condRepeatedError: "{w} 步滑窗内相同报错签名 ≥ {n} 次",
    condTargetChurn: "{w} 步内重复操作同一目标 ≥ {n} 次",
    condMinSteps: "步数 ≥ {n}",
    condLexicalScore: "词法评分 ≥ {threshold}（{scope}）",
    condCountLabel: "COUNT",
    condCountHint: "{w} 步滑窗内至少命中 {n} 次",
    condSequenceLabel: "SEQUENCE",
    condSequenceHint: "{w} 步滑窗内按序满足 {n} 步",
    condSequenceStep: "步骤 {i}",
    condUnlessLabel: "UNLESS",
    condUnlessHint: "若其间出现以下事件则打断",
    condMetric: "指标阈值",
    condMetricDuration: "命令耗时 ≥ {v}",
    condMetricArgsBytes: "参数大小 ≥ {v}",
    condMetricSubthreads: "子线程数 ≥ {v}",
    condMetricCompactions: "压缩次数 ≥ {v}",
    condMetricTurnCost: "单轮花费 ≥ ${v}",
    condMetricPresetCount: "预设「{preset}」子线程数 ≥ {v}",
    condPreCompactionErrorRepeat: "复现了上下文压缩前已出现过的报错签名",
    sectionCancelIf: "自动撤销条件 · cancel_if",
    cancelIfHint: "若后续事件匹配，自动静默撤销尚未送达的待发提示",
    sectionDecisionGate: "异步决策门禁 · Norm jev-1.16",
    decisionGateThreshold: "置信阈值 ≥ {pct}",
    decisionGateHint: "确定性条件命中后在后台异步确认（2s 硬超时，绝不阻塞主循环）",
    condEmptyGroup: "空条件组",
    condUnavailable: "暂无结构化触发条件",
    rawConditionJson: "查看原始条件 JSON",
    promptChars: "{n} 字符",
    guardLag: "新鲜度水位 lag ≤ {n}",
    guardRefractory: "不应期 refractory {n} 事件",
    guardMaxFires: "单线程上限 max {n} 次",
    sourceCluster: "痛点聚类",
    offlineReplay: "离线回放门禁",
    replayTarget: "目标命中 {hits}/{tapes} ({pct})",
    replayCleanFp: "干净磁带误报 {fp}/{tapes} ({pct})",
    prunedLabel: "淘汰原因",
    armTreatment: "实验臂 (T)",
    armControl: "对照臂 (C)",
    softCounts: "破局 {r} · 未解决 {s} · 跑偏 {d}",
    derailBeta: "跑偏 Beta({a}, {b})",
    unobservableLabel: "不可观 {n}",
    pendingCooldownLabel: "待冷却 {n}",
    scopeEvent: "当前事件",
    scopeWindow: "滑窗",
    scopeGoal: "任务目标",
  },
} as const

function fmtPct(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${(value * 100).toFixed(1)}%`
}

function fmtDec(value: number | null | undefined, digits = 2) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return value.toFixed(digits)
}

function formatDurationValue(ms: number) {
  if (ms >= 1000) {
    const secs = ms / 1000
    const secStr = Number.isInteger(secs) ? String(secs) : secs.toFixed(1)
    return `${ms.toLocaleString("en-US")} ms (${secStr}s)`
  }
  return `${ms} ms`
}

function formatBytesValue(bytes: number) {
  if (bytes >= 1024) {
    const kib = bytes / 1024
    const kibStr = Number.isInteger(kib) ? String(kib) : kib.toFixed(1)
    return `${bytes.toLocaleString("en-US")} B (${kibStr} KiB)`
  }
  return `${bytes} B`
}

function formatMetricGte(field: ReflexMetricField, value: number, language: Language) {
  const t = arcCopy[language]
  if (typeof field === "string") {
    switch (field) {
      case "duration_ms":
        return t.condMetricDuration.replace("{v}", formatDurationValue(value))
      case "args_bytes":
        return t.condMetricArgsBytes.replace("{v}", formatBytesValue(value))
      case "subthread_count":
        return t.condMetricSubthreads.replace("{v}", String(value))
      case "compaction_count":
        return t.condMetricCompactions.replace("{v}", String(value))
      case "turn_cost_usd":
        return t.condMetricTurnCost.replace("{v}", fmtDec(value, 2))
    }
  }
  return t.condMetricPresetCount
    .replace("{preset}", field.preset_count.preset)
    .replace("{v}", String(value))
}

function PrimitiveChip({
  label,
  code,
  mono = true,
  children,
}: {
  label: string
  code?: string
  mono?: boolean
  children?: React.ReactNode
}) {
  return (
    <div className="flex min-w-0 max-w-full flex-wrap items-baseline gap-1.5 rounded-md border bg-background px-2 py-1 text-xs">
      <span className="shrink-0 font-medium text-muted-foreground">{label}</span>
      {code !== undefined && (
        <code
          className={
            mono
              ? "min-w-0 max-w-full break-all font-mono text-[11px] text-foreground"
              : "min-w-0 max-w-full break-words text-xs text-foreground"
          }
        >
          {code}
        </code>
      )}
      {children}
    </div>
  )
}

export function ReflexConditionTree({
  condition,
  language,
  depth = 0,
}: {
  condition: ReflexCondition
  language: Language
  depth?: number
}) {
  const t = arcCopy[language]

  if (condition.type === "all" || condition.type === "any") {
    const isAll = condition.type === "all"
    const opLabel = isAll ? t.condAllLabel : t.condAnyLabel
    const opHint = isAll ? t.condAllHint : t.condAnyHint
    return (
      <div className={depth > 0 ? "flex min-w-0 flex-col gap-1.5 rounded-md border bg-muted/20 p-2" : "flex min-w-0 flex-col gap-1.5"}>
        <div className="flex items-center gap-1.5 text-[11px]">
          <Badge variant={isAll ? "secondary" : "outline"} className="px-1.5 py-0 font-mono text-[10px]">
            {opLabel}
          </Badge>
          <span className="text-muted-foreground">({opHint})</span>
        </div>
        {condition.conditions.length === 0 ? (
          <span className="pl-3 text-xs text-muted-foreground">{t.condEmptyGroup}</span>
        ) : (
          <div className="flex min-w-0 flex-col gap-1.5 border-l-2 border-border/70 pl-3">
            {condition.conditions.map((child, idx) => (
              <ReflexConditionTree
                key={`${child.type}-${idx}`}
                condition={child}
                language={language}
                depth={depth + 1}
              />
            ))}
          </div>
        )}
      </div>
    )
  }

  if (condition.type === "not") {
    return (
      <div className="flex min-w-0 flex-col gap-1.5 rounded-md border border-dashed bg-muted/20 p-2">
        <div className="flex items-center gap-1.5 text-[11px]">
          <Badge variant="outline" className="px-1.5 py-0 font-mono text-[10px]">
            {t.condNotLabel}
          </Badge>
          <span className="text-muted-foreground">({t.condNotHint})</span>
        </div>
        <div className="min-w-0 border-l-2 border-border/70 pl-3">
          <ReflexConditionTree condition={condition.condition} language={language} depth={depth + 1} />
        </div>
      </div>
    )
  }

  if (condition.type === "count") {
    const hint = t.condCountHint
      .replace("{n}", String(condition.min_count))
      .replace("{w}", String(condition.within_events))
    return (
      <div className="flex min-w-0 flex-col gap-1.5 rounded-md border bg-muted/20 p-2">
        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
          <Badge variant="secondary" className="px-1.5 py-0 font-mono text-[10px]">
            {t.condCountLabel}
          </Badge>
          <span className="text-muted-foreground">{hint}</span>
        </div>
        <div className="min-w-0 border-l-2 border-border/70 pl-3">
          <ReflexConditionTree condition={condition.condition} language={language} depth={depth + 1} />
        </div>
      </div>
    )
  }

  if (condition.type === "sequence") {
    const hint = t.condSequenceHint
      .replace("{n}", String(condition.steps.length))
      .replace("{w}", String(condition.within_events))
    return (
      <div className="flex min-w-0 flex-col gap-2 rounded-md border bg-muted/20 p-2">
        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
          <Badge variant="secondary" className="px-1.5 py-0 font-mono text-[10px]">
            {t.condSequenceLabel}
          </Badge>
          <span className="text-muted-foreground">{hint}</span>
        </div>
        <div className="flex min-w-0 flex-col gap-1.5 border-l-2 border-border/70 pl-3">
          {condition.steps.map((step, idx) => (
            <div key={`step-${step.type}-${idx}`} className="flex min-w-0 flex-col gap-1">
              <span className="font-mono text-[10px] font-medium text-muted-foreground">
                {t.condSequenceStep.replace("{i}", String(idx + 1))}
              </span>
              <ReflexConditionTree condition={step} language={language} depth={depth + 1} />
            </div>
          ))}
        </div>
        {condition.unless && (
          <div className="flex min-w-0 flex-col gap-1.5 rounded-md border border-dashed bg-background/60 p-2">
            <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
              <Badge variant="outline" className="px-1.5 py-0 font-mono text-[10px]">
                {t.condUnlessLabel}
              </Badge>
              <span className="text-muted-foreground">{t.condUnlessHint}</span>
            </div>
            <div className="min-w-0 border-l-2 border-border/70 pl-3">
              <ReflexConditionTree condition={condition.unless} language={language} depth={depth + 1} />
            </div>
          </div>
        )}
      </div>
    )
  }

  switch (condition.type) {
    case "event_kind":
      return <PrimitiveChip label={t.condEvent} code={`event = ${condition.kind}`} />
    case "tool_name":
      return <PrimitiveChip label={t.condTool} code={`tool = ${condition.tool}`} />
    case "exit_code":
      return <PrimitiveChip label={t.condExit} code={`exit_code = ${condition.code}`} />
    case "exit_non_zero":
      return <PrimitiveChip label={t.condExit} code="exit_code ≠ 0" />
    case "args_regex":
      return <PrimitiveChip label={t.condArgsRegex} code={`args ~ /${condition.pattern}/`} />
    case "stdout_regex":
      return <PrimitiveChip label={t.condStdoutRegex} code={`stdout ~ /${condition.pattern}/`} />
    case "stderr_regex":
      return <PrimitiveChip label={t.condStderrRegex} code={`stderr ~ /${condition.pattern}/`} />
    case "text_regex":
      return <PrimitiveChip label={t.condTextRegex} code={`text ~ /${condition.pattern}/`} />
    case "cwd_regex":
      return <PrimitiveChip label={t.condCwdRegex} code={`cwd ~ /${condition.pattern}/`} />
    case "goal_regex":
      return <PrimitiveChip label={t.condGoalRegex} code={`goal ~ /${condition.pattern}/`} />
    case "consecutive_failures": {
      const text = condition.tool
        ? t.condConsecutiveFailuresTool
            .replace("{n}", String(condition.min_count))
            .replace("{tool}", condition.tool)
        : t.condConsecutiveFailures.replace("{n}", String(condition.min_count))
      return <PrimitiveChip label={t.condDetector} code={text} mono={false} />
    }
    case "repeated_error_signature": {
      const text = t.condRepeatedError
        .replace("{n}", String(condition.min_count))
        .replace("{w}", String(condition.window_events))
      return <PrimitiveChip label={t.condDetector} code={text} mono={false} />
    }
    case "target_churn": {
      const text = t.condTargetChurn
        .replace("{n}", String(condition.min_touches))
        .replace("{w}", String(condition.window_events))
      return <PrimitiveChip label={t.condDetector} code={text} mono={false} />
    }
    case "min_steps": {
      const text = t.condMinSteps.replace("{n}", String(condition.min_events))
      return <PrimitiveChip label={t.condDetector} code={text} mono={false} />
    }
    case "lexical_score": {
      const scopeLabel =
        condition.scope === "window"
          ? t.scopeWindow
          : condition.scope === "goal"
            ? t.scopeGoal
            : t.scopeEvent
      const summary = t.condLexicalScore
        .replace("{threshold}", String(condition.threshold))
        .replace("{scope}", scopeLabel)
      return (
        <PrimitiveChip label={t.condDetector} code={summary} mono={false}>
          {condition.terms.length > 0 && (
            <span className="flex min-w-0 flex-wrap gap-1">
              {condition.terms.map((item, idx) => (
                <code
                  key={`${item.term}-${idx}`}
                  className="rounded bg-muted px-1 py-0.5 font-mono text-[10px] text-muted-foreground"
                >
                  {item.term}×{item.weight}
                </code>
              ))}
            </span>
          )}
        </PrimitiveChip>
      )
    }
    case "metric_gte":
      return (
        <PrimitiveChip
          label={t.condMetric}
          code={formatMetricGte(condition.field, condition.value, language)}
          mono={false}
        />
      )
    case "pre_compaction_error_repeat":
      return (
        <PrimitiveChip
          label={t.condDetector}
          code={t.condPreCompactionErrorRepeat}
          mono={false}
        />
      )
  }
}

export function ReflexCancelIfBlock({
  cancelIf,
  language,
}: {
  cancelIf: ReflexCondition
  language: Language
}) {
  const t = arcCopy[language]
  return (
    <div className="flex min-w-0 flex-col gap-2 rounded-md border border-dashed bg-muted/15 p-3">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <span className="text-[11px] font-medium text-muted-foreground">{t.sectionCancelIf}</span>
        <span className="text-[11px] text-muted-foreground">{t.cancelIfHint}</span>
      </div>
      <ReflexConditionTree condition={cancelIf} language={language} />
    </div>
  )
}

export function ReflexDecisionGateBlock({
  gate,
  language,
}: {
  gate: ReflexDecisionGate
  language: Language
}) {
  const t = arcCopy[language]
  const threshold = typeof gate.threshold === "number" ? gate.threshold : 0.65
  return (
    <div className="flex min-w-0 flex-col gap-2 rounded-md border bg-muted/20 p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-[11px] font-medium text-muted-foreground">{t.sectionDecisionGate}</span>
        <Badge variant="outline" className="font-mono text-[10px] font-normal tabular-nums">
          {t.decisionGateThreshold.replace("{pct}", fmtPct(threshold))}
        </Badge>
      </div>
      <p className="rounded-md border bg-background px-2.5 py-2 text-xs leading-relaxed text-foreground">
        {gate.question}
      </p>
      <p className="text-[11px] text-muted-foreground">{t.decisionGateHint}</p>
    </div>
  )
}

export function ReflexArcCard({
  rule,
  language,
}: {
  rule: ReflexRuleSummary
  language: Language
}) {
  const t = arcCopy[language]
  const isPruned = rule.stage === "pruned"
  const promptChars = Array.from(rule.prompt).length

  const stageBadge =
    rule.stage === "candidate" ? (
      <Badge variant="secondary">{t.stageCandidate}</Badge>
    ) : rule.stage === "pruned" ? (
      <Badge variant="outline">{t.stagePruned}</Badge>
    ) : (
      <Badge>{t.stageActive}</Badge>
    )

  const hasTimestamps =
    (typeof rule.created_at === "number" && rule.created_at > 0) ||
    (typeof rule.updated_at === "number" && rule.updated_at > 0)

  const hasOriginOrPosterior =
    Boolean(rule.source_cluster_id) ||
    Boolean(rule.offline_replay) ||
    Boolean(rule.pruned_reason) ||
    Boolean(rule.bayesian)

  return (
    <div className="flex min-w-0 flex-col gap-3.5 rounded-lg border bg-card/50 p-4 text-sm">
      {/* 1. Header identity */}
      <div className="flex flex-col gap-1.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <code className="font-mono text-xs font-semibold text-foreground">{rule.id}</code>
            {stageBadge}
            <Badge variant="outline">
              {rule.origin === "learned" ? t.originLearned : t.originBuiltin}
            </Badge>
            {typeof rule.apply_prob === "number" && (
              <Badge variant={isPruned ? "destructive" : "secondary"} className="font-mono tabular-nums">
                {isPruned
                  ? t.prunedZero
                  : t.applyProbTag.replace("{pct}", fmtPct(rule.apply_prob))}
              </Badge>
            )}
            {typeof rule.p_better === "number" && (
              <Badge variant="outline" className="font-mono tabular-nums">
                {t.pBetterTag.replace("{pct}", fmtPct(rule.p_better))}
              </Badge>
            )}
          </div>
          {hasTimestamps && (
            <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-muted-foreground tabular-nums">
              {typeof rule.created_at === "number" && rule.created_at > 0 && (
                <span>{t.createdAt.replace("{time}", formattedTime(language, rule.created_at))}</span>
              )}
              {typeof rule.updated_at === "number" && rule.updated_at > 0 && (
                <span>· {t.updatedAt.replace("{time}", formattedTime(language, rule.updated_at))}</span>
              )}
            </div>
          )}
        </div>
        {rule.description && (
          <p className="text-xs text-muted-foreground">{rule.description}</p>
        )}
      </div>

      {/* 2. Receptor · Trigger Condition */}
      <div className="flex min-w-0 flex-col gap-2 rounded-md border bg-muted/20 p-3">
        <div className="text-[11px] font-medium text-muted-foreground">{t.sectionReceptor}</div>
        {rule.condition ? (
          <>
            <ReflexConditionTree condition={rule.condition} language={language} />
            <details className="mt-1">
              <summary className="cursor-pointer select-none text-[11px] text-muted-foreground hover:text-foreground">
                {t.rawConditionJson}
              </summary>
              <pre className="mt-2 max-h-64 overflow-auto rounded-md border bg-background p-2.5 font-mono text-[11px] leading-relaxed whitespace-pre-wrap break-all text-foreground">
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

      {/* 3. Effector · Response Prompt & Guards */}
      <div className="flex min-w-0 flex-col gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-[11px] font-medium text-muted-foreground">{t.sectionEffector}</span>
          <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
            {t.promptChars.replace("{n}", String(promptChars))}
          </span>
        </div>
        <div className="rounded-md border bg-muted/35 px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words text-foreground">
          {rule.prompt}
        </div>
        <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
          <Badge variant="outline" className="font-mono font-normal tabular-nums">
            {t.guardLag.replace("{n}", String(rule.max_lag))}
          </Badge>
          <Badge variant="outline" className="font-mono font-normal tabular-nums">
            {t.guardRefractory.replace("{n}", String(rule.refractory_events))}
          </Badge>
          <Badge variant="outline" className="font-mono font-normal tabular-nums">
            {t.guardMaxFires.replace("{n}", String(rule.max_fires_per_session))}
          </Badge>
        </div>
      </div>

      {/* 4. Origin, Replay Gate & Posterior */}
      {hasOriginOrPosterior && (
        <div className="flex min-w-0 flex-col gap-2 border-t pt-3">
          <div className="text-[11px] font-medium text-muted-foreground">{t.sectionPosterior}</div>

          {rule.pruned_reason && (
            <div className="rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-1.5 text-xs text-destructive">
              <span className="font-medium">{t.prunedLabel}: </span>
              <span className="break-words">{rule.pruned_reason}</span>
            </div>
          )}

          {(rule.source_cluster_id || rule.offline_replay) && (
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-md border bg-muted/20 px-2.5 py-1.5 text-xs">
              {rule.source_cluster_id && (
                <span className="inline-flex items-center gap-1">
                  <span className="text-muted-foreground">{t.sourceCluster}:</span>
                  <code className="font-mono text-[11px]">{rule.source_cluster_id}</code>
                </span>
              )}
              {rule.offline_replay && (
                <span className="inline-flex flex-wrap items-center gap-1.5 font-mono text-[11px] tabular-nums">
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
          )}

          {rule.bayesian && (
            <div className="flex flex-col gap-2">
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <div className="flex flex-col gap-0.5 rounded-md border bg-muted/15 px-2.5 py-2 font-mono text-[11px] tabular-nums">
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-sans font-medium text-foreground">{t.armTreatment}</span>
                    <span>
                      T: Beta({fmtDec(rule.bayesian.alpha_t, 2)}, {fmtDec(rule.bayesian.beta_t, 2)}) · n={rule.bayesian.n_t}
                    </span>
                  </div>
                  <div className="text-muted-foreground">
                    {t.softCounts
                      .replace("{r}", fmtDec(rule.bayesian.resolved_sum_t, 2))
                      .replace("{s}", fmtDec(rule.bayesian.stuck_sum_t, 2))
                      .replace("{d}", fmtDec(rule.bayesian.derailed_sum_t, 2))}
                  </div>
                  <div className="text-muted-foreground">
                    {t.derailBeta
                      .replace("{a}", fmtDec(rule.bayesian.derailed_alpha_t, 2))
                      .replace("{b}", fmtDec(rule.bayesian.derailed_beta_t, 2))}
                  </div>
                </div>
                <div className="flex flex-col gap-0.5 rounded-md border bg-muted/15 px-2.5 py-2 font-mono text-[11px] tabular-nums">
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-sans font-medium text-foreground">{t.armControl}</span>
                    <span>
                      C: Beta({fmtDec(rule.bayesian.alpha_c, 2)}, {fmtDec(rule.bayesian.beta_c, 2)}) · n={rule.bayesian.n_c}
                    </span>
                  </div>
                  <div className="text-muted-foreground">
                    {t.softCounts
                      .replace("{r}", fmtDec(rule.bayesian.resolved_sum_c, 2))
                      .replace("{s}", fmtDec(rule.bayesian.stuck_sum_c, 2))
                      .replace("{d}", fmtDec(rule.bayesian.derailed_sum_c, 2))}
                  </div>
                  <div className="text-muted-foreground">
                    {t.derailBeta
                      .replace("{a}", fmtDec(rule.bayesian.derailed_alpha_c, 2))
                      .replace("{b}", fmtDec(rule.bayesian.derailed_beta_c, 2))}
                  </div>
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11px] text-muted-foreground tabular-nums">
                <span>{t.unobservableLabel.replace("{n}", String(rule.bayesian.unobservable_n))}</span>
                <span>·</span>
                <span>⏳ {t.pendingCooldownLabel.replace("{n}", String(rule.bayesian.pending_cooldown_n))}</span>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  )
}
