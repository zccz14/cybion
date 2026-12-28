use super::pack::{CompiledPack, PackError, ReflexPack, ReflexRule};
use super::protocol::{Event, EventKind, HintFeedbackStatus, PROTOCOL_VERSION};
use super::state::{HiddenState, StateError, extract_error_signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

pub const DEFAULT_MINE_MIN_TAPES: usize = 2;
pub const DEFAULT_MINE_MIN_UNCOVERED_REPEATS: usize = 3;
pub const DEFAULT_MINE_MAX_CLUSTERS: usize = 8;
pub const DEFAULT_MINE_REPEAT_WINDOW: usize = 24;
const COVERED_LOOKBACK_EVENTS: u64 = 8;
const MAX_SAMPLE_ARGS_CHARS: usize = 240;
const MAX_SAMPLE_STDERR_CHARS: usize = 280;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MineConfig {
    pub min_tapes: usize,
    pub min_uncovered_repeats: usize,
    pub max_clusters: usize,
    pub repeat_window_events: usize,
}

impl Default for MineConfig {
    fn default() -> Self {
        Self {
            min_tapes: DEFAULT_MINE_MIN_TAPES,
            min_uncovered_repeats: DEFAULT_MINE_MIN_UNCOVERED_REPEATS,
            max_clusters: DEFAULT_MINE_MAX_CLUSTERS,
            repeat_window_events: DEFAULT_MINE_REPEAT_WINDOW,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PainPointCluster {
    pub cluster_id: String,
    pub tool: String,
    pub exit_code: i32,
    pub error_sig: String,
    pub normalized_error: String,
    pub occurrences: usize,
    pub repeat_occurrences: usize,
    pub uncovered_repeats: usize,
    pub affected_tapes: usize,
    pub sample_args: Vec<String>,
    pub sample_stderr: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MineReport {
    pub pack_id: String,
    pub pack_hash: String,
    pub tapes_analyzed: usize,
    pub total_errors: usize,
    pub uncovered_repeat_events: usize,
    pub clusters: Vec<PainPointCluster>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CandidateGate {
    pub max_fp_rate: f64,
    pub min_hit_rate: f64,
    pub max_avg_fires_per_tape: f64,
}

impl Default for CandidateGate {
    fn default() -> Self {
        Self {
            max_fp_rate: 0.02,
            min_hit_rate: 0.50,
            max_avg_fires_per_tape: 1.5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateVerification {
    pub rule_id: String,
    pub target_tapes: usize,
    pub target_hits: usize,
    pub hit_rate: f64,
    pub clean_tapes: usize,
    pub clean_fp_tapes: usize,
    pub false_positive_rate: f64,
    pub total_fires: usize,
    pub avg_fires_per_tape: f64,
    pub gate_passed: bool,
    pub rejection_reason: Option<String>,
}

struct ClusterAcc {
    tool: String,
    exit_code: i32,
    error_sig: String,
    normalized_error: String,
    occurrences: usize,
    repeat_occurrences: usize,
    uncovered_repeats: usize,
    tapes: HashSet<usize>,
    sample_args: Vec<String>,
    sample_stderr: Vec<String>,
}

pub fn mine_tapes(
    pack: &CompiledPack,
    tapes: &[Vec<Event>],
    config: &MineConfig,
) -> Result<MineReport, StateError> {
    let mut clusters: BTreeMap<(String, String), ClusterAcc> = BTreeMap::new();
    let mut total_errors = 0usize;
    let mut uncovered_repeat_events = 0usize;
    let window_cap = config.repeat_window_events.max(1);

    for (tape_idx, tape) in tapes.iter().enumerate() {
        let mut state = HiddenState::init(pack);
        let mut recent_sigs: VecDeque<String> = VecDeque::with_capacity(window_cap);
        let mut call_args: HashMap<String, String> = HashMap::new();
        let mut last_hint_seq: Option<u64> = None;

        for raw_event in tape {
            let mut event = raw_event.clone();
            if let Some(last) = state.last_seq
                && event.seq <= last
            {
                event.seq = last + 1;
            }

            if let EventKind::ToolCall { call_id, args, .. } = &event.kind
                && !call_id.is_empty()
            {
                call_args.insert(call_id.clone(), args.clone());
            }

            let emitted = state.step(pack, &event)?;
            if emitted.is_some()
                || matches!(
                    &event.kind,
                    EventKind::HintFeedback {
                        status: HintFeedbackStatus::Delivered | HintFeedbackStatus::ShadowWithheld,
                        ..
                    }
                )
            {
                last_hint_seq = Some(event.seq);
            }

            let EventKind::ToolResult {
                call_id,
                tool,
                exit_code,
                stdout_tail,
                stderr_tail,
                ..
            } = &event.kind
            else {
                continue;
            };

            let Some(sig_info) =
                extract_error_signature(tool, *exit_code, stdout_tail, stderr_tail)
            else {
                continue;
            };

            total_errors += 1;
            let is_repeat = recent_sigs.iter().any(|sig| sig == &sig_info.signature);
            if recent_sigs.len() >= window_cap {
                recent_sigs.pop_front();
            }
            recent_sigs.push_back(sig_info.signature.clone());

            let covered = emitted.is_some()
                || last_hint_seq
                    .map(|seq| event.seq.saturating_sub(seq) <= COVERED_LOOKBACK_EVENTS)
                    .unwrap_or(false);

            let key = (tool.clone(), sig_info.signature.clone());
            let entry = clusters.entry(key).or_insert_with(|| ClusterAcc {
                tool: tool.clone(),
                exit_code: *exit_code,
                error_sig: sig_info.signature.clone(),
                normalized_error: sig_info.normalized_line.clone(),
                occurrences: 0,
                repeat_occurrences: 0,
                uncovered_repeats: 0,
                tapes: HashSet::new(),
                sample_args: Vec::new(),
                sample_stderr: Vec::new(),
            });
            entry.occurrences += 1;
            entry.tapes.insert(tape_idx);
            if is_repeat {
                entry.repeat_occurrences += 1;
                if !covered {
                    entry.uncovered_repeats += 1;
                    uncovered_repeat_events += 1;
                }
            }

            if entry.sample_args.len() < 2
                && let Some(raw_args) = call_args.get(call_id)
            {
                let snippet = truncate_clean(raw_args, MAX_SAMPLE_ARGS_CHARS);
                if !snippet.is_empty() && !entry.sample_args.contains(&snippet) {
                    entry.sample_args.push(snippet);
                }
            }
            if entry.sample_stderr.len() < 2 {
                let raw_err = if !stderr_tail.trim().is_empty() {
                    stderr_tail.as_str()
                } else {
                    stdout_tail.as_str()
                };
                let snippet = truncate_clean(raw_err, MAX_SAMPLE_STDERR_CHARS);
                if !snippet.is_empty() && !entry.sample_stderr.contains(&snippet) {
                    entry.sample_stderr.push(snippet);
                }
            }
        }
    }

    let mut ranked: Vec<PainPointCluster> = clusters
        .into_values()
        .filter(|acc| {
            acc.tapes.len() >= config.min_tapes
                && acc.uncovered_repeats >= config.min_uncovered_repeats
        })
        .map(|acc| PainPointCluster {
            cluster_id: stable_cluster_id(&acc.tool, &acc.error_sig),
            tool: acc.tool,
            exit_code: acc.exit_code,
            error_sig: acc.error_sig,
            normalized_error: acc.normalized_error,
            occurrences: acc.occurrences,
            repeat_occurrences: acc.repeat_occurrences,
            uncovered_repeats: acc.uncovered_repeats,
            affected_tapes: acc.tapes.len(),
            sample_args: acc.sample_args,
            sample_stderr: acc.sample_stderr,
        })
        .collect();

    ranked.sort_by(|a, b| {
        let score_b = b.uncovered_repeats.saturating_mul(b.affected_tapes);
        let score_a = a.uncovered_repeats.saturating_mul(a.affected_tapes);
        score_b
            .cmp(&score_a)
            .then_with(|| b.repeat_occurrences.cmp(&a.repeat_occurrences))
            .then_with(|| a.cluster_id.cmp(&b.cluster_id))
    });
    ranked.truncate(config.max_clusters);

    Ok(MineReport {
        pack_id: pack.pack_id.clone(),
        pack_hash: pack.pack_hash.clone(),
        tapes_analyzed: tapes.len(),
        total_errors,
        uncovered_repeat_events,
        clusters: ranked,
    })
}

pub fn verify_candidate_rule(
    existing_pack: &CompiledPack,
    candidate: &ReflexRule,
    tapes: &[Vec<Event>],
    target_error_sig: &str,
    gate: &CandidateGate,
) -> Result<CandidateVerification, PackError> {
    if existing_pack.rules.iter().any(|r| r.id == candidate.id) {
        return Err(PackError::DuplicateRuleId(candidate.id.clone()));
    }
    let single_pack = ReflexPack {
        schema_version: PROTOCOL_VERSION.to_string(),
        pack_id: format!("candidate-{}", candidate.id),
        max_rules: 1,
        max_prompt_chars: super::pack::DEFAULT_MAX_PROMPT_CHARS,
        rules: vec![candidate.clone()],
    };
    let compiled = single_pack.compile()?;

    let mut target_tapes = 0usize;
    let mut target_hits = 0usize;
    let mut clean_tapes = 0usize;
    let mut clean_fp_tapes = 0usize;
    let mut total_fires = 0usize;

    for tape in tapes {
        let has_target = tape_contains_error_sig(tape, target_error_sig);
        let fires = count_candidate_fires(&compiled, tape);
        total_fires += fires;
        if has_target {
            target_tapes += 1;
            if fires > 0 {
                target_hits += 1;
            }
        } else {
            clean_tapes += 1;
            if fires > 0 {
                clean_fp_tapes += 1;
            }
        }
    }

    let hit_rate = if target_tapes == 0 {
        0.0
    } else {
        target_hits as f64 / target_tapes as f64
    };
    let false_positive_rate = if clean_tapes == 0 {
        0.0
    } else {
        clean_fp_tapes as f64 / clean_tapes as f64
    };
    let avg_fires_per_tape = if tapes.is_empty() {
        0.0
    } else {
        total_fires as f64 / tapes.len() as f64
    };

    let rejection_reason = if target_tapes == 0 || total_fires == 0 {
        Some("candidate never fired on target tapes".to_string())
    } else if hit_rate < gate.min_hit_rate {
        Some(format!(
            "hit_rate {:.1}% below gate {:.1}%",
            hit_rate * 100.0,
            gate.min_hit_rate * 100.0
        ))
    } else if false_positive_rate > gate.max_fp_rate {
        Some(format!(
            "false_positive_rate {:.1}% exceeds gate {:.1}%",
            false_positive_rate * 100.0,
            gate.max_fp_rate * 100.0
        ))
    } else if avg_fires_per_tape > gate.max_avg_fires_per_tape {
        Some(format!(
            "avg_fires_per_tape {:.2} exceeds gate {:.2}",
            avg_fires_per_tape, gate.max_avg_fires_per_tape
        ))
    } else {
        None
    };

    Ok(CandidateVerification {
        rule_id: candidate.id.clone(),
        target_tapes,
        target_hits,
        hit_rate,
        clean_tapes,
        clean_fp_tapes,
        false_positive_rate,
        total_fires,
        avg_fires_per_tape,
        gate_passed: rejection_reason.is_none(),
        rejection_reason,
    })
}

fn tape_contains_error_sig(tape: &[Event], target_sig: &str) -> bool {
    tape.iter().any(|event| match &event.kind {
        EventKind::ToolResult {
            tool,
            exit_code,
            stdout_tail,
            stderr_tail,
            ..
        } => extract_error_signature(tool, *exit_code, stdout_tail, stderr_tail)
            .map(|info| info.signature == target_sig)
            .unwrap_or(false),
        _ => false,
    })
}

fn count_candidate_fires(compiled: &CompiledPack, tape: &[Event]) -> usize {
    let mut state = HiddenState::init(compiled);
    let mut fires = 0usize;
    for raw_event in tape {
        if matches!(raw_event.kind, EventKind::HintFeedback { .. }) {
            continue;
        }
        let mut event = raw_event.clone();
        if let Some(last) = state.last_seq
            && event.seq <= last
        {
            event.seq = last + 1;
        }
        let seq = event.seq;
        let ts_ms = event.ts_ms;
        if let Ok(Some(hint)) = state.step(compiled, &event) {
            let poll = state.poll_outbox(seq);
            if let Some(delivered) = poll.hint {
                fires += 1;
                let fb = Event {
                    seq: seq + 1,
                    ts_ms,
                    kind: EventKind::HintFeedback {
                        hint_id: delivered.hint_id,
                        reflex_id: delivered.reflex_id,
                        status: HintFeedbackStatus::Delivered,
                    },
                };
                let _ = state.step(compiled, &fb);
            } else {
                let _ = hint;
            }
        }
    }
    fires
}

fn stable_cluster_id(tool: &str, error_sig: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(tool.as_bytes());
    hasher.update(b"::");
    hasher.update(error_sig.as_bytes());
    let digest = hasher.finalize();
    format!("c_{}", &format!("{digest:x}")[..10])
}

fn truncate_clean(raw: &str, max_chars: usize) -> String {
    let compact: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect();
    compact
}
