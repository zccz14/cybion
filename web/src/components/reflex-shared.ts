import type { BayesianSankeyFlow } from "@/components/reflex-sankey"
import type {
  ReflexRuleSummary,
  RuleOrigin,
  RuleStage,
} from "@/components/reflex-arc-card"

export type Language = "en" | "zh"
export type ReflexWindow = "24h" | "7d" | "30d"

export type H2ArmSummary = {
  root_tasks: number
  settled_root_tasks: number
  exposed_root_tasks: number
  delivered_root_tasks?: number
  settled_idle_n: number
  blocked_n: number
  stopped_n?: number
  failed_n: number
  running_n: number
  settled_idle_rate: number | null
  blocked_rate: number | null
  stopped_rate?: number | null
  failed_rate: number | null
  cost_complete_settled_root_tasks?: number
  cost_incomplete_settled_root_tasks?: number
  known_total_cost_usd?: number
  total_cost_usd?: number
  mean_cost_usd: number | null
  median_cost_usd: number | null
  p90_cost_usd: number | null
  cost_coverage_rate: number | null
  mean_requests: number | null
  failed_requests?: number
  compaction_requests?: number
  mean_inference_secs: number | null
  mean_subthreads: number | null
  mean_worker_calls: number | null
  worker_call_failure_rate: number | null
  total_tokens: number
  mean_tokens: number | null
  cache_hit_rate: number | null
  delivered_hints: number
  shadow_withheld_hints: number
  dropped_stale_hints: number
}

export type H2RootTaskAudit = {
  min_settled_per_arm: number
  status: string
  mixed_shadow_rates?: boolean
  total_eligible_root_tasks_in_window?: number
  truncated?: boolean
  treatment: H2ArmSummary
  shadow_control: H2ArmSummary
  mean_cost_delta_usd: number | null
  mean_cost_delta_pct: number | null
  median_cost_delta_usd: number | null
  settled_idle_rate_delta: number | null
  mean_inference_secs_delta: number | null
  unassigned_root_tasks_in_window: number
  legacy_ineligible_root_tasks_in_window?: number
  includes_offline_amortization: boolean
}

export type PainPointSnapshot = {
  cluster_id: string
  tool: string
  exit_code: number
  normalized_error: string
  affected_tapes: number
  uncovered_repeats: number
}

export type EvolutionEvent = {
  timestamp: number
  kind: string
  rule_id: string
  summary: string
}

export type ReflexEvolutionSummary = {
  auto_train_enabled: boolean
  last_run_at: number | null
  last_consolidate_at: number | null
  active_rules: number
  candidate_rules: number
  pruned_rules: number
  learned_rules: number
  uncovered_pain_points: PainPointSnapshot[]
  recent_evolution: EvolutionEvent[]
  last_error?: string | null
}

export type RecentReflexEvent = {
  record_id: number
  thread_id: string
  thread_title: string
  created_at: number
  reflex_id: string
  hint_id: string
  status: string
  based_on_seq: number
  current_seq: number
  apply_prob?: number | null
  shadow_scope?: string | null
}

export type BayesianDecisionEngineStatus = {
  configured_model: string
  fallback_model: string
  last_model_used?: string | null
  norm_configured: boolean
  cooldown_secs: number
  total_decision_calls: number
  total_cost_usd: number
}

export type BayesianRuleAuditRow = {
  rule_id: string
  stage: RuleStage
  origin: RuleOrigin
  apply_prob: number
  prior_apply_prob: number
  p_better: number
  p_derail_t_gt_c: number
  alpha_t: number
  beta_t: number
  alpha_c: number
  beta_c: number
  n_t: number
  n_c: number
  resolved_rate_t: number | null
  resolved_rate_c: number | null
  derail_rate_t: number | null
  derail_rate_c: number | null
  window_delivered_t: number
  window_withheld_c: number
  window_pending_cooldown: number
  window_unobservable: number
  window_resolved: number
  window_stuck: number
  window_derailed: number
  resolved_sum: number
  stuck_sum: number
  derailed_sum: number
  unobservable_n: number
  pruned_reason?: string | null
  sankey: BayesianSankeyFlow
}

