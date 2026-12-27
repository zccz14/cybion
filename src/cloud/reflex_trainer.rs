//! Autonomous offline conditioning and self-evolution loop for Reflex.
//!
//! Periodically inspects each user's recent Thread tapes off the request path:
//! 1. Applies Shadow Holdout RCT verdicts automatically (promoting `keep_proven`
//!    trial candidates to active rules at 20% shadow and pruning `prune_no_lift`
//!    or `prune_harmful` rules).
//! 2. Mines uncovered repeating error clusters deterministically via `reflex::mine`.
//! 3. When a consolidation cadence, pain-point threshold, or pruning trigger fires
//!    (within strict daily/concurrency budgets), synthesizes a minimal candidate
//!    rule using the user's configured default model, verifies it through offline
//!    replay gating (`verify_candidate_rule`), and hot-reloads passing candidates
//!    into `ReflexHub` at 50% Shadow RCT.

use super::reflex_runtime::{
    AUDIT_MAX_THREADS, AuditTape, RuleClusterCounts, audit_tapes_root_clustered, build_audit_tape,
    build_thread_tape, thread_has_reflex_feedback,
};
use super::reflex_store::{
    CANDIDATE_SHADOW_RATE, CandidateReplaySummary, MAX_PAIN_POINT_SNAPSHOTS, ManagedReflexRule,
    PainPointSnapshot, RuleOrigin, RuleStage, UserReflexStore, save_user_store_atomic,
};
use super::*;
use ::reflex::audit::{AuditConfig, AuditReport, RuleVerdict};
use ::reflex::mine::{
    CandidateGate, MineConfig, PainPointCluster, mine_tapes, verify_candidate_rule,
};
use ::reflex::pack::{CompiledPack, Condition, ReflexPack, ReflexRule};
use ::reflex::protocol::{Event, PROTOCOL_VERSION};
use std::collections::HashSet;
use std::time::Duration;

const INITIAL_DELAY: Duration = Duration::from_secs(90);
const PATROL_INTERVAL: Duration = Duration::from_secs(15 * 60);
const MIN_USER_CYCLE_INTERVAL_SECS: i64 = 10 * 60;
const CONSOLIDATE_INTERVAL_SECS: i64 = 24 * 3600;
const CLUSTER_COOLDOWN_SECS: i64 = 7 * 24 * 3600;
const TRAIN_WINDOW_SECS: i64 = 30 * 86_400;
const MAX_MANAGED_ACTIVE_RULES: usize = 32;
const MAX_CONCURRENT_CANDIDATES: usize = 6;
const MAX_SYNTHESIS_PER_DAY: usize = 3;
const MAX_SYNTHESIS_PER_CYCLE: usize = 2;
const PAIN_REPEAT_URGENT_THRESHOLD: usize = 5;
const MAX_SYNTHESIZED_PROMPT_CHARS: usize = 260;

const SYNTHESIS_SYSTEM_PROMPT: &str = "\
You are an offline reflex conditioner for an AI coding agent harness.
Given one repeating uncovered failure cluster mined from real session tapes, emit ONE minimal, high-precision declarative `reflex/v0` rule as strict JSON (no prose, no markdown fences).

