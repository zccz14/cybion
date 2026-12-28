use super::pack::{CompiledPack, DecisionGate};
use super::protocol::{Event, EventKind, Hint, HintFeedbackStatus};
use super::state::{HiddenState, PollResult, StateError};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const WORKER_QUEUE_CAPACITY: usize = 512;

/// Background semantic gate evaluator called ONLY after cheap deterministic
/// rule conditions match, off the main ReAct thread.
pub trait DecisionGateEvaluator: Send + Sync {
    /// Returns `Ok(noul_probability)` in `[0.0, 1.0]`, or `Err(reason)` on
    /// missing credentials, timeout, or transport failure (safe skip).
    fn evaluate(&self, gate: &DecisionGate, context: &str) -> Result<f64, String>;
}

enum WorkerCommand {
    Step(Event),
    GateRejected {
        epoch: u64,
        reflex_id: String,
        hint_id: String,
    },
    Shutdown,
}

pub struct AsyncReflexWorker {
    tx: Option<SyncSender<WorkerCommand>>,
    outbox: Arc<Mutex<VecDeque<(u64, Hint)>>>,
    accepted_epoch: Arc<AtomicU64>,
    processed_seq: Arc<AtomicU64>,
    seen_any_event: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

fn format_gate_context(hidden: &HiddenState, hint: &Hint) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "reflex_id={} based_on_seq={}",
        hint.reflex_id, hint.based_on_seq
    ));
    lines.push(format!("candidate_hint={}", hint.prompt));
    lines.push("recent_events:".to_owned());
    let start = hidden.window.len().saturating_sub(12);
    for d in hidden.window.iter().skip(start) {
        let tool = d.tool.as_deref().unwrap_or("-");
        let exit = d
            .exit_code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_owned());
        let target = d.target.as_deref().unwrap_or("-");
        let sig = d.error_sig.as_deref().unwrap_or("-");
        lines.push(format!(
            "seq={} kind={} tool={} exit={} target={} err_sig={} text={}",
            d.seq, d.kind, tool, exit, target, sig, d.text_excerpt
        ));
    }
    lines.join("\n")
}

fn enqueue_outbox_hint(
    outbox: &Arc<Mutex<VecDeque<(u64, Hint)>>>,
    current_epoch: u64,
    hint: Hint,
) -> Option<(u64, Hint)> {
    let Ok(mut guard) = outbox.lock() else {
        return None;
    };
    let evicted = if guard.len() >= super::state::MAX_OUTBOX_HINTS {
        guard.pop_front()
    } else {
        None
    };
    guard.push_back((current_epoch, hint));
    evicted
}

impl AsyncReflexWorker {
    #[cfg(test)]
    pub fn spawn(
        pack: CompiledPack,
        initial_state: Option<HiddenState>,
    ) -> Result<Self, StateError> {
        Self::spawn_with_gate(pack, initial_state, None)
    }

    pub fn spawn_with_gate(
        pack: CompiledPack,
        initial_state: Option<HiddenState>,
        gate_evaluator: Option<Arc<dyn DecisionGateEvaluator>>,
    ) -> Result<Self, StateError> {
        let mut state = match initial_state {
            Some(existing) => {
                if existing.pack_hash != pack.pack_hash {
                    return Err(StateError::PackHashMismatch {
                        expected: existing.pack_hash,
                        actual: pack.pack_hash,
                    });
                }
                existing
            }
            None => HiddenState::init(&pack),
        };

        let initial_epoch = state.session_epoch;
        let initial_seen = state.total_events > 0;
        let initial_seq = state.last_seq.unwrap_or(0);
        let initial_outbox: VecDeque<(u64, Hint)> = std::mem::take(&mut state.outbox)
            .into_iter()
            .map(|h| (initial_epoch, h))
            .collect();
        let outbox = Arc::new(Mutex::new(initial_outbox));
        let worker_outbox = Arc::clone(&outbox);
        let accepted_epoch = Arc::new(AtomicU64::new(initial_epoch));
        let worker_accepted_epoch = Arc::clone(&accepted_epoch);
        let processed_seq = Arc::new(AtomicU64::new(initial_seq));
        let worker_processed_seq = Arc::clone(&processed_seq);
        let seen_any_event = Arc::new(AtomicBool::new(initial_seen));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop_flag);
        let cancelled_seqs: Arc<Mutex<HashMap<String, u64>>> = Arc::new(Mutex::new(HashMap::new()));
        let (tx, rx) = mpsc::sync_channel::<WorkerCommand>(WORKER_QUEUE_CAPACITY);
        let worker_tx = tx.clone();