export type BayesianAuditSummary = {
  engine: BayesianDecisionEngineStatus
  sankey: BayesianSankeyFlow
  rules: BayesianRuleAuditRow[]
}

export type ReflexAuditResponse = {
  enabled: boolean
  shadow_rate: number
  window: ReflexWindow
  generated_at: number
  pack_id: string
  pack_hash: string
  pack_source: string
  rules: ReflexRuleSummary[]
  audit?: {
    total_delivered: number
    total_shadow_withheld: number
    total_dropped_stale: number
  }
  h2?: H2RootTaskAudit
  recent_events: RecentReflexEvent[]
  evolution?: ReflexEvolutionSummary
  bayesian_audit?: BayesianAuditSummary
}

export type ReflexRuleDetailResponse = {
  enabled: boolean
  shadow_rate: number
  window: ReflexWindow
  generated_at: number
  pack_id: string
  pack_hash: string
  pack_source: string
  engine?: BayesianDecisionEngineStatus
  rule: ReflexRuleSummary
  bayesian_rule?: BayesianRuleAuditRow | null
  recent_events: RecentReflexEvent[]
  evolution_events: EvolutionEvent[]
}

export type EffectivenessKind =
  | "effective_scaling"
  | "observing"
  | "decaying_watch"
  | "pruned_harmful"
  | "pruned_no_lift"

export function classifyRuleEffectiveness(
  rule: {
    stage?: RuleStage
    apply_prob?: number
    p_better?: number
    pruned_reason?: string | null
    bayesian?: { n_t: number; n_c: number } | null
  },
  bayesianRow?: BayesianRuleAuditRow | null,
): EffectivenessKind {
  const stage = bayesianRow?.stage ?? rule.stage ?? "active"
  const prunedReason = (bayesianRow?.pruned_reason ?? rule.pruned_reason ?? "").toLowerCase()
  const pDerail = bayesianRow?.p_derail_t_gt_c ?? 0
  if (stage === "pruned") {
    if (pDerail >= 0.8 || prunedReason.includes("harmful") || prunedReason.includes("derail")) {
      return "pruned_harmful"
    }
    return "pruned_no_lift"
  }

  const applyProb = bayesianRow?.apply_prob ?? rule.apply_prob ?? 0.5
  const pBetter = bayesianRow?.p_better ?? rule.p_better ?? 0.5
  const nTotal =
    (bayesianRow ? bayesianRow.n_t + bayesianRow.n_c : 0) ||
    (rule.bayesian ? rule.bayesian.n_t + rule.bayesian.n_c : 0)

  if (applyProb >= 0.6 || (pBetter >= 0.7 && nTotal >= 2)) {
    return "effective_scaling"
  }
  if (applyProb <= 0.35 || (pBetter <= 0.35 && nTotal >= 2)) {
    return "decaying_watch"
  }
  return "observing"
}

export function fmtPct(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${(value * 100).toFixed(1)}%`
}

export function fmtSignedPp(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  const pp = value * 100
  return `${pp >= 0 ? "+" : ""}${pp.toFixed(1)} pp`
}

export function fmtUsd(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `$${value.toFixed(4)}`
}

export function fmtSignedUsd(value: number | null | undefined, pct?: number | null) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  const sign = value >= 0 ? "+" : "-"
  const base = `${sign}$${Math.abs(value).toFixed(4)}`
  if (pct !== null && pct !== undefined && !Number.isNaN(pct)) {
    return `${base} (${pct >= 0 ? "+" : ""}${(pct * 100).toFixed(1)}%)`
  }
  return base
}

export function fmtNum(value: number | null | undefined, digits = 1) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return value.toFixed(digits)
}

export function fmtDec(value: number | null | undefined, digits = 2) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return value.toFixed(digits)
}

export function fmtSecs(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${value.toFixed(1)}s`
}

export function fmtSignedSecs(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${value >= 0 ? "+" : ""}${value.toFixed(1)}s`
}

export function reflexRuleHref(ruleId: string): string {
  return `/reflex/${encodeURIComponent(ruleId)}`
}
