//! The request tail.
//!
//! Every inference request carries one item that is not part of the
//! conversation itself: the Thread's own bookkeeping — the notes it still owes,
//! what the Thread has spent, how long it has been running, and the nudge that
//! hands an unfinished turn back to the model. That item is frozen as an `activity` record *before* the
//! request compiles, inside the same transaction, so the compiled request stays
//! a pure function of its record range: the compiler reads records and nothing
//! else, and replaying the same range twice produces the same items.
//!
//! INVARIANT: one tail record is written per inference attempt. A `user`-role
//! tail that actually preceded a `response_output` stays in its place on
//! subsequent turns (append-only) so prompt-caching upstreams that only
//! checkpoint the final message keep hitting the previous turn's prefix; a tail
//! left behind by a failed or aborted attempt (no `response_output` after it)
//! stays in history as evidence and never reaches the model.
//!
//! Full open sticky notes are included when the open set first appears, changes,
//! survives a compaction checkpoint, or accompanies a continuation nudge; steady
//! intermediate turns carry only a one-line `Open notes: N.` heartbeat.
//!
//! The record carries the rendered text, not the inputs it was rendered from:
//! the bytes the model read stay recoverable across renderer changes, the same
//! way a `manual_loaded` record carries its copy.

use super::*;

/// `history_records.kind` stays `activity`; the payload names the type, as
/// `manual_loaded` and `context` records do.
pub(super) const TYPE: &str = "request_tail";

/// The role a tail replays as: the last turn of the request it was frozen for.
///
/// It used to be `developer`, which reads as standing state rather than a
/// request — but a provider that folds every `system`/`developer` message into
/// one leading system instruction reads the tail's volatile numbers *first*.
/// The tail carries this Thread's spend, its context and the clock, so it
/// changes on every request: folded to the front it made each request a fresh
/// prefix and the provider's prompt cache never hit. As a user turn the tail
/// stays where it was written — last — so everything before it keeps matching,
/// and a range that holds no other turn still carries one.
const TAIL_ROLE: &str = "user";

/// The role a tail written before the role was frozen into the record replays
/// as: `message` only falls back to it for records that predate the field.
const LEGACY_TAIL_ROLE: &str = "developer";

/// A Thread at this share of its context budget is told what to do about it:
/// `compact_context` buys room, and the alternative the budget line must never
/// suggest is ending the turn with a small piece of work.
const CONTEXT_PRESSURE_PERCENT: i128 = 80;

/// A turn that opens after this much silence is a new session to the model, not
/// a continuation of the old one, and saying so costs one clause.
const QUIET_SECONDS: i64 = 3_600;

/// How many newest inference audits to inspect when looking for consecutive
/// stream timeouts or premature closes on the current unprogressed step.
const STREAM_RETRY_SCAN_LIMIT: i64 = 16;

pub(super) fn is_tail(kind: &str, payload: &str) -> bool {
    if kind != "activity" {
        return false;
    }
    serde_json::from_str::<Value>(payload)
        .ok()
        .is_some_and(|payload| matches!(payload.get("type").and_then(Value::as_str), Some(TYPE)))
}

/// Whether a historical tail record (preceding an assistant output) replays
/// into subsequent turns. Requires non-empty text and an explicit `user` role
/// so pre-role legacy `developer` tails never re-enter single-system-slot
/// upstreams and bust their prompt caches.
pub(super) fn replays_in_history(payload: &str) -> bool {
    serde_json::from_str::<Value>(payload)
        .ok()
        .is_some_and(|payload| {
            payload
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| !text.is_empty())
                && payload.get("role").and_then(Value::as_str) == Some(TAIL_ROLE)
        })
}