        let handle = thread::spawn(move || {
            let active_pack = pack;
            let mut hidden = state;
            while !worker_stop.load(Ordering::Acquire) {
                let Ok(cmd) = rx.recv() else {
                    break;
                };
                if worker_stop.load(Ordering::Acquire) {
                    break;
                }
                match cmd {
                    WorkerCommand::GateRejected {
                        epoch,
                        reflex_id,
                        hint_id,
                    } => {
                        if hidden.session_epoch == epoch {
                            hidden.clear_in_flight_if_matches(&reflex_id, &hint_id);
                        }
                    }
                    WorkerCommand::Step(event) => {
                        let event_seq = event.seq;
                        let is_session_reset = matches!(event.kind, EventKind::SessionStart { .. })
                            && hidden.session_events > 0;
                        if let Ok(maybe_hint) = hidden.step(&active_pack, &event) {
                            let current_epoch = hidden.session_epoch;
                            if is_session_reset {
                                if let Ok(mut guard) = worker_outbox.lock() {
                                    guard.retain(|(ep, _)| *ep >= current_epoch);
                                }
                                if let Ok(mut guard) = cancelled_seqs.lock() {
                                    guard.clear();
                                }
                            }

                            let mut matched_cancel_rules: Vec<String> = Vec::new();
                            for rule in &active_pack.rules {
                                if rule.cancel_if.is_some()
                                    && hidden.rule_cancel_matches(&active_pack, &rule.id, &event)
                                {
                                    matched_cancel_rules.push(rule.id.clone());
                                }
                            }
                            if !matched_cancel_rules.is_empty() {
                                if let Ok(mut cguard) = cancelled_seqs.lock() {
                                    for rid in &matched_cancel_rules {
                                        let entry = cguard.entry(rid.clone()).or_insert(0);
                                        if event_seq > *entry {
                                            *entry = event_seq;
                                        }
                                    }
                                }
                                let mut revoked = Vec::new();
                                if let Ok(mut guard) = worker_outbox.lock() {
                                    let mut kept = VecDeque::with_capacity(guard.len());
                                    while let Some((ep, pending)) = guard.pop_front() {
                                        if ep == current_epoch
                                            && pending.based_on_seq < event_seq
                                            && matched_cancel_rules.contains(&pending.reflex_id)
                                        {
                                            revoked.push(pending);
                                        } else {
                                            kept.push_back((ep, pending));
                                        }
                                    }
                                    *guard = kept;
                                }
                                for pending in revoked {
                                    hidden.clear_in_flight_if_matches(
                                        &pending.reflex_id,
                                        &pending.hint_id,
                                    );
                                }
                            }

                            if let Some(hint) = maybe_hint {
                                hidden.outbox.clear();
                                let gate_opt = active_pack
                                    .rules
                                    .iter()
                                    .find(|r| r.id == hint.reflex_id)
                                    .and_then(|r| r.decision_gate.clone());
                                match gate_opt {
                                    None => {
                                        if let Some((evicted_epoch, evicted)) =
                                            enqueue_outbox_hint(&worker_outbox, current_epoch, hint)
                                        {
                                            if evicted_epoch == current_epoch {
                                                hidden.clear_in_flight_if_matches(
                                                    &evicted.reflex_id,
                                                    &evicted.hint_id,
                                                );
                                            }
                                            hidden.evicted_hints =
                                                hidden.evicted_hints.saturating_add(1);
                                        }
                                    }
                                    Some(gate) => {
                                        let Some(evaluator) = gate_evaluator.as_ref().cloned()
                                        else {
                                            hidden.clear_in_flight_if_matches(
                                                &hint.reflex_id,
                                                &hint.hint_id,
                                            );
                                            worker_processed_seq
                                                .store(event_seq, Ordering::Release);
                                            continue;
                                        };
                                        let context = format_gate_context(&hidden, &hint);
                                        let outbox_bg = Arc::clone(&worker_outbox);
                                        let stop_bg = Arc::clone(&worker_stop);
                                        let epoch_bg = Arc::clone(&worker_accepted_epoch);
                                        let cancelled_bg = Arc::clone(&cancelled_seqs);
                                        let tx_bg = worker_tx.clone();
                                        let _ = thread::Builder::new()
                                            .name("reflex-decision-gate".to_owned())
                                            .spawn(move || {
                                                let approved = match evaluator
                                                    .evaluate(&gate, &context)
                                                {
                                                    Ok(prob) => {
                                                        prob.is_finite() && prob >= gate.threshold
                                                    }
                                                    Err(_) => false,
                                                };
                                                let still_valid = approved
                                                    && !stop_bg.load(Ordering::Acquire)
                                                    && epoch_bg.load(Ordering::Acquire)
                                                        == current_epoch
                                                    && cancelled_bg
                                                        .lock()
                                                        .ok()
                                                        .and_then(|m| {
                                                            m.get(&hint.reflex_id).copied()
                                                        })
                                                        .map(|cseq| cseq <= hint.based_on_seq)
                                                        .unwrap_or(true);
                                                if still_valid {
                                                    let _ = enqueue_outbox_hint(
                                                        &outbox_bg,
                                                        current_epoch,
                                                        hint,
                                                    );
                                                } else {
                                                    let _ = tx_bg.try_send(
                                                        WorkerCommand::GateRejected {
                                                            epoch: current_epoch,
                                                            reflex_id: hint.reflex_id,
                                                            hint_id: hint.hint_id,
                                                        },
                                                    );
                                                }
                                            });
                                    }
                                }
                            }
                        }
                        worker_processed_seq.store(event_seq, Ordering::Release);
                    }
                    WorkerCommand::Shutdown => break,
                }
            }
        });

