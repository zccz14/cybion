use super::pack::{CompiledCondition, CompiledPack, CompiledRule, LexicalScope, MetricField};
use super::protocol::{Event, EventKind, HintFeedbackStatus};
use super::state::{HiddenState, StateError, eval_condition};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const DEFAULT_LOOKAHEAD_EVENTS: usize = 8;
pub const DEFAULT_MIN_SAMPLES: usize = 30;
const FISHER_EPS: f64 = 1e-12;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AuditConfig {
    pub lookahead_events: usize,
    pub min_samples: usize,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            lookahead_events: DEFAULT_LOOKAHEAD_EVENTS,
            min_samples: DEFAULT_MIN_SAMPLES,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReceiptCounts {
    pub break_out: usize,
    pub ignored: usize,
    pub backfire: usize,
    pub inconclusive: usize,
    #[serde(default)]
    pub delayed_relapse: usize,
    #[serde(default)]
    pub truncated: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RuleVerdict {
    KeepProven,
    PruneNoLift,
    PruneHarmful,
    Collecting,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleAudit {
    pub rule_id: String,
    pub delivered_n: usize,
    pub shadow_n: usize,
    pub dropped_stale_n: usize,
    #[serde(default)]
    pub valid_treatment_n: usize,
    #[serde(default)]
    pub valid_shadow_n: usize,
    #[serde(default)]
    pub truncated_n: usize,
    pub treatment_repeat_rate: Option<f64>,
    pub shadow_repeat_rate: Option<f64>,
    #[serde(default)]
    pub treatment_short_repeat_rate: Option<f64>,
    #[serde(default)]
    pub shadow_short_repeat_rate: Option<f64>,
    #[serde(default)]
    pub delayed_relapse_rate: Option<f64>,
    pub causal_lift: Option<f64>,
    pub z_score: Option<f64>,
    #[serde(default)]
    pub fisher_p_value: Option<f64>,
    pub estimated_prevented_repeats: f64,
    pub treatment_post_error_avg: Option<f64>,
    pub shadow_post_error_avg: Option<f64>,
    pub treatment_human_interrupt_rate: Option<f64>,
    pub shadow_human_interrupt_rate: Option<f64>,
    pub receipts: ReceiptCounts,
    pub verdict: RuleVerdict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub pack_id: String,
    pub pack_hash: String,
    pub tapes_analyzed: usize,
    #[serde(default)]
    pub duplicate_tapes_skipped: usize,
    #[serde(default)]
    pub mismatched_pack_tapes_skipped: usize,
    #[serde(default)]
    pub unknown_rule_feedback_skipped: usize,
    #[serde(default)]
    pub invalid_feedback_skipped: usize,
    pub total_delivered: usize,
    pub total_shadow_withheld: usize,
    pub total_dropped_stale: usize,
    #[serde(default)]
    pub valid_treatment_n: usize,
    #[serde(default)]
    pub valid_shadow_n: usize,
    #[serde(default)]
    pub truncated_n: usize,
    pub treatment_repeat_rate: Option<f64>,
    pub shadow_repeat_rate: Option<f64>,
    #[serde(default)]
    pub treatment_short_repeat_rate: Option<f64>,
    #[serde(default)]
    pub shadow_short_repeat_rate: Option<f64>,
    #[serde(default)]
    pub delayed_relapse_rate: Option<f64>,
    pub repeat_rate_reduction: Option<f64>,
    #[serde(default)]
    pub stratified_repeat_reduction: Option<f64>,
    pub estimated_prevented_repeats: f64,
    pub treatment_post_error_avg: Option<f64>,
    pub shadow_post_error_avg: Option<f64>,
    pub treatment_human_interrupt_rate: Option<f64>,
    pub shadow_human_interrupt_rate: Option<f64>,
    pub receipts: ReceiptCounts,
    pub rules: Vec<RuleAudit>,
}

#[derive(Debug, Clone)]
struct OpenExposure {
    rule_id: String,
    status: HintFeedbackStatus,
    triggered_on_error: Option<bool>,
    remaining_lookahead: usize,
    observed_post_events: usize,
    repeated_in_window: bool,
    repeated_in_session: bool,
    post_errors: usize,
    post_successes_before_human: usize,
    human_intervened: bool,
}

#[derive(Debug, Default)]
struct GroupAccumulator {
    total_n: usize,
    valid_n: usize,
    truncated_n: usize,
    repeats: usize,
    short_repeats: usize,
    delayed_relapses: usize,
    post_errors: usize,
    human_interrupts: usize,
}

#[derive(Debug, Default)]
struct RuleAccumulator {
    treatment: GroupAccumulator,
    shadow: GroupAccumulator,
    dropped_stale: usize,
    receipts: ReceiptCounts,
}

pub fn audit_tapes(
    pack: &CompiledPack,
    tapes: &[Vec<Event>],
    config: &AuditConfig,
) -> Result<AuditReport, StateError> {
    let rule_index: BTreeMap<&str, &CompiledRule> = pack
        .rules
        .iter()
        .map(|rule| (rule.id.as_str(), rule))
        .collect();
    let mut by_rule: BTreeMap<String, RuleAccumulator> = pack
        .rules
        .iter()
        .map(|rule| (rule.id.clone(), RuleAccumulator::default()))
        .collect();

    let mut seen_tape_keys: HashSet<String> = HashSet::with_capacity(tapes.len());
    let mut tapes_analyzed = 0usize;
    let mut duplicate_tapes_skipped = 0usize;
    let mut mismatched_pack_tapes_skipped = 0usize;
    let mut unknown_rule_feedback_skipped = 0usize;
    let mut invalid_feedback_skipped = 0usize;

    for tape in tapes {
        for segment in split_tape_sessions(tape) {
            if let Some(tape_pack_hash) = tape_declared_pack_hash(segment)
                && tape_pack_hash != pack.pack_hash
            {
                mismatched_pack_tapes_skipped += 1;
                continue;
            }
            let key = tape_dedup_key(segment);
            if !seen_tape_keys.insert(key) {
                duplicate_tapes_skipped += 1;
                continue;
            }
            tapes_analyzed += 1;
            audit_single_tape(
                pack,
                &rule_index,
                segment,
                config.lookahead_events,
                &mut by_rule,
                &mut unknown_rule_feedback_skipped,
                &mut invalid_feedback_skipped,
            )?;
        }
    }

    let mut global_treatment = GroupAccumulator::default();
    let mut global_shadow = GroupAccumulator::default();
    let mut total_dropped_stale = 0usize;
    let mut global_receipts = ReceiptCounts::default();
    let mut rules = Vec::with_capacity(by_rule.len());

    for (rule_id, acc) in by_rule {
        global_treatment.total_n += acc.treatment.total_n;
        global_treatment.valid_n += acc.treatment.valid_n;
        global_treatment.truncated_n += acc.treatment.truncated_n;
        global_treatment.repeats += acc.treatment.repeats;
        global_treatment.short_repeats += acc.treatment.short_repeats;
        global_treatment.delayed_relapses += acc.treatment.delayed_relapses;
        global_treatment.post_errors += acc.treatment.post_errors;
        global_treatment.human_interrupts += acc.treatment.human_interrupts;

        global_shadow.total_n += acc.shadow.total_n;
        global_shadow.valid_n += acc.shadow.valid_n;
        global_shadow.truncated_n += acc.shadow.truncated_n;
        global_shadow.repeats += acc.shadow.repeats;
        global_shadow.short_repeats += acc.shadow.short_repeats;
        global_shadow.delayed_relapses += acc.shadow.delayed_relapses;
        global_shadow.post_errors += acc.shadow.post_errors;
        global_shadow.human_interrupts += acc.shadow.human_interrupts;

        total_dropped_stale += acc.dropped_stale;
        global_receipts.break_out += acc.receipts.break_out;
        global_receipts.ignored += acc.receipts.ignored;
        global_receipts.backfire += acc.receipts.backfire;
        global_receipts.inconclusive += acc.receipts.inconclusive;
        global_receipts.delayed_relapse += acc.receipts.delayed_relapse;
        global_receipts.truncated += acc.receipts.truncated;

        rules.push(finalize_rule_audit(rule_id, &acc, config.min_samples));
    }

    let treatment_repeat_rate = ratio(global_treatment.repeats, global_treatment.valid_n);
    let shadow_repeat_rate = ratio(global_shadow.repeats, global_shadow.valid_n);
    let treatment_short_repeat_rate =
        ratio(global_treatment.short_repeats, global_treatment.valid_n);
    let shadow_short_repeat_rate = ratio(global_shadow.short_repeats, global_shadow.valid_n);
    let delayed_relapse_rate = ratio(global_treatment.delayed_relapses, global_treatment.valid_n);
    let repeat_rate_reduction = match (shadow_repeat_rate, treatment_repeat_rate) {
        (Some(s), Some(t)) => Some(s - t),
        _ => None,
    };

    let mut stratified_sum = 0.0f64;
    let mut stratified_count = 0usize;
    let mut estimated_prevented_repeats = 0.0f64;
    for rule in &rules {
        estimated_prevented_repeats += rule.estimated_prevented_repeats;
        if rule.valid_treatment_n > 0
            && rule.valid_shadow_n > 0
            && let Some(lift) = rule.causal_lift
        {
            stratified_sum += lift;
            stratified_count += 1;
        }
    }
    let stratified_repeat_reduction = if stratified_count == 0 {
        None
    } else {
        Some(stratified_sum / stratified_count as f64)
    };

    Ok(AuditReport {
        pack_id: pack.pack_id.clone(),
        pack_hash: pack.pack_hash.clone(),
        tapes_analyzed,
        duplicate_tapes_skipped,
        mismatched_pack_tapes_skipped,
        unknown_rule_feedback_skipped,
        invalid_feedback_skipped,
        total_delivered: global_treatment.total_n,
        total_shadow_withheld: global_shadow.total_n,
        total_dropped_stale,
        valid_treatment_n: global_treatment.valid_n,
        valid_shadow_n: global_shadow.valid_n,
        truncated_n: global_treatment.truncated_n + global_shadow.truncated_n,
        treatment_repeat_rate,
        shadow_repeat_rate,
        treatment_short_repeat_rate,
        shadow_short_repeat_rate,
        delayed_relapse_rate,
        repeat_rate_reduction,
        stratified_repeat_reduction,
        estimated_prevented_repeats,
        treatment_post_error_avg: ratio(global_treatment.post_errors, global_treatment.valid_n),
        shadow_post_error_avg: ratio(global_shadow.post_errors, global_shadow.valid_n),
        treatment_human_interrupt_rate: ratio(
            global_treatment.human_interrupts,
            global_treatment.valid_n,
        ),
        shadow_human_interrupt_rate: ratio(global_shadow.human_interrupts, global_shadow.valid_n),
        receipts: global_receipts,
        rules,
    })
}

fn split_tape_sessions(tape: &[Event]) -> Vec<&[Event]> {
    if tape.is_empty() {
        return Vec::new();
    }
    let mut starts = Vec::new();
    for (idx, event) in tape.iter().enumerate() {
        if matches!(event.kind, EventKind::SessionStart { .. }) {
            starts.push(idx);
        }
    }
    if starts.len() <= 1 && starts.first().copied().unwrap_or(0) == 0 {
        return vec![tape];
    }
    let mut segments = Vec::new();
    if let Some(&first) = starts.first()
        && first > 0
    {
        segments.push(&tape[..first]);
    }
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(tape.len());
        if start < end {
            segments.push(&tape[start..end]);
        }
    }
    segments
}

fn tape_dedup_key(tape: &[Event]) -> String {
    for event in tape {
        if let EventKind::SessionStart { meta, .. } = &event.kind
            && let Some(session_id) = meta.get("session_id")
            && !session_id.trim().is_empty()
        {
            return format!("sid:{}", session_id.trim());
        }
    }
    let mut hasher = Sha256::new();
    for event in tape {
        if let Ok(bytes) = serde_json::to_vec(event) {
            hasher.update(bytes);
        }
        hasher.update(b"\n");
    }
    format!("sha:{:x}", hasher.finalize())
}

fn tape_declared_pack_hash(tape: &[Event]) -> Option<&str> {
    for event in tape {
        if let EventKind::SessionStart { meta, .. } = &event.kind
            && let Some(hash) = meta.get("pack_hash")
            && !hash.trim().is_empty()
        {
            return Some(hash.trim());
        }
    }
    None
}

fn audit_single_tape(
    pack: &CompiledPack,
    rule_index: &BTreeMap<&str, &CompiledRule>,
    tape: &[Event],
    lookahead_events: usize,
    by_rule: &mut BTreeMap<String, RuleAccumulator>,
    unknown_rule_feedback_skipped: &mut usize,
    invalid_feedback_skipped: &mut usize,
) -> Result<(), StateError> {
    let mut state = HiddenState::init(pack);
    let mut open_exposures: Vec<OpenExposure> = Vec::new();
    let mut seen_exposure_keys: HashSet<(String, String)> = HashSet::new();
    let mut emitted_hint_on_error: HashMap<String, bool> = HashMap::new();
    let mut latest_emitted_by_rule: HashMap<String, bool> = HashMap::new();

    for raw_event in tape {
        if let EventKind::HintFeedback {
            hint_id,
            reflex_id,
            status,
        } = &raw_event.kind
        {
            if !rule_index.contains_key(reflex_id.as_str()) {
                *unknown_rule_feedback_skipped += 1;
                continue;
            }
            if hint_id.trim().is_empty() {
                *invalid_feedback_skipped += 1;
                continue;
            }
            if matches!(
                status,
                HintFeedbackStatus::Delivered | HintFeedbackStatus::ShadowWithheld
            ) && !seen_exposure_keys.insert((reflex_id.clone(), hint_id.clone()))
            {
                *invalid_feedback_skipped += 1;
                continue;
            }

            let mut event = raw_event.clone();
            if let Some(last) = state.last_seq
                && event.seq <= last
            {
                event.seq = last + 1;
            }
            let _ = state.step(pack, &event)?;

            let acc = by_rule.entry(reflex_id.clone()).or_default();
            match status {
                HintFeedbackStatus::DroppedStale => {
                    acc.dropped_stale += 1;
                }
                HintFeedbackStatus::Delivered | HintFeedbackStatus::ShadowWithheld => {
                    let triggered_on_error = emitted_hint_on_error
                        .remove(hint_id)
                        .or_else(|| latest_emitted_by_rule.remove(reflex_id));
                    open_exposures.push(OpenExposure {
                        rule_id: reflex_id.clone(),
                        status: *status,
                        triggered_on_error,
                        remaining_lookahead: lookahead_events,
                        observed_post_events: 0,
                        repeated_in_window: false,
                        repeated_in_session: false,
                        post_errors: 0,
                        post_successes_before_human: 0,
                        human_intervened: false,
                    });
                }
            }
            continue;
        }

        let mut event = raw_event.clone();
        if let Some(last) = state.last_seq
            && event.seq <= last
        {
            event.seq = last + 1;
        }
        let is_error_event = matches!(
            &event.kind,
            EventKind::ToolResult { exit_code, .. } if *exit_code != 0
        );
        if let Some(hint) = state.step(pack, &event)? {
            emitted_hint_on_error.insert(hint.hint_id, is_error_event);
            latest_emitted_by_rule.insert(hint.reflex_id, is_error_event);
        }

        if matches!(&event.kind, EventKind::SessionStart { .. }) {
            continue;
        }

        let is_success_event = matches!(
            &event.kind,
            EventKind::ToolResult { exit_code, .. } if *exit_code == 0
        );
        let is_user_event = matches!(&event.kind, EventKind::UserMessage { .. });

        for exp in &mut open_exposures {
            exp.observed_post_events += 1;
            let re_matched = rule_index
                .get(exp.rule_id.as_str())
                .map(|rule| is_fresh_re_match(&rule.condition, &state, &event))
                .unwrap_or(false);
            if re_matched {
                exp.repeated_in_session = true;
            }
            if exp.remaining_lookahead > 0 {
                exp.remaining_lookahead -= 1;
                if re_matched {
                    exp.repeated_in_window = true;
                }
                if is_error_event {
                    exp.post_errors += 1;
                }
                if is_user_event {
                    exp.human_intervened = true;
                }
                if is_success_event && !exp.human_intervened {
                    exp.post_successes_before_human += 1;
                }
            }
        }
    }

    for exp in open_exposures {
        let Some(acc) = by_rule.get_mut(&exp.rule_id) else {
            continue;
        };
        let group = match exp.status {
            HintFeedbackStatus::Delivered => &mut acc.treatment,
            HintFeedbackStatus::ShadowWithheld => &mut acc.shadow,
            HintFeedbackStatus::DroppedStale => continue,
        };
        group.total_n += 1;

        if exp.observed_post_events == 0 {
            group.truncated_n += 1;
            if exp.status == HintFeedbackStatus::Delivered {
                acc.receipts.truncated += 1;
            }
            continue;
        }

        group.valid_n += 1;
        if exp.repeated_in_session {
            group.repeats += 1;
        }
        if exp.repeated_in_window {
            group.short_repeats += 1;
        }
        if !exp.repeated_in_window && exp.repeated_in_session {
            group.delayed_relapses += 1;
        }
        group.post_errors += exp.post_errors;
        if exp.human_intervened {
            group.human_interrupts += 1;
        }

        if exp.status == HintFeedbackStatus::Delivered {
            let is_backfire = exp.post_errors >= 2
                || (exp.triggered_on_error == Some(false) && exp.post_errors >= 1);
            if exp.repeated_in_window {
                acc.receipts.ignored += 1;
            } else if exp.repeated_in_session {
                acc.receipts.delayed_relapse += 1;
            } else if is_backfire {
                acc.receipts.backfire += 1;
            } else if exp.post_successes_before_human >= 1 {
                acc.receipts.break_out += 1;
            } else {
                acc.receipts.inconclusive += 1;
            }
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct FreshEval {
    matched: bool,
    fresh: bool,
    has_stateful: bool,
    stateful_fresh: bool,
    stale_failure_carryover: bool,
}

fn is_fresh_re_match(cond: &CompiledCondition, state: &HiddenState, event: &Event) -> bool {
    let res = eval_fresh_rec(cond, state, event);
    res.matched && res.fresh
}

fn eval_fresh_rec(cond: &CompiledCondition, state: &HiddenState, event: &Event) -> FreshEval {
    match cond {
        CompiledCondition::EventKind(_)
        | CompiledCondition::ToolName(_)
        | CompiledCondition::ExitCode(_)
        | CompiledCondition::ExitNonZero
        | CompiledCondition::ArgsRegex(_)
        | CompiledCondition::StdoutRegex(_)
        | CompiledCondition::StderrRegex(_)
        | CompiledCondition::TextRegex(_) => {
            let m = eval_condition(cond, state, event);
            FreshEval {
                matched: m,
                fresh: m,
                has_stateful: false,
                stateful_fresh: false,
                stale_failure_carryover: false,
            }
        }
        CompiledCondition::CwdRegex(_)
        | CompiledCondition::GoalRegex(_)
        | CompiledCondition::MinSteps(_) => {
            let m = eval_condition(cond, state, event);
            FreshEval {
                matched: m,
                fresh: false,
                has_stateful: false,
                stateful_fresh: false,
                stale_failure_carryover: false,
            }
        }
        CompiledCondition::ConsecutiveFailures { tool, .. } => {
            let m = eval_condition(cond, state, event);
            let is_fresh = m
                && matches!(
                    &event.kind,
                    EventKind::ToolResult {
                        tool: ev_tool,
                        exit_code,
                        ..
                    } if *exit_code != 0 && tool.as_deref().map(|t| t == ev_tool).unwrap_or(true)
                );
            FreshEval {
                matched: m,
                fresh: is_fresh,
                has_stateful: true,
                stateful_fresh: is_fresh,
                stale_failure_carryover: m && !is_fresh,
            }
        }
        CompiledCondition::RepeatedErrorSignature { .. } => {
            let m = eval_condition(cond, state, event);
            let is_fresh =
                m && matches!(
                    &event.kind,
                    EventKind::ToolResult { exit_code, .. } if *exit_code != 0
                ) && state
                    .window
                    .back()
                    .and_then(|d| d.error_sig.as_ref())
                    .is_some();
            FreshEval {
                matched: m,
                fresh: is_fresh,
                has_stateful: true,
                stateful_fresh: is_fresh,
                stale_failure_carryover: m && !is_fresh,
            }
        }
        CompiledCondition::TargetChurn { .. } => {
            let m = eval_condition(cond, state, event);
            let is_fresh = m
                && matches!(
                    &event.kind,
                    EventKind::ToolCall {
                        target: Some(_),
                        ..
                    } | EventKind::ToolResult {
                        target: Some(_),
                        ..
                    }
                );
            FreshEval {
                matched: m,
                fresh: is_fresh,
                has_stateful: true,
                stateful_fresh: is_fresh,
                stale_failure_carryover: false,
            }
        }
        CompiledCondition::LexicalScore { terms, scope, .. } => {
            let m = eval_condition(cond, state, event);
            match scope {
                LexicalScope::Event => {
                    let is_fresh = m
                        && !matches!(
                            &event.kind,
                            EventKind::SessionStart { .. } | EventKind::HintFeedback { .. }
                        );
                    FreshEval {
                        matched: m,
                        fresh: is_fresh,
                        has_stateful: false,
                        stateful_fresh: false,
                        stale_failure_carryover: false,
                    }
                }
                LexicalScope::Window => {
                    let body = event.kind.text_body().to_lowercase();
                    let is_fresh = m
                        && terms.iter().any(|(term, weight)| {
                            *weight > 0.0 && !term.is_empty() && body.contains(term.as_str())
                        });
                    FreshEval {
                        matched: m,
                        fresh: is_fresh,
                        has_stateful: true,
                        stateful_fresh: is_fresh,
                        stale_failure_carryover: false,
                    }
                }
                LexicalScope::Goal => FreshEval {
                    matched: m,
                    fresh: false,
                    has_stateful: false,
                    stateful_fresh: false,
                    stale_failure_carryover: false,
                },
            }
        }
        CompiledCondition::Count { condition, .. } => {
            let m = eval_condition(cond, state, event);
            let is_fresh = m && eval_condition(condition, state, event);
            FreshEval {
                matched: m,
                fresh: is_fresh,
                has_stateful: true,
                stateful_fresh: is_fresh,
                stale_failure_carryover: m && !is_fresh,
            }
        }
        CompiledCondition::Sequence { .. } => {
            let m = eval_condition(cond, state, event);
            FreshEval {
                matched: m,
                fresh: m,
                has_stateful: true,
                stateful_fresh: m,
                stale_failure_carryover: false,
            }
        }
        CompiledCondition::MetricGte { field, .. } => {
            let m = eval_condition(cond, state, event);
            let is_fresh = m
                && match field {
                    MetricField::DurationMs => matches!(&event.kind, EventKind::ToolResult { .. }),
                    MetricField::ArgsBytes => matches!(
                        &event.kind,
                        EventKind::ToolCall { .. } | EventKind::ToolResult { .. }
                    ),
                    MetricField::SubthreadCount
                    | MetricField::PresetCount { .. }
                    | MetricField::TurnCostUsd => {
                        matches!(&event.kind, EventKind::TurnMetrics { .. })
                    }
                    MetricField::CompactionCount => matches!(
                        &event.kind,
                        EventKind::Compaction {} | EventKind::TurnMetrics { .. }
                    ),
                };
            FreshEval {
                matched: m,
                fresh: is_fresh,
                has_stateful: false,
                stateful_fresh: false,
                stale_failure_carryover: false,
            }
        }
        CompiledCondition::PreCompactionErrorRepeat => {
            let m = eval_condition(cond, state, event);
            FreshEval {
                matched: m,
                fresh: m,
                has_stateful: true,
                stateful_fresh: m,
                stale_failure_carryover: false,
            }
        }
        CompiledCondition::All(items) => {
            if items.is_empty() {
                return FreshEval {
                    matched: true,
                    fresh: false,
                    has_stateful: false,
                    stateful_fresh: false,
                    stale_failure_carryover: false,
                };
            }
            let results: Vec<FreshEval> = items
                .iter()
                .map(|item| eval_fresh_rec(item, state, event))
                .collect();
            let all_matched = results.iter().all(|r| r.matched);
            let has_stateful = results.iter().any(|r| r.has_stateful);
            if !all_matched {
                return FreshEval {
                    matched: false,
                    fresh: false,
                    has_stateful,
                    stateful_fresh: false,
                    stale_failure_carryover: false,
                };
            }
            let stale_failure = results.iter().any(|r| r.stale_failure_carryover);
            let stateful_fresh = !stale_failure && results.iter().any(|r| r.stateful_fresh);
            let fresh = if stale_failure {
                false
            } else if has_stateful {
                stateful_fresh
            } else {
                results.iter().any(|r| r.fresh)
            };
            FreshEval {
                matched: true,
                fresh,
                has_stateful,
                stateful_fresh,
                stale_failure_carryover: stale_failure,
            }
        }
        CompiledCondition::Any(items) => {
            let results: Vec<FreshEval> = items
                .iter()
                .map(|item| eval_fresh_rec(item, state, event))
                .collect();
            let matched = results.iter().any(|r| r.matched);
            let fresh = results.iter().any(|r| r.matched && r.fresh);
            let has_stateful = results.iter().any(|r| r.matched && r.has_stateful);
            let stateful_fresh = results.iter().any(|r| r.matched && r.stateful_fresh);
            let stale_failure = matched
                && !fresh
                && results
                    .iter()
                    .any(|r| r.matched && r.stale_failure_carryover);
            FreshEval {
                matched,
                fresh,
                has_stateful,
                stateful_fresh,
                stale_failure_carryover: stale_failure,
            }
        }
        CompiledCondition::Not(inner) => {
            if let CompiledCondition::Not(double_inner) = inner.as_ref() {
                return eval_fresh_rec(double_inner, state, event);
            }
            let m = !eval_condition(inner, state, event);
            FreshEval {
                matched: m,
                fresh: false,
                has_stateful: false,
                stateful_fresh: false,
                stale_failure_carryover: false,
            }
        }
    }
}

fn finalize_rule_audit(rule_id: String, acc: &RuleAccumulator, min_samples: usize) -> RuleAudit {
    let treatment_valid_n = acc.treatment.valid_n;
    let shadow_valid_n = acc.shadow.valid_n;
    let treatment_repeat_rate = ratio(acc.treatment.repeats, treatment_valid_n);
    let shadow_repeat_rate = ratio(acc.shadow.repeats, shadow_valid_n);
    let treatment_short_repeat_rate = ratio(acc.treatment.short_repeats, treatment_valid_n);
    let shadow_short_repeat_rate = ratio(acc.shadow.short_repeats, shadow_valid_n);
    let delayed_relapse_rate = ratio(acc.treatment.delayed_relapses, treatment_valid_n);
    let causal_lift = match (shadow_repeat_rate, treatment_repeat_rate) {
        (Some(s), Some(t)) => Some(s - t),
        _ => None,
    };
    let z_score = two_proportion_z(
        acc.shadow.repeats,
        shadow_valid_n,
        acc.treatment.repeats,
        treatment_valid_n,
    );
    let fisher_p_value = fisher_exact_one_sided_less(
        acc.treatment.repeats,
        treatment_valid_n,
        acc.shadow.repeats,
        shadow_valid_n,
    );
    let harm_fisher_p = fisher_exact_one_sided_less(
        acc.shadow.repeats,
        shadow_valid_n,
        acc.treatment.repeats,
        treatment_valid_n,
    );
    let estimated_prevented_repeats = causal_lift
        .map(|lift| lift * (treatment_valid_n as f64))
        .unwrap_or(0.0);

    let treatment_post_error_avg = ratio(acc.treatment.post_errors, treatment_valid_n);
    let shadow_post_error_avg = ratio(acc.shadow.post_errors, shadow_valid_n);
    let min_req = min_samples.max(1);
    let enough_samples = treatment_valid_n >= min_req && shadow_valid_n >= min_req;

    let harmful_lift = enough_samples
        && lift_le_rational(
            acc.shadow.repeats,
            shadow_valid_n,
            acc.treatment.repeats,
            treatment_valid_n,
            -5,
            100,
        )
        && harm_fisher_p.unwrap_or(1.0) <= 0.10 + FISHER_EPS;
    let harmful_backfire = enough_samples
        && ratio_gt_rational(acc.receipts.backfire, treatment_valid_n, 15, 100)
        && ratio_gt_ratio(
            acc.treatment.post_errors,
            treatment_valid_n,
            acc.shadow.post_errors,
            shadow_valid_n,
        );

    let verdict = if harmful_lift || harmful_backfire {
        RuleVerdict::PruneHarmful
    } else if enough_samples
        && lift_ge_rational(
            acc.shadow.repeats,
            shadow_valid_n,
            acc.treatment.repeats,
            treatment_valid_n,
            5,
            100,
        )
        && fisher_p_value.unwrap_or(1.0) <= 0.05 + FISHER_EPS
    {
        RuleVerdict::KeepProven
    } else if enough_samples
        && lift_le_rational(
            acc.shadow.repeats,
            shadow_valid_n,
            acc.treatment.repeats,
            treatment_valid_n,
            2,
            100,
        )
    {
        RuleVerdict::PruneNoLift
    } else {
        RuleVerdict::Collecting
    };

    RuleAudit {
        rule_id,
        delivered_n: acc.treatment.total_n,
        shadow_n: acc.shadow.total_n,
        dropped_stale_n: acc.dropped_stale,
        valid_treatment_n: treatment_valid_n,
        valid_shadow_n: shadow_valid_n,
        truncated_n: acc.treatment.truncated_n + acc.shadow.truncated_n,
        treatment_repeat_rate,
        shadow_repeat_rate,
        treatment_short_repeat_rate,
        shadow_short_repeat_rate,
        delayed_relapse_rate,
        causal_lift,
        z_score,
        fisher_p_value,
        estimated_prevented_repeats,
        treatment_post_error_avg,
        shadow_post_error_avg,
        treatment_human_interrupt_rate: ratio(acc.treatment.human_interrupts, treatment_valid_n),
        shadow_human_interrupt_rate: ratio(acc.shadow.human_interrupts, shadow_valid_n),
        receipts: acc.receipts,
        verdict,
    }
}

fn lift_ge_rational(
    s_rep: usize,
    s_n: usize,
    t_rep: usize,
    t_n: usize,
    num: i128,
    den: i128,
) -> bool {
    if s_n == 0 || t_n == 0 || den <= 0 {
        return false;
    }
    let lhs = ((s_rep as i128) * (t_n as i128) - (t_rep as i128) * (s_n as i128)) * den;
    let rhs = num * (s_n as i128) * (t_n as i128);
    lhs >= rhs
}

fn lift_le_rational(
    s_rep: usize,
    s_n: usize,
    t_rep: usize,
    t_n: usize,
    num: i128,
    den: i128,
) -> bool {
    if s_n == 0 || t_n == 0 || den <= 0 {
        return false;
    }
    let lhs = ((s_rep as i128) * (t_n as i128) - (t_rep as i128) * (s_n as i128)) * den;
    let rhs = num * (s_n as i128) * (t_n as i128);
    lhs <= rhs
}

fn ratio_gt_rational(num_a: usize, den_a: usize, num_b: u128, den_b: u128) -> bool {
    if den_a == 0 || den_b == 0 {
        return false;
    }
    (num_a as u128) * den_b > num_b * (den_a as u128)
}

fn ratio_gt_ratio(num_a: usize, den_a: usize, num_b: usize, den_b: usize) -> bool {
    if den_a == 0 || den_b == 0 {
        return false;
    }
    (num_a as u128) * (den_b as u128) > (num_b as u128) * (den_a as u128)
}

fn ratio(num: usize, den: usize) -> Option<f64> {
    if den == 0 {
        None
    } else {
        Some(num as f64 / den as f64)
    }
}

fn two_proportion_z(x1: usize, n1: usize, x2: usize, n2: usize) -> Option<f64> {
    if n1 == 0 || n2 == 0 {
        return None;
    }
    let p1 = x1 as f64 / n1 as f64;
    let p2 = x2 as f64 / n2 as f64;
    let pooled = (x1 + x2) as f64 / (n1 + n2) as f64;
    let se = (pooled * (1.0 - pooled) * (1.0 / n1 as f64 + 1.0 / n2 as f64)).sqrt();
    if se <= 1e-12 {
        return None;
    }
    Some((p1 - p2) / se)
}

/// Exact one-sided Fisher test P(A <= a) for a 2x2 table with row totals `n_a`, `n_b`
/// and column total `k = a + b` out of `n_total = n_a + n_b`.
fn fisher_exact_one_sided_less(a: usize, n_a: usize, b: usize, n_b: usize) -> Option<f64> {
    if n_a == 0 || n_b == 0 || a > n_a || b > n_b {
        return None;
    }
    let k = a + b;
    let n_total = n_a + n_b;
    let min_x = k.saturating_sub(n_b);
    let max_x = a.min(k).min(n_a);

    let log_denom = ln_choose(n_total, k);
    let mut p_sum = 0.0f64;
    for x in min_x..=max_x {
        let log_num = ln_choose(n_a, x) + ln_choose(n_b, k - x);
        p_sum += (log_num - log_denom).exp();
    }
    Some(p_sum.clamp(0.0, 1.0))
}

fn ln_choose(n: usize, k: usize) -> f64 {
    if k == 0 || k == n {
        return 0.0;
    }
    ln_factorial(n) - ln_factorial(k) - ln_factorial(n - k)
}

fn ln_factorial(n: usize) -> f64 {
    if n <= 1 {
        return 0.0;
    }
    ln_gamma((n as f64) + 1.0)
}

/// Lanczos approximation for ln(Gamma(z)) accurate to ~15 decimal digits for z > 0.
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z = z - 1.0;
    let mut x = COEFFS[0];
    for (idx, &coeff) in COEFFS.iter().enumerate().skip(1) {
        x += coeff / (z + idx as f64);
    }
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}