/// Whether the exact open-note id list has already been delivered in full
/// inside the active replay window (since the latest checkpoint) with no
/// intervening note change. Reading via `replay_rows` guarantees orphan tails
/// from failed retries never suppress the full block on the next attempt.
fn notes_shown_unchanged_in_window(
    connection: &Connection,
    thread_id: &str,
    open_ids: &[String],
) -> Result<bool, ApiError> {
    let latest_response: Option<i64> = connection.query_row(
        "SELECT MAX(id) FROM history_records
         WHERE thread_id=? AND kind='response_output'",
        [thread_id],
        |row| row.get(0),
    )?;
    let Some(latest_response) = latest_response else {
        return Ok(false);
    };
    let latest_checkpoint: Option<i64> = connection.query_row(
        "SELECT MAX(id) FROM history_records
         WHERE thread_id=? AND kind='checkpoint'",
        [thread_id],
        |row| row.get(0),
    )?;
    let idx_head = latest_checkpoint.unwrap_or(0);
    if latest_response < idx_head {
        return Ok(false);
    }
    let rows = replay_rows(connection, thread_id, idx_head, latest_response)?;
    for (_, _, kind, payload) in rows.iter().rev() {
        if !is_tail(kind, payload) {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            return Ok(false);
        };
        let Some(ids) = value
            .get("open_note_ids")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<Vec<String>>>()
            })
        else {
            return Ok(false);
        };
        if ids != open_ids {
            return Ok(false);
        }
        if value.get("notes_full").and_then(Value::as_bool) == Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What one Thread has spent so far, plus the context its last request read.
/// One aggregate over the Thread's audits and one O(1) row for its last request:
/// no stored total, no triggers, nothing to keep in step.
#[derive(Debug, Default)]
struct Spend {
    requests: i64,
    input_tokens: i64,
    output_tokens: i64,
    cached_tokens: i64,
    cost_usd_nanos: i64,
    settled: i64,
    last_input_tokens: Option<i64>,
    last_cost_usd_nanos: Option<i64>,
    /// How long that last request took. None when it never finished: an
    /// aborted attempt is not a pace to report.
    last_request_seconds: Option<i64>,
    /// Current context tokens against the compaction budget: the newest
    /// inference audit's reported input when no checkpoint superseded it, or
    /// the estimated post-checkpoint replay size until an inference settles.
    context_tokens: Option<i64>,
    /// True when `context_tokens` is estimated from the post-checkpoint range.
    context_estimated: bool,
    /// The user message that opened the current turn, and how many inference
    /// requests this Thread has begun since it.
    turn_started_at: Option<i64>,
    turn_requests: i64,
    /// Silence immediately before that message, None on the Thread's first turn.
    quiet_seconds: Option<i64>,
    budget: Option<i64>,
    /// The one instant this tail was frozen at, so the clock it prints and the
    /// clock the model is meant to reason from are the same.
    read_at: i64,
}

/// Never fatal: a Thread whose rollup cannot be read loses its spend line, not
/// its request. The line is useful, never essential.
fn spend(connection: &Connection, thread_id: &str) -> Option<Spend> {
    match read_spend(connection, thread_id) {
        Ok(spend) => Some(spend),
        Err(error) => {
            tracing::warn!(error = %error.message, "could not read a Thread's spend");
            None
        }
    }
}

