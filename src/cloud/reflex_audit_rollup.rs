//! Incremental per-thread audit summary extraction and cross-thread root-clustered
//! `AuditReport` rollup.
//!
//! Each settled thread is evaluated at most once per `(pack_hash, max_record_id)`
//! using upstream `reflex::audit::audit_tapes` on the thread's own tape (which
//! contains at most one first exposure per rule). Cross-thread aggregation over
//! any time window (`24h`, `7d`, `30d`, or trainer) then performs exact
//! root-task first-exposure winner selection in memory without touching SQLite.

use super::reflex::audit::{
    AuditConfig, AuditReport, ReceiptCounts, RuleAudit, RuleVerdict, audit_tapes,
};
use super::reflex::pack::CompiledPack;
use super::reflex::protocol::{Event, EventKind, HintFeedbackStatus};
use super::reflex_runtime::{
    AUDIT_RECENT_EVENTS_LIMIT, AuditTape, RecentReflexEvent, RuleClusterCounts,
};
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

const FISHER_EPS: f64 = 1e-12;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum CachedReceiptKind {
    BreakOut,
    Ignored,
    Backfire,
    Inconclusive,
    DelayedRelapse,
    Truncated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CachedExposureOutcome {
    pub(super) rule_id: String,
    pub(super) status: HintFeedbackStatus,
    pub(super) created_at: i64,
    pub(super) record_id: i64,
    pub(super) ev_idx: usize,
    #[serde(default)]
    pub(super) unknown_rule: bool,
    #[serde(default)]
    pub(super) invalid_empty_hint: bool,
    #[serde(default)]
    pub(super) truncated: bool,
    #[serde(default)]
    pub(super) repeated_in_session: bool,
    #[serde(default)]
    pub(super) repeated_in_window: bool,
    #[serde(default)]
    pub(super) post_errors: usize,
    #[serde(default)]
    pub(super) human_intervened: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) receipt: Option<CachedReceiptKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(super) struct ThreadAuditSummary {
    pub(super) root_thread_id: String,
    pub(super) has_feedback: bool,
    pub(super) mismatched_segments: usize,
    pub(super) segment_dedup_keys: Vec<String>,
    pub(super) unknown_dropped_stale: usize,
    pub(super) invalid_dropped_stale: usize,
    pub(super) dropped_stale_by_rule: BTreeMap<String, usize>,
    pub(super) candidate_within_treatment_shadow_by_rule: BTreeMap<String, usize>,
    pub(super) first_exposures: Vec<CachedExposureOutcome>,
    pub(super) recent_events: Vec<RecentReflexEvent>,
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

fn split_tape_sessions(tape: &[Event]) -> Vec<(usize, &[Event])> {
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
        return vec![(0, tape)];
    }
    let mut segments = Vec::new();
    if let Some(&first) = starts.first()
        && first > 0
    {
        segments.push((0, &tape[..first]));
    }
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(tape.len());
        if start < end {
            segments.push((start, &tape[start..end]));
        }
    }
    segments
}

fn segment_dedup_key(segment: &[Event]) -> String {
    for event in segment {
        if let EventKind::SessionStart { meta, .. } = &event.kind
            && let Some(session_id) = meta.get("session_id")
            && !session_id.trim().is_empty()
        {
            return format!("sid:{}", session_id.trim());
        }
    }
    let mut hasher = Sha256::new();
    for event in segment {
        if let Ok(bytes) = serde_json::to_vec(event) {
            hasher.update(bytes);
        }
        hasher.update(b"\n");
    }
    format!("sha:{:x}", hasher.finalize())
}

fn segment_declared_pack_hash(segment: &[Event]) -> Option<&str> {
    for event in segment {
        if let EventKind::SessionStart { meta, .. } = &event.kind
            && let Some(hash) = meta.get("pack_hash")
            && !hash.trim().is_empty()
        {
            return Some(hash.trim());
        }
    }
    None
}

