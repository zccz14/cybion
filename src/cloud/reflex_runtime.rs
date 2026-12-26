//! Conditioned reflex runtime for Cybion Threads.
//!
//! Runs `zccz14/reflex` (`AsyncReflexWorker`) in parallel off the async request
//! path: committed history events are pushed non-blockingly (`try_send`), and
//! each turn boundary polls the worker non-blockingly (`try_lock`) with a
//! causal watermark (`based_on_seq`, `max_lag`). Eligible fresh hints undergo a
//! deterministic Shadow Holdout RCT (`shadow_withheld` vs `delivered`) so every
//! rule's real-world causal lift is auditable via `/api/reflex/audit`.

use super::*;
use ::reflex::audit::{AuditConfig, AuditReport, audit_tapes};
use ::reflex::engine::AsyncReflexWorker;
use ::reflex::pack::{CompiledPack, Condition, ReflexPack, ReflexRule};
use ::reflex::protocol::{
    Event, EventKind, Hint, HintFeedbackStatus, PROTOCOL_VERSION, should_shadow_withhold,
};
use ::reflex::state::HiddenState;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex as StdMutex;

/// `history_records.kind` stays `activity`; the payload names this type so
/// every delivered, stale-dropped, or shadow-withheld reflex decision lives in
/// the same append-only Thread log without requiring a schema migration.
pub(super) const FEEDBACK_TYPE: &str = "reflex_feedback";
pub(super) const DEFAULT_SHADOW_RATE: f64 = 0.20;

const MAX_ACTIVE_SESSIONS: usize = 256;
const COLD_REPLAY_PROTOCOL_LIMIT: i64 = 128;
const AUDIT_MAX_THREADS: i64 = 100;
const AUDIT_RECENT_EVENTS_LIMIT: usize = 30;
const MAX_TEXT_CHARS: usize = 2048;
const MAX_ARGS_CHARS: usize = 4096;

#[derive(Debug, Clone)]
pub(super) struct FeedbackRecord {
    pub(super) hint: Hint,
    pub(super) status: HintFeedbackStatus,
    pub(super) current_seq: u64,
    pub(super) ack_seq: u64,
    pub(super) created_at: i64,
}

#[derive(Debug, Clone)]
pub(super) struct ReflexDecision {
    pub(super) delivered_hint: Option<Hint>,
    pub(super) feedback: Vec<FeedbackRecord>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReflexRuleSummary {
    pub(super) id: String,
    pub(super) description: String,
    pub(super) prompt: String,
    pub(super) max_lag: u64,
    pub(super) refractory_events: u64,
    pub(super) max_fires_per_session: u32,
}

#[derive(Debug, Clone, Serialize)]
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
    pub(super) recent_events: Vec<RecentReflexEvent>,
}

struct ThreadReflexSession {
    worker: AsyncReflexWorker,
    last_record_id: i64,
    next_seq: u64,
    call_tools: HashMap<String, (String, Option<String>)>,
    last_touched: i64,
}

type SessionSlot = Arc<StdMutex<ThreadReflexSession>>;
type SessionMap = HashMap<(String, String), SessionSlot>;

pub(super) struct ReflexHub {
    enabled: bool,
    shadow_rate: f64,
    pack_source: String,
    pack: ReflexPack,
    compiled: CompiledPack,
    sessions: StdMutex<SessionMap>,
}

