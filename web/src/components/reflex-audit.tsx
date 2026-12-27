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
import { ReflexSankey, type BayesianSankeyFlow } from "@/components/reflex-sankey"

type Language = "en" | "zh"
type ReflexWindow = "24h" | "7d" | "30d"

type ReceiptCounts = {
  break_out: number
  ignored: number
  backfire: number
  inconclusive: number
  delayed_relapse?: number
  truncated?: number
}

type RuleVerdict = "keep_proven" | "prune_no_lift" | "prune_harmful" | "collecting"
type RuleOrigin = "builtin" | "learned"
type RuleStage = "active" | "candidate" | "pruned"

type RuleAudit = {
  rule_id: string
  delivered_n: number
  shadow_n: number
  dropped_stale_n: number
  valid_treatment_n?: number
  valid_shadow_n?: number
  truncated_n?: number
  treatment_repeat_rate: number | null
  shadow_repeat_rate: number | null
  treatment_short_repeat_rate?: number | null
  shadow_short_repeat_rate?: number | null
  delayed_relapse_rate?: number | null
  causal_lift: number | null
  z_score: number | null
  fisher_p_value?: number | null
  estimated_prevented_repeats: number
  receipts: ReceiptCounts
  verdict: RuleVerdict
}

type AuditReport = {
  pack_id: string
  pack_hash: string
  tapes_analyzed: number
  duplicate_tapes_skipped?: number
  mismatched_pack_tapes_skipped?: number
  unknown_rule_feedback_skipped?: number
  invalid_feedback_skipped?: number
  total_delivered: number
  total_shadow_withheld: number
  total_dropped_stale: number
  valid_treatment_n?: number
  valid_shadow_n?: number
  truncated_n?: number
  treatment_repeat_rate: number | null
  shadow_repeat_rate: number | null
  treatment_short_repeat_rate?: number | null
  shadow_short_repeat_rate?: number | null
  delayed_relapse_rate?: number | null
  repeat_rate_reduction: number | null
  stratified_repeat_reduction?: number | null
  estimated_prevented_repeats: number
  receipts: ReceiptCounts
  rules: RuleAudit[]
}

type RuleClusterCounts = {
  distinct_treatment_roots: number
  distinct_shadow_roots: number
  candidate_within_treatment_shadow_n?: number
}

