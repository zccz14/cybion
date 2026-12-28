//! Conditioned reflex runtime for Cybion Threads.
//!
//! Runs embedded `cloud::reflex` (`AsyncReflexWorker`) in parallel off the
//! async request path: committed history events are pushed non-blockingly
//! (`try_send`), and each turn boundary polls the worker non-blockingly
//! (`try_lock`) with a causal watermark (`based_on_seq`, `max_lag`). Each user
//! owns an independently evolving rule pack persisted directly inside
//! `<user_id>.sqlite3` by `reflex_store` and hot-reloaded on update, with
//! outer H2 ITT control and inner per-rule two-arm Bayesian adaptive
//! scheduling audited via `/api/reflex/audit`.

use super::reflex::audit::{AuditConfig, AuditReport};
#[cfg(test)]
use super::reflex::audit::{RuleVerdict, audit_tapes};
use super::reflex::engine::{AsyncReflexWorker, DecisionGateEvaluator};
#[cfg(test)]
use super::reflex::pack::ReflexPack;
use super::reflex::pack::{CompiledPack, Condition, DecisionGate};
use super::reflex::protocol::{
    Event, EventKind, Hint, HintFeedbackStatus, should_shadow_withhold_session,
};
use super::reflex::state::HiddenState;
use super::reflex_audit_rollup::aggregate_cached_audit_summaries;
use super::reflex_bayesian::{PRIOR_APPLY_PROB, should_apply_bayesian};
use super::reflex_eval::{
    BayesianAuditSummary, BayesianDecisionEngineStatus, BayesianRuleAuditRow, UserReflexEvalLedger,
    build_bayesian_audit_summary, load_user_eval_ledger_from_db, resolve_cooldown_secs,
};
use super::reflex_scan_cache::{
    ThreadScanEntry, UserReflexScanCache, load_user_scan_cache_from_db, query_audit_freshness_key,
    save_scan_cache_delta_to_db, sync_audit_cache_for_window,
};
use super::reflex_store::{
    CandidateReplaySummary, EvolutionEvent, ManagedReflexRule, PainPointSnapshot, RuleOrigin,
    RuleStage, UserReflexStore, load_user_store_from_db,
};
use super::*;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex as StdMutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// `history_records.kind` stays `activity`; the payload names this type so
/// every delivered, stale-dropped, or shadow-withheld reflex decision lives in
/// the same append-only Thread log without requiring a schema migration.
pub(super) const FEEDBACK_TYPE: &str = "reflex_feedback";
pub(super) const ASSIGNMENT_TYPE: &str = "reflex_assignment";
pub(super) const DEFAULT_SHADOW_RATE: f64 = 0.20;

const MAX_ACTIVE_SESSIONS: usize = 256;
pub(super) const AUDIT_MAX_THREADS: i64 = 120;
pub(super) const AUDIT_RECENT_EVENTS_LIMIT: usize = 30;
const AUDIT_RESPONSE_CACHE_TTL_SECS: i64 = 60;
const H2_MIN_SETTLED_PER_ARM: usize = 30;
const H2_MAX_ROOT_TASKS: i64 = 500;
const MAX_TEXT_CHARS: usize = 2048;
const MAX_ARGS_CHARS: usize = 4096;

pub(super) use super::reflex_store::builtin_pack;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum ExperimentArm {
    Treatment,
    ShadowControl,
}