impl ReflexHub {
    pub(super) fn new(data_dir: &Path) -> Self {
        let enabled = !matches!(
            std::env::var("CYBION_REFLEX").as_deref(),
            Ok("off") | Ok("0") | Ok("false")
        );
        let shadow_rate = std::env::var("CYBION_REFLEX_SHADOW_RATE")
            .ok()
            .and_then(|raw| raw.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(DEFAULT_SHADOW_RATE);
        let (pack, compiled, pack_source) = load_pack(data_dir);
        Self {
            enabled,
            shadow_rate,
            pack_source,
            pack,
            compiled,
            sessions: StdMutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    pub(super) fn with_config(
        pack: ReflexPack,
        shadow_rate: f64,
        enabled: bool,
    ) -> Result<Self, ::reflex::pack::PackError> {
        let compiled = pack.compile()?;
        Ok(Self {
            enabled,
            shadow_rate: shadow_rate.clamp(0.0, 1.0),
            pack_source: "custom".to_owned(),
            pack,
            compiled,
            sessions: StdMutex::new(HashMap::new()),
        })
    }

    pub(super) fn pack_id(&self) -> &str {
        &self.compiled.pack_id
    }

    pub(super) fn pack_hash(&self) -> &str {
        &self.compiled.pack_hash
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
        ) {
            let _ = session.worker.push_event(event);
        }
        session.last_record_id = record_id;
        session.last_touched = now();
    }

    /// Syncs any unpushed records and non-blockingly polls one fresh hint for
    /// the upcoming inference request, applying deterministic Shadow Holdout
    /// RCT and feeding back `delivered` / `shadow_withheld` / `dropped_stale`.
    pub(super) fn prepare_for_request(
        &self,
        connection: &Connection,
        user_id: &str,
        thread_id: &str,
    ) -> Option<ReflexDecision> {
        if !self.enabled {
            return None;
        }
        let slot = self.ensure_session(connection, user_id, thread_id)?;
        let Ok(mut guard) = slot.lock() else {
            return None;
        };
        let session = &mut *guard;
        if let Ok(missed) = load_records_after(connection, thread_id, session.last_record_id) {
            for (record_id, kind, payload_raw, created_at) in missed {
                if let Ok(payload) = serde_json::from_str::<Value>(&payload_raw)
                    && let Some(event) = convert_history_record(
                        &mut session.next_seq,
                        &mut session.call_tools,
                        &kind,
                        &payload,
                        created_at,
                    )
                {
                    let _ = session.worker.push_event(event);
                }
                session.last_record_id = record_id;
            }
        }
        session.last_touched = now();
        let current_seq = session.next_seq;
        let poll = session.worker.try_poll_hint(current_seq);
        if poll.hint.is_none() && poll.dropped_stale.is_empty() {
            return None;
        }

        let ts_sec = now();
        let ts_ms = (ts_sec.max(0) as u64).saturating_mul(1000);
        let session_key = format!("{user_id}:{thread_id}");
        let mut feedback = Vec::with_capacity(poll.dropped_stale.len() + 1);

        for stale in poll.dropped_stale {
            session.next_seq += 1;
            let ack_seq = session.next_seq;
            let _ = session.worker.ack_feedback(
                ack_seq,
                ts_ms,
                &stale,
                HintFeedbackStatus::DroppedStale,
            );
            feedback.push(FeedbackRecord {
                hint: stale,
                status: HintFeedbackStatus::DroppedStale,
                current_seq,
                ack_seq,
                created_at: ts_sec,
            });
        }

        let delivered_hint = if let Some(hint) = poll.hint {
            let status = if should_shadow_withhold(&session_key, &hint.reflex_id, self.shadow_rate)
            {
                HintFeedbackStatus::ShadowWithheld
            } else {
                HintFeedbackStatus::Delivered
            };
            session.next_seq += 1;
            let ack_seq = session.next_seq;
            let _ = session.worker.ack_feedback(ack_seq, ts_ms, &hint, status);
            feedback.push(FeedbackRecord {
                hint: hint.clone(),
                status,
                current_seq,
                ack_seq,
                created_at: ts_sec,
            });
            match status {
                HintFeedbackStatus::Delivered => Some(hint),
                HintFeedbackStatus::ShadowWithheld | HintFeedbackStatus::DroppedStale => None,
            }
        } else {
            None
        };

        Some(ReflexDecision {
            delivered_hint,
            feedback,
        })
    }

    /// Advances `last_record_id` past the `reflex_feedback` rows we just
    /// persisted so the next turn does not re-ingest feedback already acked.
    pub(super) fn advance_last_record_id(&self, user_id: &str, thread_id: &str, record_id: i64) {
        let slot = {
            let Ok(guard) = self.sessions.lock() else {
                return;
            };
            guard
                .get(&(user_id.to_owned(), thread_id.to_owned()))
                .cloned()
        };
        if let Some(slot) = slot
            && let Ok(mut session) = slot.try_lock()
            && record_id > session.last_record_id
        {
            session.last_record_id = record_id;
        }
    }

    fn ensure_session(
        &self,
        connection: &Connection,
        user_id: &str,
        thread_id: &str,
    ) -> Option<Arc<StdMutex<ThreadReflexSession>>> {
        let key = (user_id.to_owned(), thread_id.to_owned());
        {
            let guard = self.sessions.lock().ok()?;
            if let Some(existing) = guard.get(&key) {
                return Some(Arc::clone(existing));
            }
        }

        let built = build_cold_session(connection, thread_id, &self.compiled).ok()?;
        let slot = Arc::new(StdMutex::new(built));
        let mut guard = self.sessions.lock().ok()?;
        if let Some(existing) = guard.get(&key) {
            return Some(Arc::clone(existing));
        }
        if guard.len() >= MAX_ACTIVE_SESSIONS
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
        connection: &Connection,
        window: &str,
    ) -> Result<ReflexAuditResponse, ApiError> {
        let now_ts = now();
        let (window_label, cutoff) = match window {
            "24h" => ("24h", now_ts.saturating_sub(86_400)),
            "7d" => ("7d", now_ts.saturating_sub(7 * 86_400)),
            _ => ("30d", now_ts.saturating_sub(30 * 86_400)),
        };

        let mut threads_stmt = connection.prepare(
            "SELECT id, title FROM threads WHERE updated_at >= ? ORDER BY updated_at DESC LIMIT ?",
        )?;
        let candidate_threads: Vec<(String, String)> = threads_stmt
            .query_map(params![cutoff, AUDIT_MAX_THREADS], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut tapes: Vec<Vec<Event>> = Vec::new();
        let mut recent_events: Vec<RecentReflexEvent> = Vec::new();

        for (thread_id, thread_title) in candidate_threads {
            let has_feedback: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM history_records
                 WHERE thread_id=? AND kind='activity'
                   AND json_extract(payload,'$.type')=?
                 LIMIT 1)",
                params![thread_id, FEEDBACK_TYPE],
                |row| row.get(0),
            )?;
            if !has_feedback {
                continue;
            }
            let (tape, thread_events) = build_audit_tape(connection, &thread_id, &thread_title)?;
            if !tape.is_empty() {
                tapes.push(tape);
            }
            recent_events.extend(thread_events);
        }

        recent_events.sort_by_key(|a| std::cmp::Reverse((a.created_at, a.record_id)));
        recent_events.truncate(AUDIT_RECENT_EVENTS_LIMIT);

        let audit = audit_tapes(&self.compiled, &tapes, &AuditConfig::default())
            .map_err(|err| ApiError::internal(err.to_string()))?;

        let rules = self
            .pack
            .rules
            .iter()
            .map(|rule| ReflexRuleSummary {
                id: rule.id.clone(),
                description: rule.description.clone(),
                prompt: rule.prompt.clone(),
                max_lag: rule.max_lag,
                refractory_events: rule.refractory_events,
                max_fires_per_session: rule.max_fires_per_session,
            })
            .collect();

        Ok(ReflexAuditResponse {
            enabled: self.enabled,
            shadow_rate: self.shadow_rate,
            window: window_label.to_owned(),
            generated_at: now_ts,
            pack_id: self.compiled.pack_id.clone(),
            pack_hash: self.compiled.pack_hash.clone(),
            pack_source: self.pack_source.clone(),
            rules,
            audit,
            recent_events,
        })
    }
}

pub(super) fn persist_feedback(
    tx: &Connection,
    thread_id: &str,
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

pub(super) fn builtin_pack() -> ReflexPack {
    ReflexPack {
        schema_version: PROTOCOL_VERSION.to_owned(),
        pack_id: "cybion-builtin-reflexes-v1".to_owned(),
        max_rules: 64,
        max_prompt_chars: 600,
        rules: vec![
            ReflexRule {
                id: "github-403-use-gh".to_owned(),
                description: "Catch unauthenticated curl hitting GitHub API 403 rate limits"
                    .to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::StderrRegex {
                            pattern: r"(?i)api\.github\.com.*(403|rate limit)".to_owned(),
                        },
                    ],
                },
                prompt: "Unauthenticated curl against api.github.com triggers misleading 403 rate limits. Switch to authenticated `gh api` instead.".to_owned(),
                max_lag: 4,
                refractory_events: 8,
                max_fires_per_session: 1,
            },
            ReflexRule {
                id: "same-error-repeat-stop-retrying".to_owned(),
                description: "Stop repeating the exact same non-zero error signature (also guards against compaction amnesia)".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::RepeatedErrorSignature {
                            min_count: 2,
                            window_events: 24,
                        },
                    ],
                },
                prompt: "The exact same non-zero error signature has recurred. Stop repeating the same command or local patch; inspect full stderr/environment state and change approach.".to_owned(),
                max_lag: 4,
                refractory_events: 10,
                max_fires_per_session: 2,
            },
            ReflexRule {
                id: "consecutive-tool-failures-reassess".to_owned(),
                description: "Pause and switch hypothesis after 3 consecutive failing tool calls"
                    .to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::ConsecutiveFailures {
                            min_count: 3,
                            tool: None,
                        },
                    ],
                },
                prompt: "Three consecutive tool failures in a row. Pause, verify preconditions and actual outputs, and switch hypothesis instead of retrying blindly.".to_owned(),
                max_lag: 4,
                refractory_events: 10,
                max_fires_per_session: 2,
            },
            ReflexRule {
                id: "bash-long-sleep-use-delay-seconds".to_owned(),
                description: "Prefer Cybion bash delay_seconds over long embedded shell sleeps"
                    .to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_call".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::ArgsRegex {
                            pattern: r"(?i)(^|[;&|]\s*)sleep\s+([3-9][0-9]|[1-9][0-9]{2,})\b"
                                .to_owned(),
                        },
                    ],
                },
                prompt: "Avoid embedding long shell `sleep` inside bash commands; use the `bash` tool's `delay_seconds` parameter so wait time is not counted toward Worker execution duration.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 1,
            },
            ReflexRule {
                id: "git-worktree-branch-collision".to_owned(),
                description: "Avoid retrying git worktree/branch creation on an already-used branch"
                    .to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::StderrRegex {
                            pattern: r"(?i)is already (checked out|used by worktree)|a branch named .* already exists".to_owned(),
                        },
                    ],
                },
                prompt: "That branch or worktree already exists. Run `git worktree list` to inspect and reuse it or pick a fresh slug instead of recreating the same branch.".to_owned(),
                max_lag: 4,
                refractory_events: 8,
                max_fires_per_session: 1,
            },
            ReflexRule {
                id: "cargo-locked-out-of-sync".to_owned(),
                description: "Refresh Cargo.lock before rerunning cargo --locked".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::StderrRegex {
                            pattern: r"(?i)lock file .* needs to be updated.*--locked".to_owned(),
                        },
                    ],
                },
                prompt: "Cargo.lock is out of sync with Cargo.toml under `--locked`. Run `cargo check` (without `--locked`) to update Cargo.lock first, then rerun with `--locked`.".to_owned(),
                max_lag: 4,
                refractory_events: 8,
                max_fires_per_session: 1,
            },
        ],
    }
}