JSON schema:
{
  \"id\": \"learned-<short-kebab-slug>\",
  \"description\": \"<one concise sentence>\",
  \"condition\": {
    \"type\": \"all\",
    \"conditions\": [
      { \"type\": \"event_kind\", \"kind\": \"tool_result\" },
      { \"type\": \"tool_name\", \"tool\": \"<tool>\" },
      { \"type\": \"exit_non_zero\" },
      { \"type\": \"stderr_regex\", \"pattern\": \"<specific anchor regex>\" }
    ]
  },
  \"prompt\": \"<1-2 actionable sentences <= 240 chars telling the agent what to do instead>\",
  \"max_lag\": 4,
  \"refractory_events\": 8,
  \"max_fires_per_session\": 1
}

Allowed condition variants inside `all`: `event_kind`, `tool_name`, `exit_code`, `exit_non_zero`, `args_regex`, `stdout_regex`, `stderr_regex`.
Hard rules:
- Use a specific regex anchored to the real error phrase; NEVER use broad matchers like `.*` or `.+`.
- Keep `prompt` concrete, concise, and focused on breaking the repeat loop.
- Return ONLY the single JSON object.";

pub(super) struct UserTrainingInputs {
    pub(super) audit_tapes: Vec<AuditTape>,
    pub(super) mining_tapes: Vec<Vec<Event>>,
    pub(super) upstream: Option<upstreams::Upstream>,
    pub(super) model: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct TrainingCycleSummary {
    pub(super) promoted: usize,
    pub(super) pruned: usize,
    pub(super) learned: usize,
    pub(super) rejected_by_gate: usize,
    pub(super) uncovered_clusters: usize,
}

pub(super) async fn supervise(state: AppState) {
    if !state.reflex.is_auto_train_enabled() {
        return;
    }
    tokio::time::sleep(INITIAL_DELAY).await;
    loop {
        if let Err(error) = patrol_pass(&state).await {
            tracing::warn!(error = %error.message, "reflex auto-training patrol pass failed");
        }
        tokio::time::sleep(PATROL_INTERVAL).await;
    }
}

async fn patrol_pass(state: &AppState) -> Result<(), ApiError> {
    let users_dir = state.data_dir.join("users");
    if !users_dir.exists() {
        return Ok(());
    }
    let mut users: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&users_dir).map_err(ApiError::internal)? {
        let path = entry.map_err(ApiError::internal)?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sqlite3") {
            continue;
        }
        let Some(user_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        users.push((user_id.to_owned(), path));
    }
    users.sort();

    for (user_id, db_path) in users {
        if let Err(error) = train_user_once(state, &user_id, &db_path).await {
            tracing::warn!(
                user_id = %user_id,
                error = %error.message,
                "reflex auto-training deferred for user"
            );
        }
    }
    Ok(())
}

async fn train_user_once(
    state: &AppState,
    user_id: &str,
    db_path: &Path,
) -> Result<TrainingCycleSummary, ApiError> {
    let now_ts = now();
    let mut store = state.reflex.user_store(user_id);
    if let Some(last_run) = store.trainer.last_run_at
        && now_ts.saturating_sub(last_run) < MIN_USER_CYCLE_INTERVAL_SECS
    {
        return Ok(TrainingCycleSummary::default());
    }

    let inputs = collect_training_inputs_chunked(state, db_path, now_ts).await?;

    if inputs.audit_tapes.is_empty() && inputs.mining_tapes.is_empty() {
        store.trainer.last_run_at = Some(now_ts);
        return Ok(TrainingCycleSummary::default());
    }

    let upstream = inputs.upstream.clone();
    let model = inputs.model.clone();
    let state_ref = state.clone();
    let default_shadow = state.reflex.default_shadow_rate();

    let (summary, changed) = run_training_cycle_with_audit_and_mining_tapes(
        &mut store,
        &inputs.audit_tapes,
        &inputs.mining_tapes,
        default_shadow,
        now_ts,
        &AuditConfig::default(),
        &MineConfig::default(),
        |cluster, existing_ids| {
            let state_clone = state_ref.clone();
            let upstream_clone = upstream.clone();
            let model_clone = model.clone();
            let cluster_owned = cluster.clone();
            let existing_owned = existing_ids.to_vec();
            async move {
                let (Some(up), Some(mdl)) = (upstream_clone, model_clone) else {
                    return Err("no configured upstream/model for candidate synthesis".to_owned());
                };
                synthesize_candidate_via_llm(
                    &state_clone,
                    &up,
                    &mdl,
                    &cluster_owned,
                    &existing_owned,
                )
                .await
            }
        },
    )
    .await?;

    if changed || store.trainer.last_run_at.is_some() {
        save_user_store_atomic(state.data_dir.as_path(), user_id, &store)?;
        state
            .reflex
            .reload_user_store(user_id, store)
            .map_err(|err| ApiError::internal(err.to_string()))?;
    }

    if summary.promoted > 0 || summary.pruned > 0 || summary.learned > 0 {
        tracing::info!(
            user_id = %user_id,
            promoted = summary.promoted,
            pruned = summary.pruned,
            learned = summary.learned,
            rejected = summary.rejected_by_gate,
            uncovered = summary.uncovered_clusters,
            "reflex auto-training cycle evolved user rule pack"
        );
    }

    Ok(summary)
}

struct TrainingScanPlan {
    candidates: Vec<(String, String, bool)>,
    upstream: Option<upstreams::Upstream>,
    model: Option<String>,
}

fn prepare_training_scan_plan(
    connection: &Connection,
    now_ts: i64,
) -> Result<TrainingScanPlan, ApiError> {
    let cutoff = now_ts.saturating_sub(TRAIN_WINDOW_SECS);
    let mut stmt = connection.prepare(
        "SELECT id, title FROM threads WHERE updated_at >= ? ORDER BY updated_at DESC LIMIT ?",
    )?;
    let threads: Vec<(String, String)> = stmt
        .query_map(params![cutoff, AUDIT_MAX_THREADS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut candidates = Vec::with_capacity(threads.len());
    for (thread_id, title) in threads {
        let has_feedback = thread_has_reflex_feedback(connection, &thread_id)?;
        candidates.push((thread_id, title, has_feedback));
    }

    let upstream = upstreams::account(connection)?;
    let model = resolve_training_model(connection)?;
    Ok(TrainingScanPlan {
        candidates,
        upstream,
        model,
    })
}

fn collect_thread_training_tapes(
    connection: &Connection,
    thread_id: &str,
    title: &str,
    has_feedback: bool,
) -> Result<(Option<AuditTape>, Option<Vec<Event>>), ApiError> {
    let audit_tape = if has_feedback {
        let (tape, _) = build_audit_tape(connection, thread_id, title)?;
        (!tape.events.is_empty()).then_some(tape)
    } else {
        None
    };
    let mining_tape = build_thread_tape(connection, thread_id)?;
    let mining_tape = (!mining_tape.is_empty()).then_some(mining_tape);
    Ok((audit_tape, mining_tape))
}

async fn collect_training_inputs_chunked(
    state: &AppState,
    db_path: &Path,
    now_ts: i64,
) -> Result<UserTrainingInputs, ApiError> {
    let plan = state
        .user_databases
        .run(db_path, false, move |connection| {
            prepare_training_scan_plan(connection, now_ts)
        })
        .await?;

    let mut audit_tapes = Vec::new();
    let mut mining_tapes = Vec::with_capacity(plan.candidates.len());
    for (thread_id, title, has_feedback) in plan.candidates {
        let (audit_tape, mining_tape) = state
            .user_databases
            .run(db_path, false, move |connection| {
                collect_thread_training_tapes(connection, &thread_id, &title, has_feedback)
            })
            .await?;
        if let Some(tape) = audit_tape {
            audit_tapes.push(tape);
        }
        if let Some(tape) = mining_tape {
            mining_tapes.push(tape);
        }
        tokio::task::yield_now().await;
    }

    Ok(UserTrainingInputs {
        audit_tapes,
        mining_tapes,
        upstream: plan.upstream,
        model: plan.model,
    })
}

#[cfg(test)]
pub(super) fn collect_training_inputs(
    connection: &Connection,
    now_ts: i64,
) -> Result<UserTrainingInputs, ApiError> {
    let plan = prepare_training_scan_plan(connection, now_ts)?;
    let mut audit_tapes = Vec::new();
    let mut mining_tapes = Vec::with_capacity(plan.candidates.len());
    for (thread_id, title, has_feedback) in plan.candidates {
        let (audit_tape, mining_tape) =
            collect_thread_training_tapes(connection, &thread_id, &title, has_feedback)?;
        if let Some(tape) = audit_tape {
            audit_tapes.push(tape);
        }
        if let Some(tape) = mining_tape {
            mining_tapes.push(tape);
        }
    }

    Ok(UserTrainingInputs {
        audit_tapes,
        mining_tapes,
        upstream: plan.upstream,
        model: plan.model,
    })
}

fn resolve_training_model(connection: &Connection) -> Result<Option<String>, ApiError> {
    let preset_raw: Option<String> = connection
        .query_row(
            "SELECT settings FROM thread_presets WHERE name=?1",
            [DEFAULT_PRESET_NAME],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(raw) = preset_raw
        && let Ok(settings) = serde_json::from_str::<Value>(&raw)
        && let Some(model) = settings
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
    {
        return Ok(Some(model.to_owned()));
    }
    let latest_model: Option<String> = connection
        .query_row(
            "SELECT model FROM threads WHERE TRIM(model) != '' ORDER BY updated_at DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(latest_model.filter(|m| !m.trim().is_empty()))
}

#[cfg(test)]
pub(super) async fn run_training_cycle_with_synthesizer<F, Fut>(
    store: &mut UserReflexStore,
    tapes: &[Vec<Event>],
    default_shadow_rate: f64,
    now_ts: i64,
    audit_config: &AuditConfig,
    mine_config: &MineConfig,
    synthesize: F,
) -> Result<(TrainingCycleSummary, bool), ApiError>
where
    F: FnMut(&PainPointCluster, &[String]) -> Fut,
    Fut: std::future::Future<Output = Result<ReflexRule, String>>,
{
    let audit_tapes: Vec<AuditTape> = tapes
        .iter()
        .enumerate()
        .map(|(idx, events)| AuditTape::from_raw(idx, events.clone()))
        .collect();
    run_training_cycle_with_audit_and_mining_tapes(
        store,
        &audit_tapes,
        tapes,
        default_shadow_rate,
        now_ts,
        audit_config,
        mine_config,
        synthesize,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_training_cycle_with_audit_and_mining_tapes<F, Fut>(
    store: &mut UserReflexStore,
    audit_tapes: &[AuditTape],
    mining_tapes: &[Vec<Event>],
    default_shadow_rate: f64,
    now_ts: i64,
    audit_config: &AuditConfig,
    mine_config: &MineConfig,
    mut synthesize: F,
) -> Result<(TrainingCycleSummary, bool), ApiError>
where
    F: FnMut(&PainPointCluster, &[String]) -> Fut,
    Fut: std::future::Future<Output = Result<ReflexRule, String>>,
{
    let mut summary = TrainingCycleSummary::default();
    let mut changed = false;

    // 1. Apply Shadow Holdout RCT promotion and pruning verdicts using
    // pack_hash-verified, chronologically root-clustered first-exposure tapes
    // so stale rule packs and subthread fan-out cannot distort verdicts.
    let (_, active_compiled, _) = store
        .compile_active()
        .map_err(|err| ApiError::internal(err.to_string()))?;
    let (audit, rule_clusters) =
        audit_tapes_root_clustered(&active_compiled, audit_tapes, audit_config)?;
    let (promoted, pruned) = apply_rct_verdicts(
        store,
        &audit,
        &rule_clusters,
        audit_config.min_samples,
        default_shadow_rate,
        now_ts,
    );
    summary.promoted = promoted;
    summary.pruned = pruned;
    if promoted > 0 || pruned > 0 {
        changed = true;
    }

    // 2. Mine uncovered repeating pain points against the post-verdict active pack
    let (_, post_verdict_compiled, _) = store
        .compile_active()
        .map_err(|err| ApiError::internal(err.to_string()))?;
    let mined = mine_tapes(&post_verdict_compiled, mining_tapes, mine_config)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    summary.uncovered_clusters = mined.clusters.len();

    let next_snapshots: Vec<PainPointSnapshot> = mined
        .clusters
        .iter()
        .take(MAX_PAIN_POINT_SNAPSHOTS)
        .map(PainPointSnapshot::from)
        .collect();
    if serde_json::to_string(&store.trainer.uncovered_pain_points).ok()
        != serde_json::to_string(&next_snapshots).ok()
    {
        store.trainer.uncovered_pain_points = next_snapshots;
        changed = true;
    }

    // 3. Determine whether any training trigger fired and select eligible clusters
    let selected = select_clusters_to_synthesize(store, &mined.clusters, pruned, now_ts);
    if !selected.is_empty() {
        store.trainer.last_consolidate_at = Some(now_ts);
        store.trainer.last_error = None;
        changed = true;

        for cluster in selected {
            let existing_ids: Vec<String> = store.rules.iter().map(|r| r.rule.id.clone()).collect();
            match synthesize(&cluster, &existing_ids).await {
                Ok(candidate) => {
                    store.trainer.synthesis_timestamps.push(now_ts);
                    prune_old_timestamps(&mut store.trainer.synthesis_timestamps, now_ts);
                    let (_, current_compiled, _) = store
                        .compile_active()
                        .map_err(|err| ApiError::internal(err.to_string()))?;
                    if admit_candidate_through_gate(
                        store,
                        &current_compiled,
                        candidate,
                        &cluster,
                        mining_tapes,
                        now_ts,
                    ) {
                        summary.learned += 1;
                    } else {
                        summary.rejected_by_gate += 1;
                    }
                }
                Err(err) => {
                    store.trainer.last_error = Some(err);
                    break;
                }
            }
        }
    } else if store
        .trainer
        .last_consolidate_at
        .map(|ts| now_ts.saturating_sub(ts) >= CONSOLIDATE_INTERVAL_SECS)
        .unwrap_or(true)
    {
        store.trainer.last_consolidate_at = Some(now_ts);
        changed = true;
    }

    store.trainer.last_run_at = Some(now_ts);
    Ok((summary, changed))
}

fn apply_rct_verdicts(
    store: &mut UserReflexStore,
    audit: &AuditReport,
    rule_clusters: &std::collections::BTreeMap<String, RuleClusterCounts>,
    min_distinct_roots: usize,
    default_shadow_rate: f64,
    now_ts: i64,
) -> (usize, usize) {
    let verdict_by_id: std::collections::HashMap<&str, &reflex::audit::RuleAudit> = audit
        .rules
        .iter()
        .map(|rule| (rule.rule_id.as_str(), rule))
        .collect();

    let mut promoted = 0usize;
    let mut pruned = 0usize;
    let mut events = Vec::new();

    for managed in &mut store.rules {
        if managed.stage == RuleStage::Pruned {
            continue;
        }
        let Some(rule_audit) = verdict_by_id.get(managed.rule.id.as_str()) else {
            continue;
        };
        let clusters = rule_clusters
            .get(&managed.rule.id)
            .copied()
            .unwrap_or_default();
        // Gate every automatic promotion/pruning verdict on independent root
        // task counts so same-root subthread fan-out cannot manufacture lift.
        if clusters.distinct_treatment_roots < min_distinct_roots
            || clusters.distinct_shadow_roots < min_distinct_roots
        {
            continue;
        }
        let p_str = rule_audit
            .fisher_p_value
            .map(|p| {
                if p < 0.001 {
                    "p_benefit<0.001".to_owned()
                } else {
                    format!("p_benefit={p:.3}")
                }
            })
            .unwrap_or_else(|| "p_benefit=n/a".to_owned());
        match rule_audit.verdict {
            RuleVerdict::PruneHarmful => {
                managed.stage = RuleStage::Pruned;
                managed.updated_at = now_ts;
                let lift_pp = rule_audit.causal_lift.unwrap_or(0.0) * 100.0;
                let reason = format!(
                    "RCT prune_harmful (roots={}/{}, valid={}/{}, lift={lift_pp:+.1}pp, backfire={})",
                    clusters.distinct_treatment_roots,
                    clusters.distinct_shadow_roots,
                    rule_audit.valid_treatment_n,
                    rule_audit.valid_shadow_n,
                    rule_audit.receipts.backfire
                );
                managed.pruned_reason = Some(reason.clone());
                events.push(("pruned_harmful", managed.rule.id.clone(), reason));
                pruned += 1;
            }
            RuleVerdict::PruneNoLift => {
                managed.stage = RuleStage::Pruned;
                managed.updated_at = now_ts;
                let lift_pp = rule_audit.causal_lift.unwrap_or(0.0) * 100.0;
                let reason = format!(
                    "RCT prune_no_lift (roots={}/{}, valid={}/{}, {}, lift={lift_pp:+.1}pp)",
                    clusters.distinct_treatment_roots,
                    clusters.distinct_shadow_roots,
                    rule_audit.valid_treatment_n,
                    rule_audit.valid_shadow_n,
                    p_str
                );
                managed.pruned_reason = Some(reason.clone());
                events.push(("pruned_no_lift", managed.rule.id.clone(), reason));
                pruned += 1;
            }
            RuleVerdict::KeepProven if managed.stage == RuleStage::Candidate => {
                managed.stage = RuleStage::Active;
                managed.shadow_rate = default_shadow_rate.clamp(0.0, 1.0);
                managed.updated_at = now_ts;
                let lift_pp = rule_audit.causal_lift.unwrap_or(0.0) * 100.0;
                let summary = format!(
                    "RCT keep_proven (roots={}/{}, valid={}/{}, {}, lift={lift_pp:+.1}pp) -> active ({:.0}% shadow)",
                    clusters.distinct_treatment_roots,
                    clusters.distinct_shadow_roots,
                    rule_audit.valid_treatment_n,
                    rule_audit.valid_shadow_n,
                    p_str,
                    managed.shadow_rate * 100.0
                );
                events.push(("promoted_active", managed.rule.id.clone(), summary));
                promoted += 1;
            }
            RuleVerdict::KeepProven | RuleVerdict::Collecting => {}
        }
    }

    for (kind, rule_id, summary) in events {
        store.push_evolution(now_ts, kind, rule_id, summary);
    }
    (promoted, pruned)
}

fn select_clusters_to_synthesize(
    store: &mut UserReflexStore,
    clusters: &[PainPointCluster],
    pruned_this_round: usize,
    now_ts: i64,
) -> Vec<PainPointCluster> {
    if clusters.is_empty() {
        return Vec::new();
    }
    prune_old_timestamps(&mut store.trainer.synthesis_timestamps, now_ts);
    let daily_remaining =
        MAX_SYNTHESIS_PER_DAY.saturating_sub(store.trainer.synthesis_timestamps.len());
    if daily_remaining == 0 {
        return Vec::new();
    }

    let (active_count, candidate_count, _, _) = store.stage_counts();
    let total_live = active_count + candidate_count;
    let live_room = MAX_MANAGED_ACTIVE_RULES.saturating_sub(total_live);
    let candidate_room = MAX_CONCURRENT_CANDIDATES.saturating_sub(candidate_count);
    let cap = daily_remaining
        .min(live_room)
        .min(candidate_room)
        .min(MAX_SYNTHESIS_PER_CYCLE);
    if cap == 0 {
        return Vec::new();
    }

    let addressed_clusters: HashSet<&str> = store
        .rules
        .iter()
        .filter_map(|r| r.source_cluster_id.as_deref())
        .collect();

    let eligible: Vec<PainPointCluster> = clusters
        .iter()
        .filter(|cluster| {
            if addressed_clusters.contains(cluster.cluster_id.as_str()) {
                return false;
            }
            let cooling = store
                .trainer
                .cluster_cooldowns
                .get(&cluster.cluster_id)
                .map(|until| *until > now_ts)
                .unwrap_or(false);
            !cooling
        })
        .cloned()
        .collect();

    if eligible.is_empty() {
        return Vec::new();
    }

    let periodic_due = store
        .trainer
        .last_consolidate_at
        .map(|ts| now_ts.saturating_sub(ts) >= CONSOLIDATE_INTERVAL_SECS)
        .unwrap_or(true);
    let urgent_pain = eligible.len() >= 2
        || eligible
            .iter()
            .any(|c| c.uncovered_repeats >= PAIN_REPEAT_URGENT_THRESHOLD);
    let prune_triggered = pruned_this_round > 0;

    if !periodic_due && !urgent_pain && !prune_triggered {
        return Vec::new();
    }

    eligible.into_iter().take(cap).collect()
}

fn admit_candidate_through_gate(
    store: &mut UserReflexStore,
    active_compiled: &CompiledPack,
    mut candidate: ReflexRule,
    cluster: &PainPointCluster,
    tapes: &[Vec<Event>],
    now_ts: i64,
) -> bool {
    candidate.id = normalize_candidate_id(&candidate.id, &cluster.cluster_id);
    store
        .trainer
        .cluster_cooldowns
        .insert(cluster.cluster_id.clone(), now_ts + CLUSTER_COOLDOWN_SECS);

    if let Err(reason) = validate_synthesized_rule(&candidate, store) {
        store.push_evolution(now_ts, "rejected_by_gate", &candidate.id, reason);
        return false;
    }

    let gate = CandidateGate::default();
    match verify_candidate_rule(
        active_compiled,
        &candidate,
        tapes,
        &cluster.error_sig,
        &gate,
    ) {
        Ok(verification) if verification.gate_passed => {
            let summary = format!(
                "offline replay passed (hit={}/{}, fp={}/{}) -> candidate (target {:.0}% shadow)",
                verification.target_hits,
                verification.target_tapes,
                verification.clean_fp_tapes,
                verification.clean_tapes,
                CANDIDATE_SHADOW_RATE * 100.0
            );
            let rule_id = candidate.id.clone();
            store.rules.push(ManagedReflexRule {
                rule: candidate,
                origin: RuleOrigin::Learned,
                stage: RuleStage::Candidate,
                shadow_rate: CANDIDATE_SHADOW_RATE,
                created_at: now_ts,
                updated_at: now_ts,
                source_cluster_id: Some(cluster.cluster_id.clone()),
                offline_replay: Some(CandidateReplaySummary::from(&verification)),
                pruned_reason: None,
            });
            store.push_evolution(now_ts, "learned_candidate", rule_id, summary);
            true
        }
        Ok(verification) => {
            let reason = verification
                .rejection_reason
                .unwrap_or_else(|| "offline replay gate failed".to_owned());
            store.push_evolution(now_ts, "rejected_by_gate", &candidate.id, reason);
            false
        }
        Err(err) => {
            store.push_evolution(now_ts, "rejected_by_gate", &candidate.id, err.to_string());
            false
        }
    }
}

fn normalize_candidate_id(raw: &str, cluster_id: &str) -> String {
    let slug: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(48)
        .collect();
    if slug.is_empty() {
        format!("learned-{cluster_id}")
    } else if slug.starts_with("learned-") {
        slug
    } else {
        format!("learned-{slug}")
    }
}

fn validate_synthesized_rule(
    candidate: &ReflexRule,
    store: &UserReflexStore,
) -> Result<(), String> {
    if store.rules.iter().any(|r| r.rule.id == candidate.id) {
        return Err(format!("duplicate rule id `{}`", candidate.id));
    }
    let prompt_chars = candidate.prompt.trim().chars().count();
    if prompt_chars == 0 || prompt_chars > MAX_SYNTHESIZED_PROMPT_CHARS {
        return Err(format!(
            "prompt length {prompt_chars} outside 1..={MAX_SYNTHESIZED_PROMPT_CHARS}"
        ));
    }
    if !condition_has_specific_anchor(&candidate.condition) {
        return Err("condition lacks a specific non-wildcard regex anchor".to_owned());
    }
    let probe = ReflexPack {
        schema_version: PROTOCOL_VERSION.to_owned(),
        pack_id: "validate-candidate".to_owned(),
        max_rules: 1,
        max_prompt_chars: MAX_SYNTHESIZED_PROMPT_CHARS,
        rules: vec![candidate.clone()],
    };
    probe.compile().map_err(|err| err.to_string())?;
    Ok(())
}

fn condition_has_specific_anchor(condition: &Condition) -> bool {
    match condition {
        Condition::StderrRegex { pattern }
        | Condition::StdoutRegex { pattern }
        | Condition::ArgsRegex { pattern }
        | Condition::TextRegex { pattern } => is_specific_regex(pattern),
        Condition::All { conditions } => conditions.iter().any(condition_has_specific_anchor),
        Condition::Any { conditions } => {
            !conditions.is_empty() && conditions.iter().all(condition_has_specific_anchor)
        }
        _ => false,
    }
}

fn is_specific_regex(pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.len() < 4 {
        return false;
    }
    let stripped = trimmed
        .trim_start_matches("(?i)")
        .trim_start_matches("^")
        .trim_end_matches("$");
    if matches!(stripped, ".*" | ".+" | "\\S" | "\\S+" | ".+?" | ".*?") {
        return false;
    }
    stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .count()
        >= 3
}

async fn synthesize_candidate_via_llm(
    state: &AppState,
    upstream: &upstreams::Upstream,
    model: &str,
    cluster: &PainPointCluster,
    existing_ids: &[String],
) -> Result<ReflexRule, String> {
    let prompt_payload = json!({
        "cluster_id": cluster.cluster_id,
        "tool": cluster.tool,
        "exit_code": cluster.exit_code,
        "normalized_error": cluster.normalized_error,
        "affected_tapes": cluster.affected_tapes,
        "uncovered_repeats": cluster.uncovered_repeats,
        "sample_args": cluster.sample_args,
        "sample_stderr": cluster.sample_stderr,
        "existing_rule_ids": existing_ids,
    });
    let input = json!([
        {
            "role": "developer",
            "content": SYNTHESIS_SYSTEM_PROMPT,
        },
        {
            "role": "user",
            "content": serde_json::to_string_pretty(&prompt_payload).unwrap_or_default(),
        }
    ]);
    let response = send_responses_request(
        state,
        None,
        upstream,
        model,
        Some("low"),
        false,
        input,
        false,
        false,
        false,
        false,
        false,
        false,
        None,
    )
    .await
    .map_err(|err| err.message)?;

    let text = response_text(&response.value)
        .ok_or_else(|| "synthesizer returned empty response".to_owned())?;
    parse_candidate_rule_json(&text)
}

pub(super) fn parse_candidate_rule_json(raw: &str) -> Result<ReflexRule, String> {
    let trimmed = raw.trim();
    let unfenced = if trimmed.starts_with("```") {
        let after_header = trimmed
            .split_once('\n')
            .map(|(_, rest)| rest)
            .unwrap_or(trimmed);
        after_header
            .rsplit_once("```")
            .map(|(body, _)| body)
            .unwrap_or(after_header)
            .trim()
    } else {
        trimmed
    };
    let json_slice = match (unfenced.find('{'), unfenced.rfind('}')) {
        (Some(start), Some(end)) if start < end => &unfenced[start..=end],
        _ => unfenced,
    };
    serde_json::from_str::<ReflexRule>(json_slice)
        .map_err(|err| format!("invalid synthesized ReflexRule JSON: {err}"))
}

fn prune_old_timestamps(timestamps: &mut Vec<i64>, now_ts: i64) {
    let cutoff = now_ts.saturating_sub(86_400);
    timestamps.retain(|ts| *ts >= cutoff);
}
