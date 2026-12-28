use super::pack::{CompiledCondition, CompiledPack, CompiledRule, LexicalScope, MetricField};
use super::protocol::{Event, EventKind, Hint, HintFeedbackStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

pub const MAX_WINDOW_EVENTS: usize = 64;
pub const MAX_OUTBOX_HINTS: usize = 16;
pub const MAX_PRE_COMPACTION_ERROR_SIGS: usize = 64;
const MAX_DIGEST_TEXT_CHARS: usize = 256;
const MAX_WINDOW_EVENT_TEXT_CHARS: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    PackHashMismatch { expected: String, actual: String },
    NonMonotonicSeq { last_seq: u64, incoming_seq: u64 },
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::PackHashMismatch { expected, actual } => {
                write!(
                    f,
                    "hidden state belongs to pack_hash={expected}, cannot step with pack_hash={actual}"
                )
            }
            StateError::NonMonotonicSeq {
                last_seq,
                incoming_seq,
            } => {
                write!(
                    f,
                    "non-monotonic event seq: incoming {incoming_seq} <= last_seq {last_seq}"
                )
            }
        }
    }
}

impl std::error::Error for StateError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventDigest {
    pub seq: u64,
    pub kind: String,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub error_sig: Option<String>,
    #[serde(default)]
    pub text_excerpt: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryRecord {
    pub count: u32,
    #[serde(default)]
    pub shadow_count: u32,
    pub last_delivered_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollResult {
    pub hint: Option<Hint>,
    pub dropped_stale: Vec<Hint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HiddenState {
    pub pack_id: String,
    pub pack_hash: String,
    pub last_seq: Option<u64>,
    pub total_events: u64,
    pub hint_counter: u64,
    pub session_goal: String,
    pub session_cwd: String,
    pub consecutive_failures_all: u32,
    pub consecutive_failures_by_tool: BTreeMap<String, u32>,
    pub delivered_by_rule: BTreeMap<String, DeliveryRecord>,
    pub in_flight_by_rule: BTreeMap<String, String>,
    pub window: VecDeque<EventDigest>,
    #[serde(default)]
    pub recent_events: VecDeque<Event>,
    pub outbox: VecDeque<Hint>,
    #[serde(default)]
    pub evicted_hints: u64,
    #[serde(default)]
    pub session_epoch: u64,
    #[serde(default)]
    pub session_events: u64,
    #[serde(default)]
    pub current_session_hints: BTreeSet<String>,
    #[serde(default)]
    pub pre_compaction_error_sigs: BTreeSet<String>,
    #[serde(default)]
    pub current_epoch_error_sigs: BTreeSet<String>,
    #[serde(default)]
    pub compaction_count: u32,
    #[serde(default)]
    pub last_subthread_count: u32,
    #[serde(default)]
    pub last_preset_counts: BTreeMap<String, u32>,
    #[serde(default)]
    pub last_turn_cost_usd_nanos: u64,
}

impl HiddenState {
    pub fn init(pack: &CompiledPack) -> Self {
        Self {
            pack_id: pack.pack_id.clone(),
            pack_hash: pack.pack_hash.clone(),
            last_seq: None,
            total_events: 0,
            hint_counter: 0,
            session_goal: String::new(),
            session_cwd: String::new(),
            consecutive_failures_all: 0,
            consecutive_failures_by_tool: BTreeMap::new(),
            delivered_by_rule: BTreeMap::new(),
            in_flight_by_rule: BTreeMap::new(),
            window: VecDeque::with_capacity(MAX_WINDOW_EVENTS),
            recent_events: VecDeque::with_capacity(MAX_WINDOW_EVENTS),
            outbox: VecDeque::with_capacity(MAX_OUTBOX_HINTS),
            evicted_hints: 0,
            session_epoch: 0,
            session_events: 0,
            current_session_hints: BTreeSet::new(),
            pre_compaction_error_sigs: BTreeSet::new(),
            current_epoch_error_sigs: BTreeSet::new(),
            compaction_count: 0,
            last_subthread_count: 0,
            last_preset_counts: BTreeMap::new(),
            last_turn_cost_usd_nanos: 0,
        }
    }

    pub(crate) fn clear_in_flight_if_matches(&mut self, reflex_id: &str, hint_id: &str) {
        if self
            .in_flight_by_rule
            .get(reflex_id)
            .map(|id| id == hint_id)
            .unwrap_or(false)
        {
            self.in_flight_by_rule.remove(reflex_id);
        }
    }

    pub(crate) fn rule_cancel_matches(
        &self,
        pack: &CompiledPack,
        reflex_id: &str,
        event: &Event,
    ) -> bool {
        pack.rules
            .iter()
            .find(|r| r.id == reflex_id)
            .and_then(|r| r.cancel_if.as_ref())
            .map(|cond| eval_condition(cond, self, event))
            .unwrap_or(false)
    }

    fn cancel_matching_outbox_hints(&mut self, pack: &CompiledPack, event: &Event) {
        if self.outbox.is_empty() {
            return;
        }
        let mut retained = VecDeque::with_capacity(self.outbox.len());
        let mut cancelled = Vec::new();
        while let Some(hint) = self.outbox.pop_front() {
            if hint.based_on_seq < event.seq
                && self.rule_cancel_matches(pack, &hint.reflex_id, event)
            {
                cancelled.push(hint);
            } else {
                retained.push_back(hint);
            }
        }
        self.outbox = retained;
        for hint in cancelled {
            self.clear_in_flight_if_matches(&hint.reflex_id, &hint.hint_id);
        }
    }

    pub fn step(&mut self, pack: &CompiledPack, event: &Event) -> Result<Option<Hint>, StateError> {
        if self.pack_hash != pack.pack_hash {
            return Err(StateError::PackHashMismatch {
                expected: self.pack_hash.clone(),
                actual: pack.pack_hash.clone(),
            });
        }
        if let Some(last) = self.last_seq
            && event.seq <= last
        {
            return Err(StateError::NonMonotonicSeq {
                last_seq: last,
                incoming_seq: event.seq,
            });
        }

        self.last_seq = Some(event.seq);
        self.total_events += 1;

        match &event.kind {
            EventKind::SessionStart { goal, cwd, .. } => {
                if self.session_events > 0 {
                    self.session_epoch = self.session_epoch.saturating_add(1);
                    self.session_events = 1;
                    self.consecutive_failures_all = 0;
                    self.consecutive_failures_by_tool.clear();
                    self.delivered_by_rule.clear();
                    self.in_flight_by_rule.clear();
                    self.current_session_hints.clear();
                    self.window.clear();
                    self.recent_events.clear();
                    self.outbox.clear();
                    self.pre_compaction_error_sigs.clear();
                    self.current_epoch_error_sigs.clear();
                    self.compaction_count = 0;
                    self.last_subthread_count = 0;
                    self.last_preset_counts.clear();
                    self.last_turn_cost_usd_nanos = 0;
                    self.session_goal = goal.clone();
                    self.session_cwd = cwd.clone();
                } else {
                    self.session_events = 1;
                    if !goal.is_empty() {
                        self.session_goal = goal.clone();
                    }
                    if !cwd.is_empty() {
                        self.session_cwd = cwd.clone();
                    }
                }
            }
            EventKind::HintFeedback {
                hint_id,
                reflex_id,
                status,
            } => {
                if self.session_epoch > 0 && !self.current_session_hints.contains(hint_id) {
                    return Ok(None);
                }
                self.session_events = self.session_events.saturating_add(1);
                self.clear_in_flight_if_matches(reflex_id, hint_id);
                match status {
                    HintFeedbackStatus::Delivered => {
                        let entry = self.delivered_by_rule.entry(reflex_id.clone()).or_default();
                        entry.count += 1;
                        entry.last_delivered_seq = event.seq;
                    }
                    HintFeedbackStatus::ShadowWithheld => {
                        let entry = self.delivered_by_rule.entry(reflex_id.clone()).or_default();
                        entry.count += 1;
                        entry.shadow_count += 1;
                        entry.last_delivered_seq = event.seq;
                    }
                    HintFeedbackStatus::DroppedStale => {}
                }
                return Ok(None);
            }
            EventKind::ToolResult {
                tool, exit_code, ..
            } => {
                self.session_events = self.session_events.saturating_add(1);
                if *exit_code != 0 {
                    self.consecutive_failures_all = self.consecutive_failures_all.saturating_add(1);
                    let entry = self
                        .consecutive_failures_by_tool
                        .entry(tool.clone())
                        .or_insert(0);
                    *entry = entry.saturating_add(1);
                } else {
                    self.consecutive_failures_all = 0;
                    self.consecutive_failures_by_tool.insert(tool.clone(), 0);
                }
            }
            EventKind::Compaction {} => {
                self.session_events = self.session_events.saturating_add(1);
                self.compaction_count = self.compaction_count.saturating_add(1);
                let mut epoch_sigs = std::mem::take(&mut self.current_epoch_error_sigs);
                for d in &self.window {
                    if let Some(sig) = d.error_sig.as_ref() {
                        epoch_sigs.insert(sig.clone());
                    }
                }
                for sig in epoch_sigs {
                    if self.pre_compaction_error_sigs.len() >= MAX_PRE_COMPACTION_ERROR_SIGS {
                        break;
                    }
                    self.pre_compaction_error_sigs.insert(sig);
                }
            }
            EventKind::TurnMetrics {
                subthread_count,
                preset_counts,
                compaction_count,
                turn_cost_usd_nanos,
            } => {
                self.session_events = self.session_events.saturating_add(1);
                self.last_subthread_count = *subthread_count;
                self.last_preset_counts = preset_counts.clone();
                self.compaction_count = self.compaction_count.max(*compaction_count);
                self.last_turn_cost_usd_nanos = *turn_cost_usd_nanos;
            }
            EventKind::UserMessage { .. }
            | EventKind::AssistantTurn { .. }
            | EventKind::ToolCall { .. } => {
                self.session_events = self.session_events.saturating_add(1);
            }
        }

        let digest = build_digest(event);
        if let Some(sig) = digest.error_sig.as_ref()
            && self.current_epoch_error_sigs.len() < MAX_PRE_COMPACTION_ERROR_SIGS
        {
            self.current_epoch_error_sigs.insert(sig.clone());
        }
        if self.window.len() >= MAX_WINDOW_EVENTS {
            self.window.pop_front();
        }
        self.window.push_back(digest);

        let compact_event = compact_event_for_window(event);
        if self.recent_events.len() >= MAX_WINDOW_EVENTS {
            self.recent_events.pop_front();
        }
        self.recent_events.push_back(compact_event);

        // Silently revoke queued hints whose `cancel_if` condition is satisfied
        // by this newer event (for example, a bash command recovering with exit_code=0).
        self.cancel_matching_outbox_hints(pack, event);

        for rule in &pack.rules {
            if !self.is_rule_eligible(rule, event.seq) {
                continue;
            }
            if eval_condition(&rule.condition, self, event) {
                self.hint_counter += 1;
                let prompt = render_prompt_template(
                    &rule.prompt,
                    &rule.condition,
                    self,
                    event,
                    pack.max_prompt_chars,
                );
                let hint = Hint {
                    hint_id: format!("h_{}_{}", event.seq, self.hint_counter),
                    reflex_id: rule.id.clone(),
                    based_on_seq: event.seq,
                    max_lag: rule.max_lag,
                    prompt,
                };
                self.in_flight_by_rule
                    .insert(rule.id.clone(), hint.hint_id.clone());
                self.current_session_hints.insert(hint.hint_id.clone());
                if self.outbox.len() >= MAX_OUTBOX_HINTS
                    && let Some(evicted) = self.outbox.pop_front()
                {
                    self.clear_in_flight_if_matches(&evicted.reflex_id, &evicted.hint_id);
                    self.evicted_hints = self.evicted_hints.saturating_add(1);
                }
                self.outbox.push_back(hint.clone());
                return Ok(Some(hint));
            }
        }

        Ok(None)
    }

    pub fn poll_outbox(&mut self, current_seq: u64) -> PollResult {
        let mut dropped_stale = Vec::new();
        while let Some(front) = self.outbox.pop_front() {
            if front.is_fresh_at(current_seq) {
                return PollResult {
                    hint: Some(front),
                    dropped_stale,
                };
            }
            self.clear_in_flight_if_matches(&front.reflex_id, &front.hint_id);
            dropped_stale.push(front);
        }
        PollResult {
            hint: None,
            dropped_stale,
        }
    }

    fn is_rule_eligible(&self, rule: &CompiledRule, current_seq: u64) -> bool {
        if self.in_flight_by_rule.contains_key(&rule.id) {
            return false;
        }
        if let Some(rec) = self.delivered_by_rule.get(&rule.id) {
            if rule.max_fires_per_session > 0 && rec.count >= rule.max_fires_per_session {
                return false;
            }
            if current_seq.saturating_sub(rec.last_delivered_seq) < rule.refractory_events {
                return false;
            }
        }
        true
    }
}

fn compact_event_for_window(event: &Event) -> Event {
    let kind = match &event.kind {
        EventKind::SessionStart { goal, cwd, meta } => EventKind::SessionStart {
            goal: truncate_chars(goal, MAX_WINDOW_EVENT_TEXT_CHARS),
            cwd: truncate_chars(cwd, MAX_WINDOW_EVENT_TEXT_CHARS),
            meta: meta.clone(),
        },
        EventKind::UserMessage { text } => EventKind::UserMessage {
            text: truncate_chars(text, MAX_WINDOW_EVENT_TEXT_CHARS),
        },
        EventKind::AssistantTurn {
            text_tail,
            tool_calls,
        } => EventKind::AssistantTurn {
            text_tail: truncate_chars(text_tail, MAX_WINDOW_EVENT_TEXT_CHARS),
            tool_calls: tool_calls.clone(),
        },
        EventKind::ToolCall {
            call_id,
            tool,
            args,
            target,
        } => EventKind::ToolCall {
            call_id: call_id.clone(),
            tool: tool.clone(),
            args: truncate_chars(args, MAX_WINDOW_EVENT_TEXT_CHARS),
            target: target.clone(),
        },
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
        } => EventKind::ToolResult {
            call_id: call_id.clone(),
            tool: tool.clone(),
            exit_code: *exit_code,
            stdout_tail: truncate_chars(stdout_tail, MAX_WINDOW_EVENT_TEXT_CHARS),
            stderr_tail: truncate_chars(stderr_tail, MAX_WINDOW_EVENT_TEXT_CHARS),
            duration_ms: *duration_ms,
            target: target.clone(),
            call_args: truncate_chars(call_args, MAX_WINDOW_EVENT_TEXT_CHARS),
            args_bytes: *args_bytes,
        },
        other => other.clone(),
    };
    Event {
        seq: event.seq,
        ts_ms: event.ts_ms,
        kind,
    }
}

fn build_digest(event: &Event) -> EventDigest {
    let text_excerpt = truncate_chars(&event.kind.text_body(), MAX_DIGEST_TEXT_CHARS);
    match &event.kind {
        EventKind::ToolCall { tool, target, .. } => EventDigest {
            seq: event.seq,
            kind: event.kind.kind_name().to_string(),
            tool: Some(tool.clone()),
            exit_code: None,
            target: target.clone(),
            error_sig: None,
            text_excerpt,
        },
        EventKind::ToolResult {
            tool,
            exit_code,
            stderr_tail,
            stdout_tail,
            target,
            ..
        } => {
            let error_sig = extract_error_signature(tool, *exit_code, stdout_tail, stderr_tail)
                .map(|info| info.signature);
            EventDigest {
                seq: event.seq,
                kind: event.kind.kind_name().to_string(),
                tool: Some(tool.clone()),
                exit_code: Some(*exit_code),
                target: target.clone(),
                error_sig,
                text_excerpt,
            }
        }
        _ => EventDigest {
            seq: event.seq,
            kind: event.kind.kind_name().to_string(),
            tool: None,
            exit_code: None,
            target: None,
            error_sig: None,
            text_excerpt,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorSignatureInfo {
    pub signature: String,
    pub normalized_line: String,
}

fn is_summary_tail_line(lower: &str) -> bool {
    lower.contains("aborting due to")
        || (lower.contains("could not compile") && lower.contains("previous error"))
        || lower.starts_with("for more information about this error")
        || lower.starts_with("some errors have detailed explanations")
        || lower.starts_with("test result: failed")
        || (lower.starts_with("tests:") && (lower.contains("failed") || lower.contains("passed")))
        || (lower.starts_with("test files") && lower.contains("failed"))
        || lower.starts_with("elifecycle")
        || lower.contains("command failed with exit code")
        || lower.starts_with("npm err!")
        || lower.starts_with("process didn't exit successfully")
        || (lower.starts_with("===")
            && lower.ends_with("===")
            && (lower.contains("failed") || lower.contains("short test summary")))
        || lower == "failures:"
        || lower.starts_with("error: test failed")
}

fn is_diagnostic_error_line(line: &str, lower: &str) -> bool {
    if is_summary_tail_line(lower) {
        return false;
    }
    lower.starts_with("error[")
        || lower.starts_with("error:")
        || lower.contains("error ts")
        || lower.contains("panicked at")
        || lower.starts_with("fatal:")
        || lower.contains("typeerror:")
        || lower.contains("syntaxerror:")
        || lower.contains("referenceerror:")
        || lower.contains("assertionerror")
        || lower.contains("traceback")
        || lower.contains("permission denied")
        || lower.contains("no such file or directory")
        || lower.contains("command not found")
        || lower.contains("cannot find")
        || lower.contains("mismatched types")
        || lower.contains("already exists")
        || lower.contains("already checked out")
        || lower.contains("already used by worktree")
        || lower.contains("rate limit")
        || lower.contains("lock file")
        || lower.contains("failed:")
        || line.contains("FAILED")
}

fn has_meaningful_alpha(line: &str) -> bool {
    line.chars().filter(|c| c.is_alphabetic()).count() >= 3
}

/// Extracts a deterministic error signature from a failing tool result.
/// Returns `None` for zero exit codes or silent non-zero probes (such as `rg`
/// or `test` returning exit code 1 with no stderr/stdout diagnostic text) so
/// unrelated silent probes never collide into a false repeated-error cluster.
/// Skips generic build/test runner summary tail lines (cargo/vitest/pytest/pnpm)
/// and prefers the first real diagnostic error line so distinct errors never
/// collide on `aborting due to # previous errors`.
pub fn extract_error_signature(
    tool: &str,
    exit_code: i32,
    stdout_tail: &str,
    stderr_tail: &str,
) -> Option<ErrorSignatureInfo> {
    if exit_code == 0 {
        return None;
    }
    let sample = if !stderr_tail.trim().is_empty() {
        stderr_tail
    } else if !stdout_tail.trim().is_empty() {
        stdout_tail
    } else {
        return None;
    };

    let lines: Vec<&str> = sample
        .lines()
        .map(str::trim)
        .filter(|line| has_meaningful_alpha(line))
        .collect();
    if lines.is_empty() {
        return None;
    }

    let line = lines
        .iter()
        .copied()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            is_diagnostic_error_line(line, &lower)
        })
        .or_else(|| {
            lines
                .iter()
                .copied()
                .find(|line| !is_summary_tail_line(&line.to_ascii_lowercase()))
        })
        .or_else(|| lines.last().copied())?;

    let normalized_line: String = line
        .chars()
        .map(|c| {
            if c.is_ascii_digit() {
                '#'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .take(120)
        .collect();
    if !has_meaningful_alpha(&normalized_line) {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(tool.as_bytes());
    hasher.update(exit_code.to_le_bytes());
    hasher.update(normalized_line.as_bytes());
    let digest = hasher.finalize();
    Some(ErrorSignatureInfo {
        signature: format!("{digest:x}")[..12].to_string(),
        normalized_line,
    })
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub(crate) fn eval_metric_value(
    field: &MetricField,
    state: &HiddenState,
    event: &Event,
) -> Option<f64> {
    match field {
        MetricField::DurationMs => match &event.kind {
            EventKind::ToolResult { duration_ms, .. } => Some(*duration_ms as f64),
            _ => None,
        },
        MetricField::ArgsBytes => match &event.kind {
            EventKind::ToolCall { args, .. } => Some(args.len() as f64),
            EventKind::ToolResult {
                args_bytes,
                call_args,
                ..
            } => Some((*args_bytes).max(call_args.len()) as f64),
            _ => None,
        },
        MetricField::SubthreadCount => match &event.kind {
            EventKind::TurnMetrics {
                subthread_count, ..
            } => Some(*subthread_count as f64),
            _ => Some(state.last_subthread_count as f64),
        },
        MetricField::PresetCount { preset } => match &event.kind {
            EventKind::TurnMetrics { preset_counts, .. } => {
                Some(preset_counts.get(preset).copied().unwrap_or(0) as f64)
            }
            _ => Some(state.last_preset_counts.get(preset).copied().unwrap_or(0) as f64),
        },
        MetricField::CompactionCount => match &event.kind {
            EventKind::TurnMetrics {
                compaction_count, ..
            } => Some((*compaction_count).max(state.compaction_count) as f64),
            _ => Some(state.compaction_count as f64),
        },
        MetricField::TurnCostUsd => match &event.kind {
            EventKind::TurnMetrics {
                turn_cost_usd_nanos,
                ..
            } => Some(*turn_cost_usd_nanos as f64 / 1_000_000_000.0),
            _ => Some(state.last_turn_cost_usd_nanos as f64 / 1_000_000_000.0),
        },
    }
}

fn format_metric_value(val: f64) -> String {
    if !val.is_finite() {
        return String::new();
    }
    if (val - val.round()).abs() < 1e-6 {
        format!("{}", val.round() as i64)
    } else {
        format!("{val:.2}")
    }
}

fn format_duration_s(duration_ms: u64) -> String {
    if duration_ms.is_multiple_of(1000) {
        format!("{}", duration_ms / 1000)
    } else {
        format!("{:.1}", duration_ms as f64 / 1000.0)
    }
}

fn extract_matched_count(cond: &CompiledCondition, state: &HiddenState) -> Option<usize> {
    match cond {
        CompiledCondition::Count {
            condition,
            within_events,
            ..
        } => {
            let count = state
                .recent_events
                .iter()
                .rev()
                .take(*within_events)
                .filter(|ev| eval_condition(condition, state, ev))
                .count();
            Some(count)
        }
        CompiledCondition::RepeatedErrorSignature { window_events, .. } => {
            let sig = state.window.back().and_then(|d| d.error_sig.as_deref())?;
            let count = state
                .window
                .iter()
                .rev()
                .take(*window_events)
                .filter(|d| d.error_sig.as_deref() == Some(sig))
                .count();
            Some(count)
        }
        CompiledCondition::TargetChurn { window_events, .. } => {
            let target = state.window.back().and_then(|d| d.target.as_deref())?;
            let touches = state
                .window
                .iter()
                .rev()
                .take(*window_events)
                .filter(|d| d.target.as_deref() == Some(target))
                .count();
            Some(touches)
        }
        CompiledCondition::ConsecutiveFailures { tool, .. } => {
            let count = match tool {
                Some(name) => state
                    .consecutive_failures_by_tool
                    .get(name)
                    .copied()
                    .unwrap_or(0),
                None => state.consecutive_failures_all,
            };
            Some(count as usize)
        }
        CompiledCondition::All(items) | CompiledCondition::Any(items) => {
            items.iter().find_map(|c| extract_matched_count(c, state))
        }
        _ => None,
    }
}

fn extract_matched_metric(
    cond: &CompiledCondition,
    state: &HiddenState,
    event: &Event,
) -> Option<f64> {
    match cond {
        CompiledCondition::MetricGte { field, .. } => eval_metric_value(field, state, event),
        CompiledCondition::All(items) => items
            .iter()
            .find_map(|c| extract_matched_metric(c, state, event)),
        CompiledCondition::Any(items) => items.iter().find_map(|c| {
            if eval_condition(c, state, event) {
                extract_matched_metric(c, state, event)
            } else {
                None
            }
        }),
        _ => None,
    }
}

pub(crate) fn render_prompt_template(
    template: &str,
    cond: &CompiledCondition,
    state: &HiddenState,
    event: &Event,
    max_prompt_chars: usize,
) -> String {
    if !template.contains('{') {
        return truncate_chars(template, max_prompt_chars);
    }

    let target = match &event.kind {
        EventKind::ToolCall { target, .. } | EventKind::ToolResult { target, .. } => {
            target.as_deref()
        }
        _ => None,
    }
    .or_else(|| state.window.iter().rev().find_map(|d| d.target.as_deref()))
    .unwrap_or("");

    let duration_s = match &event.kind {
        EventKind::ToolResult { duration_ms, .. } => format_duration_s(*duration_ms),
        _ => "0".to_owned(),
    };

    let count_str = extract_matched_count(cond, state)
        .map(|n| n.to_string())
        .unwrap_or_default();

    let error_sig = state
        .window
        .back()
        .and_then(|d| d.error_sig.as_deref())
        .unwrap_or("");

    let metric_str = extract_matched_metric(cond, state, event)
        .map(format_metric_value)
        .unwrap_or_default();

    let rendered = template
        .replace("{target}", target)
        .replace("{duration_s}", &duration_s)
        .replace("{count}", &count_str)
        .replace("{error_sig}", error_sig)
        .replace("{metric_value}", &metric_str);

    truncate_chars(&rendered, max_prompt_chars)
}

pub(crate) fn eval_condition(cond: &CompiledCondition, state: &HiddenState, event: &Event) -> bool {
    match cond {
        CompiledCondition::EventKind(expected) => event.kind.kind_name() == expected,
        CompiledCondition::ToolName(expected) => match &event.kind {
            EventKind::ToolCall { tool, .. } | EventKind::ToolResult { tool, .. } => {
                tool == expected
            }
            _ => false,
        },
        CompiledCondition::ExitCode(expected) => match &event.kind {
            EventKind::ToolResult { exit_code, .. } => exit_code == expected,
            _ => false,
        },
        CompiledCondition::ExitNonZero => match &event.kind {
            EventKind::ToolResult { exit_code, .. } => *exit_code != 0,
            _ => false,
        },
        CompiledCondition::ArgsRegex(re) => match &event.kind {
            EventKind::ToolCall { args, .. } => re.is_match(args),
            EventKind::ToolResult { call_args, .. } => re.is_match(call_args),
            _ => false,
        },
        CompiledCondition::StdoutRegex(re) => match &event.kind {
            EventKind::ToolResult { stdout_tail, .. } => re.is_match(stdout_tail),
            _ => false,
        },
        CompiledCondition::StderrRegex(re) => match &event.kind {
            EventKind::ToolResult { stderr_tail, .. } => re.is_match(stderr_tail),
            _ => false,
        },
        CompiledCondition::TextRegex(re) => re.is_match(&event.kind.text_body()),
        CompiledCondition::CwdRegex(re) => re.is_match(&state.session_cwd),
        CompiledCondition::GoalRegex(re) => re.is_match(&state.session_goal),
        CompiledCondition::ConsecutiveFailures { min_count, tool } => match tool {
            Some(name) => {
                state
                    .consecutive_failures_by_tool
                    .get(name)
                    .copied()
                    .unwrap_or(0)
                    >= *min_count
            }
            None => state.consecutive_failures_all >= *min_count,
        },
        CompiledCondition::RepeatedErrorSignature {
            min_count,
            window_events,
        } => {
            let current_sig = state.window.back().and_then(|d| d.error_sig.as_deref());
            let Some(sig) = current_sig else {
                return false;
            };
            let count = state
                .window
                .iter()
                .rev()
                .take(*window_events)
                .filter(|d| d.error_sig.as_deref() == Some(sig))
                .count();
            count >= *min_count as usize
        }
        CompiledCondition::TargetChurn {
            min_touches,
            window_events,
        } => {
            let current_target = state.window.back().and_then(|d| d.target.as_deref());
            let Some(target) = current_target else {
                return false;
            };
            let touches = state
                .window
                .iter()
                .rev()
                .take(*window_events)
                .filter(|d| d.target.as_deref() == Some(target))
                .count();
            touches >= *min_touches as usize
        }
        CompiledCondition::MinSteps(min_events) => state.session_events >= *min_events,
        CompiledCondition::LexicalScore {
            terms,
            threshold,
            scope,
        } => {
            let haystack = match scope {
                LexicalScope::Event => event.kind.text_body().to_lowercase(),
                LexicalScope::Window => state
                    .window
                    .iter()
                    .map(|d| d.text_excerpt.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase(),
                LexicalScope::Goal => state.session_goal.to_lowercase(),
            };
            let score: f32 = terms
                .iter()
                .filter(|(term, _)| !term.is_empty() && haystack.contains(term.as_str()))
                .map(|(_, weight)| *weight)
                .sum();
            score >= *threshold
        }
        CompiledCondition::Count {
            condition,
            min_count,
            within_events,
        } => {
            let count = state
                .recent_events
                .iter()
                .rev()
                .take(*within_events)
                .filter(|ev| eval_condition(condition, state, ev))
                .count();
            count >= *min_count as usize
        }
        CompiledCondition::Sequence {
            steps,
            within_events,
            unless,
        } => {
            let Some(last_step) = steps.last() else {
                return false;
            };
            if !eval_condition(last_step, state, event) {
                return false;
            }
            if steps.len() <= 1 {
                return true;
            }
            let total = state.recent_events.len();
            let take = (*within_events).min(total);
            if take < steps.len() {
                return false;
            }
            let start = total - take;
            let mut need = steps.len() - 1;
            for idx in (start..total.saturating_sub(1)).rev() {
                let Some(ev) = state.recent_events.get(idx) else {
                    continue;
                };
                if eval_condition(&steps[need - 1], state, ev) {
                    need -= 1;
                    if need == 0 {
                        return true;
                    }
                    continue;
                }
                if let Some(u) = unless
                    && eval_condition(u, state, ev)
                {
                    return false;
                }
            }
            false
        }
        CompiledCondition::MetricGte { field, value } => eval_metric_value(field, state, event)
            .map(|actual| actual >= *value)
            .unwrap_or(false),
        CompiledCondition::PreCompactionErrorRepeat => {
            if state.pre_compaction_error_sigs.is_empty() {
                return false;
            }
            let EventKind::ToolResult { exit_code, .. } = &event.kind else {
                return false;
            };
            if *exit_code == 0 {
                return false;
            }
            state
                .window
                .back()
                .and_then(|d| d.error_sig.as_deref())
                .map(|sig| state.pre_compaction_error_sigs.contains(sig))
                .unwrap_or(false)
        }
        CompiledCondition::All(items) => items.iter().all(|c| eval_condition(c, state, event)),
        CompiledCondition::Any(items) => items.iter().any(|c| eval_condition(c, state, event)),
        CompiledCondition::Not(inner) => !eval_condition(inner, state, event),
    }
}