fn read_spend(connection: &Connection, thread_id: &str) -> Result<Spend, ApiError> {
    // The same aggregate `THREAD_USAGE_SELECT` computes for the UI, narrowed to
    // one Thread: an index scan over this Thread's audits, cheaper than the
    // context estimate the very same request already pays for. Recomputed, never
    // carried forward from the previous tail: the audit rows behind it keep
    // changing while their requests run, so a running total would go stale.
    let usage = connection.query_row(
        "SELECT COUNT(*),COALESCE(SUM(input_tokens),0),COALESCE(SUM(output_tokens),0),
                COALESCE(SUM(cached_tokens),0),COALESCE(SUM(cost_usd_nanos),0),
                COALESCE(SUM(CASE WHEN cost_usd_nanos IS NOT NULL THEN 1 ELSE 0 END),0)
         FROM reasoning_audits WHERE thread_id=?",
        [thread_id],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
            ))
        },
    )?;
    let last = connection
        .query_row(
            "SELECT input_tokens,cost_usd_nanos,started_at,finished_at,idx_tail FROM reasoning_audits
             WHERE thread_id=? AND request_kind='inference' AND input_tokens IS NOT NULL
             ORDER BY id DESC LIMIT 1",
            [thread_id],
            |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .optional()?;
    let latest_checkpoint: Option<(i64, i64)> = connection
        .query_row(
            "SELECT id,created_at FROM history_records
             WHERE thread_id=? AND kind='checkpoint'
             ORDER BY id DESC LIMIT 1",
            [thread_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let last_pre_checkpoint = match (latest_checkpoint, last) {
        (
            Some((checkpoint_id, checkpoint_created_at)),
            Some((_, _, started, finished, idx_tail)),
        ) => match idx_tail {
            Some(tail) => tail < checkpoint_id,
            None => finished.unwrap_or(started) < checkpoint_created_at,
        },
        (Some(_), None) => true,
        (None, _) => false,
    };
    let (context_tokens, context_estimated) = if let Some((checkpoint_id, _)) = latest_checkpoint
        && last_pre_checkpoint
    {
        let protocol_tail: Option<i64> = connection.query_row(
            &format!(
                "SELECT MAX(id) FROM history_records WHERE thread_id=? AND {PROTOCOL_RECORDS}"
            ),
            [thread_id],
            |row| row.get(0),
        )?;
        match protocol_tail {
            Some(tail) if tail >= checkpoint_id => {
                let bytes = estimate_range_bytes(connection, thread_id, checkpoint_id, tail)?;
                let estimated = (bytes + CONTEXT_ESTIMATE_BYTES_PER_TOKEN - 1)
                    / CONTEXT_ESTIMATE_BYTES_PER_TOKEN;
                (Some(estimated), true)
            }
            _ => (None, false),
        }
    } else {
        (last.and_then(|(input, _, _, _, _)| input), false)
    };
    // Two point lookups over indexes this schema already keeps: the newest user
    // record opens the turn, the record before it says how long the Thread was
    // silent. The count since that message is one index range. All three are
    // cheaper than the context estimate this very request already pays for, and
    // a Thread that cannot read them loses the clock, never the request.
    let turn = connection
        .query_row(
            "SELECT id,created_at FROM history_records
             WHERE thread_id=? AND kind='input'
             ORDER BY created_at DESC,id DESC LIMIT 1",
            [thread_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let turn_requests = match turn {
        Some((_, started_at)) => connection.query_row(
            "SELECT COUNT(*) FROM reasoning_audits
             WHERE thread_id=? AND request_kind='inference' AND started_at>=?",
            params![thread_id, started_at],
            |row| row.get::<_, i64>(0),
        )?,
        None => 0,
    };
    let quiet_seconds = match turn {
        Some((id, started_at)) => connection
            .query_row(
                "SELECT created_at FROM history_records
                 WHERE thread_id=? AND id<? ORDER BY id DESC LIMIT 1",
                params![thread_id, id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .map(|previous| (started_at - previous).max(0)),
        None => None,
    };
    // The Thread's own budget snapshot; NULL only exists on hand-seeded test
    // rows and falls back to the built-in default budget.
    let budget: Option<i64> = connection.query_row(
        "SELECT context_budget_tokens FROM threads WHERE id=?",
        [thread_id],
        |row| row.get(0),
    )?;
    Ok(Spend {
        requests: usage.0,
        input_tokens: usage.1,
        output_tokens: usage.2,
        cached_tokens: usage.3,
        cost_usd_nanos: usage.4,
        settled: usage.5,
        last_input_tokens: last.and_then(|(input, _, _, _, _)| input),
        last_cost_usd_nanos: last.and_then(|(_, cost, _, _, _)| cost),
        last_request_seconds: last
            .and_then(|(_, _, started, finished, _)| finished.map(|f| (f - started).max(0))),
        context_tokens,
        context_estimated,
        turn_started_at: turn.map(|(_, created_at)| created_at),
        turn_requests,
        quiet_seconds,
        budget,
        read_at: now(),
    })
}

fn tokens(value: i64) -> String {
    match value {
        value if value >= 1_000_000 => format!("{:.2}M", value as f64 / 1_000_000.0),
        value if value >= 1_000 => format!("{:.1}k", value as f64 / 1_000.0),
        value => value.to_string(),
    }
}

/// A span the way a person reads it: 41s, 3m12s, 2h05m, 1d01h.
fn duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    match seconds {
        seconds if seconds < 60 => format!("{seconds}s"),
        seconds if seconds < 3_600 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        seconds if seconds < 86_400 => format!("{}h{:02}m", seconds / 3_600, seconds % 3_600 / 60),
        seconds => format!("{}d{:02}h", seconds / 86_400, seconds % 86_400 / 3_600),
    }
}

fn dollars(nanos: i64) -> String {
    let value = nanos as f64 / 1_000_000_000.0;
    if value > 0.0 && value < 0.01 {
        "<$0.01".to_owned()
    } else {
        format!("${value:.2}")
    }
}

impl Spend {
    /// What one request adds to this Thread's context, which is what decides how
    /// many are left: every request replays the same prefix, so the reply and
    /// the tool results are the only things that grow it. Counting the settled
    /// input instead prices that replay again on every request and tells a
    /// Thread at 44% that it has one request left, which is the same story that
    /// makes a Thread stop early.
    fn average_growth_tokens(&self) -> Option<i64> {
        if self.requests <= 0 || self.output_tokens <= 0 {
            return None;
        }
        Some((self.output_tokens / self.requests).max(1))
    }

    /// The one line the Thread reads about itself. Reported usage and settled
    /// amounts only: an unsettled call is never priced as free.
    fn line(&self) -> String {
        let cache = if self.input_tokens > 0 {
            Some(self.cached_tokens as f64 / self.input_tokens as f64 * 100.0)
        } else {
            None
        };
        let mut line = format!(
            "[spend] {} tokens total ({} in / {} out{}).",
            tokens(self.input_tokens + self.output_tokens),
            tokens(self.input_tokens),
            tokens(self.output_tokens),
            cache.map_or_else(String::new, |share| format!(", cache {share:.0}%")),
        );
        if self.settled == 0 {
            line.push_str(if self.requests == 0 {
                " Nothing spent yet."
            } else {
                " No cost settled yet."
            });
        } else {
            line.push_str(&format!(" {}", dollars(self.cost_usd_nanos)));
            let settled = if self.settled < self.requests {
                format!(
                    " settled over {} of {} requests.",
                    self.settled, self.requests
                )
            } else {
                format!(" settled over {} requests.", self.requests)
            };
            line.push_str(&settled);
        }
        if let Some(input) = self.last_input_tokens {
            line.push_str(&format!(" Last request {} tokens", tokens(input)));
            if let Some(cost) = self.last_cost_usd_nanos {
                line.push_str(&format!(" / {}", dollars(cost)));
            }
            if let Some(seconds) = self.last_request_seconds {
                line.push_str(&format!(" in {}", duration(seconds)));
            }
            line.push('.');
        }
        line
    }

    /// The context sentence, which is also the only place the Thread is told
    /// when its budget is nearly gone: automatic compaction is about to replace
    /// the conversation, so the model should write down what matters first.
    fn context(&self) -> Option<String> {
        let input = self.context_tokens?;
        let budget = self.budget?;
        let prefix = if self.context_estimated { "~" } else { "" };
        if budget <= 0 {
            return Some(format!(
                "Context {prefix}{} tokens; automatic compaction is off.",
                tokens(input)
            ));
        }
        let share = (i128::from(input) * 100 / i128::from(budget)).max(0);
        let mut line = format!(
            "Context {prefix}{} of the {} budget ({share}%).",
            tokens(input),
            tokens(budget)
        );
        // The share says how full the Thread is; a request count says what is
        // left to spend it on, which is the thing a Thread deciding whether to
        // start a long job actually needs.
        if let Some(growth) = self.average_growth_tokens() {
            let left = (budget - input).max(0);
            line.push_str(&match left / growth {
                0 => " Less than one more request at the current rate.".to_owned(),
                1 => " About 1 more request at the current rate.".to_owned(),
                rounds => format!(" About {rounds} more requests at the current rate."),
            });
        }
        if share >= CONTEXT_PRESSURE_PERCENT {
            line.push_str(
                " Compaction is close: call compact_context to shrink the context and keep \
                 working, instead of trading a small piece of work for ending the turn.",
            );
        }
        Some(line)
    }
}

impl Spend {
    /// The Thread's clock. What it spent says how much is gone; only this says
    /// how long it has been going, which is what separates a Thread that is
    /// working from one that has been retrying the same command for eleven
    /// minutes. Absolute time is UTC and labelled as such: the controller keeps
    /// no timezone of its own, and a wrong local time is worse than a right UTC.
    fn clock(&self) -> Option<String> {
        let stamp = chrono::DateTime::from_timestamp(self.read_at, 0)?;
        let mut line = format!("It is now {} UTC.", stamp.format("%Y-%m-%d %H:%M (%a)"));
        if let Some(started_at) = self.turn_started_at
            && self.turn_requests > 0
        {
            let elapsed = (self.read_at - started_at).max(0);
            line.push_str(&format!(
                " This turn: {} request{} over {}.",
                self.turn_requests,
                if self.turn_requests == 1 { "" } else { "s" },
                duration(elapsed)
            ));
            if let Some(quiet) = self.quiet_seconds
                && quiet >= QUIET_SECONDS
            {
                line.push_str(&format!(
                    " It sat quiet for {} before this turn.",
                    duration(quiet)
                ));
            }
        }
        Some(line)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamFailureKind {
    Timeout,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartialStage {
    None,
    Reasoning,
    Output,
}

impl PartialStage {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Output, _) | (_, Self::Output) => Self::Output,
            (Self::Reasoning, _) | (_, Self::Reasoning) => Self::Reasoning,
            (Self::None, Self::None) => Self::None,
        }
    }
}

/// Recent stream-stall or premature-close failures on the exact step this
/// request is retrying. Fed back in the tail (user role, after the warm prefix)
/// so a model that keeps stalling while buffering an oversized tool call or
/// single-turn output can split the work instead of repeating the same failure.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StreamRetry {
    attempts: i64,
    latest_kind: StreamFailureKind,
    latest_elapsed_seconds: Option<i64>,
    partial: PartialStage,
}

impl StreamRetry {
    fn notice(&self) -> String {
        let failure = match self.latest_kind {
            StreamFailureKind::Timeout => "timed out waiting for the next SSE frame",
            StreamFailureKind::Closed => {
                "ended early (upstream SSE stream closed before response.completed)"
            }
        };
        let after = self
            .latest_elapsed_seconds
            .map(|seconds| format!(" after {}", duration(seconds)))
            .unwrap_or_default();
        let stage = match self.partial {
            PartialStage::Reasoning => {
                " after partial reasoning had already arrived and the stream then went silent"
            }
            PartialStage::Output => " after partial output had already arrived",
            PartialStage::None => " before any output arrived",
        };
        let lead = if self.attempts == 1 {
            format!("The previous attempt for this step {failure}{after}{stage}.")
        } else {
            format!(
                "The last {} attempts for this step failed before completing; the latest {failure}{after}{stage}.",
                self.attempts
            )
        };
        format!(
            "[Runtime retry notice — not the user; the user has not replied]\n\
             {lead}\n\
             This can be a transient upstream stall, or an oversized single output / tool-call argument \
             (for example writing a large file in one bash call on a model that buffers tool-call JSON until complete, exceeding the stream idle window).\n\
             If you were about to emit a very large single reply or tool call, split it into smaller incremental steps \
             (such as writing a file in chunks or sections); otherwise retry normally."
        )
    }
}

fn classify_stream_failure(
    error: Option<&str>,
    snapshot: Option<&Value>,
) -> Option<StreamFailureKind> {
    if let Some(code) = snapshot
        .and_then(|value| value.get("error"))
        .and_then(|value| value.get("code"))
        .and_then(Value::as_str)
    {
        match code {
            "timeout" => return Some(StreamFailureKind::Timeout),
            "closed" => return Some(StreamFailureKind::Closed),
            _ => {}
        }
    }
    let error = error?;
    if error.contains("idle timeout waiting for SSE") {
        Some(StreamFailureKind::Timeout)
    } else if error.contains("stream closed before response.completed") {
        Some(StreamFailureKind::Closed)
    } else {
        None
    }
}

fn partial_stage_from_snapshot(snapshot: Option<&Value>) -> PartialStage {
    let Some(items) = snapshot
        .and_then(|value| value.get("output"))
        .and_then(Value::as_array)
    else {
        return PartialStage::None;
    };
    let mut stage = PartialStage::None;
    for entry in items {
        let item_type = entry
            .get("item")
            .and_then(|item| item.get("type"))
            .and_then(Value::as_str);
        stage = stage.merge(match item_type {
            Some("reasoning") => PartialStage::Reasoning,
            _ => PartialStage::Output,
        });
    }
    stage
}

/// Never fatal: a Thread whose retry history cannot be read loses the notice,
/// not its request.
fn stream_retry(connection: &Connection, thread_id: &str) -> Option<StreamRetry> {
    match read_stream_retry(connection, thread_id) {
        Ok(retry) => retry,
        Err(error) => {
            tracing::warn!(error = %error.message, "could not read a Thread's stream retry history");
            None
        }
    }
}

fn read_stream_retry(
    connection: &Connection,
    thread_id: &str,
) -> Result<Option<StreamRetry>, ApiError> {
    let progress = connection
        .query_row(
            "SELECT id, created_at FROM history_records
             WHERE thread_id=? AND kind IN ('input','response_output','tool_output','checkpoint')
             ORDER BY id DESC LIMIT 1",
            [thread_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let mut query = connection.prepare(
        "SELECT a.status, a.started_at, a.finished_at, a.idx_tail, a.error, r.snapshot
         FROM reasoning_audits a
         LEFT JOIN response_states r ON r.audit_id = a.id AND a.status = 'failed'
         WHERE a.thread_id=? AND a.request_kind='inference'
         ORDER BY a.id DESC
         LIMIT ?",
    )?;
    let rows = query
        .query_map(params![thread_id, STREAM_RETRY_SCAN_LIMIT], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut attempts = 0_i64;
    let mut latest_kind = None;
    let mut latest_elapsed_seconds = None;
    let mut partial = PartialStage::None;

    for (status, started_at, finished_at, idx_tail, error, snapshot_raw) in rows {
        if status == "completed" {
            break;
        }
        if let Some((progress_id, progress_created_at)) = progress {
            match idx_tail {
                Some(tail) if tail < progress_id => break,
                None if finished_at.unwrap_or(started_at) < progress_created_at => break,
                _ => {}
            }
        }
        if status != "failed" {
            continue;
        }
        let snapshot = snapshot_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        let Some(kind) = classify_stream_failure(error.as_deref(), snapshot.as_ref()) else {
            continue;
        };
        attempts += 1;
        if latest_kind.is_none() {
            latest_kind = Some(kind);
            latest_elapsed_seconds = finished_at.map(|finished| (finished - started_at).max(0));
        }
        partial = partial.merge(partial_stage_from_snapshot(snapshot.as_ref()));
    }

    let Some(latest_kind) = latest_kind else {
        return Ok(None);
    };
    // A single zero-output timeout or drop looks like a slow prefill or
    // transient upstream hiccup; let the first retry run clean without nudging
    // the model. Once partial output had already arrived or the same step
    // stalls repeatedly, feed the observed failure back in the tail.
    if attempts == 1 && partial == PartialStage::None {
        return Ok(None);
    }
    Ok(Some(StreamRetry {
        attempts,
        latest_kind,
        latest_elapsed_seconds,
        partial,
    }))
}

/// Freezes this request's tail and returns the record id. Called inside the
/// transaction that compiles the request, after the Manual copies, so the tail
/// is the last record of the range the model reads.
#[cfg(test)]
pub(super) fn append(
    connection: &Connection,
    thread_id: &str,
    nudge: Option<&str>,
) -> Result<Option<i64>, ApiError> {
    append_with_reflex(connection, thread_id, nudge, None)
}

pub(super) fn append_with_reflex(
    connection: &Connection,
    thread_id: &str,
    nudge: Option<&str>,
    reflex_hint: Option<&super::reflex::protocol::Hint>,
) -> Result<Option<i64>, ApiError> {
    let open_notes = notes::open_notes(connection, thread_id)?;
    let open_note_ids: Vec<String> = open_notes.iter().map(|(id, _)| id.clone()).collect();
    let show_full_notes = !open_notes.is_empty()
        && (nudge.is_some()
            || !notes_shown_unchanged_in_window(connection, thread_id, &open_note_ids)?);

    let mut text = String::new();
    if show_full_notes {
        text.push_str(&notes::format_injection_block(&open_notes));
        text.push_str("\n\n");
    }
    let mut reported = Value::Null;
    if let Some(spend) = spend(connection, thread_id) {
        text.push_str(&spend.line());
        if let Some(context) = spend.context() {
            text.push(' ');
            text.push_str(&context);
        }
        if let Some(clock) = spend.clock() {
            text.push(' ');
            text.push_str(&clock);
        }
        reported = json!({
            "requests": spend.requests,
            "input_tokens": spend.input_tokens,
            "output_tokens": spend.output_tokens,
            "cached_tokens": spend.cached_tokens,
            "cost_usd_nanos": spend.cost_usd_nanos,
            "cost_settled_requests": spend.settled,
            "context_tokens": spend.context_tokens,
            "context_budget_tokens": spend.budget,
            "last_request_seconds": spend.last_request_seconds,
            "turn_started_at": spend.turn_started_at,
            "turn_requests": spend.turn_requests,
            "quiet_seconds": spend.quiet_seconds,
            "read_at": spend.read_at,
        });
    }
    if !open_notes.is_empty() && !show_full_notes {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&format!("Open notes: {}.", open_notes.len()));
    }
    if let Some(retry) = stream_retry(connection, thread_id) {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&retry.notice());
    }
    if let Some(hint) = reflex_hint {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&reflex_runtime::format_hint_block(hint));
    }
    if let Some(nudge) = nudge {
        // The nudge closes the tail: the most recent instruction in the request
        // is "the Thread is not done", while the user's message stays the goal.
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(nudge);
    }
    if text.is_empty() {
        return Ok(None);
    }
    let role = TAIL_ROLE;
    let reflex_meta = reflex_hint.map(|hint| {
        json!({
            "hint_id": hint.hint_id,
            "reflex_id": hint.reflex_id,
            "based_on_seq": hint.based_on_seq,
        })
    });
    let payload = json!({
        "type": TYPE,
        "text": text,
        "spend": reported,
        "role": role,
        "notes_full": show_full_notes,
        "open_note_ids": open_note_ids,
        "reflex": reflex_meta,
    });
    // A tail that cannot be written must not cost the request: the model simply
    // reads a request without it, exactly as before this feature existed.
    match persist_history_record(
        connection,
        HistoryRecordInsert {
            thread_id,
            kind: "activity",
            payload: &payload,
            created_at: now(),
        },
    ) {
        Ok(id) => Ok(Some(id)),
        Err(error) => {
            if reflex_hint.is_some() {
                // When a Reflex hint is being delivered inside a SAVEPOINT, do not
                // swallow write failures or leave orphaned delivered feedback behind.
                return Err(error);
            }
            tracing::warn!(error = %error.message, "could not freeze a request tail");
            Ok(None)
        }
    }
}

/// Whether a tail record replays at all: a record that froze no text is
/// evidence only.
pub(super) fn replays(payload: &str) -> bool {
    serde_json::from_str::<Value>(payload)
        .ok()
        .and_then(|payload| {
            payload
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .is_some_and(|text| !text.is_empty())
}

/// A tail record replays as the message it froze, in the role it froze with it:
/// the folded card in the conversation is the same text the model reads, and a
/// record written before roles were frozen keeps the developer role it had.
pub(super) fn message(payload: &Value) -> Option<Value> {
    if payload.get("type").and_then(Value::as_str)? != TYPE {
        return None;
    }
    let content = payload.get("text").and_then(Value::as_str)?;
    if content.is_empty() {
        return None;
    }
    let role = payload
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or(LEGACY_TAIL_ROLE);
    Some(json!({ "role": role, "content": content }))
}