        Ok(Self {
            tx: Some(tx),
            outbox,
            accepted_epoch,
            processed_seq,
            seen_any_event,
            stop_flag,
            handle: Some(handle),
        })
    }

    pub fn push_event(&self, event: Event) -> bool {
        let Some(tx) = self.tx.as_ref() else {
            return false;
        };
        let is_session_start = matches!(event.kind, EventKind::SessionStart { .. });
        match tx.try_send(WorkerCommand::Step(event)) {
            Ok(()) => {
                if is_session_start {
                    if self.seen_any_event.swap(true, Ordering::AcqRel) {
                        self.accepted_epoch.fetch_add(1, Ordering::Release);
                    }
                } else {
                    self.seen_any_event.store(true, Ordering::Release);
                }
                true
            }
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// Briefly waits (bounded by `timeout`) for the background worker's O(1)
    /// deterministic step loop to catch up to `target_seq`. Never waits on
    /// async network `decision_gate` calls.
    pub fn wait_processed(&self, target_seq: u64, timeout: Duration) {
        if self.processed_seq.load(Ordering::Acquire) >= target_seq {
            return;
        }
        let deadline = Instant::now() + timeout;
        while self.processed_seq.load(Ordering::Acquire) < target_seq && Instant::now() < deadline {
            thread::sleep(Duration::from_micros(100));
        }
    }

    pub fn try_poll_hint(&self, current_seq: u64) -> PollResult {
        let Ok(mut guard) = self.outbox.try_lock() else {
            return PollResult {
                hint: None,
                dropped_stale: Vec::new(),
            };
        };
        let live_epoch = self.accepted_epoch.load(Ordering::Acquire);
        let mut dropped_stale = Vec::new();
        while let Some((ep, front)) = guard.pop_front() {
            if ep < live_epoch {
                continue;
            }
            if front.is_fresh_at(current_seq) {
                return PollResult {
                    hint: Some(front),
                    dropped_stale,
                };
            }
            dropped_stale.push(front);
        }
        PollResult {
            hint: None,
            dropped_stale,
        }
    }

    pub fn ack_feedback(
        &self,
        seq: u64,
        ts_ms: u64,
        hint: &Hint,
        status: HintFeedbackStatus,
    ) -> bool {
        let feedback = Event {
            seq,
            ts_ms,
            kind: EventKind::HintFeedback {
                hint_id: hint.hint_id.clone(),
                reflex_id: hint.reflex_id.clone(),
                status,
            },
        };
        self.push_event(feedback)
    }
}

impl Drop for AsyncReflexWorker {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(WorkerCommand::Shutdown);
            drop(tx);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