fn receipt_kind_from_counts(receipts: &ReceiptCounts) -> Option<CachedReceiptKind> {
    if receipts.truncated > 0 {
        Some(CachedReceiptKind::Truncated)
    } else if receipts.ignored > 0 {
        Some(CachedReceiptKind::Ignored)
    } else if receipts.delayed_relapse > 0 {
        Some(CachedReceiptKind::DelayedRelapse)
    } else if receipts.backfire > 0 {
        Some(CachedReceiptKind::Backfire)
    } else if receipts.break_out > 0 {
        Some(CachedReceiptKind::BreakOut)
    } else if receipts.inconclusive > 0 {
        Some(CachedReceiptKind::Inconclusive)
    } else {
        None
    }
}

/// Evaluates a single thread's `AuditTape` against `compiled` into a compact,
/// cacheable `ThreadAuditSummary`.
pub(super) fn evaluate_thread_audit_summary(
    compiled: &CompiledPack,
    tape: &AuditTape,
    mut recent_events: Vec<RecentReflexEvent>,
    config: &AuditConfig,
) -> Result<ThreadAuditSummary, ApiError> {
    recent_events.sort_by_key(|a| std::cmp::Reverse((a.created_at, a.record_id)));
    recent_events.truncate(AUDIT_RECENT_EVENTS_LIMIT);

    let root_thread_id = tape
        .events
        .iter()
        .find_map(|ev| match &ev.kind {
            EventKind::SessionStart { meta, .. } => meta
                .get("root_thread_id")
                .or_else(|| meta.get("session_id"))
                .cloned(),
            _ => None,
        })
        .unwrap_or_else(|| tape.thread_id.clone());

    if tape.events.is_empty() {
        return Ok(ThreadAuditSummary {
            root_thread_id,
            has_feedback: !recent_events.is_empty(),
            recent_events,
            ..Default::default()
        });
    }

    let known_rules: HashSet<&str> = compiled.rules.iter().map(|r| r.id.as_str()).collect();
    let mut mismatched_segments = 0usize;
    let mut segment_dedup_keys: Vec<String> = Vec::new();
    let mut seen_local_keys: HashSet<String> = HashSet::new();
    let mut unknown_dropped_stale = 0usize;
    let mut invalid_dropped_stale = 0usize;
    let mut dropped_stale_by_rule: BTreeMap<String, usize> = BTreeMap::new();
    let mut candidate_within_treatment_shadow_by_rule: BTreeMap<String, usize> = BTreeMap::new();

    // Pass 1 (thread-local): pick earliest eligible exposure per rule_id across
    // all pack-matching segments of this thread.
    struct LocalWinner {
        rank: (i64, i64, usize),
        status: HintFeedbackStatus,
        unknown_rule: bool,
        invalid_empty_hint: bool,
    }
    let mut local_winners: HashMap<String, LocalWinner> = HashMap::new();
    let mut matching_segments: Vec<(usize, &[Event])> = Vec::new();

    for (seg_offset, segment) in split_tape_sessions(&tape.events) {
        if let Some(seg_hash) = segment_declared_pack_hash(segment)
            && seg_hash != compiled.pack_hash
        {
            mismatched_segments += 1;
            continue;
        }
        let dedup_key = segment_dedup_key(segment);
        if !seen_local_keys.insert(dedup_key.clone()) {
            continue;
        }
        segment_dedup_keys.push(dedup_key);
        matching_segments.push((seg_offset, segment));

        for (local_idx, ev) in segment.iter().enumerate() {
            let ev_idx = seg_offset + local_idx;
            if let EventKind::HintFeedback {
                hint_id,
                reflex_id,
                status,
            } = &ev.kind
            {
                if *status == HintFeedbackStatus::ShadowWithheld
                    && tape.candidate_within_treatment_hint_ids.contains(hint_id)
                {
                    *candidate_within_treatment_shadow_by_rule
                        .entry(reflex_id.clone())
                        .or_insert(0) += 1;
                    continue;
                }
                if *status == HintFeedbackStatus::DroppedStale {
                    if !known_rules.contains(reflex_id.as_str()) {
                        unknown_dropped_stale += 1;
                    } else if hint_id.trim().is_empty() {
                        invalid_dropped_stale += 1;
                    } else {
                        *dropped_stale_by_rule.entry(reflex_id.clone()).or_insert(0) += 1;
                    }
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
                let rank = (created_at, record_id, ev_idx);
                let unknown_rule = !known_rules.contains(reflex_id.as_str());
                let invalid_empty_hint = !unknown_rule && hint_id.trim().is_empty();
                match local_winners.get_mut(reflex_id) {
                    Some(existing) if rank < existing.rank => {
                        *existing = LocalWinner {
                            rank,
                            status: *status,
                            unknown_rule,
                            invalid_empty_hint,
                        };
                    }
                    Some(_) => {}
                    None => {
                        local_winners.insert(
                            reflex_id.clone(),
                            LocalWinner {
                                rank,
                                status: *status,
                                unknown_rule,
                                invalid_empty_hint,
                            },
                        );
                    }
                }
            }
        }
    }

    // Pass 2: build a thread-local filtered tape containing at most 1 known
    // non-empty exposure per rule, and run upstream `audit_tapes` once.
    let mut filtered_tape: Vec<Event> = Vec::with_capacity(tape.events.len());
    for (seg_offset, segment) in matching_segments {
        for (local_idx, ev) in segment.iter().enumerate() {
            let ev_idx = seg_offset + local_idx;
            if let EventKind::HintFeedback {
                hint_id,
                reflex_id,
                status,
            } = &ev.kind
            {
                if *status == HintFeedbackStatus::ShadowWithheld
                    && tape.candidate_within_treatment_hint_ids.contains(hint_id)
                {
                    continue;
                }
                if matches!(
                    status,
                    HintFeedbackStatus::Delivered | HintFeedbackStatus::ShadowWithheld
                ) {
                    let is_known_winner = local_winners.get(reflex_id).is_some_and(|w| {
                        w.rank.2 == ev_idx && !w.unknown_rule && !w.invalid_empty_hint
                    });
                    if !is_known_winner {
                        continue;
                    }
                }
            }
            filtered_tape.push(ev.clone());
        }
    }

    let report = if filtered_tape.is_empty() {
        None
    } else {
        Some(
            audit_tapes(compiled, &[filtered_tape], config)
                .map_err(|err| ApiError::internal(err.to_string()))?,
        )
    };
    let rule_audit_by_id: HashMap<&str, &RuleAudit> = report
        .as_ref()
        .map(|r| r.rules.iter().map(|ra| (ra.rule_id.as_str(), ra)).collect())
        .unwrap_or_default();

    let mut first_exposures: Vec<CachedExposureOutcome> = Vec::with_capacity(local_winners.len());
    for (rule_id, winner) in local_winners {
        let (created_at, record_id, ev_idx) = winner.rank;
        if winner.unknown_rule || winner.invalid_empty_hint {
            first_exposures.push(CachedExposureOutcome {
                rule_id,
                status: winner.status,
                created_at,
                record_id,
                ev_idx,
                unknown_rule: winner.unknown_rule,
                invalid_empty_hint: winner.invalid_empty_hint,
                truncated: false,
                repeated_in_session: false,
                repeated_in_window: false,
                post_errors: 0,
                human_intervened: false,
                receipt: None,
            });
            continue;
        }
        let Some(ra) = rule_audit_by_id.get(rule_id.as_str()) else {
            continue;
        };
        let is_treatment = winner.status == HintFeedbackStatus::Delivered;
        let truncated = ra.truncated_n > 0;
        let (repeated_in_session, repeated_in_window, post_errors, human_intervened, receipt) =
            if truncated {
                (
                    false,
                    false,
                    0,
                    false,
                    if is_treatment {
                        Some(CachedReceiptKind::Truncated)
                    } else {
                        None
                    },
                )
            } else if is_treatment {
                (
                    ra.treatment_repeat_rate.unwrap_or(0.0) >= 0.5,
                    ra.treatment_short_repeat_rate.unwrap_or(0.0) >= 0.5,
                    ra.treatment_post_error_avg.unwrap_or(0.0).round() as usize,
                    ra.treatment_human_interrupt_rate.unwrap_or(0.0) >= 0.5,
                    receipt_kind_from_counts(&ra.receipts),
                )
            } else {
                (
                    ra.shadow_repeat_rate.unwrap_or(0.0) >= 0.5,
                    ra.shadow_short_repeat_rate.unwrap_or(0.0) >= 0.5,
                    ra.shadow_post_error_avg.unwrap_or(0.0).round() as usize,
                    ra.shadow_human_interrupt_rate.unwrap_or(0.0) >= 0.5,
                    None,
                )
            };
        first_exposures.push(CachedExposureOutcome {
            rule_id,
            status: winner.status,
            created_at,
            record_id,
            ev_idx,
            unknown_rule: false,
            invalid_empty_hint: false,
            truncated,
            repeated_in_session,
            repeated_in_window,
            post_errors,
            human_intervened,
            receipt,
        });
    }
    first_exposures.sort_by(|a, b| a.rule_id.cmp(&b.rule_id));

    Ok(ThreadAuditSummary {
        root_thread_id,
        has_feedback: true,
        mismatched_segments,
        segment_dedup_keys,
        unknown_dropped_stale,
        invalid_dropped_stale,
        dropped_stale_by_rule,
        candidate_within_treatment_shadow_by_rule,
        first_exposures,
        recent_events,
    })
}

/// Aggregates cached per-thread summaries across a window into the exact same
/// `(AuditReport, BTreeMap<String, RuleClusterCounts>)` produced by
/// `audit_tapes_root_clustered`.
pub(super) fn aggregate_cached_audit_summaries(
    compiled: &CompiledPack,
    summaries: &[(&str, &ThreadAuditSummary)],
    config: &AuditConfig,
) -> (AuditReport, BTreeMap<String, RuleClusterCounts>) {
    let mut by_rule: BTreeMap<String, RuleAccumulator> = compiled
        .rules
        .iter()
        .map(|rule| (rule.id.clone(), RuleAccumulator::default()))
        .collect();

    let mut seen_tape_keys: HashSet<&str> = HashSet::with_capacity(summaries.len());
    let mut tapes_analyzed = 0usize;
    let mut duplicate_tapes_skipped = 0usize;
    let mut mismatched_pack_tapes_skipped = 0usize;
    let mut unknown_rule_feedback_skipped = 0usize;
    let mut invalid_feedback_skipped = 0usize;

    let mut candidate_within_treatment_shadow_n: BTreeMap<String, usize> = BTreeMap::new();

    // Pass 1: find globally earliest exposure per (root_thread_id, rule_id).
    type GlobalRank<'a> = (i64, i64, &'a str, usize);
    let mut winners: HashMap<(&str, &str), (GlobalRank<'_>, &CachedExposureOutcome)> =
        HashMap::new();

    for &(thread_id, summary) in summaries {
        if !summary.has_feedback {
            continue;
        }
        mismatched_pack_tapes_skipped += summary.mismatched_segments;
        let mut any_fresh_segment = false;
        for key in &summary.segment_dedup_keys {
            if seen_tape_keys.insert(key.as_str()) {
                tapes_analyzed += 1;
                any_fresh_segment = true;
            } else {
                duplicate_tapes_skipped += 1;
            }
        }
        if !any_fresh_segment {
            continue;
        }

        unknown_rule_feedback_skipped += summary.unknown_dropped_stale;
        invalid_feedback_skipped += summary.invalid_dropped_stale;
        for (rule_id, count) in &summary.dropped_stale_by_rule {
            if let Some(acc) = by_rule.get_mut(rule_id) {
                acc.dropped_stale += *count;
            }
        }
        for (rule_id, count) in &summary.candidate_within_treatment_shadow_by_rule {
            *candidate_within_treatment_shadow_n
                .entry(rule_id.clone())
                .or_insert(0) += *count;
        }

        let root_id = summary.root_thread_id.as_str();
        for exp in &summary.first_exposures {
            let rank: GlobalRank<'_> = (exp.created_at, exp.record_id, thread_id, exp.ev_idx);
            let key = (root_id, exp.rule_id.as_str());
            match winners.get_mut(&key) {
                Some((best_rank, best_exp)) if rank < *best_rank => {
                    *best_rank = rank;
                    *best_exp = exp;
                }
                Some(_) => {}
                None => {
                    winners.insert(key, (rank, exp));
                }
            }
        }
    }

    // Pass 2: fold winning exposures into rule accumulators and root counts.
    let mut treatment_roots: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut shadow_roots: BTreeMap<String, HashSet<String>> = BTreeMap::new();

    for ((root_id, rule_id), (_, exp)) in winners {
        match exp.status {
            HintFeedbackStatus::Delivered => {
                treatment_roots
                    .entry(rule_id.to_owned())
                    .or_default()
                    .insert(root_id.to_owned());
            }
            HintFeedbackStatus::ShadowWithheld => {
                shadow_roots
                    .entry(rule_id.to_owned())
                    .or_default()
                    .insert(root_id.to_owned());
            }
            HintFeedbackStatus::DroppedStale => continue,
        }

        if exp.unknown_rule {
            unknown_rule_feedback_skipped += 1;
            continue;
        }
        if exp.invalid_empty_hint {
            invalid_feedback_skipped += 1;
            continue;
        }
        let Some(acc) = by_rule.get_mut(rule_id) else {
            unknown_rule_feedback_skipped += 1;
            continue;
        };
        let group = match exp.status {
            HintFeedbackStatus::Delivered => &mut acc.treatment,
            HintFeedbackStatus::ShadowWithheld => &mut acc.shadow,
            HintFeedbackStatus::DroppedStale => continue,
        };
        group.total_n += 1;
        if exp.truncated {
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
        if exp.status == HintFeedbackStatus::Delivered
            && let Some(receipt) = exp.receipt
        {
            match receipt {
                CachedReceiptKind::BreakOut => acc.receipts.break_out += 1,
                CachedReceiptKind::Ignored => acc.receipts.ignored += 1,
                CachedReceiptKind::Backfire => acc.receipts.backfire += 1,
                CachedReceiptKind::Inconclusive => acc.receipts.inconclusive += 1,
                CachedReceiptKind::DelayedRelapse => acc.receipts.delayed_relapse += 1,
                CachedReceiptKind::Truncated => acc.receipts.truncated += 1,
            }
        }
    }

    let mut all_rules: HashSet<String> = HashSet::new();
    all_rules.extend(treatment_roots.keys().cloned());
    all_rules.extend(shadow_roots.keys().cloned());
    all_rules.extend(candidate_within_treatment_shadow_n.keys().cloned());
    let mut rule_clusters = BTreeMap::new();
    for rule_id in all_rules {
        rule_clusters.insert(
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

        let mut rule_audit = finalize_rule_audit(rule_id, &acc, config.min_samples);
        let clusters = rule_clusters
            .get(&rule_audit.rule_id)
            .copied()
            .unwrap_or_default();
        if clusters.distinct_treatment_roots < config.min_samples
            || clusters.distinct_shadow_roots < config.min_samples
        {
            rule_audit.verdict = RuleVerdict::Collecting;
        }
        rules.push(rule_audit);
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

    let report = AuditReport {
        pack_id: compiled.pack_id.clone(),
        pack_hash: compiled.pack_hash.clone(),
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
    };

    (report, rule_clusters)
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
