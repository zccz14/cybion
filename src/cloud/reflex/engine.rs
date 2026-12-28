use super::pack::CompiledPack;
use super::protocol::{Event, EventKind, Hint, HintFeedbackStatus};
use super::state::{HiddenState, PollResult, StateError};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const WORKER_QUEUE_CAPACITY: usize = 512;

enum WorkerCommand {
    Step(Event),
    Shutdown,
}

pub struct AsyncReflexWorker {
    tx: Option<SyncSender<WorkerCommand>>,
    outbox: Arc<Mutex<VecDeque<(u64, Hint)>>>,
    accepted_epoch: Arc<AtomicU64>,
    seen_any_event: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AsyncReflexWorker {
    pub fn spawn(
        pack: CompiledPack,
        initial_state: Option<HiddenState>,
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
        let initial_outbox: VecDeque<(u64, Hint)> = std::mem::take(&mut state.outbox)
            .into_iter()
            .map(|h| (initial_epoch, h))
            .collect();
        let outbox = Arc::new(Mutex::new(initial_outbox));
        let worker_outbox = Arc::clone(&outbox);
        let accepted_epoch = Arc::new(AtomicU64::new(initial_epoch));
        let seen_any_event = Arc::new(AtomicBool::new(initial_seen));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop_flag);
        let (tx, rx) = mpsc::sync_channel::<WorkerCommand>(WORKER_QUEUE_CAPACITY);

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
                    WorkerCommand::Step(event) => {
                        let is_session_reset = matches!(event.kind, EventKind::SessionStart { .. })
                            && hidden.session_events > 0;
                        if let Ok(maybe_hint) = hidden.step(&active_pack, &event) {
                            let current_epoch = hidden.session_epoch;
                            if is_session_reset && let Ok(mut guard) = worker_outbox.lock() {
                                guard.retain(|(ep, _)| *ep >= current_epoch);
                            }
                            if let Some(hint) = maybe_hint {
                                hidden.outbox.clear();
                                if let Ok(mut guard) = worker_outbox.lock() {
                                    if guard.len() >= super::state::MAX_OUTBOX_HINTS
                                        && let Some((evicted_epoch, evicted)) = guard.pop_front()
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
                                    guard.push_back((current_epoch, hint));
                                }
                            }
                        }
                    }
                    WorkerCommand::Shutdown => break,
                }
            }
        });

        Ok(Self {
            tx: Some(tx),
            outbox,
            accepted_epoch,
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