impl ExperimentArm {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Treatment => "treatment",
            Self::ShadowControl => "shadow_control",
        }
    }

    pub(super) fn from_str_opt(raw: &str) -> Option<Self> {
        match raw {
            "treatment" => Some(Self::Treatment),
            "shadow_control" => Some(Self::ShadowControl),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct AssignmentRecord {
    pub(super) root_thread_id: String,
    pub(super) arm: ExperimentArm,
    pub(super) shadow_rate: f64,
    pub(super) eligible: bool,
    pub(super) ineligible_reason: Option<String>,
    pub(super) pack_id: String,
    pub(super) pack_hash: String,
    pub(super) assigned_at: i64,
}

#[derive(Debug, Clone)]
pub(super) enum RootAssignmentState {
    Assigned(AssignmentRecord),
    Ineligible { already_persisted: bool },
    FreshEligible,
}

#[derive(Debug, Clone)]
pub(super) struct FeedbackRecord {
    pub(super) hint: Hint,
    pub(super) status: HintFeedbackStatus,
    pub(super) shadow_scope: &'static str,
    pub(super) apply_prob: Option<f64>,
    pub(super) current_seq: u64,
    pub(super) ack_seq: u64,
    pub(super) created_at: i64,
}

#[derive(Debug, Clone)]
pub(super) struct ReflexDecision {
    pub(super) pack_id: String,
    pub(super) pack_hash: String,
    pub(super) root_thread_id: String,
    pub(super) experiment_arm_label: &'static str,
    pub(super) new_assignment: Option<AssignmentRecord>,
    pub(super) delivered_hint: Option<Hint>,
    pub(super) feedback: Vec<FeedbackRecord>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub(super) struct RuleClusterCounts {
    pub(super) distinct_treatment_roots: usize,
    pub(super) distinct_shadow_roots: usize,
    pub(super) candidate_within_treatment_shadow_n: usize,
}

#[derive(Debug, Clone)]
pub(super) struct AuditTape {
    pub(super) thread_id: String,
    /// Per-event chronological order `(created_at, record_id)` keyed by index in `events`.
    pub(super) feedback_order: HashMap<usize, (i64, i64)>,
    pub(super) candidate_within_treatment_hint_ids: HashSet<String>,
    pub(super) events: Vec<Event>,
}

#[cfg(test)]
impl AuditTape {
    pub(super) fn from_raw(idx: usize, events: Vec<Event>) -> Self {
        let thread_id = events
            .iter()
            .find_map(|ev| match &ev.kind {
                EventKind::SessionStart { meta, .. } => meta.get("session_id").cloned(),
                _ => None,
            })
            .unwrap_or_else(|| format!("tape-{idx}"));
        let mut feedback_order = HashMap::new();
        for (ev_idx, ev) in events.iter().enumerate() {
            if matches!(ev.kind, EventKind::HintFeedback { .. }) {
                let ts_secs = i64::try_from(ev.ts_ms / 1000).unwrap_or(i64::MAX);
                let synthetic_record_id = (idx as i64)
                    .saturating_mul(1_000_000)
                    .saturating_add(ev_idx as i64);
                feedback_order.insert(ev_idx, (ts_secs, synthetic_record_id));
            }
        }
        Self {
            thread_id,
            feedback_order,
            candidate_within_treatment_hint_ids: HashSet::new(),
            events,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct BayesianRuleSnapshot {
    pub(super) alpha_t: f64,
    pub(super) beta_t: f64,
    pub(super) alpha_c: f64,
    pub(super) beta_c: f64,
    pub(super) derailed_alpha_t: f64,
    pub(super) derailed_beta_t: f64,
    pub(super) derailed_alpha_c: f64,
    pub(super) derailed_beta_c: f64,
    pub(super) n_t: usize,
    pub(super) n_c: usize,
    pub(super) resolved_sum_t: f64,
    pub(super) stuck_sum_t: f64,
    pub(super) derailed_sum_t: f64,
    pub(super) resolved_sum_c: f64,
    pub(super) stuck_sum_c: f64,
    pub(super) derailed_sum_c: f64,
    pub(super) unobservable_n: usize,
    pub(super) pending_cooldown_n: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReflexRuleSummary {
    pub(super) id: String,
    pub(super) description: String,
    pub(super) condition: Condition,
    pub(super) prompt: String,
    pub(super) max_lag: u64,
    pub(super) refractory_events: u64,
    pub(super) max_fires_per_session: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cancel_if: Option<Condition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) decision_gate: Option<DecisionGate>,
    pub(super) origin: RuleOrigin,
    pub(super) stage: RuleStage,
    pub(super) shadow_rate: f64,
    pub(super) apply_prob: f64,
    pub(super) p_better: f64,
    pub(super) created_at: i64,
    pub(super) updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) source_cluster_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pruned_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) offline_replay: Option<CandidateReplaySummary>,
    pub(super) bayesian: BayesianRuleSnapshot,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReflexEvolutionSummary {
    pub(super) auto_train_enabled: bool,
    pub(super) last_run_at: Option<i64>,
    pub(super) last_consolidate_at: Option<i64>,
    pub(super) active_rules: usize,
    pub(super) candidate_rules: usize,
    pub(super) pruned_rules: usize,
    pub(super) learned_rules: usize,
    pub(super) uncovered_pain_points: Vec<PainPointSnapshot>,
    pub(super) recent_evolution: Vec<EvolutionEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RecentReflexEvent {
    pub(super) record_id: i64,
    pub(super) thread_id: String,
    pub(super) thread_title: String,
    pub(super) created_at: i64,
    pub(super) reflex_id: String,
    pub(super) hint_id: String,
    pub(super) status: String,
    pub(super) based_on_seq: u64,
    pub(super) current_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) apply_prob: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) shadow_scope: Option<String>,
}

/// Root-task-level ITT metrics for one experiment arm.
///
/// Per-task averages and cost quantiles are computed strictly over **settled
/// root tasks** (where the entire root subtree has no `running` thread and no
/// `in_flight` reasoning audit). Cost averages/quantiles are returned only when
/// every settled root task in the arm has 100% billing coverage (no NULL
/// `cost_usd_nanos` on settled requests), and `cache_hit_rate` is returned only
/// when no settled request has unreported `cached_tokens` (NULL is never coerced
/// to zero).
#[derive(Debug, Clone, Serialize)]
pub(super) struct H2ArmSummary {
    pub(super) root_tasks: usize,
    pub(super) settled_root_tasks: usize,
    pub(super) exposed_root_tasks: usize,
    pub(super) delivered_root_tasks: usize,
    pub(super) settled_idle_n: usize,
    pub(super) blocked_n: usize,
    pub(super) stopped_n: usize,
    pub(super) failed_n: usize,
    pub(super) running_n: usize,
    pub(super) settled_idle_rate: Option<f64>,
    pub(super) blocked_rate: Option<f64>,
    pub(super) stopped_rate: Option<f64>,
    pub(super) failed_rate: Option<f64>,
    pub(super) cost_complete_settled_root_tasks: usize,
    pub(super) cost_incomplete_settled_root_tasks: usize,
    pub(super) known_total_cost_usd: f64,
    pub(super) mean_cost_usd: Option<f64>,
    pub(super) median_cost_usd: Option<f64>,
    pub(super) p90_cost_usd: Option<f64>,
    pub(super) cost_coverage_rate: Option<f64>,
    pub(super) mean_requests: Option<f64>,
    pub(super) failed_requests: usize,
    pub(super) compaction_requests: usize,
    pub(super) mean_inference_secs: Option<f64>,
    pub(super) mean_subthreads: Option<f64>,
    pub(super) mean_worker_calls: Option<f64>,
    pub(super) worker_call_failure_rate: Option<f64>,
    pub(super) total_tokens: u64,
    pub(super) mean_tokens: Option<f64>,
    pub(super) cache_hit_rate: Option<f64>,
    pub(super) delivered_hints: usize,
    pub(super) shadow_withheld_hints: usize,
    pub(super) dropped_stale_hints: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct H2RootTaskAudit {
    pub(super) min_settled_per_arm: usize,
    pub(super) status: String,
    pub(super) mixed_shadow_rates: bool,
    pub(super) total_eligible_root_tasks_in_window: usize,
    pub(super) truncated: bool,
    pub(super) treatment: H2ArmSummary,
    pub(super) shadow_control: H2ArmSummary,
    pub(super) mean_cost_delta_usd: Option<f64>,
    pub(super) mean_cost_delta_pct: Option<f64>,
    pub(super) median_cost_delta_usd: Option<f64>,
    pub(super) settled_idle_rate_delta: Option<f64>,
    pub(super) mean_inference_secs_delta: Option<f64>,
    pub(super) unassigned_root_tasks_in_window: usize,
    pub(super) legacy_ineligible_root_tasks_in_window: usize,
    pub(super) includes_offline_amortization: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReflexAuditResponse {
    pub(super) enabled: bool,
    pub(super) shadow_rate: f64,
    pub(super) window: String,
    pub(super) generated_at: i64,
    pub(super) pack_id: String,
    pub(super) pack_hash: String,
    pub(super) pack_source: String,
    pub(super) rules: Vec<ReflexRuleSummary>,
    pub(super) audit: AuditReport,
    pub(super) rule_clusters: BTreeMap<String, RuleClusterCounts>,
    pub(super) h2: H2RootTaskAudit,
    pub(super) recent_events: Vec<RecentReflexEvent>,
    pub(super) evolution: ReflexEvolutionSummary,
    pub(super) bayesian_audit: BayesianAuditSummary,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReflexRuleDetailResponse {
    pub(super) enabled: bool,
    pub(super) shadow_rate: f64,
    pub(super) window: String,
    pub(super) generated_at: i64,
    pub(super) pack_id: String,
    pub(super) pack_hash: String,
    pub(super) pack_source: String,
    pub(super) engine: BayesianDecisionEngineStatus,
    pub(super) rule: ReflexRuleSummary,
    pub(super) bayesian_rule: Option<BayesianRuleAuditRow>,
    pub(super) recent_events: Vec<RecentReflexEvent>,
    pub(super) evolution_events: Vec<EvolutionEvent>,
}

struct UserPackRuntime {
    pack_source: String,
    policy_fingerprint: String,
    store: UserReflexStore,
    compiled: CompiledPack,
    apply_probs: HashMap<String, f64>,
    rule_stages: HashMap<String, RuleStage>,
}

struct CachedAuditResponse {
    policy_fingerprint: String,
    last_run_at: Option<i64>,
    eval_ledger_len: usize,
    freshness_key: (i64, i64, i64, i64),
    generated_at: i64,
    response: ReflexAuditResponse,
}

const DECISION_GATE_MODEL: &str = "jev-1.16";
const DECISION_GATE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
struct CallContext {
    tool: String,
    target: Option<String>,
    args: String,
    args_bytes: usize,
    called_at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TurnMetricsSnapshot {
    subthread_count: u32,
    preset_counts: BTreeMap<String, u32>,
    compaction_count: u32,
    turn_cost_usd_nanos: u64,
}

impl TurnMetricsSnapshot {
    fn is_non_empty(&self) -> bool {
        self.subthread_count > 0
            || !self.preset_counts.is_empty()
            || self.compaction_count > 0
            || self.turn_cost_usd_nanos > 0
    }
}

pub(super) struct NormDecisionGateEvaluator {
    base_url: String,
    api_key: String,
    user_id: String,
    client: reqwest::Client,
    runtime: tokio::runtime::Handle,
}

impl NormDecisionGateEvaluator {
    pub(super) fn from_upstream(
        upstream: &upstreams::Upstream,
        user_id: &str,
        runtime: tokio::runtime::Handle,
    ) -> Option<Self> {
        let key = upstream.api_key.trim();
        let url = upstream.base_url.trim();
        if key.is_empty() || url.is_empty() {
            return None;
        }
        let client = reqwest::Client::builder()
            .timeout(DECISION_GATE_TIMEOUT)
            .build()
            .ok()?;
        Some(Self {
            base_url: url.trim_end_matches('/').to_owned(),
            api_key: key.to_owned(),
            user_id: user_id.to_owned(),
            client,
            runtime,
        })
    }
}

pub(super) fn parse_decision_gate_noul(raw_json: &str) -> Result<f64, String> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|err| format!("invalid decision gate JSON: {err}"))?;
    let gate_item = root
        .get("answers")
        .and_then(|a| a.get("gate"))
        .and_then(Value::as_object)
        .ok_or_else(|| "decision gate response missing answers.gate".to_owned())?;
    if gate_item.get("type").and_then(Value::as_str) == Some("refusal") {
        return Ok(0.0);
    }
    gate_item
        .get("noul")
        .or_else(|| gate_item.get("probability"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
        .ok_or_else(|| "answers.gate missing noul probability".to_owned())
}

impl DecisionGateEvaluator for NormDecisionGateEvaluator {
    fn evaluate(&self, gate: &DecisionGate, context: &str) -> Result<f64, String> {
        let url = format!("{}/decisions", self.base_url);
        let body = json!({
            "model": DECISION_GATE_MODEL,
            "state": context,
            "questions": {
                "gate": {
                    "type": "noul",
                    "instructions": gate.question,
                    "criteria": {
                        "true": "The condition described in the question is clearly true based on the recent trace.",
                        "false": "The condition is false, ambiguous, or represents normal productive progress."
                    }
                }
            },
            "user": self.user_id,
        });
        let client = self.client.clone();
        let api_key = self.api_key.clone();
        self.runtime.block_on(async move {
            let response = client
                .post(&url)
                .timeout(DECISION_GATE_TIMEOUT)
                .bearer_auth(&api_key)
                .json(&body)
                .send()
                .await
                .map_err(|err| format!("decision gate request failed: {err}"))?;
            if !response.status().is_success() {
                return Err(format!("decision gate HTTP {}", response.status().as_u16()));
            }
            let text = response
                .text()
                .await
                .map_err(|err| format!("decision gate body read failed: {err}"))?;
            parse_decision_gate_noul(&text)
        })
    }
}

struct ThreadReflexSession {
    pack_hash: String,
    worker: AsyncReflexWorker,
    last_record_id: i64,
    next_seq: u64,
    call_tools: HashMap<String, CallContext>,
    last_turn_metrics: Option<TurnMetricsSnapshot>,
    last_touched: i64,
}

type SessionSlot = Arc<StdMutex<ThreadReflexSession>>;
type SessionMap = HashMap<(String, String), SessionSlot>;

pub(super) struct ReflexHub {
    data_dir: PathBuf,
    enabled: bool,
    auto_train_enabled: bool,
    shadow_rate: f64,
    fixed_runtime: Option<Arc<UserPackRuntime>>,
    user_packs: StdMutex<HashMap<String, Arc<UserPackRuntime>>>,
    sessions: StdMutex<SessionMap>,
    scan_caches: StdMutex<HashMap<String, UserReflexScanCache>>,
    eval_ledgers: StdMutex<HashMap<String, UserReflexEvalLedger>>,
    audit_response_cache: StdMutex<HashMap<(String, String), CachedAuditResponse>>,
    audit_thread_scans_total: AtomicUsize,
    mine_thread_scans_total: AtomicUsize,
    #[cfg(test)]
    test_apply_prob_override: Option<f64>,
}

impl ReflexHub {
    pub(super) fn new(data_dir: &Path) -> Self {
        let enabled = !matches!(
            std::env::var("CYBION_REFLEX").as_deref(),
            Ok("off") | Ok("0") | Ok("false")
        );
        let auto_train_enabled = enabled
            && !matches!(
                std::env::var("CYBION_REFLEX_AUTO_TRAIN").as_deref(),
                Ok("off") | Ok("0") | Ok("false")
            );
        let shadow_rate = std::env::var("CYBION_REFLEX_SHADOW_RATE")
            .ok()
            .and_then(|raw| raw.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(DEFAULT_SHADOW_RATE);
        Self {
            data_dir: data_dir.to_path_buf(),
            enabled,
            auto_train_enabled,
            shadow_rate,
            fixed_runtime: None,
            user_packs: StdMutex::new(HashMap::new()),
            sessions: StdMutex::new(HashMap::new()),
            scan_caches: StdMutex::new(HashMap::new()),
            eval_ledgers: StdMutex::new(HashMap::new()),
            audit_response_cache: StdMutex::new(HashMap::new()),
            audit_thread_scans_total: AtomicUsize::new(0),
            mine_thread_scans_total: AtomicUsize::new(0),
            #[cfg(test)]
            test_apply_prob_override: None,
        }
    }

    #[cfg(test)]
    pub(super) fn with_config(
        pack: ReflexPack,
        shadow_rate: f64,
        enabled: bool,
    ) -> Result<Self, super::reflex::pack::PackError> {
        let shadow_rate = shadow_rate.clamp(0.0, 1.0);
        let store = UserReflexStore::from_pack(pack, RuleOrigin::Builtin, shadow_rate);
        let (_pack, compiled, _shadow_rates) = store.compile_active()?;
        let apply_probs = store.apply_probs();
        let rule_stages = store
            .rules
            .iter()
            .map(|r| (r.rule.id.clone(), r.stage))
            .collect();
        let policy_fingerprint = store.runtime_policy_fingerprint()?;
        let runtime = Arc::new(UserPackRuntime {
            pack_source: "custom".to_owned(),
            policy_fingerprint,
            store,
            compiled,
            apply_probs,
            rule_stages,
        });
        Ok(Self {
            data_dir: PathBuf::new(),
            enabled,
            auto_train_enabled: false,
            shadow_rate,
            fixed_runtime: Some(runtime),
            user_packs: StdMutex::new(HashMap::new()),
            sessions: StdMutex::new(HashMap::new()),
            scan_caches: StdMutex::new(HashMap::new()),
            eval_ledgers: StdMutex::new(HashMap::new()),
            audit_response_cache: StdMutex::new(HashMap::new()),
            audit_thread_scans_total: AtomicUsize::new(0),
            mine_thread_scans_total: AtomicUsize::new(0),
            test_apply_prob_override: if shadow_rate <= 0.0 {
                Some(1.0)
            } else if shadow_rate >= 1.0 {
                Some(0.0)
            } else {
                None
            },
        })
    }

    pub(super) fn is_auto_train_enabled(&self) -> bool {
        self.auto_train_enabled
    }

    pub(super) fn ensure_user_initialized(
        &self,
        connection: &Connection,
        user_id: &str,
    ) -> Result<(), ApiError> {
        if !self.enabled {
            return Ok(());
        }
        let _ = self.runtime_for_user(connection, user_id)?;
        Ok(())
    }

    pub(super) fn user_store(
        &self,
        connection: &Connection,
        user_id: &str,
    ) -> Result<UserReflexStore, ApiError> {
        Ok(self.runtime_for_user(connection, user_id)?.store.clone())
    }

    /// Hot-reloads a user's updated rule pack into memory. Active sessions for
    /// `user_id` are evicted ONLY when the effective runtime policy
    /// (`pack_hash`, rule stages, or `shadow_rate` / `apply_prob`) actually
    /// changed; trainer metadata updates (`last_run_at`, watermarks, pain-point
    /// snapshots) never evict live `AsyncReflexWorker` sessions.
    pub(super) fn reload_user_store(
        &self,
        user_id: &str,
        store: UserReflexStore,
    ) -> Result<(), super::reflex::pack::PackError> {
        let (_pack, compiled, _shadow_rates) = store.compile_active()?;
        let apply_probs = store.apply_probs();
        let policy_fingerprint = store.runtime_policy_fingerprint()?;
        let has_learned = store.rules.iter().any(|r| r.origin == RuleOrigin::Learned)
            || !store.evolution_log.is_empty();
        let rule_stages = store
            .rules
            .iter()
            .map(|r| (r.rule.id.clone(), r.stage))
            .collect();
        let runtime = Arc::new(UserPackRuntime {
            pack_source: if has_learned {
                "evolved".to_owned()
            } else {
                "builtin".to_owned()
            },
            policy_fingerprint: policy_fingerprint.clone(),
            store,
            compiled,
            apply_probs,
            rule_stages,
        });
        let policy_changed = if let Ok(mut guard) = self.user_packs.lock() {
            let prev = guard.insert(user_id.to_owned(), runtime);
            prev.as_ref()
                .map(|old| old.policy_fingerprint != policy_fingerprint)
                .unwrap_or(true)
        } else {
            true
        };
        if let Ok(mut cache) = self.audit_response_cache.lock() {
            cache.retain(|(uid, _), _| uid != user_id);
        }
        if policy_changed && let Ok(mut sessions) = self.sessions.lock() {
            sessions.retain(|(uid, _), _| uid != user_id);
        }
        Ok(())
    }

    /// Refreshes trainer metadata (`last_run_at`, `uncovered_pain_points`, etc.)
    /// in memory without evicting active `AsyncReflexWorker` sessions.
    pub(super) fn update_user_store_metadata(
        &self,
        user_id: &str,
        store: UserReflexStore,
    ) -> Result<(), super::reflex::pack::PackError> {
        let existing = if let Some(fixed) = self.fixed_runtime.as_ref() {
            Some(Arc::clone(fixed))
        } else if let Ok(guard) = self.user_packs.lock() {
            guard.get(user_id).cloned()
        } else {
            None
        };
        let Some(existing) = existing else {
            return self.reload_user_store(user_id, store);
        };
        let new_fingerprint = store.runtime_policy_fingerprint()?;
        if new_fingerprint != existing.policy_fingerprint {
            return self.reload_user_store(user_id, store);
        }
        let runtime = Arc::new(UserPackRuntime {
            pack_source: existing.pack_source.clone(),
            policy_fingerprint: existing.policy_fingerprint.clone(),
            store,
            compiled: existing.compiled.clone(),
            apply_probs: existing.apply_probs.clone(),
            rule_stages: existing.rule_stages.clone(),
        });
        if let Ok(mut guard) = self.user_packs.lock() {
            guard.insert(user_id.to_owned(), runtime);
        }
        if let Ok(mut cache) = self.audit_response_cache.lock() {
            cache.retain(|(uid, _), _| uid != user_id);
        }
        Ok(())
    }

    pub(super) fn take_or_load_eval_ledger(
        &self,
        connection: &Connection,
        user_id: &str,
    ) -> Result<UserReflexEvalLedger, ApiError> {
        if let Ok(guard) = self.eval_ledgers.lock()
            && let Some(existing) = guard.get(user_id)
        {
            return Ok(existing.clone());
        }
        let loaded =
            load_user_eval_ledger_from_db(connection, &self.data_dir, user_id, self.shadow_rate)?;
        if let Ok(mut guard) = self.eval_ledgers.lock() {
            guard.insert(user_id.to_owned(), loaded.clone());
        }
        Ok(loaded)
    }

    pub(super) fn store_eval_ledger_cache(&self, user_id: &str, ledger: UserReflexEvalLedger) {
        if let Ok(mut guard) = self.eval_ledgers.lock() {
            guard.insert(user_id.to_owned(), ledger);
        }
        if let Ok(mut cache) = self.audit_response_cache.lock() {
            cache.retain(|(uid, _), _| uid != user_id);
        }
    }

    pub(super) fn take_or_load_scan_cache(
        &self,
        connection: &Connection,
        user_id: &str,
    ) -> Result<UserReflexScanCache, ApiError> {
        if let Ok(guard) = self.scan_caches.lock()
            && let Some(existing) = guard.get(user_id)
        {
            return Ok(existing.clone());
        }
        let loaded =
            load_user_scan_cache_from_db(connection, &self.data_dir, user_id, self.shadow_rate)?;
        if let Ok(mut guard) = self.scan_caches.lock() {
            guard.insert(user_id.to_owned(), loaded.clone());
        }
        Ok(loaded)
    }

    pub(super) fn store_scan_cache_in_memory(&self, user_id: &str, cache: UserReflexScanCache) {
        if let Ok(mut guard) = self.scan_caches.lock() {
            guard.insert(user_id.to_owned(), cache);
        }
    }

    pub(super) fn record_scan_counts(&self, audit_scanned: usize, mine_scanned: usize) {
        if audit_scanned > 0 {
            self.audit_thread_scans_total
                .fetch_add(audit_scanned, Ordering::Relaxed);
        }
        if mine_scanned > 0 {
            self.mine_thread_scans_total
                .fetch_add(mine_scanned, Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    pub(super) fn scan_counts(&self) -> (usize, usize) {
        (
            self.audit_thread_scans_total.load(Ordering::Relaxed),
            self.mine_thread_scans_total.load(Ordering::Relaxed),
        )
    }

    #[cfg(test)]
    pub(super) fn session_ptr(&self, user_id: &str, thread_id: &str) -> Option<usize> {
        let guard = self.sessions.lock().ok()?;
        guard
            .get(&(user_id.to_owned(), thread_id.to_owned()))
            .map(|slot| Arc::as_ptr(slot) as usize)
    }

    fn runtime_for_user(
        &self,
        connection: &Connection,
        user_id: &str,
    ) -> Result<Arc<UserPackRuntime>, ApiError> {
        if let Some(fixed) = self.fixed_runtime.as_ref() {
            return Ok(Arc::clone(fixed));
        }
        if let Ok(guard) = self.user_packs.lock()
            && let Some(existing) = guard.get(user_id)
        {
            return Ok(Arc::clone(existing));
        }
        let (store, pack_source) =
            load_user_store_from_db(connection, &self.data_dir, user_id, self.shadow_rate)?;
        let (_pack, compiled, _shadow_rates) = store.compile_active().unwrap_or_else(|_| {
            let fallback =
                UserReflexStore::from_pack(builtin_pack(), RuleOrigin::Builtin, self.shadow_rate);
            fallback
                .compile_active()
                .expect("built-in Reflex pack must compile")
        });
        let apply_probs = store.apply_probs();
        let policy_fingerprint = store
            .runtime_policy_fingerprint()
            .unwrap_or_else(|_| compiled.pack_hash.clone());
        let rule_stages = store
            .rules
            .iter()
            .map(|r| (r.rule.id.clone(), r.stage))
            .collect();
        let runtime = Arc::new(UserPackRuntime {
            pack_source,
            policy_fingerprint,
            store,
            compiled,
            apply_probs,
            rule_stages,
        });
        if let Ok(mut guard) = self.user_packs.lock() {
            guard.insert(user_id.to_owned(), Arc::clone(&runtime));
        }
        Ok(runtime)
    }

    /// Non-blocking fire-and-forget push right after a history record commits,
    /// so `AsyncReflexWorker` steps the event on its background OS thread while
    /// tools execute or SQLite queries settle.
    pub(super) fn notify_record(
        &self,
        user_id: &str,
        thread_id: &str,
        record_id: i64,
        kind: &str,
        payload: &Value,
        created_at: i64,
    ) {
        self.notify_record_with_duration(
            user_id, thread_id, record_id, kind, payload, created_at, None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn notify_record_with_duration(
        &self,
        user_id: &str,
        thread_id: &str,
        record_id: i64,
        kind: &str,
        payload: &Value,
        created_at: i64,
        worker_duration_ms: Option<u64>,
    ) {
        if !self.enabled {
            return;
        }
        let slot = {
            let Ok(guard) = self.sessions.lock() else {
                return;
            };
            guard
                .get(&(user_id.to_owned(), thread_id.to_owned()))
                .cloned()
        };
        let Some(slot) = slot else {
            return;
        };
        let Ok(mut guard) = slot.try_lock() else {
            return;
        };
        let session = &mut *guard;
        if record_id <= session.last_record_id {
            return;
        }
        if let Some(event) = convert_history_record(
            &mut session.next_seq,
            &mut session.call_tools,
            kind,
            payload,
            created_at,
            worker_duration_ms,
        ) {
            let _ = session.worker.push_event(event);
        }
        session.last_record_id = record_id;
        session.last_touched = now();
    }

    /// Syncs any unpushed records, resolves the immutable root-thread pre-trigger
    /// ITT assignment state, and non-blockingly polls one fresh hint without
    /// mutating the worker's ack state until the surrounding DB transaction commits.
    pub(super) fn prepare_for_request(
        &self,
        connection: &Connection,
        user_id: &str,
        thread_id: &str,
    ) -> Result<Option<ReflexDecision>, ApiError> {
        if !self.enabled {
            return Ok(None);
        }
        let runtime = self.runtime_for_user(connection, user_id)?;
        let root_thread_id = resolve_root_thread_id(connection, thread_id)?;
        let ts_sec = now();
        let assignment_state = load_root_assignment_state(connection, &root_thread_id)?;

        let (active_assignment, new_assignment) = match assignment_state {
            RootAssignmentState::Assigned(existing) => (Some(existing), None),
            RootAssignmentState::Ineligible { already_persisted } => {
                let marker = if already_persisted {
                    None
                } else {
                    Some(AssignmentRecord {
                        root_thread_id: root_thread_id.clone(),
                        arm: ExperimentArm::Treatment,
                        shadow_rate: self.shadow_rate,
                        eligible: false,
                        ineligible_reason: Some("preexisting_execution_history".to_owned()),
                        pack_id: runtime.compiled.pack_id.clone(),
                        pack_hash: runtime.compiled.pack_hash.clone(),
                        assigned_at: ts_sec,
                    })
                };
                (None, marker)
            }
            RootAssignmentState::FreshEligible => {
                let root_session_key = format!("{user_id}:{root_thread_id}");
                let arm = if should_shadow_withhold_session(&root_session_key, self.shadow_rate) {
                    ExperimentArm::ShadowControl
                } else {
                    ExperimentArm::Treatment
                };
                let rec = AssignmentRecord {
                    root_thread_id: root_thread_id.clone(),
                    arm,
                    shadow_rate: self.shadow_rate,
                    eligible: true,
                    ineligible_reason: None,
                    pack_id: runtime.compiled.pack_id.clone(),
                    pack_hash: runtime.compiled.pack_hash.clone(),
                    assigned_at: ts_sec,
                };
                (Some(rec.clone()), Some(rec))
            }
        };

        let Some(slot) = self.ensure_session(connection, user_id, thread_id, &runtime.compiled)
        else {
            return Ok(None);
        };
        let Ok(mut guard) = slot.lock() else {
            return Ok(None);
        };
        let session = &mut *guard;
        let missed = load_records_after(connection, thread_id, session.last_record_id)?;
        let mut pushed_any = false;
        let worker_durations = if missed.iter().any(|(_, kind, _, _)| kind == "tool_output") {
            load_worker_call_durations(connection, thread_id).unwrap_or_default()
        } else {
            WorkerCallDurations::default()
        };
        for (record_id, kind, payload_raw, created_at) in missed {
            if let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) {
                let dur = if kind == "tool_output" {
                    worker_durations
                        .lookup(record_id, payload.get("call_id").and_then(Value::as_str))
                } else {
                    None
                };
                if let Some(event) = convert_history_record(
                    &mut session.next_seq,
                    &mut session.call_tools,
                    &kind,
                    &payload,
                    created_at,
                    dur,
                ) {
                    let _ = session.worker.push_event(event);
                    pushed_any = true;
                }
            }
            session.last_record_id = record_id;
        }
        if let Ok(metrics) = load_turn_metrics_snapshot(connection, &root_thread_id, thread_id)
            && metrics.is_non_empty()
            && session.last_turn_metrics.as_ref() != Some(&metrics)
        {
            session.next_seq += 1;
            let metrics_event = Event {
                seq: session.next_seq,
                ts_ms: (ts_sec.max(0) as u64).saturating_mul(1000),
                kind: EventKind::TurnMetrics {
                    subthread_count: metrics.subthread_count,
                    preset_counts: metrics.preset_counts.clone(),
                    compaction_count: metrics.compaction_count,
                    turn_cost_usd_nanos: metrics.turn_cost_usd_nanos,
                },
            };
            let _ = session.worker.push_event(metrics_event);
            session.last_turn_metrics = Some(metrics);
            pushed_any = true;
        }
        if pushed_any {
            session
                .worker
                .wait_processed(session.next_seq, Duration::from_millis(5));
        }
        session.last_touched = ts_sec;
        let current_seq = session.next_seq;
        let poll = session.worker.try_poll_hint(current_seq);
        if poll.hint.is_none() && poll.dropped_stale.is_empty() && new_assignment.is_none() {
            return Ok(None);
        }

        let root_session_key = format!("{user_id}:{root_thread_id}");
        let experiment_arm_label = match active_assignment.as_ref() {
            Some(a) => a.arm.as_str(),
            None => "legacy_ineligible",
        };
        let mut feedback = Vec::with_capacity(poll.dropped_stale.len() + 1);
        let mut planned_seq = current_seq;

        for stale in poll.dropped_stale {
            planned_seq += 1;
            let stale_apply_prob = runtime
                .apply_probs
                .get(&stale.reflex_id)
                .copied()
                .unwrap_or(PRIOR_APPLY_PROB);
            feedback.push(FeedbackRecord {
                hint: stale,
                status: HintFeedbackStatus::DroppedStale,
                shadow_scope: "stale",
                apply_prob: Some(stale_apply_prob),
                current_seq,
                ack_seq: planned_seq,
                created_at: ts_sec,
            });
        }

        let delivered_hint = if let Some(hint) = poll.hint {
            let rule_apply_prob = runtime
                .apply_probs
                .get(&hint.reflex_id)
                .copied()
                .unwrap_or(PRIOR_APPLY_PROB);
            #[cfg(test)]
            let effective_apply_prob =
                match (self.test_apply_prob_override, active_assignment.as_ref()) {
                    (Some(p), None) => p,
                    (Some(p), Some(_)) if p > 0.0 => p,
                    _ => rule_apply_prob,
                };
            #[cfg(not(test))]
            let effective_apply_prob = rule_apply_prob;
            let rule_stage = runtime
                .rule_stages
                .get(&hint.reflex_id)
                .copied()
                .unwrap_or(RuleStage::Active);
            let (status, shadow_scope, recorded_apply_prob) = match active_assignment.as_ref() {
                Some(assignment) => match assignment.arm {
                    ExperimentArm::ShadowControl => (
                        HintFeedbackStatus::ShadowWithheld,
                        "root_control",
                        effective_apply_prob,
                    ),
                    ExperimentArm::Treatment => {
                        if rule_stage == RuleStage::Pruned || effective_apply_prob <= 0.0 {
                            (
                                HintFeedbackStatus::ShadowWithheld,
                                "bayesian_within_treatment",
                                0.0,
                            )
                        } else if should_apply_bayesian(
                            &root_session_key,
                            &hint.reflex_id,
                            effective_apply_prob,
                        ) {
                            (
                                HintFeedbackStatus::Delivered,
                                "treatment",
                                effective_apply_prob,
                            )
                        } else {
                            (
                                HintFeedbackStatus::ShadowWithheld,
                                "bayesian_within_treatment",
                                effective_apply_prob,
                            )
                        }
                    }
                },
                None => {
                    // Legacy pre-existing root thread excluded from H2 ITT; still follows per-rule Bayesian apply_prob.
                    if rule_stage == RuleStage::Pruned || effective_apply_prob <= 0.0 {
                        (HintFeedbackStatus::ShadowWithheld, "legacy_ineligible", 0.0)
                    } else if should_apply_bayesian(
                        &root_session_key,
                        &hint.reflex_id,
                        effective_apply_prob,
                    ) {
                        (
                            HintFeedbackStatus::Delivered,
                            "legacy_ineligible",
                            effective_apply_prob,
                        )
                    } else {
                        (
                            HintFeedbackStatus::ShadowWithheld,
                            "legacy_ineligible",
                            effective_apply_prob,
                        )
                    }
                }
            };
            planned_seq += 1;
            feedback.push(FeedbackRecord {
                hint: hint.clone(),
                status,
                shadow_scope,
                apply_prob: Some(recorded_apply_prob),
                current_seq,
                ack_seq: planned_seq,
                created_at: ts_sec,
            });
            match status {
                HintFeedbackStatus::Delivered => Some(hint),
                HintFeedbackStatus::ShadowWithheld | HintFeedbackStatus::DroppedStale => None,
            }
        } else {
            None
        };

        Ok(Some(ReflexDecision {
            pack_id: runtime.compiled.pack_id.clone(),
            pack_hash: runtime.compiled.pack_hash.clone(),
            root_thread_id,
            experiment_arm_label,
            new_assignment,
            delivered_hint,
            feedback,
        }))
    }

    /// Commits deferred worker acks and advances `last_record_id` strictly after
    /// the surrounding SQLite transaction has committed.
    pub(super) fn commit_decision(
        &self,
        user_id: &str,
        thread_id: &str,
        decision: &ReflexDecision,
        persisted_record_id: Option<i64>,
    ) {
        let slot = {
            let Ok(guard) = self.sessions.lock() else {
                return;
            };
            guard
                .get(&(user_id.to_owned(), thread_id.to_owned()))
                .cloned()
        };
        if let Some(slot) = slot
            && let Ok(mut session) = slot.lock()
        {
            for rec in &decision.feedback {
                let ts_ms = (rec.created_at.max(0) as u64).saturating_mul(1000);
                let _ = session
                    .worker
                    .ack_feedback(rec.ack_seq, ts_ms, &rec.hint, rec.status);
                if rec.ack_seq > session.next_seq {
                    session.next_seq = rec.ack_seq;
                }
            }
            if let Some(record_id) = persisted_record_id
                && record_id > session.last_record_id
            {
                session.last_record_id = record_id;
            }
        }
    }

    /// Evicts an in-memory session after a rolled-back transaction so the next
    /// request cleanly rebuilds state from committed SQLite history.
    pub(super) fn invalidate_session(&self, user_id: &str, thread_id: &str) {
        if let Ok(mut guard) = self.sessions.lock() {
            guard.remove(&(user_id.to_owned(), thread_id.to_owned()));
        }
    }

    fn ensure_session(
        &self,
        connection: &Connection,
        user_id: &str,
        thread_id: &str,
        compiled: &CompiledPack,
    ) -> Option<Arc<StdMutex<ThreadReflexSession>>> {
        let key = (user_id.to_owned(), thread_id.to_owned());
        {
            let guard = self.sessions.lock().ok()?;
            if let Some(existing) = guard.get(&key)
                && existing
                    .try_lock()
                    .map(|s| s.pack_hash == compiled.pack_hash)
                    .unwrap_or(true)
            {
                return Some(Arc::clone(existing));
            }
        }

        let built = build_cold_session(connection, user_id, thread_id, compiled).ok()?;
        let slot = Arc::new(StdMutex::new(built));
        let mut guard = self.sessions.lock().ok()?;
        if let Some(existing) = guard.get(&key)
            && existing
                .try_lock()
                .map(|s| s.pack_hash == compiled.pack_hash)
                .unwrap_or(false)
        {
            return Some(Arc::clone(existing));
        }
        if guard.len() >= MAX_ACTIVE_SESSIONS
            && !guard.contains_key(&key)
            && let Some(evict_key) = guard
                .iter()
                .min_by_key(|(_, session)| session.try_lock().map(|s| s.last_touched).unwrap_or(0))
                .map(|(k, _)| k.clone())
        {
            guard.remove(&evict_key);
        }
        guard.insert(key, Arc::clone(&slot));
        Some(slot)
    }

    pub(super) fn audit_user_db(
        &self,
        user_id: &str,
        connection: &Connection,
        window: &str,
    ) -> Result<ReflexAuditResponse, ApiError> {
        let runtime = self.runtime_for_user(connection, user_id)?;
        let now_ts = now();
        let (window_label, cutoff) = resolve_audit_window(window, now_ts);

        let eval_ledger = self.take_or_load_eval_ledger(connection, user_id)?;
        let eval_ledger_len = eval_ledger.entries.len();
        let freshness_key = query_audit_freshness_key(connection)?;
        let cache_key = (user_id.to_owned(), window_label.to_owned());
        if let Ok(guard) = self.audit_response_cache.lock()
            && let Some(cached) = guard.get(&cache_key)
            && cached.policy_fingerprint == runtime.policy_fingerprint
            && cached.last_run_at == runtime.store.trainer.last_run_at
            && cached.eval_ledger_len == eval_ledger_len
            && cached.freshness_key == freshness_key
            && now_ts.saturating_sub(cached.generated_at) < AUDIT_RESPONSE_CACHE_TTL_SECS
        {
            return Ok(cached.response.clone());
        }

        let mut scan_cache = self.take_or_load_scan_cache(connection, user_id)?;
        let audit_cfg = AuditConfig::default();
        let (window_thread_ids, sync_stats) = sync_audit_cache_for_window(
            &mut scan_cache,
            connection,
            &runtime.compiled,
            cutoff,
            &audit_cfg,
        )?;
        self.record_scan_counts(sync_stats.audit_threads_scanned, 0);

        let summaries = scan_cache.audit_summaries_for(&window_thread_ids);
        let (audit, rule_clusters) =
            aggregate_cached_audit_summaries(&runtime.compiled, &summaries, &audit_cfg);
        let recent_events = scan_cache.collect_recent_events(&window_thread_ids);

        if sync_stats.dirty {
            let dirty_entries: Vec<&ThreadScanEntry> = sync_stats
                .dirty_thread_ids
                .iter()
                .filter_map(|tid| scan_cache.threads.get(tid))
                .collect();
            let _ = save_scan_cache_delta_to_db(
                connection,
                &scan_cache.pack_hash,
                sync_stats.pack_reset,
                &dirty_entries,
                None,
                None,
            );
            self.store_scan_cache_in_memory(user_id, scan_cache);
        }

        let h2 = compute_h2_root_task_audit(connection, cutoff)?;
        let bayesian_audit = build_bayesian_audit_summary(
            connection,
            &runtime.store,
            &eval_ledger,
            cutoff,
            resolve_cooldown_secs(),
        )?;
        let pending_cooldown_by_rule: HashMap<&str, usize> = bayesian_audit
            .rules
            .iter()
            .map(|row| (row.rule_id.as_str(), row.window_pending_cooldown))
            .collect();

        let rules = runtime
            .store
            .rules
            .iter()
            .map(|item| {
                let pending_cooldown_n = pending_cooldown_by_rule
                    .get(item.rule.id.as_str())
                    .copied()
                    .unwrap_or(0);
                build_rule_summary(item, pending_cooldown_n)
            })
            .collect();

        let (active_rules, candidate_rules, pruned_rules, learned_rules) =
            runtime.store.stage_counts();
        let mut recent_evolution = runtime.store.evolution_log.clone();
        recent_evolution.reverse();
        recent_evolution.truncate(20);

        let evolution = ReflexEvolutionSummary {
            auto_train_enabled: self.auto_train_enabled,
            last_run_at: runtime.store.trainer.last_run_at,
            last_consolidate_at: runtime.store.trainer.last_consolidate_at,
            active_rules,
            candidate_rules,
            pruned_rules,
            learned_rules,
            uncovered_pain_points: runtime.store.trainer.uncovered_pain_points.clone(),
            recent_evolution,
            last_error: runtime.store.trainer.last_error.clone(),
        };

        let response = ReflexAuditResponse {
            enabled: self.enabled,
            shadow_rate: self.shadow_rate,
            window: window_label.to_owned(),
            generated_at: now_ts,
            pack_id: runtime.compiled.pack_id.clone(),
            pack_hash: runtime.compiled.pack_hash.clone(),
            pack_source: runtime.pack_source.clone(),
            rules,
            audit,
            rule_clusters,
            h2,
            recent_events,
            evolution,
            bayesian_audit,
        };

        if let Ok(mut guard) = self.audit_response_cache.lock() {
            guard.insert(
                cache_key,
                CachedAuditResponse {
                    policy_fingerprint: runtime.policy_fingerprint.clone(),
                    last_run_at: runtime.store.trainer.last_run_at,
                    eval_ledger_len,
                    freshness_key,
                    generated_at: now_ts,
                    response: response.clone(),
                },
            );
        }

        Ok(response)
    }

    /// Read-only isolated detail view for a single reflex arc (`rule_id`),
    /// returning its full rule definition, per-rule Bayesian posterior & Sankey
    /// flow, up to `AUDIT_RECENT_EVENTS_LIMIT` recent triggers exclusively for
    /// this rule (queried via `history_records_reflex_activity`), and all
    /// evolution events belonging to this rule without global truncation.
    pub(super) fn rule_detail_user_db(
        &self,
        user_id: &str,
        connection: &Connection,
        rule_id: &str,
        window: &str,
    ) -> Result<ReflexRuleDetailResponse, ApiError> {
        let runtime = self.runtime_for_user(connection, user_id)?;
        let Some(item) = runtime.store.rules.iter().find(|r| r.rule.id == rule_id) else {
            return Err(ApiError::not_found(format!(
                "reflex rule `{rule_id}` not found"
            )));
        };

        let now_ts = now();
        let (window_label, cutoff) = resolve_audit_window(window, now_ts);
        let eval_ledger = self.take_or_load_eval_ledger(connection, user_id)?;
        let bayesian_audit = build_bayesian_audit_summary(
            connection,
            &runtime.store,
            &eval_ledger,
            cutoff,
            resolve_cooldown_secs(),
        )?;

        let bayesian_rule = bayesian_audit
            .rules
            .into_iter()
            .find(|row| row.rule_id == rule_id);
        let pending_cooldown_n = bayesian_rule
            .as_ref()
            .map(|row| row.window_pending_cooldown)
            .unwrap_or(0);
        let rule = build_rule_summary(item, pending_cooldown_n);
        let recent_events =
            query_rule_recent_events(connection, cutoff, rule_id, AUDIT_RECENT_EVENTS_LIMIT)?;

        let mut evolution_events: Vec<EvolutionEvent> = runtime
            .store
            .evolution_log
            .iter()
            .filter(|ev| ev.rule_id == rule_id)
            .cloned()
            .collect();
        evolution_events.reverse();

        Ok(ReflexRuleDetailResponse {
            enabled: self.enabled,
            shadow_rate: self.shadow_rate,
            window: window_label.to_owned(),
            generated_at: now_ts,
            pack_id: runtime.compiled.pack_id.clone(),
            pack_hash: runtime.compiled.pack_hash.clone(),
            pack_source: runtime.pack_source.clone(),
            engine: bayesian_audit.engine,
            rule,
            bayesian_rule,
            recent_events,
            evolution_events,
        })
    }
}

fn resolve_audit_window(window: &str, now_ts: i64) -> (&'static str, i64) {
    match window {
        "24h" => ("24h", now_ts.saturating_sub(86_400)),
        "7d" => ("7d", now_ts.saturating_sub(7 * 86_400)),
        _ => ("30d", now_ts.saturating_sub(30 * 86_400)),
    }
}

fn build_rule_summary(item: &ManagedReflexRule, pending_cooldown_n: usize) -> ReflexRuleSummary {
    ReflexRuleSummary {
        id: item.rule.id.clone(),
        description: item.rule.description.clone(),
        condition: item.rule.condition.clone(),
        prompt: item.rule.prompt.clone(),
        max_lag: item.rule.max_lag,
        refractory_events: item.rule.refractory_events,
        max_fires_per_session: item.rule.max_fires_per_session,
        cancel_if: item.rule.cancel_if.clone(),
        decision_gate: item.rule.decision_gate.clone(),
        origin: item.origin,
        stage: item.stage,
        shadow_rate: item.shadow_rate,
        apply_prob: item.effective_apply_prob(),
        p_better: item.bayesian.p_better(),
        created_at: item.created_at,
        updated_at: item.updated_at,
        source_cluster_id: item.source_cluster_id.clone(),
        pruned_reason: item.pruned_reason.clone(),
        offline_replay: item.offline_replay.clone(),
        bayesian: BayesianRuleSnapshot {
            alpha_t: item.bayesian.alpha_t,
            beta_t: item.bayesian.beta_t,
            alpha_c: item.bayesian.alpha_c,
            beta_c: item.bayesian.beta_c,
            derailed_alpha_t: item.bayesian.derailed_alpha_t,
            derailed_beta_t: item.bayesian.derailed_beta_t,
            derailed_alpha_c: item.bayesian.derailed_alpha_c,
            derailed_beta_c: item.bayesian.derailed_beta_c,
            n_t: item.bayesian.n_t,
            n_c: item.bayesian.n_c,
            resolved_sum_t: item.bayesian.resolved_sum_t,
            stuck_sum_t: item.bayesian.stuck_sum_t,
            derailed_sum_t: item.bayesian.derailed_sum_t,
            resolved_sum_c: item.bayesian.resolved_sum_c,
            stuck_sum_c: item.bayesian.stuck_sum_c,
            derailed_sum_c: item.bayesian.derailed_sum_c,
            unobservable_n: item.bayesian.unobservable_n,
            pending_cooldown_n,
        },
    }
}

pub(super) fn query_rule_recent_events(
    connection: &Connection,
    cutoff: i64,
    rule_id: &str,
    limit: usize,
) -> Result<Vec<RecentReflexEvent>, ApiError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(AUDIT_RECENT_EVENTS_LIMIT as i64);
    let mut stmt = connection.prepare(
        "SELECT h.id, h.thread_id, COALESCE(t.title, ''), h.payload, h.created_at
         FROM history_records h INDEXED BY history_records_reflex_activity
         LEFT JOIN threads t ON t.id = h.thread_id
         WHERE h.created_at >= ?1
           AND h.kind = 'activity'
           AND json_valid(h.payload)
           AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
           AND json_extract(h.payload, '$.type') = 'reflex_feedback'
           AND json_extract(h.payload, '$.reflex_id') = ?2
         ORDER BY h.created_at DESC, h.id DESC
         LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(params![cutoff, rule_id, limit_i64], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut out = Vec::with_capacity(rows.len());
    for (record_id, thread_id, thread_title, payload_raw, created_at) in rows {
        let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) else {
            continue;
        };
        let shadow_scope = payload
            .get("shadow_scope")
            .and_then(Value::as_str)
            .unwrap_or("");
        out.push(RecentReflexEvent {
            record_id,
            thread_id,
            thread_title,
            created_at,
            reflex_id: payload
                .get("reflex_id")
                .and_then(Value::as_str)
                .unwrap_or(rule_id)
                .to_owned(),
            hint_id: payload
                .get("hint_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            status: payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            based_on_seq: payload
                .get("based_on_seq")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            current_seq: payload
                .get("current_seq")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            apply_prob: payload
                .get("apply_prob")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 1.0)),
            shadow_scope: (!shadow_scope.is_empty()).then(|| shadow_scope.to_owned()),
        });
    }
    Ok(out)
}

pub(super) fn resolve_root_thread_id(
    connection: &Connection,
    thread_id: &str,
) -> Result<String, ApiError> {
    let found: Option<String> = connection
        .query_row(
            "WITH RECURSIVE up(id, parent_thread_id, depth) AS (
               SELECT id, parent_thread_id, 0 FROM threads WHERE id = ?1
               UNION ALL
               SELECT t.id, t.parent_thread_id, up.depth + 1
               FROM up
               JOIN threads t ON t.id = up.parent_thread_id
               WHERE up.parent_thread_id IS NOT NULL AND up.depth < 32
             )
             SELECT id FROM up ORDER BY depth DESC LIMIT 1",
            [thread_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| thread_id.to_owned()))
}

pub(super) fn load_root_assignment_state(
    connection: &Connection,
    root_thread_id: &str,
) -> Result<RootAssignmentState, ApiError> {
    let existing: Option<(String, i64)> = connection
        .query_row(
            "SELECT payload, created_at FROM history_records INDEXED BY history_records_reflex_activity
             WHERE thread_id = ?1
               AND kind = 'activity'
               AND json_valid(payload)
               AND json_extract(payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(payload, '$.type') = 'reflex_assignment'
             ORDER BY id ASC LIMIT 1",
            [root_thread_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    if let Some((payload_raw, created_at)) = existing {
        let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) else {
            return Ok(RootAssignmentState::Ineligible {
                already_persisted: true,
            });
        };
        let eligible = payload
            .get("eligible")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !eligible {
            return Ok(RootAssignmentState::Ineligible {
                already_persisted: true,
            });
        }
        let Some(arm) = payload
            .get("arm")
            .and_then(Value::as_str)
            .and_then(ExperimentArm::from_str_opt)
        else {
            return Ok(RootAssignmentState::Ineligible {
                already_persisted: true,
            });
        };
        let shadow_rate = payload
            .get("shadow_rate")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(DEFAULT_SHADOW_RATE);
        let pack_id = payload
            .get("pack_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let pack_hash = payload
            .get("pack_hash")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        return Ok(RootAssignmentState::Assigned(AssignmentRecord {
            root_thread_id: root_thread_id.to_owned(),
            arm,
            shadow_rate,
            eligible: true,
            ineligible_reason: None,
            pack_id,
            pack_hash,
            assigned_at: created_at,
        }));
    }

    // No assignment exists yet: check whether this root subtree already has
    // prior execution history (reasoning_audits, response_output, tool_output,
    // or reflex_feedback). Legacy pre-existing roots must NOT be retroactively
    // enrolled into the Pre-Trigger ITT cohort.
    let has_preexisting: bool = connection.query_row(
        "WITH RECURSIVE sub(id, depth) AS MATERIALIZED (
           SELECT id, 0 FROM threads WHERE id = ?1
           UNION ALL
           SELECT t.id, sub.depth + 1
           FROM sub
           JOIN threads t ON t.parent_thread_id = sub.id
           WHERE sub.depth < 32
         )
         SELECT
           EXISTS(SELECT 1 FROM reasoning_audits a WHERE a.thread_id IN (SELECT id FROM sub) LIMIT 1)
           OR EXISTS(
             SELECT 1 FROM history_records h
             WHERE h.thread_id IN (SELECT id FROM sub)
               AND h.kind IN ('response_output', 'tool_output')
             LIMIT 1
           )
           OR EXISTS(
             SELECT 1 FROM history_records h INDEXED BY history_records_reflex_activity
             WHERE h.thread_id IN (SELECT id FROM sub)
               AND h.kind = 'activity'
               AND json_valid(h.payload)
               AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(h.payload, '$.type') = 'reflex_feedback'
             LIMIT 1
           )",
        [root_thread_id],
        |row| row.get(0),
    )?;
    if has_preexisting {
        Ok(RootAssignmentState::Ineligible {
            already_persisted: false,
        })
    } else {
        Ok(RootAssignmentState::FreshEligible)
    }
}

pub(super) fn persist_assignment(
    tx: &Connection,
    record: &AssignmentRecord,
) -> Result<Option<i64>, ApiError> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM history_records INDEXED BY history_records_reflex_activity
           WHERE thread_id = ?1
             AND kind = 'activity'
             AND json_valid(payload)
             AND json_extract(payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
             AND json_extract(payload, '$.type') = 'reflex_assignment'
           LIMIT 1
         )",
        [record.root_thread_id.as_str()],
        |row| row.get(0),
    )?;
    if exists {
        return Ok(None);
    }
    let mut payload = json!({
        "type": ASSIGNMENT_TYPE,
        "version": 1,
        "eligible": record.eligible,
        "root_thread_id": record.root_thread_id,
        "arm": if record.eligible { record.arm.as_str() } else { "legacy_ineligible" },
        "shadow_rate": record.shadow_rate,
        "pack_id": record.pack_id,
        "pack_hash": record.pack_hash,
    });
    if let Some(reason) = record.ineligible_reason.as_ref()
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert(
            "ineligible_reason".to_owned(),
            Value::String(reason.clone()),
        );
    }
    let id = persist_history_record(
        tx,
        HistoryRecordInsert {
            thread_id: &record.root_thread_id,
            kind: "activity",
            payload: &payload,
            created_at: record.assigned_at,
        },
    )?;
    Ok(Some(id))
}

pub(super) fn persist_feedback(
    tx: &Connection,
    thread_id: &str,
    root_thread_id: &str,
    experiment_arm_label: &str,
    pack_id: &str,
    pack_hash: &str,
    records: &[FeedbackRecord],
) -> Result<Option<i64>, ApiError> {
    let mut last_id = None;
    for record in records {
        let status = feedback_status_str(record.status);
        let payload = json!({
            "type": FEEDBACK_TYPE,
            "hint_id": record.hint.hint_id,
            "reflex_id": record.hint.reflex_id,
            "status": status,
            "based_on_seq": record.hint.based_on_seq,
            "max_lag": record.hint.max_lag,
            "current_seq": record.current_seq,
            "ack_seq": record.ack_seq,
            "pack_id": pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": root_thread_id,
            "experiment_arm": experiment_arm_label,
            "shadow_scope": record.shadow_scope,
            "apply_prob": record.apply_prob,
            "prompt": record.hint.prompt,
        });
        let id = persist_history_record(
            tx,
            HistoryRecordInsert {
                thread_id,
                kind: "activity",
                payload: &payload,
                created_at: record.created_at,
            },
        )?;
        last_id = Some(id);
    }
    Ok(last_id)
}

pub(super) fn format_hint_block(hint: &Hint) -> String {
    format!("[reflex · {}] {}", hint.reflex_id, hint.prompt.trim())
}

fn make_session_start_event(
    session_id: &str,
    root_thread_id: Option<&str>,
    pack_hash: Option<&str>,
    ts_ms: u64,
) -> Event {
    let mut meta = BTreeMap::new();
    meta.insert("session_id".to_owned(), session_id.to_owned());
    if let Some(root_id) = root_thread_id {
        meta.insert("root_thread_id".to_owned(), root_id.to_owned());
    }
    if let Some(hash) = pack_hash {
        meta.insert("pack_hash".to_owned(), hash.to_owned());
    }
    Event {
        seq: 1,
        ts_ms,
        kind: EventKind::SessionStart {
            goal: String::new(),
            cwd: String::new(),
            meta,
        },
    }
}

pub(super) fn build_thread_tape(
    connection: &Connection,
    thread_id: &str,
) -> Result<Vec<Event>, ApiError> {
    let rows = load_records_after(connection, thread_id, 0)?;
    let worker_durations = load_worker_call_durations(connection, thread_id).unwrap_or_default();
    let root_id = resolve_root_thread_id(connection, thread_id)?;
    let mut next_seq = 1_u64;
    let mut call_tools: HashMap<String, CallContext> = HashMap::new();
    let mut events = Vec::with_capacity(rows.len());
    for (record_id, kind, payload_raw, created_at) in rows {
        let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) else {
            continue;
        };
        let dur = if kind == "tool_output" {
            worker_durations.lookup(record_id, payload.get("call_id").and_then(Value::as_str))
        } else {
            None
        };
        if let Some(event) = convert_history_record(
            &mut next_seq,
            &mut call_tools,
            &kind,
            &payload,
            created_at,
            dur,
        ) {
            events.push(event);
        }
    }
    if events.is_empty() {
        return Ok(events);
    }
    let first_ts_ms = events[0].ts_ms;
    let mut tape = Vec::with_capacity(events.len() + 1);
    tape.push(make_session_start_event(
        thread_id,
        Some(&root_id),
        None,
        first_ts_ms,
    ));
    tape.extend(events);
    Ok(tape)
}

pub(super) fn thread_has_reflex_feedback(
    connection: &Connection,
    thread_id: &str,
) -> Result<bool, ApiError> {
    Ok(connection.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM history_records INDEXED BY history_records_reflex_activity
           WHERE thread_id = ?1
             AND kind = 'activity'
             AND json_valid(payload)
             AND json_extract(payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
             AND json_extract(payload, '$.type') = 'reflex_feedback'
           LIMIT 1
         )",
        [thread_id],
        |row| row.get(0),
    )?)
}

/// Shared audit-tape sampling entrypoint used by both `/api/reflex/audit`
/// (`audit_user_db`) and the offline trainer (`reflex_trainer`) so both see
/// the exact same thread window (`AUDIT_MAX_THREADS`) and `pack_hash`-verified
/// tapes.
#[cfg(test)]
pub(super) fn collect_audit_tapes_in_window(
    connection: &Connection,
    cutoff: i64,
) -> Result<(Vec<AuditTape>, Vec<RecentReflexEvent>), ApiError> {
    let mut threads_stmt = connection.prepare(
        "SELECT id, title FROM threads WHERE updated_at >= ? ORDER BY updated_at DESC LIMIT ?",
    )?;
    let candidate_threads: Vec<(String, String)> = threads_stmt
        .query_map(params![cutoff, AUDIT_MAX_THREADS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut tapes: Vec<AuditTape> = Vec::new();
    let mut recent_events: Vec<RecentReflexEvent> = Vec::new();

    for (thread_id, thread_title) in candidate_threads {
        if !thread_has_reflex_feedback(connection, &thread_id)? {
            continue;
        }
        let (tape, thread_events) = build_audit_tape(connection, &thread_id, &thread_title)?;
        if !tape.events.is_empty() {
            tapes.push(tape);
        }
        recent_events.extend(thread_events);
    }

    recent_events.sort_by_key(|a| std::cmp::Reverse((a.created_at, a.record_id)));
    recent_events.truncate(AUDIT_RECENT_EVENTS_LIMIT);
    Ok((tapes, recent_events))
}

/// Filters tapes via a two-pass per-feedback chronological scan so each
/// `(root_thread_id, rule_id)` retains its globally earliest eligible exposure
/// ranked by `(created_at, record_id, thread_id, ev_idx)` across all threads
/// in the root tree — never distorted by another rule's earlier firing on a
/// sibling thread.
///
/// Candidate-within-treatment shadows (`shadow_scope == "candidate_within_treatment"`)
/// are isolated into `RuleClusterCounts.candidate_within_treatment_shadow_n`
/// and never mixed into the root-level `root_control` shadow pool.
///
/// Segments whose `SessionStart.pack_hash` does not match `compiled_pack_hash`
/// are passed through untouched so upstream `audit_tapes` accounts for them in
/// `mismatched_pack_tapes_skipped`, without polluting winner selection or
/// `RuleClusterCounts`.
#[cfg(test)]
pub(super) fn cluster_audit_tapes_by_root_first_exposure(
    tapes: &[AuditTape],
    compiled_pack_hash: Option<&str>,
) -> (Vec<Vec<Event>>, BTreeMap<String, RuleClusterCounts>) {
    let root_ids: Vec<String> = tapes
        .iter()
        .map(|tape| {
            tape.events
                .iter()
                .find_map(|ev| match &ev.kind {
                    EventKind::SessionStart { meta, .. } => meta
                        .get("root_thread_id")
                        .or_else(|| meta.get("session_id"))
                        .cloned(),
                    _ => None,
                })
                .unwrap_or_else(|| tape.thread_id.clone())
        })
        .collect();

    // Pass 1: find the globally earliest eligible exposure `(tape_idx, ev_idx)`
    // per `(root_id, reflex_id)` using each feedback's own `(created_at, record_id)`.
    type FeedbackRank<'a> = (i64, i64, &'a str, usize);
    let mut winners: HashMap<(String, String), (FeedbackRank<'_>, (usize, usize))> = HashMap::new();

    for (tape_idx, tape) in tapes.iter().enumerate() {
        let root_id = &root_ids[tape_idx];
        let mut current_segment_matches_pack = true;
        for (ev_idx, ev) in tape.events.iter().enumerate() {
            if let EventKind::SessionStart { meta, .. } = &ev.kind {
                current_segment_matches_pack = match compiled_pack_hash {
                    Some(expected) => meta
                        .get("pack_hash")
                        .is_none_or(|hash| hash.as_str() == expected),
                    None => true,
                };
            }
            if !current_segment_matches_pack {
                continue;
            }
            if let EventKind::HintFeedback {
                hint_id,
                reflex_id,
                status,
                ..
            } = &ev.kind
            {
                if *status == HintFeedbackStatus::ShadowWithheld
                    && tape.candidate_within_treatment_hint_ids.contains(hint_id)
                {
                    continue;
                }
                if !matches!(
                    status,
                    HintFeedbackStatus::Delivered | HintFeedbackStatus::ShadowWithheld
                ) {
                    continue;
                }
                let (created_at, record_id) = tape
                    .feedback_order
                    .get(&ev_idx)
                    .copied()
                    .unwrap_or_else(|| {
                        (i64::try_from(ev.ts_ms / 1000).unwrap_or(i64::MAX), i64::MAX)
                    });
                let rank: FeedbackRank<'_> =
                    (created_at, record_id, tape.thread_id.as_str(), ev_idx);
                let key = (root_id.clone(), reflex_id.clone());
                match winners.get_mut(&key) {
                    Some((best_rank, best_loc)) if rank < *best_rank => {
                        *best_rank = rank;
                        *best_loc = (tape_idx, ev_idx);
                    }
                    Some(_) => {}
                    None => {
                        winners.insert(key, (rank, (tape_idx, ev_idx)));
                    }
                }
            }
        }
    }

    // Pass 2: retain only winning exposures and compute distinct root counts.
    let mut treatment_roots: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut shadow_roots: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut candidate_within_treatment_shadow_n: BTreeMap<String, usize> = BTreeMap::new();
    let mut filtered_tapes = Vec::with_capacity(tapes.len());

    for (tape_idx, tape) in tapes.iter().enumerate() {
        let root_id = &root_ids[tape_idx];
        let mut out_tape = Vec::with_capacity(tape.events.len());
        let mut current_segment_matches_pack = true;
        for (ev_idx, ev) in tape.events.iter().enumerate() {
            if let EventKind::SessionStart { meta, .. } = &ev.kind {
                current_segment_matches_pack = match compiled_pack_hash {
                    Some(expected) => meta
                        .get("pack_hash")
                        .is_none_or(|hash| hash.as_str() == expected),
                    None => true,
                };
            }
            if current_segment_matches_pack
                && let EventKind::HintFeedback {
                    hint_id,
                    reflex_id,
                    status,
                    ..
                } = &ev.kind
            {
                if *status == HintFeedbackStatus::ShadowWithheld
                    && tape.candidate_within_treatment_hint_ids.contains(hint_id)
                {
                    *candidate_within_treatment_shadow_n
                        .entry(reflex_id.clone())
                        .or_insert(0) += 1;
                    continue;
                }
                if matches!(
                    status,
                    HintFeedbackStatus::Delivered | HintFeedbackStatus::ShadowWithheld
                ) {
                    let is_winner = winners
                        .get(&(root_id.clone(), reflex_id.clone()))
                        .is_some_and(|&(_, loc)| loc == (tape_idx, ev_idx));
                    if !is_winner {
                        continue;
                    }
                    match status {
                        HintFeedbackStatus::Delivered => {
                            treatment_roots
                                .entry(reflex_id.clone())
                                .or_default()
                                .insert(root_id.clone());
                        }
                        HintFeedbackStatus::ShadowWithheld => {
                            shadow_roots
                                .entry(reflex_id.clone())
                                .or_default()
                                .insert(root_id.clone());
                        }
                        HintFeedbackStatus::DroppedStale => {}
                    }
                }
            }
            out_tape.push(ev.clone());
        }
        filtered_tapes.push(out_tape);
    }

    let mut all_rules: HashSet<String> = HashSet::new();
    all_rules.extend(treatment_roots.keys().cloned());
    all_rules.extend(shadow_roots.keys().cloned());
    all_rules.extend(candidate_within_treatment_shadow_n.keys().cloned());
    let mut counts = BTreeMap::new();
    for rule_id in all_rules {
        counts.insert(
            rule_id.clone(),
            RuleClusterCounts {
                distinct_treatment_roots: treatment_roots.get(&rule_id).map_or(0, HashSet::len),
                distinct_shadow_roots: shadow_roots.get(&rule_id).map_or(0, HashSet::len),
                candidate_within_treatment_shadow_n: candidate_within_treatment_shadow_n
                    .get(&rule_id)
                    .copied()
                    .unwrap_or(0),
            },
        );
    }
    (filtered_tapes, counts)
}

/// Unified root-clustered Shadow RCT audit shared by both `/api/reflex/audit`
/// (`audit_user_db`) and the autonomous offline trainer (`reflex_trainer`) so
/// UI verdicts and background promotion/pruning decisions stay 100% consistent.
#[cfg(test)]
pub(super) fn audit_tapes_root_clustered(
    compiled: &CompiledPack,
    tapes: &[AuditTape],
    config: &AuditConfig,
) -> Result<(AuditReport, BTreeMap<String, RuleClusterCounts>), ApiError> {
    let (clustered_tapes, rule_clusters) =
        cluster_audit_tapes_by_root_first_exposure(tapes, Some(compiled.pack_hash.as_str()));
    let mut audit = audit_tapes(compiled, &clustered_tapes, config)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    for rule_audit in &mut audit.rules {
        let clusters = rule_clusters
            .get(&rule_audit.rule_id)
            .copied()
            .unwrap_or_default();
        if clusters.distinct_treatment_roots < config.min_samples
            || clusters.distinct_shadow_roots < config.min_samples
        {
            rule_audit.verdict = RuleVerdict::Collecting;
        }
    }
    Ok((audit, rule_clusters))
}

#[derive(Debug, Default)]
struct WorkerCallDurations {
    by_output_record_id: HashMap<i64, u64>,
    by_call_id: HashMap<String, u64>,
}

impl WorkerCallDurations {
    fn lookup(&self, output_record_id: i64, call_id: Option<&str>) -> Option<u64> {
        if let Some(&ms) = self.by_output_record_id.get(&output_record_id) {
            return Some(ms);
        }
        call_id.and_then(|cid| self.by_call_id.get(cid).copied())
    }
}

fn load_worker_call_durations(
    connection: &Connection,
    thread_id: &str,
) -> Result<WorkerCallDurations, ApiError> {
    let mut stmt = connection.prepare(
        "SELECT output_record_id, responses_call_id, created_at, started_at, completed_at
         FROM worker_calls
         WHERE thread_id = ?1 AND completed_at IS NOT NULL",
    )?;
    let mut durations = WorkerCallDurations::default();
    let rows = stmt.query_map([thread_id], |row| {
        Ok((
            row.get::<_, Option<i64>>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, Option<i64>>(3)?,
            row.get::<_, Option<i64>>(4)?,
        ))
    })?;
    for row in rows {
        let (output_record_id, call_id, created_at, started_at, completed_at) = row?;
        let Some(end) = completed_at else {
            continue;
        };
        let start = started_at.unwrap_or(created_at);
        let dur_ms = (end.saturating_sub(start).max(0) as u64).saturating_mul(1000);
        if let Some(rec_id) = output_record_id {
            durations.by_output_record_id.insert(rec_id, dur_ms);
        }
        if !call_id.is_empty() {
            durations.by_call_id.insert(call_id, dur_ms);
        }
    }
    Ok(durations)
}

fn load_turn_metrics_snapshot(
    connection: &Connection,
    root_thread_id: &str,
    thread_id: &str,
) -> Result<TurnMetricsSnapshot, ApiError> {
    let mut subthread_count: u32 = 0;
    let mut preset_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut stmt = connection.prepare(
        "WITH RECURSIVE descendants(id, preset_name) AS (
           SELECT id, preset_name FROM threads WHERE parent_thread_id = ?1
           UNION ALL
           SELECT t.id, t.preset_name
           FROM threads t
           JOIN descendants d ON t.parent_thread_id = d.id
         )
         SELECT COALESCE(preset_name, '') FROM descendants",
    )?;
    let rows = stmt.query_map([root_thread_id], |row| row.get::<_, String>(0))?;
    for row in rows {
        let preset = row?;
        subthread_count = subthread_count.saturating_add(1);
        let trimmed = preset.trim();
        if !trimmed.is_empty() {
            let entry = preset_counts.entry(trimmed.to_owned()).or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }

    let compaction_count: u32 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records WHERE thread_id = ?1 AND kind = 'checkpoint'",
            [thread_id],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u32;

    let turn_cost_usd_nanos: u64 = connection
        .query_row(
            "SELECT COALESCE(SUM(cost_usd_nanos), 0)
             FROM reasoning_audits
             WHERE thread_id = ?1 AND cost_usd_nanos IS NOT NULL",
            [thread_id],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;

    Ok(TurnMetricsSnapshot {
        subthread_count,
        preset_counts,
        compaction_count,
        turn_cost_usd_nanos,
    })
}

fn build_cold_session(
    connection: &Connection,
    user_id: &str,
    thread_id: &str,
    compiled: &CompiledPack,
) -> Result<ThreadReflexSession, ApiError> {
    let root_id = resolve_root_thread_id(connection, thread_id)?;
    // Load the complete protocol record stream (`id ASC`) rather than a truncated
    // tail window so online `seq` and `hint_id` match offline `build_audit_tape`
    // 1:1 even on long threads (>128 protocol records).
    let rows = load_records_after(connection, thread_id, 0)?;
    let worker_durations = load_worker_call_durations(connection, thread_id).unwrap_or_default();

    // Only keep hints triggered on or after the latest response_output (the
    // live turn's trailing tool outputs / inputs) so pre-Reflex historical
    // threads never emit bogus `dropped_stale` records on cold load.
    let live_boundary_id = rows
        .iter()
        .rev()
        .find(|(_, kind, _, _)| kind == "response_output")
        .map(|(id, _, _, _)| *id)
        .unwrap_or(0);

    let first_ts_ms = rows
        .first()
        .map(|(_, _, _, created_at)| ((*created_at).max(0) as u64).saturating_mul(1000))
        .unwrap_or_else(|| (now().max(0) as u64).saturating_mul(1000));

    let mut hidden = HiddenState::init(compiled);
    // Align online `seq` contract 1:1 with offline audit tapes: seq = 1 is SessionStart,
    // real history records start at seq = 2.
    let session_start = make_session_start_event(thread_id, Some(&root_id), None, first_ts_ms);
    let _ = hidden.step(compiled, &session_start);
    let mut next_seq = 1_u64;
    let mut call_tools: HashMap<String, CallContext> = HashMap::new();
    let mut last_record_id = 0_i64;
    let mut cleared_historical_outbox = false;

    for (record_id, kind, payload_raw, created_at) in rows {
        if !cleared_historical_outbox && record_id >= live_boundary_id {
            hidden.outbox.clear();
            hidden.in_flight_by_rule.clear();
            cleared_historical_outbox = true;
        }
        if let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) {
            let dur = if kind == "tool_output" {
                worker_durations.lookup(record_id, payload.get("call_id").and_then(Value::as_str))
            } else {
                None
            };
            if let Some(event) = convert_history_record(
                &mut next_seq,
                &mut call_tools,
                &kind,
                &payload,
                created_at,
                dur,
            ) {
                let ack_info = match &event.kind {
                    EventKind::HintFeedback {
                        hint_id, reflex_id, ..
                    } => Some((hint_id.clone(), reflex_id.clone(), event.seq)),
                    _ => None,
                };
                let _ = hidden.step(compiled, &event);
                if let Some((acked_hint_id, acked_reflex_id, ack_seq)) = ack_info {
                    hidden.outbox.retain(|h| {
                        h.hint_id != acked_hint_id
                            && !(h.reflex_id == acked_reflex_id && h.based_on_seq <= ack_seq)
                    });
                }
            }
        }
        last_record_id = record_id;
    }

    let gate_evaluator: Option<Arc<dyn DecisionGateEvaluator>> =
        tokio::runtime::Handle::try_current()
            .ok()
            .and_then(|handle| {
                upstreams::account(connection)
                    .ok()
                    .flatten()
                    .and_then(|upstream| {
                        NormDecisionGateEvaluator::from_upstream(&upstream, user_id, handle)
                    })
                    .map(|eval| Arc::new(eval) as Arc<dyn DecisionGateEvaluator>)
            });

    let worker = AsyncReflexWorker::spawn_with_gate(compiled.clone(), Some(hidden), gate_evaluator)
        .map_err(|err| ApiError::internal(err.to_string()))?;

    Ok(ThreadReflexSession {
        pack_hash: compiled.pack_hash.clone(),
        worker,
        last_record_id,
        next_seq,
        call_tools,
        last_turn_metrics: None,
        last_touched: now(),
    })
}

fn load_records_after(
    connection: &Connection,
    thread_id: &str,
    after_id: i64,
) -> Result<Vec<(i64, String, String, i64)>, ApiError> {
    let mut stmt = connection.prepare(
        "SELECT id, kind, payload, created_at FROM history_records
         WHERE thread_id=? AND id>?
           AND (kind IN ('input','response_output','tool_output','checkpoint')
                OR (kind='activity' AND json_extract(payload,'$.type')=?))
         ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map(params![thread_id, after_id, FEEDBACK_TYPE], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(super) fn build_audit_tape(
    connection: &Connection,
    thread_id: &str,
    thread_title: &str,
) -> Result<(AuditTape, Vec<RecentReflexEvent>), ApiError> {
    let rows = load_records_after(connection, thread_id, 0)?;
    let worker_durations = load_worker_call_durations(connection, thread_id).unwrap_or_default();
    let root_id = resolve_root_thread_id(connection, thread_id)?;
    let mut next_seq = 1_u64;
    let mut call_tools: HashMap<String, CallContext> = HashMap::new();
    type AuditEventRow = (Event, Option<String>, Option<(i64, i64)>);
    let mut events_with_pack: Vec<AuditEventRow> = Vec::with_capacity(rows.len());
    let mut recent = Vec::new();
    let mut distinct_pack_hashes: Vec<String> = Vec::new();
    let mut candidate_within_treatment_hint_ids: HashSet<String> = HashSet::new();

    for (record_id, kind, payload_raw, created_at) in rows {
        let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) else {
            continue;
        };
        let mut feedback_pack_hash: Option<String> = None;
        let mut feedback_pos: Option<(i64, i64)> = None;
        if kind == "activity" && payload.get("type").and_then(Value::as_str) == Some(FEEDBACK_TYPE)
        {
            let hash = payload
                .get("pack_hash")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .unwrap_or("legacy-unversioned")
                .to_owned();
            if !distinct_pack_hashes.contains(&hash) {
                distinct_pack_hashes.push(hash.clone());
            }
            feedback_pack_hash = Some(hash);
            feedback_pos = Some((created_at, record_id));
            let hint_id = payload
                .get("hint_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let status = payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let shadow_scope = payload
                .get("shadow_scope")
                .and_then(Value::as_str)
                .unwrap_or("");
            let is_candidate_within_treatment =
                status == "shadow_withheld" && shadow_scope == "candidate_within_treatment";
            if is_candidate_within_treatment && !hint_id.is_empty() {
                candidate_within_treatment_hint_ids.insert(hint_id.clone());
            }
            recent.push(RecentReflexEvent {
                record_id,
                thread_id: thread_id.to_owned(),
                thread_title: thread_title.to_owned(),
                created_at,
                reflex_id: payload
                    .get("reflex_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                hint_id,
                status,
                based_on_seq: payload
                    .get("based_on_seq")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                current_seq: payload
                    .get("current_seq")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                apply_prob: payload
                    .get("apply_prob")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.0, 1.0)),
                shadow_scope: (!shadow_scope.is_empty()).then(|| shadow_scope.to_owned()),
            });
        }
        let dur = if kind == "tool_output" {
            worker_durations.lookup(record_id, payload.get("call_id").and_then(Value::as_str))
        } else {
            None
        };
        if let Some(event) = convert_history_record(
            &mut next_seq,
            &mut call_tools,
            &kind,
            &payload,
            created_at,
            dur,
        ) {
            events_with_pack.push((event, feedback_pack_hash, feedback_pos));
        }
    }

    if events_with_pack.is_empty() {
        return Ok((
            AuditTape {
                thread_id: thread_id.to_owned(),
                feedback_order: HashMap::new(),
                candidate_within_treatment_hint_ids,
                events: Vec::new(),
            },
            recent,
        ));
    }

    let mut feedback_order = HashMap::new();

    // If the thread's feedback all belongs to one pack_hash (the normal case),
    // emit one SessionStart with that exact pack_hash so upstream `audit_tapes`
    // verifies pack compatibility genuinely. If a hot-reload changed pack_hash
    // mid-thread, split into pack-scoped segments so stale segments are accounted
    // in `mismatched_pack_tapes_skipped` instead of contaminating the live pack.
    if distinct_pack_hashes.len() <= 1 {
        let pack_hash = distinct_pack_hashes.first().map(String::as_str);
        let first_ts_ms = events_with_pack[0].0.ts_ms;
        let mut tape = Vec::with_capacity(events_with_pack.len() + 1);
        tape.push(make_session_start_event(
            thread_id,
            Some(&root_id),
            pack_hash,
            first_ts_ms,
        ));
        for (ev, _, pos) in events_with_pack {
            let ev_idx = tape.len();
            if let Some(order) = pos {
                feedback_order.insert(ev_idx, order);
            }
            tape.push(ev);
        }
        return Ok((
            AuditTape {
                thread_id: thread_id.to_owned(),
                feedback_order,
                candidate_within_treatment_hint_ids,
                events: tape,
            },
            recent,
        ));
    }

    let mut tape = Vec::with_capacity(events_with_pack.len() + distinct_pack_hashes.len());
    let mut current_hash = distinct_pack_hashes[0].clone();
    let mut seg_idx = 0usize;
    let first_ts_ms = events_with_pack[0].0.ts_ms;
    tape.push(make_session_start_event(
        &format!("{thread_id}#seg{seg_idx}"),
        Some(&root_id),
        Some(&current_hash),
        first_ts_ms,
    ));
    for (ev, ev_hash, pos) in events_with_pack {
        if let Some(next_hash) = ev_hash
            && next_hash != current_hash
        {
            seg_idx += 1;
            current_hash = next_hash;
            tape.push(make_session_start_event(
                &format!("{thread_id}#seg{seg_idx}"),
                Some(&root_id),
                Some(&current_hash),
                ev.ts_ms,
            ));
        }
        let ev_idx = tape.len();
        if let Some(order) = pos {
            feedback_order.insert(ev_idx, order);
        }
        tape.push(ev);
    }
    Ok((
        AuditTape {
            thread_id: thread_id.to_owned(),
            feedback_order,
            candidate_within_treatment_hint_ids,
            events: tape,
        },
        recent,
    ))
}

fn convert_history_record(
    next_seq: &mut u64,
    call_tools: &mut HashMap<String, CallContext>,
    kind: &str,
    payload: &Value,
    created_at: i64,
    worker_duration_ms: Option<u64>,
) -> Option<Event> {
    let ts_ms = (created_at.max(0) as u64).saturating_mul(1000);
    let event_kind = match kind {
        "input" => {
            let text = extract_text_content(payload.get("content")?);
            if text.is_empty() {
                return None;
            }
            EventKind::UserMessage {
                text: take_tail_chars(&text, MAX_TEXT_CHARS),
            }
        }
        "checkpoint" => EventKind::Compaction {},
        "response_output" => match payload.get("type").and_then(Value::as_str) {
            Some("function_call") => {
                let call_id = payload
                    .get("call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let tool = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_owned();
                let args_raw = match payload.get("arguments") {
                    Some(Value::String(text)) => text.clone(),
                    Some(other) => other.to_string(),
                    None => String::new(),
                };
                let args_bytes = args_raw.len();
                let args = take_head_chars(&args_raw, MAX_ARGS_CHARS);
                let target = extract_target(&args_raw);
                if !call_id.is_empty() {
                    call_tools.insert(
                        call_id.clone(),
                        CallContext {
                            tool: tool.clone(),
                            target: target.clone(),
                            args: args.clone(),
                            args_bytes,
                            called_at_ms: ts_ms,
                        },
                    );
                }
                EventKind::ToolCall {
                    call_id,
                    tool,
                    args,
                    target,
                }
            }
            Some("message") => {
                let text = payload
                    .get("content")
                    .map(extract_text_content)
                    .unwrap_or_default();
                if text.is_empty() {
                    return None;
                }
                EventKind::AssistantTurn {
                    text_tail: take_tail_chars(&text, MAX_TEXT_CHARS),
                    tool_calls: Vec::new(),
                }
            }
            _ => return None,
        },
        "tool_output" => {
            let call_id = payload
                .get("call_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let ctx = call_tools.get(&call_id).cloned();
            let tool = ctx
                .as_ref()
                .map(|c| c.tool.clone())
                .unwrap_or_else(|| "tool".to_owned());
            let call_args = ctx.as_ref().map(|c| c.args.clone()).unwrap_or_default();
            let args_bytes = ctx.as_ref().map(|c| c.args_bytes).unwrap_or(0);
            let (exit_code, stdout_tail, stderr_tail, output_duration_ms) =
                parse_tool_output(payload.get("output"));
            let target = ctx
                .as_ref()
                .and_then(|c| c.target.clone())
                .or_else(|| extract_path_from_text(&stderr_tail))
                .or_else(|| extract_path_from_text(&stdout_tail));
            let duration_ms = worker_duration_ms
                .or(output_duration_ms)
                .unwrap_or_else(|| {
                    ctx.as_ref()
                        .map(|c| ts_ms.saturating_sub(c.called_at_ms))
                        .unwrap_or(0)
                });
            EventKind::ToolResult {
                call_id,
                tool,
                exit_code,
                stdout_tail,
                stderr_tail,
                duration_ms,
                target,
                call_args,
                args_bytes,
            }
        }
        "activity" => {
            if payload.get("type").and_then(Value::as_str) != Some(FEEDBACK_TYPE) {
                return None;
            }
            let hint_id = payload.get("hint_id").and_then(Value::as_str)?.to_owned();
            let reflex_id = payload.get("reflex_id").and_then(Value::as_str)?.to_owned();
            let status = match payload.get("status").and_then(Value::as_str)? {
                "delivered" => HintFeedbackStatus::Delivered,
                "dropped_stale" => HintFeedbackStatus::DroppedStale,
                "shadow_withheld" => HintFeedbackStatus::ShadowWithheld,
                _ => return None,
            };
            EventKind::HintFeedback {
                hint_id,
                reflex_id,
                status,
            }
        }
        _ => return None,
    };

    *next_seq += 1;
    Some(Event {
        seq: *next_seq,
        ts_ms,
        kind: event_kind,
    })
}

fn parse_tool_output(output: Option<&Value>) -> (i32, String, String, Option<u64>) {
    let parsed: Option<Value> = match output {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).ok(),
        Some(Value::Object(_)) => output.cloned(),
        _ => None,
    };
    if let Some(Value::Object(map)) = parsed {
        let duration_ms = map.get("duration_ms").and_then(Value::as_u64);
        if let Some(exit) = map.get("exit_code").and_then(Value::as_i64) {
            let stdout = map
                .get("stdout")
                .and_then(Value::as_str)
                .map(|s| take_tail_chars(s, MAX_TEXT_CHARS))
                .unwrap_or_default();
            let stderr = map
                .get("stderr")
                .and_then(Value::as_str)
                .map(|s| take_tail_chars(s, MAX_TEXT_CHARS))
                .unwrap_or_default();
            return (
                exit.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                stdout,
                stderr,
                duration_ms,
            );
        }
        if let Some(error) = map.get("error").and_then(Value::as_str)
            && !error.trim().is_empty()
        {
            return (
                1,
                String::new(),
                take_tail_chars(error, MAX_TEXT_CHARS),
                duration_ms,
            );
        }
        if map.get("ok").and_then(Value::as_bool) == Some(false) {
            return (
                1,
                String::new(),
                take_tail_chars(&Value::Object(map).to_string(), MAX_TEXT_CHARS),
                duration_ms,
            );
        }
        return (
            0,
            take_tail_chars(&Value::Object(map).to_string(), MAX_TEXT_CHARS),
            String::new(),
            duration_ms,
        );
    }
    let raw = match output {
        Some(Value::String(text)) => text.as_str(),
        _ => "",
    };
    (0, take_tail_chars(raw, MAX_TEXT_CHARS), String::new(), None)
}

fn extract_text_content(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn source_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?:^|[\s'"`(=,:;\[{>])((?:\./)?(?:[A-Za-z0-9._-]+/)+[A-Za-z0-9._-]+\.(?:rs|tsx?|jsx?|mjs|cjs|py|go|toml|json|ya?ml|sql|sh|css|html|md)|(?:Cargo\.toml|package\.json|sutra\.json|tsconfig\.json))(?:[:\d]*)?(?:$|[\s'"`),;\]}])"#,
        )
        .expect("source_path_regex must compile")
    })
}

fn is_ignored_path(path: &str) -> bool {
    path.starts_with("/tmp/")
        || path.starts_with("/dev/")
        || path.starts_with("/usr/")
        || path.starts_with("/opt/")
        || path.starts_with("/var/")
        || path.starts_with("/etc/")
        || path.starts_with("http://")
        || path.starts_with("https://")
}

fn is_repo_priority_path(path: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "src/",
        "web/",
        "crates/",
        "packages/",
        "tests/",
        "scripts/",
        ".github/",
        "deploy/",
    ];
    PREFIXES.iter().any(|p| path.starts_with(p))
}

pub(super) fn extract_path_from_text(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let re = source_path_regex();
    let mut first_candidate: Option<String> = None;
    for caps in re.captures_iter(text) {
        let Some(m) = caps.get(1) else {
            continue;
        };
        let normalized = m.as_str().trim_start_matches("./");
        if normalized.is_empty() || is_ignored_path(normalized) {
            continue;
        }
        if is_repo_priority_path(normalized) {
            return Some(normalized.to_owned());
        }
        if first_candidate.is_none() {
            first_candidate = Some(normalized.to_owned());
        }
    }
    first_candidate
}

pub(super) fn extract_target(args_raw: &str) -> Option<String> {
    if let Ok(parsed) = serde_json::from_str::<Value>(args_raw) {
        for key in ["path", "file_path", "target", "filename", "manual_id"] {
            if let Some(found) = parsed.get(key).and_then(Value::as_str)
                && !found.trim().is_empty()
            {
                return Some(found.to_owned());
            }
        }
        if let Some(cmd) = parsed.get("command").and_then(Value::as_str)
            && let Some(found) = extract_path_from_text(cmd)
        {
            return Some(found);
        }
    }
    extract_path_from_text(args_raw)
}

fn take_head_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn take_tail_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    text.chars().skip(count - max_chars).collect()
}

fn feedback_status_str(status: HintFeedbackStatus) -> &'static str {
    match status {
        HintFeedbackStatus::Delivered => "delivered",
        HintFeedbackStatus::DroppedStale => "dropped_stale",
        HintFeedbackStatus::ShadowWithheld => "shadow_withheld",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootTaskOutcome {
    Running,
    Failed,
    Blocked,
    Stopped,
    SettledIdle,
}

#[derive(Debug, Clone)]
struct RootTaskMetrics {
    outcome: RootTaskOutcome,
    known_cost_usd: f64,
    total_requests: usize,
    settled_requests: usize,
    cost_known_settled_requests: usize,
    cost_missing_settled_requests: usize,
    failed_requests: usize,
    compaction_requests: usize,
    input_tokens: u64,
    output_tokens: u64,
    cached_tokens: u64,
    missing_cache_requests: usize,
    inference_duration_secs: f64,
    worker_calls_total: usize,
    worker_calls_terminal: usize,
    worker_calls_failed: usize,
    subthread_count: usize,
    delivered_hints: usize,
    shadow_withheld_hints: usize,
    dropped_stale_hints: usize,
}

fn roots_values_placeholders(count: usize) -> String {
    (1..=count)
        .map(|i| format!("(?{i})"))
        .collect::<Vec<_>>()
        .join(",")
}

fn percentile_sorted(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let pos = p.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    if lo == hi {
        Some(sorted[lo])
    } else {
        let weight = pos - (lo as f64);
        Some(sorted[lo] * (1.0 - weight) + sorted[hi] * weight)
    }
}

fn summarize_h2_arm(tasks: &[RootTaskMetrics]) -> H2ArmSummary {
    let root_tasks = tasks.len();
    let mut settled_idle_n = 0usize;
    let mut blocked_n = 0usize;
    let mut stopped_n = 0usize;
    let mut failed_n = 0usize;
    let mut running_n = 0usize;
    let mut exposed_root_tasks = 0usize;
    let mut delivered_root_tasks = 0usize;

    let mut known_total_cost_usd = 0.0_f64;
    let mut failed_requests_total = 0usize;
    let mut compaction_requests_total = 0usize;
    let mut total_input_tokens = 0_u64;
    let mut total_output_tokens = 0_u64;
    let mut worker_calls_terminal = 0usize;
    let mut worker_calls_failed = 0usize;
    let mut delivered_hints = 0usize;
    let mut shadow_withheld_hints = 0usize;
    let mut dropped_stale_hints = 0usize;

    let mut cost_complete_settled_root_tasks = 0usize;
    let mut cost_incomplete_settled_root_tasks = 0usize;
    let mut settled_ended_requests = 0usize;
    let mut settled_cost_known_requests = 0usize;
    let mut settled_costs: Vec<f64> = Vec::new();
    let mut settled_requests_sum = 0usize;
    let mut settled_inference_secs_sum = 0.0_f64;
    let mut settled_subthreads_sum = 0usize;
    let mut settled_worker_calls_sum = 0usize;
    let mut settled_tokens_sum = 0_u64;
    let mut settled_input_tokens_sum = 0_u64;
    let mut settled_cached_tokens_sum = 0_u64;
    let mut settled_missing_cache_requests = 0usize;

    for task in tasks {
        match task.outcome {
            RootTaskOutcome::Running => running_n += 1,
            RootTaskOutcome::Failed => failed_n += 1,
            RootTaskOutcome::Blocked => blocked_n += 1,
            RootTaskOutcome::Stopped => stopped_n += 1,
            RootTaskOutcome::SettledIdle => settled_idle_n += 1,
        }
        if task.delivered_hints + task.shadow_withheld_hints > 0 {
            exposed_root_tasks += 1;
        }
        if task.delivered_hints > 0 {
            delivered_root_tasks += 1;
        }
        known_total_cost_usd += task.known_cost_usd;
        failed_requests_total += task.failed_requests;
        compaction_requests_total += task.compaction_requests;
        total_input_tokens = total_input_tokens.saturating_add(task.input_tokens);
        total_output_tokens = total_output_tokens.saturating_add(task.output_tokens);
        worker_calls_terminal += task.worker_calls_terminal;
        worker_calls_failed += task.worker_calls_failed;
        delivered_hints += task.delivered_hints;
        shadow_withheld_hints += task.shadow_withheld_hints;
        dropped_stale_hints += task.dropped_stale_hints;

        if task.outcome != RootTaskOutcome::Running {
            settled_ended_requests += task.settled_requests;
            settled_cost_known_requests += task.cost_known_settled_requests;
            if task.cost_missing_settled_requests == 0 {
                cost_complete_settled_root_tasks += 1;
            } else {
                cost_incomplete_settled_root_tasks += 1;
            }
            settled_costs.push(task.known_cost_usd);
            settled_requests_sum += task.total_requests;
            settled_inference_secs_sum += task.inference_duration_secs;
            settled_subthreads_sum += task.subthread_count;
            settled_worker_calls_sum += task.worker_calls_total;
            settled_tokens_sum = settled_tokens_sum
                .saturating_add(task.input_tokens.saturating_add(task.output_tokens));
            settled_input_tokens_sum = settled_input_tokens_sum.saturating_add(task.input_tokens);
            settled_cached_tokens_sum =
                settled_cached_tokens_sum.saturating_add(task.cached_tokens);
            settled_missing_cache_requests += task.missing_cache_requests;
        }
    }

    let settled_root_tasks = settled_idle_n + blocked_n + stopped_n + failed_n;
    let all_settled_costs_complete =
        settled_root_tasks > 0 && cost_incomplete_settled_root_tasks == 0;
    settled_costs.sort_by(|a, b| a.total_cmp(b));
    let mean_cost_usd = if all_settled_costs_complete {
        Some(settled_costs.iter().sum::<f64>() / (settled_root_tasks as f64))
    } else {
        None
    };
    let median_cost_usd = if all_settled_costs_complete {
        percentile_sorted(&settled_costs, 0.50)
    } else {
        None
    };
    let p90_cost_usd = if all_settled_costs_complete {
        percentile_sorted(&settled_costs, 0.90)
    } else {
        None
    };

    let ratio = |num: usize, den: usize| -> Option<f64> {
        if den > 0 {
            Some((num as f64) / (den as f64))
        } else {
            None
        }
    };

    let cache_hit_rate = if settled_root_tasks > 0
        && settled_missing_cache_requests == 0
        && settled_input_tokens_sum > 0
    {
        Some(
            ((settled_cached_tokens_sum as f64) / (settled_input_tokens_sum as f64))
                .clamp(0.0, 1.0),
        )
    } else {
        None
    };

    H2ArmSummary {
        root_tasks,
        settled_root_tasks,
        exposed_root_tasks,
        delivered_root_tasks,
        settled_idle_n,
        blocked_n,
        stopped_n,
        failed_n,
        running_n,
        settled_idle_rate: ratio(settled_idle_n, settled_root_tasks),
        blocked_rate: ratio(blocked_n, settled_root_tasks),
        stopped_rate: ratio(stopped_n, settled_root_tasks),
        failed_rate: ratio(failed_n, settled_root_tasks),
        cost_complete_settled_root_tasks,
        cost_incomplete_settled_root_tasks,
        known_total_cost_usd,
        mean_cost_usd,
        median_cost_usd,
        p90_cost_usd,
        cost_coverage_rate: ratio(settled_cost_known_requests, settled_ended_requests),
        mean_requests: ratio(settled_requests_sum, settled_root_tasks),
        failed_requests: failed_requests_total,
        compaction_requests: compaction_requests_total,
        mean_inference_secs: if settled_root_tasks > 0 {
            Some(settled_inference_secs_sum / (settled_root_tasks as f64))
        } else {
            None
        },
        mean_subthreads: ratio(settled_subthreads_sum, settled_root_tasks),
        mean_worker_calls: ratio(settled_worker_calls_sum, settled_root_tasks),
        worker_call_failure_rate: ratio(worker_calls_failed, worker_calls_terminal),
        total_tokens: total_input_tokens.saturating_add(total_output_tokens),
        mean_tokens: if settled_root_tasks > 0 {
            Some((settled_tokens_sum as f64) / (settled_root_tasks as f64))
        } else {
            None
        },
        cache_hit_rate,
        delivered_hints,
        shadow_withheld_hints,
        dropped_stale_hints,
    }
}

pub(super) fn compute_h2_root_task_audit(
    connection: &Connection,
    cutoff: i64,
) -> Result<H2RootTaskAudit, ApiError> {
    // 1. Scan strictly inside the partial index `history_records_reflex_activity`
    //    (only `reflex_assignment` activity rows), never scanning unrelated
    //    history payloads. Keep only the earliest assignment record per root.
    let mut assign_stmt = connection.prepare(
        "SELECT
           h.thread_id,
           t.status,
           t.blocked,
           h.created_at,
           json_extract(h.payload, '$.eligible') AS eligible,
           json_extract(h.payload, '$.arm') AS arm,
           json_extract(h.payload, '$.shadow_rate') AS shadow_rate
         FROM history_records h INDEXED BY history_records_reflex_activity
         CROSS JOIN threads t ON t.id = h.thread_id
         WHERE h.created_at >= ?1
           AND h.kind = 'activity'
           AND t.parent_thread_id IS NULL
           AND json_valid(h.payload)
           AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
           AND json_extract(h.payload, '$.type') = 'reflex_assignment'
           AND NOT EXISTS (
             SELECT 1 FROM history_records h2 INDEXED BY history_records_reflex_activity
             WHERE h2.thread_id = h.thread_id
               AND h2.kind = 'activity'
               AND h2.id < h.id
               AND json_valid(h2.payload)
               AND json_extract(h2.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(h2.payload, '$.type') = 'reflex_assignment'
           )
         ORDER BY h.created_at DESC, h.thread_id ASC",
    )?;

    struct SelectedRoot {
        root_id: String,
        status: String,
        blocked: bool,
        arm: ExperimentArm,
        shadow_rate: Option<f64>,
    }

    let mut eligible_roots: Vec<SelectedRoot> = Vec::new();
    let mut legacy_ineligible_root_tasks_in_window = 0usize;

    for row in assign_stmt.query_map([cutoff], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)? != 0,
            row.get::<_, i64>(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<f64>>(6)?,
        ))
    })? {
        let (root_id, status, blocked, _assigned_at, eligible_flag, arm_raw, shadow_rate) = row?;
        let is_eligible = eligible_flag == Some(1);
        if !is_eligible {
            legacy_ineligible_root_tasks_in_window += 1;
            continue;
        }
        let Some(arm) = arm_raw.as_deref().and_then(ExperimentArm::from_str_opt) else {
            legacy_ineligible_root_tasks_in_window += 1;
            continue;
        };
        eligible_roots.push(SelectedRoot {
            root_id,
            status,
            blocked,
            arm,
            shadow_rate,
        });
    }

    let total_eligible_root_tasks_in_window = eligible_roots.len();
    let max_roots = H2_MAX_ROOT_TASKS.max(0) as usize;
    let truncated = total_eligible_root_tasks_in_window > max_roots;
    if truncated {
        eligible_roots.truncate(max_roots);
    }

    // Unassigned root tasks in window: drive from `threads` so each root is
    // checked once instead of once per `reasoning_audits` row, and check
    // assignment absence via the partial index `history_records_reflex_activity`.
    let unassigned_root_tasks_in_window: i64 = connection.query_row(
        "SELECT COUNT(*)
         FROM threads t
         WHERE t.parent_thread_id IS NULL
           AND t.created_at >= ?1
           AND EXISTS (
             SELECT 1 FROM reasoning_audits a
             WHERE a.thread_id = t.id
               AND a.started_at >= ?1
           )
           AND NOT EXISTS (
             SELECT 1 FROM history_records h INDEXED BY history_records_reflex_activity
             WHERE h.thread_id = t.id
               AND h.kind = 'activity'
               AND json_valid(h.payload)
               AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(h.payload, '$.type') = 'reflex_assignment'
           )",
        [cutoff],
        |row| row.get(0),
    )?;

    if eligible_roots.is_empty() {
        let empty = summarize_h2_arm(&[]);
        return Ok(H2RootTaskAudit {
            min_settled_per_arm: H2_MIN_SETTLED_PER_ARM,
            status: "collecting".to_owned(),
            mixed_shadow_rates: false,
            total_eligible_root_tasks_in_window,
            truncated,
            treatment: empty.clone(),
            shadow_control: empty,
            mean_cost_delta_usd: None,
            mean_cost_delta_pct: None,
            median_cost_delta_usd: None,
            settled_idle_rate_delta: None,
            mean_inference_secs_delta: None,
            unassigned_root_tasks_in_window: unassigned_root_tasks_in_window.max(0) as usize,
            legacy_ineligible_root_tasks_in_window,
            includes_offline_amortization: false,
        });
    }

    let root_ids: Vec<&str> = eligible_roots.iter().map(|r| r.root_id.as_str()).collect();
    let placeholders = roots_values_placeholders(root_ids.len());
    let cte_prefix = format!(
        "WITH RECURSIVE
           roots(root_id) AS (VALUES {placeholders}),
           sub(root_id, id, depth) AS MATERIALIZED (
             SELECT root_id, root_id, 0 FROM roots
             UNION ALL
             SELECT sub.root_id, t.id, sub.depth + 1
             FROM sub
             JOIN threads t ON t.parent_thread_id = sub.id
             WHERE sub.depth < 32
           )"
    );
    let root_params = rusqlite::params_from_iter(root_ids.iter().copied());

    // Batch Query 1: subtree size & whether any node in the subtree is running
    let mut subtree_info: HashMap<String, (usize, bool)> = HashMap::with_capacity(root_ids.len());
    {
        let sql = format!(
            "{cte_prefix}
             SELECT sub.root_id,
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN t.status = 'running' THEN 1 ELSE 0 END), 0)
             FROM sub
             CROSS JOIN threads t ON t.id = sub.id
             GROUP BY sub.root_id"
        );
        let mut stmt = connection.prepare(&sql)?;
        for row in stmt.query_map(root_params.clone(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })? {
            let (rid, size, running_nodes) = row?;
            subtree_info.insert(
                rid,
                (size.saturating_sub(1).max(0) as usize, running_nodes > 0),
            );
        }
    }

    // Batch Query 2: reasoning_audits rollup per root subtree
    #[derive(Default)]
    struct AuditAgg {
        in_flight_n: usize,
        known_cost_nanos: i64,
        total_requests: usize,
        settled_requests: usize,
        cost_known_settled_requests: usize,
        cost_missing_settled_requests: usize,
        failed_requests: usize,
        compaction_requests: usize,
        input_tokens: u64,
        output_tokens: u64,
        cached_tokens: u64,
        missing_cache_requests: usize,
        inference_secs: f64,
    }
    let mut audit_aggs: HashMap<String, AuditAgg> = HashMap::with_capacity(root_ids.len());
    {
        let sql = format!(
            "{cte_prefix}
             SELECT sub.root_id,
                    COALESCE(SUM(CASE WHEN a.status = 'in_flight' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(COALESCE(a.cost_usd_nanos, 0)), 0),
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN a.status != 'in_flight' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN a.status != 'in_flight' AND a.cost_usd_nanos IS NOT NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN a.status != 'in_flight' AND a.cost_usd_nanos IS NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN a.status = 'failed' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN a.request_kind = 'compaction' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(COALESCE(a.input_tokens, 0)), 0),
                    COALESCE(SUM(COALESCE(a.output_tokens, 0)), 0),
                    COALESCE(SUM(COALESCE(a.cached_tokens, 0)), 0),
                    COALESCE(SUM(CASE WHEN (a.input_tokens > 0 AND a.cached_tokens IS NULL)
                                        OR (a.input_tokens IS NULL AND a.cached_tokens IS NOT NULL)
                                      THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN a.finished_at IS NOT NULL AND a.finished_at >= a.started_at
                                      THEN a.finished_at - a.started_at ELSE 0 END), 0)
             FROM sub
             CROSS JOIN reasoning_audits a ON a.thread_id = sub.id
             GROUP BY sub.root_id"
        );
        let mut stmt = connection.prepare(&sql)?;
        for row in stmt.query_map(root_params.clone(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, i64>(9)?,
                row.get::<_, i64>(10)?,
                row.get::<_, i64>(11)?,
                row.get::<_, i64>(12)?,
                row.get::<_, i64>(13)?,
            ))
        })? {
            let (
                rid,
                in_flight_n,
                known_cost_nanos,
                total_requests,
                settled_requests,
                cost_known_settled_requests,
                cost_missing_settled_requests,
                failed_requests,
                compaction_requests,
                input_tokens,
                output_tokens,
                cached_tokens,
                missing_cache_requests,
                inference_secs,
            ) = row?;
            audit_aggs.insert(
                rid,
                AuditAgg {
                    in_flight_n: in_flight_n.max(0) as usize,
                    known_cost_nanos: known_cost_nanos.max(0),
                    total_requests: total_requests.max(0) as usize,
                    settled_requests: settled_requests.max(0) as usize,
                    cost_known_settled_requests: cost_known_settled_requests.max(0) as usize,
                    cost_missing_settled_requests: cost_missing_settled_requests.max(0) as usize,
                    failed_requests: failed_requests.max(0) as usize,
                    compaction_requests: compaction_requests.max(0) as usize,
                    input_tokens: input_tokens.max(0) as u64,
                    output_tokens: output_tokens.max(0) as u64,
                    cached_tokens: cached_tokens.max(0) as u64,
                    missing_cache_requests: missing_cache_requests.max(0) as usize,
                    inference_secs: inference_secs.max(0) as f64,
                },
            );
        }
    }

    // Batch Query 3: worker_calls rollup (exclude Ultimate Machine probes via machine_id IS NULL)
    let mut worker_aggs: HashMap<String, (usize, usize, usize)> =
        HashMap::with_capacity(root_ids.len());
    {
        let sql = format!(
            "{cte_prefix}
             SELECT sub.root_id,
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN w.status IN ('completed', 'failed') THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN w.status = 'failed' THEN 1 ELSE 0 END), 0)
             FROM sub
             CROSS JOIN worker_calls w ON w.thread_id = sub.id
             WHERE w.machine_id IS NULL
             GROUP BY sub.root_id"
        );
        let mut stmt = connection.prepare(&sql)?;
        for row in stmt.query_map(root_params.clone(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })? {
            let (rid, total, terminal, failed) = row?;
            worker_aggs.insert(
                rid,
                (
                    total.max(0) as usize,
                    terminal.max(0) as usize,
                    failed.max(0) as usize,
                ),
            );
        }
    }

    // Batch Query 4: deduplicated reflex_feedback counts per root subtree
    let mut hint_aggs: HashMap<String, (usize, usize, usize)> =
        HashMap::with_capacity(root_ids.len());
    {
        let sql = format!(
            "{cte_prefix}
             SELECT d.root_id,
                    COALESCE(SUM(CASE WHEN d.status = 'delivered' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN d.status = 'shadow_withheld' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN d.status = 'dropped_stale' THEN 1 ELSE 0 END), 0)
             FROM (
               SELECT DISTINCT
                 sub.root_id,
                 h.thread_id,
                 COALESCE(json_extract(h.payload, '$.reflex_id'), '') AS reflex_id,
                 COALESCE(json_extract(h.payload, '$.hint_id'), '') AS hint_id,
                 COALESCE(json_extract(h.payload, '$.status'), '') AS status
               FROM sub
               CROSS JOIN history_records h INDEXED BY history_records_reflex_activity ON h.thread_id = sub.id
               WHERE h.kind = 'activity'
                 AND json_valid(h.payload)
                 AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
                 AND json_extract(h.payload, '$.type') = 'reflex_feedback'
             ) d
             GROUP BY d.root_id"
        );
        let mut stmt = connection.prepare(&sql)?;
        for row in stmt.query_map(root_params.clone(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })? {
            let (rid, del, shd, stl) = row?;
            hint_aggs.insert(
                rid,
                (
                    del.max(0) as usize,
                    shd.max(0) as usize,
                    stl.max(0) as usize,
                ),
            );
        }
    }

    // Batch Query 5: root user-cancellation (`stopped`) detection
    let mut stopped_roots: HashSet<String> = HashSet::new();
    {
        let sql = format!(
            "WITH roots(root_id) AS (VALUES {placeholders})
             SELECT r.root_id,
                    COALESCE((
                      SELECT a.status FROM reasoning_audits a
                      WHERE a.thread_id = r.root_id
                      ORDER BY a.id DESC LIMIT 1
                    ), ''),
                    COALESCE((
                      SELECT h.id FROM history_records h
                      WHERE h.thread_id = r.root_id
                        AND h.kind = 'activity'
                        AND json_valid(h.payload)
                        AND json_extract(h.payload, '$.type') = 'thread_control'
                        AND json_extract(h.payload, '$.action') = 'cancel'
                      ORDER BY h.id DESC LIMIT 1
                    ), 0),
                    COALESCE((
                      SELECT MAX(h.id) FROM history_records h
                      WHERE h.thread_id = r.root_id
                        AND h.kind IN ('input', 'response_output')
                    ), 0)
             FROM roots r"
        );
        let mut stmt = connection.prepare(&sql)?;
        for row in stmt.query_map(root_params, |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })? {
            let (rid, latest_audit_status, latest_cancel_id, latest_work_id) = row?;
            if latest_audit_status == "cancelled"
                || (latest_cancel_id > 0 && latest_cancel_id > latest_work_id)
            {
                stopped_roots.insert(rid);
            }
        }
    }

    let mut distinct_rate_bps: HashSet<i64> = HashSet::new();
    let mut has_present_rate = false;
    let mut has_missing_rate = false;
    for root in &eligible_roots {
        if let Some(rate) = root.shadow_rate.filter(|r| r.is_finite()) {
            has_present_rate = true;
            distinct_rate_bps.insert((rate.clamp(0.0, 1.0) * 10_000.0).round() as i64);
        } else {
            has_missing_rate = true;
        }
    }
    let mixed_shadow_rates = distinct_rate_bps.len() > 1 || (has_missing_rate && has_present_rate);

    let mut treatment_tasks = Vec::new();
    let mut shadow_tasks = Vec::new();
    for root in eligible_roots {
        let (subthread_count, any_node_running) = subtree_info
            .get(&root.root_id)
            .copied()
            .unwrap_or((0, root.status == "running"));
        let audit_agg = audit_aggs.remove(&root.root_id).unwrap_or_default();
        let (worker_calls_total, worker_calls_terminal, worker_calls_failed) =
            worker_aggs.get(&root.root_id).copied().unwrap_or((0, 0, 0));
        let (delivered_hints, shadow_withheld_hints, dropped_stale_hints) =
            hint_aggs.get(&root.root_id).copied().unwrap_or((0, 0, 0));

        let outcome = if any_node_running || audit_agg.in_flight_n > 0 {
            RootTaskOutcome::Running
        } else if root.status == "failed" {
            RootTaskOutcome::Failed
        } else if root.blocked {
            RootTaskOutcome::Blocked
        } else if stopped_roots.contains(&root.root_id) {
            RootTaskOutcome::Stopped
        } else {
            RootTaskOutcome::SettledIdle
        };

        let metrics = RootTaskMetrics {
            outcome,
            known_cost_usd: (audit_agg.known_cost_nanos as f64) / 1_000_000_000.0,
            total_requests: audit_agg.total_requests,
            settled_requests: audit_agg.settled_requests,
            cost_known_settled_requests: audit_agg.cost_known_settled_requests,
            cost_missing_settled_requests: audit_agg.cost_missing_settled_requests,
            failed_requests: audit_agg.failed_requests,
            compaction_requests: audit_agg.compaction_requests,
            input_tokens: audit_agg.input_tokens,
            output_tokens: audit_agg.output_tokens,
            cached_tokens: audit_agg.cached_tokens,
            missing_cache_requests: audit_agg.missing_cache_requests,
            inference_duration_secs: audit_agg.inference_secs,
            worker_calls_total,
            worker_calls_terminal,
            worker_calls_failed,
            subthread_count,
            delivered_hints,
            shadow_withheld_hints,
            dropped_stale_hints,
        };
        match root.arm {
            ExperimentArm::Treatment => treatment_tasks.push(metrics),
            ExperimentArm::ShadowControl => shadow_tasks.push(metrics),
        }
    }

    let treatment = summarize_h2_arm(&treatment_tasks);
    let shadow_control = summarize_h2_arm(&shadow_tasks);

    let status = if mixed_shadow_rates {
        "mixed_cohorts".to_owned()
    } else if treatment
        .settled_root_tasks
        .min(shadow_control.settled_root_tasks)
        < H2_MIN_SETTLED_PER_ARM
    {
        "collecting".to_owned()
    } else {
        "exploratory_comparison".to_owned()
    };

    let (
        mean_cost_delta_usd,
        mean_cost_delta_pct,
        median_cost_delta_usd,
        settled_idle_rate_delta,
        mean_inference_secs_delta,
    ) = if mixed_shadow_rates {
        // Never emit naive pooled deltas across cohorts assigned under
        // different frozen `shadow_rate` probabilities (Simpson's paradox).
        (None, None, None, None, None)
    } else {
        (
            match (treatment.mean_cost_usd, shadow_control.mean_cost_usd) {
                (Some(t), Some(c)) => Some(t - c),
                _ => None,
            },
            match (treatment.mean_cost_usd, shadow_control.mean_cost_usd) {
                (Some(t), Some(c)) if c > 1e-9 => Some((t - c) / c),
                _ => None,
            },
            match (treatment.median_cost_usd, shadow_control.median_cost_usd) {
                (Some(t), Some(c)) => Some(t - c),
                _ => None,
            },
            match (
                treatment.settled_idle_rate,
                shadow_control.settled_idle_rate,
            ) {
                (Some(t), Some(c)) => Some(t - c),
                _ => None,
            },
            match (
                treatment.mean_inference_secs,
                shadow_control.mean_inference_secs,
            ) {
                (Some(t), Some(c)) => Some(t - c),
                _ => None,
            },
        )
    };

    Ok(H2RootTaskAudit {
        min_settled_per_arm: H2_MIN_SETTLED_PER_ARM,
        status,
        mixed_shadow_rates,
        total_eligible_root_tasks_in_window,
        truncated,
        treatment,
        shadow_control,
        mean_cost_delta_usd,
        mean_cost_delta_pct,
        median_cost_delta_usd,
        settled_idle_rate_delta,
        mean_inference_secs_delta,
        unassigned_root_tasks_in_window: unassigned_root_tasks_in_window.max(0) as usize,
        legacy_ineligible_root_tasks_in_window,
        includes_offline_amortization: false,
    })
}