fn load_pack(data_dir: &Path) -> (ReflexPack, CompiledPack, String) {
    let custom_path = std::env::var("CYBION_REFLEX_PACK")
        .ok()
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.join("reflex-pack.json"));
    if custom_path.exists() {
        match fs::read_to_string(&custom_path)
            .map_err(|err| err.to_string())
            .and_then(|raw| serde_json::from_str::<ReflexPack>(&raw).map_err(|err| err.to_string()))
            .and_then(|pack| {
                pack.compile()
                    .map(|compiled| (pack, compiled))
                    .map_err(|err| err.to_string())
            }) {
            Ok((pack, compiled)) => {
                tracing::info!(
                    path = %custom_path.display(),
                    pack_id = %compiled.pack_id,
                    rules = compiled.rules.len(),
                    "loaded custom Reflex pack"
                );
                return (pack, compiled, "custom".to_owned());
            }
            Err(error) => {
                tracing::warn!(
                    path = %custom_path.display(),
                    %error,
                    "invalid custom Reflex pack; falling back to built-in pack"
                );
            }
        }
    }
    let pack = builtin_pack();
    let compiled = pack.compile().expect("built-in Reflex pack must compile");
    (pack, compiled, "builtin".to_owned())
}

fn build_cold_session(
    connection: &Connection,
    thread_id: &str,
    compiled: &CompiledPack,
) -> Result<ThreadReflexSession, ApiError> {
    let mut rows_by_id: BTreeMap<i64, (String, String, i64)> = BTreeMap::new();

    if let Some((id, payload, created_at)) = connection
        .query_row(
            "SELECT id, payload, created_at FROM history_records
             WHERE thread_id=? AND kind='input'
             ORDER BY id ASC LIMIT 1",
            [thread_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?
    {
        rows_by_id.insert(id, ("input".to_owned(), payload, created_at));
    }

    let mut feedback_stmt = connection.prepare(
        "SELECT id, payload, created_at FROM history_records
         WHERE thread_id=? AND kind='activity' AND json_extract(payload,'$.type')=?
         ORDER BY id ASC",
    )?;
    for row in feedback_stmt.query_map(params![thread_id, FEEDBACK_TYPE], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })? {
        let (id, payload, created_at) = row?;
        rows_by_id.insert(id, ("activity".to_owned(), payload, created_at));
    }

    let mut recent_stmt = connection.prepare(
        "SELECT id, kind, payload, created_at FROM history_records
         WHERE thread_id=? AND kind IN ('input','response_output','tool_output')
         ORDER BY id DESC LIMIT ?",
    )?;
    for row in recent_stmt.query_map(params![thread_id, COLD_REPLAY_PROTOCOL_LIMIT], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })? {
        let (id, kind, payload, created_at) = row?;
        rows_by_id.insert(id, (kind, payload, created_at));
    }

    // Only keep hints triggered on or after the latest response_output (the
    // live turn's trailing tool outputs / inputs) so pre-Reflex historical
    // threads never emit bogus `dropped_stale` records on cold load.
    let live_boundary_id = rows_by_id
        .iter()
        .rev()
        .find(|(_, (kind, _, _))| kind == "response_output")
        .map(|(id, _)| *id)
        .unwrap_or(0);

    let mut hidden = HiddenState::init(compiled);
    let mut next_seq = 0_u64;
    let mut call_tools: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut last_record_id = 0_i64;
    let mut cleared_historical_outbox = false;

    for (record_id, (kind, payload_raw, created_at)) in rows_by_id {
        if !cleared_historical_outbox && record_id >= live_boundary_id {
            hidden.outbox.clear();
            hidden.in_flight_by_rule.clear();
            cleared_historical_outbox = true;
        }
        if let Ok(payload) = serde_json::from_str::<Value>(&payload_raw)
            && let Some(event) =
                convert_history_record(&mut next_seq, &mut call_tools, &kind, &payload, created_at)
        {
            let _ = hidden.step(compiled, &event);
        }
        last_record_id = record_id;
    }

    let worker = AsyncReflexWorker::spawn(compiled.clone(), Some(hidden))
        .map_err(|err| ApiError::internal(err.to_string()))?;

    Ok(ThreadReflexSession {
        worker,
        last_record_id,
        next_seq,
        call_tools,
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
           AND (kind IN ('input','response_output','tool_output')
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

fn build_audit_tape(
    connection: &Connection,
    thread_id: &str,
    thread_title: &str,
) -> Result<(Vec<Event>, Vec<RecentReflexEvent>), ApiError> {
    let rows = load_records_after(connection, thread_id, 0)?;
    let mut next_seq = 0_u64;
    let mut call_tools: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut tape = Vec::with_capacity(rows.len());
    let mut recent = Vec::new();

    for (record_id, kind, payload_raw, created_at) in rows {
        let Ok(payload) = serde_json::from_str::<Value>(&payload_raw) else {
            continue;
        };
        if kind == "activity" && payload.get("type").and_then(Value::as_str) == Some(FEEDBACK_TYPE)
        {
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
            });
        }
        if let Some(event) =
            convert_history_record(&mut next_seq, &mut call_tools, &kind, &payload, created_at)
        {
            tape.push(event);
        }
    }

    Ok((tape, recent))
}

fn convert_history_record(
    next_seq: &mut u64,
    call_tools: &mut HashMap<String, (String, Option<String>)>,
    kind: &str,
    payload: &Value,
    created_at: i64,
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
                let target = extract_target(&args_raw);
                if !call_id.is_empty() {
                    call_tools.insert(call_id.clone(), (tool.clone(), target.clone()));
                }
                EventKind::ToolCall {
                    call_id,
                    tool,
                    args: take_head_chars(&args_raw, MAX_ARGS_CHARS),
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
            let (tool, target) = call_tools
                .get(&call_id)
                .cloned()
                .unwrap_or_else(|| ("tool".to_owned(), None));
            let (exit_code, stdout_tail, stderr_tail) = parse_tool_output(payload.get("output"));
            EventKind::ToolResult {
                call_id,
                tool,
                exit_code,
                stdout_tail,
                stderr_tail,
                duration_ms: 0,
                target,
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

fn parse_tool_output(output: Option<&Value>) -> (i32, String, String) {
    let parsed: Option<Value> = match output {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).ok(),
        Some(Value::Object(_)) => output.cloned(),
        _ => None,
    };
    if let Some(Value::Object(map)) = parsed {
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
            );
        }
        if let Some(error) = map.get("error").and_then(Value::as_str)
            && !error.trim().is_empty()
        {
            return (1, String::new(), take_tail_chars(error, MAX_TEXT_CHARS));
        }
        if map.get("ok").and_then(Value::as_bool) == Some(false) {
            return (
                1,
                String::new(),
                take_tail_chars(&Value::Object(map).to_string(), MAX_TEXT_CHARS),
            );
        }
        return (
            0,
            take_tail_chars(&Value::Object(map).to_string(), MAX_TEXT_CHARS),
            String::new(),
        );
    }
    let raw = match output {
        Some(Value::String(text)) => text.as_str(),
        _ => "",
    };
    (0, take_tail_chars(raw, MAX_TEXT_CHARS), String::new())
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

fn extract_target(args_raw: &str) -> Option<String> {
    let parsed = serde_json::from_str::<Value>(args_raw).ok()?;
    for key in ["path", "file_path", "target", "filename", "manual_id"] {
        if let Some(found) = parsed.get(key).and_then(Value::as_str)
            && !found.trim().is_empty()
        {
            return Some(found.to_owned());
        }
    }
    None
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