type H2ArmSummary = {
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

type H2RootTaskAudit = {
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

type CandidateReplaySummary = {
  target_tapes: number
  target_hits: number
  hit_rate: number
  clean_tapes: number
  clean_fp_tapes: number
  false_positive_rate: number
}

type ReflexRuleSummary = {
  id: string
  description: string
  prompt: string
  max_lag: number
  refractory_events: number
  max_fires_per_session: number
  origin?: RuleOrigin
  stage?: RuleStage
  shadow_rate?: number
  apply_prob?: number
  p_better?: number
  pruned_reason?: string | null
  offline_replay?: CandidateReplaySummary | null
}

type PainPointSnapshot = {
  cluster_id: string
  tool: string
  exit_code: number
  normalized_error: string
  affected_tapes: number
  uncovered_repeats: number
}

type EvolutionEvent = {
  timestamp: number
  kind: string
  rule_id: string
  summary: string
}

type ReflexEvolutionSummary = {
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
  apply_prob?: number | null
  shadow_scope?: string | null
}

type BayesianDecisionEngineStatus = {
  configured_model: string
  fallback_model: string
  last_model_used?: string | null
  norm_configured: boolean
  cooldown_secs: number
  total_decision_calls: number
  total_cost_usd: number
}

type BayesianRuleAuditRow = {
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

type BayesianAuditSummary = {
  engine: BayesianDecisionEngineStatus
  sankey: BayesianSankeyFlow
  rules: BayesianRuleAuditRow[]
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
  rule_clusters?: Record<string, RuleClusterCounts>
  h2?: H2RootTaskAudit
  recent_events: RecentReflexEvent[]
  evolution?: ReflexEvolutionSummary
  bayesian_audit?: BayesianAuditSummary
}

const copy = {
  en: {
    window: "Window",
    w24h: "Last 24 hours",
    w7d: "Last 7 days",
    w30d: "Last 30 days",
    refresh: "Refresh",
    loading: "Loading Reflex experiment audit…",
    loadError: "Could not read Reflex audit",
    retry: "Retry",
    active: "Active",
    disabled: "Paused",
    autoTrainOn: "Auto-learning on",
    autoTrainOff: "Auto-learning paused",
    packSourceBuiltin: "Built-in",
    packSourceEvolved: "Self-evolved",
    packSourceCustom: "Custom",
    shadowRate: "Shadow RCT",
    delivered: "Delivered",
    shadow: "Shadow withheld",
    stale: "Dropped stale",
    tapes: "Threads audited",
    stratifiedReduction: "Stratified repeat reduction",
    noSharedRule: "No shared rule",
    crudeRef: "Crude: {value}",
    prevented: "Net prevented repeats",
    delayedRelapseRate: "Delayed relapse rate",
    truncatedCount: "Window truncated",
    filterAuditNote: "Filtered during audit:",
    filterDuplicateTapes: "{n} duplicate tapes",
    filterMismatchedPack: "{n} mismatched pack tapes",
    filterUnknownRule: "{n} unknown-rule feedback",
    filterInvalidFeedback: "{n} invalid feedback",
    h2Title: "H2 Root-Task End-to-End ITT Comparison",
    h2Desc: "Retained root-task ITT comparison (pre-trigger root assignment, including subthreads and unexposed root tasks). Compares hint injection vs. shadow withhold with sidecar active on both arms.",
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
    receiptsTitle: "Honest 6-way receipts",
    receiptsDesc: "Every delivered exposure is classified across both the immediate window and session tail without crediting truncated or relapsing runs.",
    breakOut: "Break out",
    ignored: "Ignored",
    backfire: "Backfire",
    delayedRelapse: "Delayed relapse",
    truncated: "Window truncated",
    inconclusive: "Inconclusive",
    evolutionTitle: "Autonomous learning & evolution",
    evolutionDesc: "Background conditioning mines uncovered repeating failures, gates synthesized candidates via offline replay, hot-reloads trials targeting 50% shadow (effective rate bounded by max(root_shadow, target)), and promotes or prunes rules automatically.",
    metricActiveRules: "Active rules",
    metricCandidates: "In trial (target 50% shadow)",
    metricLearned: "Auto-learned",
    metricPruned: "Auto-pruned",
    lastTrainRun: "Last patrol",
    lastConsolidate: "Last consolidation",
    never: "Pending",
    painPointsHeading: "Uncovered repeating pain points",
    colTool: "Tool",
    colError: "Normalized error",
    colAffectedTapes: "Threads",
    colUncoveredRepeats: "Uncovered repeats",
    evolutionLogHeading: "Recent evolution decisions",
    evolutionEmpty: "No automatic promotions, prunings, or newly synthesized rules yet. The trainer runs silently in the background.",
    evLearned: "Trial admitted",
    evPromoted: "Promoted",
    evPrunedNoLift: "Pruned (no lift)",
    evPrunedHarmful: "Pruned (harmful)",
    evRejected: "Gate rejected",
    rulesTableTitle: "Rule exploratory comparison",
    rulesTableDesc: "Exploratory local signal (use root-task H2 ITT as the product-level criterion). Exact Fisher test requires sufficient valid non-truncated samples per arm.",
    colRule: "Rule",
    colDelivered: "Delivered",
    colShadow: "Shadow",
    colValidSamples: "Valid (T / S)",
    colDistinctRoots: "Distinct roots (T / S)",
    colTreatRepeat: "Treat repeat",
    colShadowRepeat: "Shadow repeat",
    colDelayedRelapse: "Delayed relapse",
    colLift: "Exploratory lift",
    colFisherP: "p (benefit)",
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
    activeRulesTitle: "Rule pack lifecycle",
    activeRulesDesc: "Zero-LLM incremental rules running off-path per user with automatic hot-reload.",
    originBuiltin: "Built-in",
    originLearned: "Learned",
    stageActive: "Active",
    stageCandidate: "Trial",
    stagePruned: "Pruned",
    verdictKeep: "KEEP (EXPLORATORY)",
    verdictPruneNoLift: "PRUNE NO LIFT",
    verdictPruneHarmful: "PRUNE HARMFUL",
    verdictCollecting: "COLLECTING",
    statusDelivered: "delivered",
    statusShadow: "shadow_withheld",
    statusStale: "dropped_stale",
    generated: "Updated {time}",
    engineBadge: "Eval engine: {model}",
    engineNoNorm: "Norm key not configured",
    engineCost: "{calls} evals · {cost}",
    cooldownPill: "{hours}h cooldown",
    sankeyTitle: "Bayesian Evaluation Flow (Sankey)",
    sankeyDesc: "End-to-end exposure flow: triggers → dispatch (T / C / stale) → 24h cooldown & blinded decision model (3+1 outcomes) → two-arm Bayesian posterior updates.",
    sankeyFilterLabel: "Rule scope",
    sankeyAllRules: "All rules",
    bayesTableTitle: "Bayesian Two-Arm Adaptive Rules",
    bayesTableDesc: "Each rule starts at 50% symmetric prior Beta(2,2) vs Beta(2,2), adapts continuously in [5%, 95%] from blinded post-24h evaluations with heavy derailment penalty (2.5x), and auto-prunes harmful or no-lift rules.",
    colApplyProb: "Apply prob (50% → now)",
    colPBetter: "P(T > C)",
    colArmsResolved: "Resolved (T / C)",
    colArmsDerailed: "Derailed (T / C)",
    colOutcomes31: "3+1 & cooldown (R / S / D / U / ⏳)",
    colIndependentRoots: "Eval roots (T / C)",
    prunedZero: "0% (Pruned)",
    applyProbTag: "apply {pct}",
  },
  zh: {
    window: "时间窗口",
    w24h: "最近 24 小时",
    w7d: "最近 7 天",
    w30d: "最近 30 天",
    refresh: "刷新",
    loading: "正在读取条件反射实验审计…",
    loadError: "读取条件反射审计失败",
    retry: "重试",
    active: "运行中",
    disabled: "已关闭",
    autoTrainOn: "自动学习运行中",
    autoTrainOff: "自动学习已暂停",
    packSourceBuiltin: "内置规则包",
    packSourceEvolved: "自演化规则包",
    packSourceCustom: "自定义规则包",
    shadowRate: "阴影对照比例",
    delivered: "实际送达",
    shadow: "阴影对照憋住",
    stale: "过时丢弃",
    tapes: "审计线程数",
    stratifiedReduction: "分层复犯率下降",
    noSharedRule: "无共同可比较规则",
    crudeRef: "粗汇总：{value}",
    prevented: "估计净止损复犯",
    delayedRelapseRate: "延迟复发率",
    truncatedCount: "窗口截断数",
    filterAuditNote: "审计过滤项：",
    filterDuplicateTapes: "去重跳过 {n} 条磁带",
    filterMismatchedPack: "规则包不匹配跳过 {n} 条",
    filterUnknownRule: "未知规则反馈 {n} 条",
    filterInvalidFeedback: "无效反馈 {n} 条",
    h2Title: "H2 根任务级端到端 ITT 对比",
    h2Desc: "保留根任务 ITT 观察对比（触发前根线程预分配，含整棵子线程树与未触发根任务）。衡量均运行 sidecar 时提示注入 vs 留空的边际差异。",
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
    receiptsTitle: "诚实六分类收据",
    receiptsDesc: "同时核对短期窗口与会话尾部，不把窗口截断或延迟复发错算作有效破局。",
    breakOut: "成功破局",
    ignored: "无视继续",
    backfire: "反效果",
    delayedRelapse: "延迟复发",
    truncated: "窗口截断",
    inconclusive: "样本不足",
    evolutionTitle: "自动学习与演化闭环",
    evolutionDesc: "后台自动挖掘未覆盖复犯痛点、合成最小候选规则并经历史磁带离线回放门禁防误报，通过后以目标 50% 阴影留空热加载试跑（实际留空率受 max(root_shadow, target) 约束），样本达标后自动晋升或淘汰，无需人工运维。",
    metricActiveRules: "正式生效规则",
    metricCandidates: "试跑中（目标 50% 留空）",
    metricLearned: "自动习得规则",
    metricPruned: "已自动淘汰",
    lastTrainRun: "上次巡检",
    lastConsolidate: "上次巩固",
    never: "等待首轮巡检",
    painPointsHeading: "当前挖掘到的未覆盖复犯痛点",
    colTool: "工具",
    colError: "归一化报错",
    colAffectedTapes: "涉及线程",
    colUncoveredRepeats: "未覆盖复犯",
    evolutionLogHeading: "最近自动演化记录",
    evolutionEmpty: "尚无自动晋升、自动淘汰或新学规则记录。后台学习器正静默巡检中。",
    evLearned: "新学入试跑",
    evPromoted: "自动晋升",
    evPrunedNoLift: "无增益自动淘汰",
    evPrunedHarmful: "有害自动淘汰",
    evRejected: "离线门禁拦截",
    rulesTableTitle: "规则探索性对照表（Treatment vs. Shadow）",
    rulesTableDesc: "探索性局部信号（以根任务级 H2 ITT 为产品级判据）。每条规则使用精确 Fisher 检验对比有效非截断样本。",
    colRule: "规则",
    colDelivered: "送达",
    colShadow: "对照",
    colValidSamples: "有效样本 (T/S)",
    colDistinctRoots: "独立根任务 (T/S)",
    colTreatRepeat: "送达复犯率",
    colShadowRepeat: "对照复犯率",
    colDelayedRelapse: "延迟复发率",
    colLift: "探索性净差",
    colFisherP: "p (改善单侧)",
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
    activeRulesTitle: "规则包生命周期",
    activeRulesDesc: "零 LLM、非阻塞并行运行在每条 Thread 上的用户级规则包，自动学习更新后立即热重载。",
    originBuiltin: "内置",
    originLearned: "自动习得",
    stageActive: "正式生效",
    stageCandidate: "试跑中",
    stagePruned: "已淘汰",
    verdictKeep: "探索性通过",
    verdictPruneNoLift: "无增益淘汰",
    verdictPruneHarmful: "有害淘汰",
    verdictCollecting: "收集中",
    statusDelivered: "已送达",
    statusShadow: "阴影对照",
    statusStale: "过时丢弃",
    generated: "读取于 {time}",
    engineBadge: "评估引擎：{model}",
    engineNoNorm: "未配置 Norm 密钥",
    engineCost: "{calls} 次盲评 · {cost}",
    cooldownPill: "{hours}h 冷却",
    sankeyTitle: "贝叶斯自适应评估流向（桑基图）",
    sankeyDesc: "全链路样本流向：规则触发 → 投递分流（送达 T / 留空 C / 过时丢弃）→ 24h 冷却匿名盲评（3+1 分类）→ 双臂贝叶斯后验更新。",
    sankeyFilterLabel: "筛选规则",
    sankeyAllRules: "全部规则",
    bayesTableTitle: "双臂贝叶斯自适应规则明细",
    bayesTableDesc: "每条规则以 50% 对称先验 Beta(2,2) 起步，基于 24h 冷却后的匿名盲评结果在 [5%, 95%] 连续自适应调整应用概率，对跑偏恶化施加 2.5 倍重罚并自动淘汰无效/有害规则。",
    colApplyProb: "应用概率（50% → 当前）",
    colPBetter: "后验胜率 P(T > C)",
    colArmsResolved: "双臂破局率 (T / C)",
    colArmsDerailed: "双臂跑偏率 (T / C)",
    colOutcomes31: "3+1 与冷却 (破/卡/偏/不可观/⏳)",
    colIndependentRoots: "已评根任务 (T / C)",
    prunedZero: "0%（已淘汰）",
    applyProbTag: "应用概率 {pct}",
  },
} as const

type Props = {
  language: Language
  sessionId: string | null | undefined
  request: <T>(path: string, init?: RequestInit) => Promise<T>
}

function fmtPct(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${(value * 100).toFixed(1)}%`
}

function fmtSignedPp(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  const pp = value * 100
  return `${pp >= 0 ? "+" : ""}${pp.toFixed(1)} pp`
}

function fmtSignedNum(value: number, digits = 1) {
  if (Number.isNaN(value)) return "—"
  return `${value >= 0 ? "+" : ""}${value.toFixed(digits)}`
}

function fmtUsd(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `$${value.toFixed(4)}`
}

function fmtSignedUsd(value: number | null | undefined, pct?: number | null) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  const sign = value >= 0 ? "+" : "-"
  const base = `${sign}$${Math.abs(value).toFixed(4)}`
  if (pct !== null && pct !== undefined && !Number.isNaN(pct)) {
    return `${base} (${pct >= 0 ? "+" : ""}${(pct * 100).toFixed(1)}%)`
  }
  return base
}

function fmtNum(value: number | null | undefined, digits = 1) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return value.toFixed(digits)
}

function fmtSecs(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${value.toFixed(1)}s`
}

function fmtSignedSecs(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return `${value >= 0 ? "+" : ""}${value.toFixed(1)}s`
}

function fmtPValue(value: number | null | undefined) {
  if (value === null || value === undefined || Number.isNaN(value)) return "—"
  return value < 0.001 ? "<0.001" : value.toFixed(3)
}

export function ReflexAudit({ language, sessionId, request }: Props) {
  const t = copy[language]
  const [window, setWindow] = useState<ReflexWindow>("30d")
  const [sankeyRuleId, setSankeyRuleId] = useState<string>("__all__")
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
  const h2 = data.h2
  const evolution = data.evolution
  const bayesian = data.bayesian_audit
  const selectedSankeyRow = bayesian?.rules.find((r) => r.rule_id === sankeyRuleId)
  const activeSankeyFlow = selectedSankeyRow ? selectedSankeyRow.sankey : bayesian?.sankey
  const filterItems: string[] = []
  if ((audit.duplicate_tapes_skipped ?? 0) > 0) {
    filterItems.push(t.filterDuplicateTapes.replace("{n}", String(audit.duplicate_tapes_skipped)))
  }
  if ((audit.mismatched_pack_tapes_skipped ?? 0) > 0) {
    filterItems.push(t.filterMismatchedPack.replace("{n}", String(audit.mismatched_pack_tapes_skipped)))
  }
  if ((audit.unknown_rule_feedback_skipped ?? 0) > 0) {
    filterItems.push(t.filterUnknownRule.replace("{n}", String(audit.unknown_rule_feedback_skipped)))
  }
  if ((audit.invalid_feedback_skipped ?? 0) > 0) {
    filterItems.push(t.filterInvalidFeedback.replace("{n}", String(audit.invalid_feedback_skipped)))
  }
  const ruleClusters = data.rule_clusters ?? {}

  const packSourceLabel =
    data.pack_source === "evolved"
      ? t.packSourceEvolved
      : data.pack_source === "custom"
        ? t.packSourceCustom
        : t.packSourceBuiltin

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

  const stageBadge = (stage: RuleStage | undefined) => {
    if (stage === "candidate") return <Badge variant="secondary">{t.stageCandidate}</Badge>
    if (stage === "pruned") return <Badge variant="outline">{t.stagePruned}</Badge>
    return <Badge>{t.stageActive}</Badge>
  }

  const evolutionBadge = (kind: string) => {
    if (kind === "promoted_active") return <Badge>{t.evPromoted}</Badge>
    if (kind === "learned_candidate") return <Badge variant="secondary">{t.evLearned}</Badge>
    if (kind === "pruned_harmful") return <Badge variant="destructive">{t.evPrunedHarmful}</Badge>
    if (kind === "pruned_no_lift") return <Badge variant="secondary">{t.evPrunedNoLift}</Badge>
    return <Badge variant="outline">{t.evRejected}</Badge>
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
          {evolution && (
            <Badge variant={evolution.auto_train_enabled ? "outline" : "secondary"}>
              {evolution.auto_train_enabled ? t.autoTrainOn : t.autoTrainOff}
            </Badge>
          )}
          <Badge variant="outline">{data.pack_id} · {packSourceLabel}</Badge>
          <Badge variant="outline">{t.shadowRate}: {Math.round(data.shadow_rate * 100)}%</Badge>
          {bayesian && (
            <>
              <Badge variant={bayesian.engine.norm_configured ? "outline" : "secondary"}>
                {bayesian.engine.norm_configured
                  ? t.engineBadge.replace(
                      "{model}",
                      bayesian.engine.last_model_used || bayesian.engine.configured_model,
                    )
                  : t.engineNoNorm}
              </Badge>
              <Badge variant="outline">
                {t.cooldownPill.replace("{hours}", String(Math.round(bayesian.engine.cooldown_secs / 3600)))}
              </Badge>
              <Badge variant="outline" className="font-mono tabular-nums">
                {t.engineCost
                  .replace("{calls}", String(bayesian.engine.total_decision_calls))
                  .replace("{cost}", fmtUsd(bayesian.engine.total_cost_usd))}
              </Badge>
            </>
          )}
          <span className="ml-auto text-xs text-muted-foreground tabular-nums">
            {t.generated.replace("{time}", formattedTime(language, data.generated_at))}
          </span>
        </CardContent>
      </Card>

      <Card>
        <CardContent className="flex flex-col gap-4 pt-6">
          <dl className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-4 lg:grid-cols-8">
            <div><dt className="text-xs text-muted-foreground">{t.tapes}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.tapes_analyzed}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.delivered}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.total_delivered}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.shadow}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.total_shadow_withheld}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.stale}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.total_dropped_stale}</dd></div>
            <div>
              <dt className="text-xs text-muted-foreground">{t.stratifiedReduction}</dt>
              <dd className="mt-1 font-mono text-lg font-medium tabular-nums">{fmtSignedPp(audit.stratified_repeat_reduction)}</dd>
              <p className="text-[11px] text-muted-foreground tabular-nums">
                {audit.stratified_repeat_reduction === null || audit.stratified_repeat_reduction === undefined
                  ? `${t.noSharedRule} · ${t.crudeRef.replace("{value}", fmtSignedPp(audit.repeat_rate_reduction))}`
                  : t.crudeRef.replace("{value}", fmtSignedPp(audit.repeat_rate_reduction))}
              </p>
            </div>
            <div><dt className="text-xs text-muted-foreground">{t.prevented}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{fmtSignedNum(audit.estimated_prevented_repeats, 1)}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.delayedRelapseRate}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{fmtPct(audit.delayed_relapse_rate)}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.truncatedCount}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.truncated_n ?? audit.receipts.truncated ?? 0}</dd></div>
          </dl>
          {filterItems.length > 0 && (
            <p className="border-t pt-3 text-xs text-muted-foreground tabular-nums">
              {t.filterAuditNote} {filterItems.join(" · ")}
            </p>
          )}
        </CardContent>
      </Card>

      {bayesian && activeSankeyFlow && (
        <Card>
          <CardHeader>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <CardTitle>{t.sankeyTitle}</CardTitle>
                <CardDescription className="mt-1">{t.sankeyDesc}</CardDescription>
              </div>
              {bayesian.rules.length > 0 && (
                <Select value={selectedSankeyRow ? sankeyRuleId : "__all__"} onValueChange={setSankeyRuleId}>
                  <SelectTrigger aria-label={t.sankeyFilterLabel} size="sm">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="__all__">{t.sankeyAllRules}</SelectItem>
                    {bayesian.rules.map((r) => (
                      <SelectItem key={r.rule_id} value={r.rule_id}>
                        {r.rule_id}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
            </div>
          </CardHeader>
          <CardContent>
            <ReflexSankey language={language} flow={activeSankeyFlow} />
          </CardContent>
        </Card>
      )}

      {bayesian && bayesian.rules.length > 0 && (
        <Card>
          <CardHeader>
            <CardTitle>{t.bayesTableTitle}</CardTitle>
            <CardDescription>{t.bayesTableDesc}</CardDescription>
          </CardHeader>
          <CardContent>
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead className="border-b text-xs text-muted-foreground">
                  <tr>
                    <th className="px-3 py-2 font-medium">{t.colRule}</th>
                    <th className="px-3 py-2 font-medium">{t.colApplyProb}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colPBetter}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colIndependentRoots}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colArmsResolved}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colArmsDerailed}</th>
                    <th className="px-3 py-2 text-right font-medium">{t.colOutcomes31}</th>
                  </tr>
                </thead>
                <tbody className="divide-y">
                  {bayesian.rules.map((row) => {
                    const pct = Math.round(row.apply_prob * 1000) / 10
                    const priorPct = Math.round(row.prior_apply_prob * 100)
                    const isPruned = row.stage === "pruned"
                    const barWidth = Math.max(0, Math.min(100, row.apply_prob * 100))
                    return (
                      <tr key={row.rule_id}>
                        <td className="px-3 py-2">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <code className="font-mono text-xs">{row.rule_id}</code>
                            {stageBadge(row.stage)}
                          </div>
                        </td>
                        <td className="px-3 py-2">
                          <div className="flex min-w-[8rem] flex-col gap-1">
                            <div className="flex items-center justify-between gap-2 font-mono text-xs tabular-nums">
                              {isPruned ? (
                                <span className="text-destructive">{t.prunedZero}</span>
                              ) : (
                                <span>{priorPct}% → {pct.toFixed(1)}%</span>
                              )}
                            </div>
                            <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                              <div
                                className={
                                  isPruned
                                    ? "h-full bg-destructive"
                                    : row.apply_prob >= 0.65
                                      ? "h-full bg-emerald-500"
                                      : row.apply_prob <= 0.35
                                        ? "h-full bg-amber-500"
                                        : "h-full bg-foreground/70"
                                }
                                style={{ width: `${barWidth}%` }}
                              />
                            </div>
                          </div>
                        </td>
                        <td className="px-3 py-2 text-right font-mono text-xs tabular-nums">
                          {fmtPct(row.p_better)}
                        </td>
                        <td className="px-3 py-2 text-right font-mono text-xs tabular-nums">
                          {row.n_t} / {row.n_c}
                        </td>
                        <td className="px-3 py-2 text-right font-mono text-xs tabular-nums">
                          {fmtPct(row.resolved_rate_t)} / {fmtPct(row.resolved_rate_c)}
                        </td>
                        <td className="px-3 py-2 text-right font-mono text-xs tabular-nums">
                          {fmtPct(row.derail_rate_t)} / {fmtPct(row.derail_rate_c)}
                        </td>
                        <td className="whitespace-nowrap px-3 py-2 text-right font-mono text-xs tabular-nums">
                          {row.window_resolved} / {row.window_stuck} / {row.window_derailed} / {row.window_unobservable} / {row.window_pending_cooldown}
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
          </CardContent>
        </Card>
      )}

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
                <thead className="border-b text-xs text-muted-foreground">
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
            <CardTitle>{t.evolutionTitle}</CardTitle>
            <CardDescription>{t.evolutionDesc}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-5">
            <dl className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3 lg:grid-cols-6">
              <div><dt className="text-xs text-muted-foreground">{t.metricActiveRules}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{evolution.active_rules}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.metricCandidates}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{evolution.candidate_rules}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.metricLearned}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{evolution.learned_rules}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.metricPruned}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{evolution.pruned_rules}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.lastTrainRun}</dt><dd className="mt-1 text-xs font-medium tabular-nums">{evolution.last_run_at ? formattedTime(language, evolution.last_run_at) : t.never}</dd></div>
              <div><dt className="text-xs text-muted-foreground">{t.lastConsolidate}</dt><dd className="mt-1 text-xs font-medium tabular-nums">{evolution.last_consolidate_at ? formattedTime(language, evolution.last_consolidate_at) : t.never}</dd></div>
            </dl>

            {evolution.uncovered_pain_points.length > 0 && (
              <div className="flex flex-col gap-2">
                <h4 className="text-xs font-medium text-muted-foreground">{t.painPointsHeading}</h4>
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[40rem] text-left text-sm">
                    <thead className="border-b text-xs text-muted-foreground">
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
              </div>
            )}

            <div className="flex flex-col gap-2">
              <h4 className="text-xs font-medium text-muted-foreground">{t.evolutionLogHeading}</h4>
              {evolution.recent_evolution.length === 0 ? (
                <p className="text-xs text-muted-foreground">{t.evolutionEmpty}</p>
              ) : (
                <div className="flex flex-col divide-y rounded-md border">
                  {evolution.recent_evolution.slice(0, 8).map((item, idx) => (
                    <div key={`${item.timestamp}-${item.rule_id}-${idx}`} className="flex flex-wrap items-center gap-2 px-3 py-2 text-xs">
                      <span className="whitespace-nowrap text-muted-foreground tabular-nums">{formattedTime(language, item.timestamp)}</span>
                      {evolutionBadge(item.kind)}
                      <code className="font-mono font-medium">{item.rule_id}</code>
                      <span className="text-muted-foreground">{item.summary}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </CardContent>
        </Card>
      )}

      <Card>
        <CardHeader>
          <CardTitle>{t.receiptsTitle}</CardTitle>
          <CardDescription>{t.receiptsDesc}</CardDescription>
        </CardHeader>
        <CardContent>
          <dl className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-6">
            <div><dt className="text-xs text-muted-foreground">{t.breakOut}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.break_out}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.ignored}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.ignored}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.backfire}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.backfire}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.delayedRelapse}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.delayed_relapse ?? 0}</dd></div>
            <div><dt className="text-xs text-muted-foreground">{t.truncated}</dt><dd className="mt-1 font-mono text-lg font-medium tabular-nums">{audit.receipts.truncated ?? 0}</dd></div>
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
            <table className="w-full min-w-[60rem] text-left text-sm">
              <thead className="border-b text-xs text-muted-foreground">
                <tr>
                  <th className="px-3 py-2 font-medium">{t.colRule}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colDelivered}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colShadow}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colValidSamples}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colDistinctRoots}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colTreatRepeat}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colShadowRepeat}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colDelayedRelapse}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colLift}</th>
                  <th className="px-3 py-2 text-right font-medium">{t.colFisherP}</th>
                  <th className="px-3 py-2 font-medium">{t.colVerdict}</th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {audit.rules.map((rule) => (
                  <tr key={rule.rule_id}>
                    <td className="px-3 py-2 font-mono text-xs">{rule.rule_id}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{rule.delivered_n}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{rule.shadow_n}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">
                      {rule.valid_treatment_n ?? rule.delivered_n} / {rule.valid_shadow_n ?? rule.shadow_n}
                    </td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">
                      {ruleClusters[rule.rule_id]
                        ? `${ruleClusters[rule.rule_id].distinct_treatment_roots} / ${ruleClusters[rule.rule_id].distinct_shadow_roots}`
                        : "—"}
                    </td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(rule.treatment_repeat_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(rule.shadow_repeat_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPct(rule.delayed_relapse_rate)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtSignedPp(rule.causal_lift)}</td>
                    <td className="px-3 py-2 text-right font-mono tabular-nums">{fmtPValue(rule.fisher_p_value)}</td>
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
                {stageBadge(rule.stage)}
                <Badge variant="outline">{rule.origin === "learned" ? t.originLearned : t.originBuiltin}</Badge>
                {typeof rule.apply_prob === "number" && (
                  <Badge variant="outline">
                    {t.applyProbTag.replace("{pct}", fmtPct(rule.apply_prob))}
                  </Badge>
                )}
                {typeof rule.shadow_rate === "number" && (
                  <Badge variant="outline">target shadow {Math.round(rule.shadow_rate * 100)}%</Badge>
                )}
                <Badge variant="outline">lag ≤ {rule.max_lag}</Badge>
                <Badge variant="outline">refractory {rule.refractory_events}</Badge>
                <Badge variant="outline">max {rule.max_fires_per_session}/thread</Badge>
              </div>
              {rule.description && <p className="mt-1 text-xs text-muted-foreground">{rule.description}</p>}
              {rule.pruned_reason && <p className="mt-1 text-xs text-muted-foreground">{rule.pruned_reason}</p>}
              <p className="mt-2 font-mono text-xs">{rule.prompt}</p>
            </div>
          ))}
        </CardContent>
      </Card>
    </div>
  )
}
