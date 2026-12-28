use super::pack::{CompiledCondition, CompiledPack, CompiledRule, LexicalScope};
use super::protocol::{Event, EventKind, Hint, HintFeedbackStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

pub const MAX_WINDOW_EVENTS: usize = 64;
pub const MAX_OUTBOX_HINTS: usize = 16;
const MAX_DIGEST_TEXT_CHARS: usize = 256;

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
    pub outbox: VecDeque<Hint>,
    #[serde(default)]
    pub evicted_hints: u64,
    #[serde(default)]
    pub session_epoch: u64,
    #[serde(default)]
    pub session_events: u64,
    #[serde(default)]
    pub current_session_hints: BTreeSet<String>,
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
            outbox: VecDeque::with_capacity(MAX_OUTBOX_HINTS),
            evicted_hints: 0,
            session_epoch: 0,
            session_events: 0,
            current_session_hints: BTreeSet::new(),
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
                    self.outbox.clear();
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
            EventKind::UserMessage { .. }
            | EventKind::AssistantTurn { .. }
            | EventKind::ToolCall { .. } => {
                self.session_events = self.session_events.saturating_add(1);
            }
        }

        let digest = build_digest(event);
        if self.window.len() >= MAX_WINDOW_EVENTS {
            self.window.pop_front();
        }
        self.window.push_back(digest);

        for rule in &pack.rules {
            if !self.is_rule_eligible(rule, event.seq) {
                continue;
            }
            if eval_condition(&rule.condition, self, event) {
                self.hint_counter += 1;
                let hint = Hint {
                    hint_id: format!("h_{}_{}", event.seq, self.hint_counter),
                    reflex_id: rule.id.clone(),
                    based_on_seq: event.seq,
                    max_lag: rule.max_lag,
                    prompt: rule.prompt.clone(),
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

/// Extracts a deterministic error signature from a failing tool result.
/// Returns `None` for zero exit codes or silent non-zero probes (such as `rg`
/// or `test` returning exit code 1 with no stderr/stdout diagnostic text) so
/// unrelated silent probes never collide into a false repeated-error cluster.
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
    let line = sample
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.chars().any(|c| c.is_alphabetic()))?;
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
    if normalized_line
        .chars()
        .filter(|c| c.is_alphabetic())
        .count()
        < 3
    {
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
        CompiledCondition::All(items) => items.iter().all(|c| eval_condition(c, state, event)),
        CompiledCondition::Any(items) => items.iter().any(|c| eval_condition(c, state, event)),
        CompiledCondition::Not(inner) => !eval_condition(inner, state, event),
    }
}
