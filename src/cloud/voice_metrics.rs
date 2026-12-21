//! In-process observability for Voice Desk and Thread Voice sessions:
//! structured `INFO` tracing events, bounded latency histograms, wake-word
//! cold/hot funnel counters, and a periodic JSON snapshot under `run/voice-metrics.json`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// Upper bounds (milliseconds) for conservative percentile estimation.
const LATENCY_BOUNDS_MS: [u64; 14] = [
    50,
    100,
    150,
    200,
    300,
    500,
    800,
    1_200,
    2_000,
    3_000,
    5_000,
    8_000,
    15_000,
    u64::MAX,
];

const MAX_ACTIVE_TURNS: usize = 256;
const MAX_TELEMETRY_BATCH: usize = 32;
const SNAPSHOT_FLUSH_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default)]
struct LatencyHistogram {
    count: u64,
    sum_ms: u64,
    max_ms: u64,
    buckets: [u64; 14],
}

impl LatencyHistogram {
    fn record(&mut self, ms: u64) {
        self.count = self.count.saturating_add(1);
        self.sum_ms = self.sum_ms.saturating_add(ms);
        if ms > self.max_ms {
            self.max_ms = ms;
        }
        let idx = LATENCY_BOUNDS_MS
            .iter()
            .position(|bound| ms <= *bound)
            .unwrap_or(LATENCY_BOUNDS_MS.len() - 1);
        self.buckets[idx] = self.buckets[idx].saturating_add(1);
    }

    fn percentile(&self, p: f64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let target = ((self.count as f64) * p).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (idx, count) in self.buckets.iter().enumerate() {
            seen = seen.saturating_add(*count);
            if seen >= target {
                let bound = LATENCY_BOUNDS_MS[idx];
                return if bound == u64::MAX {
                    self.max_ms
                } else {
                    bound.min(self.max_ms)
                };
            }
        }
        self.max_ms
    }

    fn summary(&self) -> LatencySummary {
        let avg_ms = if self.count == 0 {
            0
        } else {
            self.sum_ms / self.count
        };
        LatencySummary {
            count: self.count,
            avg_ms,
            p50_ms: self.percentile(0.50),
            p95_ms: self.percentile(0.95),
            p99_ms: self.percentile(0.99),
            max_ms: self.max_ms,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub(super) struct LatencySummary {
    pub(super) count: u64,
    pub(super) avg_ms: u64,
    pub(super) p50_ms: u64,
    pub(super) p95_ms: u64,
    pub(super) p99_ms: u64,
    pub(super) max_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct FillerDecisionSnapshot {
    pub(super) total: u64,
    pub(super) invoked: u64,
    pub(super) none_count: u64,
    pub(super) none_rate: f64,
    pub(super) timeout_count: u64,
    pub(super) timeout_rate: f64,
    pub(super) by_surface: BTreeMap<String, u64>,
    pub(super) by_branch: BTreeMap<String, u64>,
    pub(super) by_outcome: BTreeMap<String, u64>,
    pub(super) by_bucket: BTreeMap<String, u64>,
    pub(super) latency_ms: LatencySummary,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct FillerPlaybackSnapshot {
    pub(super) total: u64,
    pub(super) triggered: u64,
    pub(super) played: u64,
    pub(super) preempted: u64,
    pub(super) dropped: u64,
    pub(super) played_rate: f64,
    pub(super) preempted_rate: f64,
    pub(super) dropped_rate: f64,
    pub(super) by_surface: BTreeMap<String, u64>,
    pub(super) by_outcome: BTreeMap<String, u64>,
    pub(super) by_bucket: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct VoiceLatencySnapshot {
    pub(super) stt_total: u64,
    pub(super) stt_by_outcome: BTreeMap<String, u64>,
    pub(super) stt_ms: LatencySummary,
    pub(super) ttft_ms: LatencySummary,
    pub(super) ttfs_ms: LatencySummary,
    pub(super) e2e_ttft_ms: LatencySummary,
    pub(super) e2e_ttfs_ms: LatencySummary,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct WakeMetricsSnapshot {
    pub(super) funnel: BTreeMap<String, u64>,
    pub(super) suspected_false_wake: u64,
    pub(super) suspected_missed_wake: u64,
    pub(super) matched_by_word: BTreeMap<String, u64>,
    pub(super) hot_window_events: BTreeMap<String, u64>,
    pub(super) chime_played: u64,
    pub(super) chime_suppressed_muted: u64,
    pub(super) chime_failed: u64,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct VoiceMetricsSnapshot {
    pub(super) started_at: i64,
    pub(super) updated_at: i64,
    pub(super) filler_decision: FillerDecisionSnapshot,
    pub(super) filler_playback: FillerPlaybackSnapshot,
    pub(super) latency: VoiceLatencySnapshot,
    pub(super) wake: WakeMetricsSnapshot,
}

#[derive(Clone, Debug)]
struct TurnTiming {
    surface: &'static str,
    utterance_started_at: Instant,
    enqueued_at: Instant,
    stt_ms: Option<u64>,
    filler_bucket: &'static str,
    first_token_recorded: bool,
    first_sentence_recorded: bool,
}

#[derive(Default)]
struct MetricsInner {
    started_at: i64,
    updated_at: i64,
    decision_total: u64,
    decision_invoked: u64,
    decision_by_surface: BTreeMap<String, u64>,
    decision_by_branch: BTreeMap<String, u64>,
    decision_by_outcome: BTreeMap<String, u64>,
    decision_by_bucket: BTreeMap<String, u64>,
    decision_latency: LatencyHistogram,

    playback_total: u64,
    playback_by_surface: BTreeMap<String, u64>,
    playback_by_outcome: BTreeMap<String, u64>,
    playback_by_bucket: BTreeMap<String, u64>,

    stt_total: u64,
    stt_by_outcome: BTreeMap<String, u64>,
    stt_latency: LatencyHistogram,
    ttft_latency: LatencyHistogram,
    ttfs_latency: LatencyHistogram,
    e2e_ttft_latency: LatencyHistogram,
    e2e_ttfs_latency: LatencyHistogram,

    wake_funnel: BTreeMap<String, u64>,
    suspected_false_wake: u64,
    suspected_missed_wake: u64,
    matched_by_word: BTreeMap<String, u64>,
    hot_window_events: BTreeMap<String, u64>,
    chime_played: u64,
    chime_suppressed_muted: u64,
    chime_failed: u64,

    active_turns: HashMap<(String, String, i64), TurnTiming>,
}

pub(super) struct VoiceMetrics {
    inner: Mutex<MetricsInner>,
    revision: AtomicU64,
}

#[derive(Clone, Debug)]
pub(super) struct FillerDecisionRecord<'a> {
    pub(super) surface: &'static str,
    pub(super) branch: &'static str,
    pub(super) outcome: &'static str,
    pub(super) bucket: &'static str,
    pub(super) model: &'a str,
    pub(super) raw_choice: Option<&'a str>,
    pub(super) confidence: Option<f64>,
    pub(super) http_status: Option<u16>,
    pub(super) latency_ms: Option<u64>,
    pub(super) invoked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WakeMatchDetail {
    pub(super) matched: bool,
    pub(super) matched_word: Option<String>,
    pub(super) transcript_chars: usize,
    pub(super) remaining_chars: usize,
    pub(super) near_miss: bool,
}

fn bump(map: &mut BTreeMap<String, u64>, key: &str) {
    let entry = map.entry(key.to_owned()).or_insert(0);
    *entry = entry.saturating_add(1);
}

fn ratio(num: u64, den: u64) -> f64 {
    if den == 0 {
        0.0
    } else {
        ((num as f64) / (den as f64) * 10_000.0).round() / 10_000.0
    }
}

impl VoiceMetrics {
    pub(super) fn new() -> Self {
        let ts = now();
        Self {
            inner: Mutex::new(MetricsInner {
                started_at: ts,
                updated_at: ts,
                ..MetricsInner::default()
            }),
            revision: AtomicU64::new(1),
        }
    }

    fn touch(&self, inner: &mut MetricsInner) {
        inner.updated_at = now();
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_filler_decision(&self, rec: FillerDecisionRecord<'_>) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.decision_total = inner.decision_total.saturating_add(1);
            if rec.invoked {
                inner.decision_invoked = inner.decision_invoked.saturating_add(1);
            }
            bump(&mut inner.decision_by_surface, rec.surface);
            bump(&mut inner.decision_by_branch, rec.branch);
            bump(&mut inner.decision_by_outcome, rec.outcome);
            bump(&mut inner.decision_by_bucket, rec.bucket);
            if let Some(ms) = rec.latency_ms {
                inner.decision_latency.record(ms);
            }
            self.touch(&mut inner);
        }
        tracing::info!(
            event = "voice.filler.decision",
            surface = rec.surface,
            branch = rec.branch,
            outcome = rec.outcome,
            bucket = rec.bucket,
            model = rec.model,
            raw_choice = rec.raw_choice.unwrap_or(""),
            confidence = rec.confidence.unwrap_or(-1.0),
            http_status = rec.http_status.unwrap_or(0),
            latency_ms = rec.latency_ms.unwrap_or(0),
            "voice filler decision"
        );
    }

    pub(super) fn record_filler_playback(
        &self,
        surface: &str,
        outcome: &str,
        bucket: &str,
        turn_id: Option<&str>,
        delay_ms: Option<u64>,
    ) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.playback_total = inner.playback_total.saturating_add(1);
            bump(&mut inner.playback_by_surface, surface);
            bump(&mut inner.playback_by_outcome, outcome);
            bump(&mut inner.playback_by_bucket, bucket);
            self.touch(&mut inner);
        }
        tracing::info!(
            event = "voice.filler.playback",
            surface,
            outcome,
            bucket,
            turn_id = turn_id.unwrap_or(""),
            delay_ms = delay_ms.unwrap_or(0),
            "voice filler playback"
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_stt(
        &self,
        surface: &'static str,
        outcome: &'static str,
        window_state: &'static str,
        model: &str,
        audio_bytes: usize,
        stt_ms: u64,
        transcript_chars: usize,
    ) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.stt_total = inner.stt_total.saturating_add(1);
            bump(&mut inner.stt_by_outcome, outcome);
            inner.stt_latency.record(stt_ms);
            if window_state == "cold" {
                match outcome {
                    "ok" => bump(&mut inner.wake_funnel, "cold_stt_ok"),
                    "no_speech" => bump(&mut inner.wake_funnel, "cold_stt_no_speech"),
                    _ => {}
                }
            }
            self.touch(&mut inner);
        }
        tracing::info!(
            event = "voice.stt",
            surface,
            outcome,
            window_state,
            model,
            audio_bytes,
            stt_ms,
            transcript_chars,
            "voice speech-to-text"
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_turn_enqueued(
        &self,
        user_id: &str,
        thread_id: &str,
        record_idx: i64,
        surface: &'static str,
        utterance_started_at: Instant,
        enqueued_at: Instant,
        stt_ms: Option<u64>,
        filler_bucket: &'static str,
    ) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.active_turns.len() >= MAX_ACTIVE_TURNS {
            let cutoff = Duration::from_secs(600);
            inner
                .active_turns
                .retain(|_, timing| timing.enqueued_at.elapsed() < cutoff);
        }
        inner.active_turns.insert(
            (user_id.to_owned(), thread_id.to_owned(), record_idx),
            TurnTiming {
                surface,
                utterance_started_at,
                enqueued_at,
                stt_ms,
                filler_bucket,
                first_token_recorded: false,
                first_sentence_recorded: false,
            },
        );
    }

    pub(super) fn record_turn_first_token(&self, user_id: &str, thread_id: &str, record_idx: i64) {
        let snapshot = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let key = (user_id.to_owned(), thread_id.to_owned(), record_idx);
            let Some(timing) = inner.active_turns.get_mut(&key) else {
                return;
            };
            if timing.first_token_recorded {
                return;
            }
            timing.first_token_recorded = true;
            let ttft_ms = timing.enqueued_at.elapsed().as_millis() as u64;
            let e2e_ms = timing.utterance_started_at.elapsed().as_millis() as u64;
            let surface = timing.surface;
            let stt_ms = timing.stt_ms;
            let filler_bucket = timing.filler_bucket;
            inner.ttft_latency.record(ttft_ms);
            inner.e2e_ttft_latency.record(e2e_ms);
            self.touch(&mut inner);
            (surface, ttft_ms, e2e_ms, stt_ms, filler_bucket)
        };
        tracing::info!(
            event = "voice.turn.latency",
            stage = "first_token",
            surface = snapshot.0,
            thread_id,
            turn_id = record_idx,
            ttft_ms = snapshot.1,
            e2e_ms = snapshot.2,
            stt_ms = snapshot.3.unwrap_or(0),
            filler_bucket = snapshot.4,
            "voice first token latency"
        );
    }

    pub(super) fn record_turn_first_sentence(
        &self,
        user_id: &str,
        thread_id: &str,
        record_idx: i64,
    ) {
        let snapshot = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let key = (user_id.to_owned(), thread_id.to_owned(), record_idx);
            let Some(timing) = inner.active_turns.remove(&key) else {
                return;
            };
            if timing.first_sentence_recorded {
                return;
            }
            let ttfs_ms = timing.enqueued_at.elapsed().as_millis() as u64;
            let e2e_ms = timing.utterance_started_at.elapsed().as_millis() as u64;
            inner.ttfs_latency.record(ttfs_ms);
            inner.e2e_ttfs_latency.record(e2e_ms);
            self.touch(&mut inner);
            (
                timing.surface,
                ttfs_ms,
                e2e_ms,
                timing.stt_ms,
                timing.filler_bucket,
            )
        };
        tracing::info!(
            event = "voice.turn.latency",
            stage = "first_sentence",
            surface = snapshot.0,
            thread_id,
            turn_id = record_idx,
            ttfs_ms = snapshot.1,
            e2e_ms = snapshot.2,
            stt_ms = snapshot.3.unwrap_or(0),
            filler_bucket = snapshot.4,
            "voice first sentence latency"
        );
    }

    pub(super) fn record_wake_stage(
        &self,
        presence_mode: &str,
        window_state: &str,
        stage: &str,
        detail: Option<&WakeMatchDetail>,
        voiced_ms: Option<u64>,
        audio_bytes: Option<u64>,
    ) {
        let mut suspected_false_wake = false;
        let mut near_miss = false;
        let mut matched_word = "";
        let mut transcript_chars = 0usize;
        let mut remaining_chars = 0usize;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            bump(&mut inner.wake_funnel, stage);
            if let Some(d) = detail {
                transcript_chars = d.transcript_chars;
                remaining_chars = d.remaining_chars;
                near_miss = d.near_miss;
                if let Some(word) = d.matched_word.as_deref() {
                    matched_word = word;
                    bump(&mut inner.matched_by_word, word);
                }
                if stage == "cold_wake_matched" && d.remaining_chars <= 1 {
                    suspected_false_wake = true;
                    inner.suspected_false_wake = inner.suspected_false_wake.saturating_add(1);
                }
                if stage == "cold_wake_missing" && d.near_miss {
                    bump(&mut inner.wake_funnel, "cold_wake_near_miss");
                    inner.suspected_missed_wake = inner.suspected_missed_wake.saturating_add(1);
                }
            } else if stage == "wake_false_positive_cancel" {
                suspected_false_wake = true;
                inner.suspected_false_wake = inner.suspected_false_wake.saturating_add(1);
            }
            self.touch(&mut inner);
        }
        tracing::info!(
            event = "voice.wake",
            presence_mode,
            window_state,
            stage,
            matched_word,
            near_miss,
            suspected_false_wake,
            transcript_chars,
            remaining_chars,
            voiced_ms = voiced_ms.unwrap_or(0),
            audio_bytes = audio_bytes.unwrap_or(0),
            "voice wake funnel"
        );
    }

    pub(super) fn record_hot_window_event(
        &self,
        action: &str,
        chime_status: Option<&str>,
        remaining_ms: Option<u64>,
    ) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            bump(&mut inner.hot_window_events, action);
            match chime_status {
                Some("played") => inner.chime_played = inner.chime_played.saturating_add(1),
                Some("muted") => {
                    inner.chime_suppressed_muted = inner.chime_suppressed_muted.saturating_add(1)
                }
                Some("failed") => inner.chime_failed = inner.chime_failed.saturating_add(1),
                _ => {}
            }
            self.touch(&mut inner);
        }
        tracing::info!(
            event = "voice.hot_window",
            action,
            chime_status = chime_status.unwrap_or("none"),
            remaining_ms = remaining_ms.unwrap_or(0),
            "voice hot window transition"
        );
    }

    pub(super) fn snapshot(&self) -> VoiceMetricsSnapshot {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let none_count = inner.decision_by_bucket.get("none").copied().unwrap_or(0);
        let timeout_count = inner
            .decision_by_outcome
            .get("grace_timeout")
            .copied()
            .unwrap_or(0)
            .saturating_add(
                inner
                    .decision_by_outcome
                    .get("request_timeout")
                    .copied()
                    .unwrap_or(0),
            );

        let decision_none_playback = inner
            .playback_by_outcome
            .get("decision_none")
            .copied()
            .unwrap_or(0);
        let triggered = inner.playback_total.saturating_sub(decision_none_playback);
        let played = inner
            .playback_by_outcome
            .get("played")
            .copied()
            .unwrap_or(0)
            .saturating_add(
                inner
                    .playback_by_outcome
                    .get("session_sent_sse")
                    .copied()
                    .unwrap_or(0),
            );
        let preempted = inner
            .playback_by_outcome
            .get("preempted_by_reply")
            .copied()
            .unwrap_or(0);
        let dropped = triggered.saturating_sub(played).saturating_sub(preempted);

        VoiceMetricsSnapshot {
            started_at: inner.started_at,
            updated_at: inner.updated_at,
            filler_decision: FillerDecisionSnapshot {
                total: inner.decision_total,
                invoked: inner.decision_invoked,
                none_count,
                none_rate: ratio(none_count, inner.decision_total),
                timeout_count,
                timeout_rate: ratio(timeout_count, inner.decision_invoked),
                by_surface: inner.decision_by_surface.clone(),
                by_branch: inner.decision_by_branch.clone(),
                by_outcome: inner.decision_by_outcome.clone(),
                by_bucket: inner.decision_by_bucket.clone(),
                latency_ms: inner.decision_latency.summary(),
            },
            filler_playback: FillerPlaybackSnapshot {
                total: inner.playback_total,
                triggered,
                played,
                preempted,
                dropped,
                played_rate: ratio(played, triggered),
                preempted_rate: ratio(preempted, triggered),
                dropped_rate: ratio(dropped, triggered),
                by_surface: inner.playback_by_surface.clone(),
                by_outcome: inner.playback_by_outcome.clone(),
                by_bucket: inner.playback_by_bucket.clone(),
            },
            latency: VoiceLatencySnapshot {
                stt_total: inner.stt_total,
                stt_by_outcome: inner.stt_by_outcome.clone(),
                stt_ms: inner.stt_latency.summary(),
                ttft_ms: inner.ttft_latency.summary(),
                ttfs_ms: inner.ttfs_latency.summary(),
                e2e_ttft_ms: inner.e2e_ttft_latency.summary(),
                e2e_ttfs_ms: inner.e2e_ttfs_latency.summary(),
            },
            wake: WakeMetricsSnapshot {
                funnel: inner.wake_funnel.clone(),
                suspected_false_wake: inner.suspected_false_wake,
                suspected_missed_wake: inner.suspected_missed_wake,
                matched_by_word: inner.matched_by_word.clone(),
                hot_window_events: inner.hot_window_events.clone(),
                chime_played: inner.chime_played,
                chime_suppressed_muted: inner.chime_suppressed_muted,
                chime_failed: inner.chime_failed,
            },
        }
    }

    pub(super) fn persist_snapshot_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(&self.snapshot())
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(tmp, path)
    }

    pub(super) async fn persist_periodically(hub: Arc<voice::DeskHub>, run_dir: PathBuf) {
        let target = run_dir.join("voice-metrics.json");
        let mut last_rev = 0u64;
        loop {
            let rev = hub.metrics.revision.load(Ordering::Relaxed);
            if rev != last_rev {
                if let Err(error) = hub.metrics.persist_snapshot_to(&target) {
                    tracing::warn!(%error, "could not persist voice metrics snapshot");
                } else {
                    last_rev = rev;
                }
            }
            tokio::time::sleep(SNAPSHOT_FLUSH_INTERVAL).await;
        }
    }
}

fn normalize_for_wake_distance(text: &str) -> Vec<char> {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn levenshtein_leq_one(a: &[char], b: &[char]) -> bool {
    let len_a = a.len();
    let len_b = b.len();
    if len_a.abs_diff(len_b) > 1 {
        return false;
    }
    let mut i = 0;
    let mut j = 0;
    let mut edits = 0;
    while i < len_a && j < len_b {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if len_a > len_b {
                i += 1;
            } else if len_b > len_a {
                j += 1;
            } else {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (len_a - i) + (len_b - j) <= 1
}

/// Evaluates wake-word matching, post-wake remaining content length (to flag
/// suspected false wakes), and edit-distance-1 near-misses (to flag suspected
/// missed wakes caused by ASR typos like 「赛比昂」 for 「赛比翁」).
pub(super) fn evaluate_wake_match(transcript: &str, wake_words: &[String]) -> WakeMatchDetail {
    let lower = transcript.to_lowercase();
    let transcript_chars = normalize_for_wake_distance(transcript).len();
    for raw_word in wake_words {
        let trimmed = raw_word.trim();
        if trimmed.is_empty() {
            continue;
        }
        let needle = trimmed.to_lowercase();
        if let Some(pos) = lower.find(&needle) {
            let mut rest = String::with_capacity(lower.len());
            rest.push_str(&lower[..pos]);
            rest.push_str(&lower[pos + needle.len()..]);
            let remaining_chars = normalize_for_wake_distance(&rest).len();
            return WakeMatchDetail {
                matched: true,
                matched_word: Some(trimmed.to_owned()),
                transcript_chars,
                remaining_chars,
                near_miss: false,
            };
        }
    }

    let hay = normalize_for_wake_distance(transcript);
    let mut near_miss = false;
    'outer: for raw_word in wake_words {
        let target = normalize_for_wake_distance(raw_word);
        if target.len() < 2 {
            continue;
        }
        let min_w = target.len().saturating_sub(1).max(2);
        let max_w = target.len().saturating_add(1);
        for w in min_w..=max_w {
            if w > hay.len() {
                continue;
            }
            for start in 0..=hay.len() - w {
                if levenshtein_leq_one(&hay[start..start + w], &target) {
                    near_miss = true;
                    break 'outer;
                }
            }
        }
    }

    WakeMatchDetail {
        matched: false,
        matched_word: None,
        transcript_chars,
        remaining_chars: transcript_chars,
        near_miss,
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TelemetryEventInput {
    pub(super) kind: String,
    #[serde(default)]
    pub(super) outcome: Option<String>,
    #[serde(default)]
    pub(super) bucket: Option<String>,
    #[serde(default)]
    pub(super) turn_id: Option<String>,
    #[serde(default)]
    pub(super) delay_ms: Option<u64>,
    #[serde(default)]
    pub(super) presence_mode: Option<String>,
    #[serde(default)]
    pub(super) window_state: Option<String>,
    #[serde(default)]
    pub(super) stage: Option<String>,
    #[serde(default)]
    pub(super) voiced_ms: Option<u64>,
    #[serde(default)]
    pub(super) audio_bytes: Option<u64>,
    #[serde(default)]
    pub(super) action: Option<String>,
    #[serde(default)]
    pub(super) chime_status: Option<String>,
    #[serde(default)]
    pub(super) remaining_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TelemetryBatchInput {
    pub(super) events: Vec<TelemetryEventInput>,
}

fn clean_enum_label(
    raw: Option<&str>,
    allowed: &[&'static str],
    fallback: &'static str,
) -> &'static str {
    let Some(value) = raw else {
        return fallback;
    };
    allowed
        .iter()
        .copied()
        .find(|candidate| *candidate == value)
        .unwrap_or(fallback)
}

pub(super) async fn read_metrics(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<VoiceMetricsSnapshot>, ApiError> {
    if !is_admin(&state, &identity.user.id, false).await? {
        return Err(ApiError::forbidden("administrator access is required"));
    }
    Ok(Json(state.voice.metrics.snapshot()))
}

pub(super) async fn ingest_telemetry(
    State(state): State<AppState>,
    axum::Extension(_identity): axum::Extension<Caller>,
    Json(input): Json<TelemetryBatchInput>,
) -> Result<Json<Value>, ApiError> {
    if input.events.len() > MAX_TELEMETRY_BATCH {
        return Err(ApiError::bad_request(
            "too many telemetry events in one batch",
        ));
    }
    for item in &input.events {
        match item.kind.as_str() {
            "filler_playback" => {
                let outcome = clean_enum_label(
                    item.outcome.as_deref(),
                    &[
                        "played",
                        "preempted_by_reply",
                        "interrupted_by_user",
                        "dropped_cache_miss",
                        "dropped_disabled",
                        "dropped_muted",
                        "dropped_cooldown",
                        "dropped_user_speaking",
                        "dropped_already_speaking",
                        "dropped_autoplay_blocked",
                        "decision_none",
                    ],
                    "dropped_disabled",
                );
                let bucket = clean_enum_label(
                    item.bucket.as_deref(),
                    &[
                        "none",
                        "ack_neutral",
                        "check_lookup",
                        "think_analyze",
                        "execute_action",
                        "working",
                        "briefing",
                        "alert",
                    ],
                    "none",
                );
                let turn_id = item
                    .turn_id
                    .as_deref()
                    .map(|s| truncate_chars(s.trim(), 64));
                state.voice.metrics.record_filler_playback(
                    "desk",
                    outcome,
                    bucket,
                    turn_id.as_deref(),
                    item.delay_ms,
                );
            }
            "wake_funnel" => {
                let presence =
                    clean_enum_label(item.presence_mode.as_deref(), &["solo", "shared"], "solo");
                let window_state = clean_enum_label(
                    item.window_state.as_deref(),
                    &["cold", "hot", "solo"],
                    "solo",
                );
                let stage = clean_enum_label(
                    item.stage.as_deref(),
                    &[
                        "cold_speech_start",
                        "cold_speech_abort",
                        "cold_segment_emitted",
                        "hot_speech_start",
                        "hot_speech_abort",
                        "hot_segment_emitted",
                        "solo_speech_start",
                        "solo_speech_abort",
                        "solo_segment_emitted",
                        "queue_dropped",
                        "wake_false_positive_cancel",
                    ],
                    "cold_speech_start",
                );
                state.voice.metrics.record_wake_stage(
                    presence,
                    window_state,
                    stage,
                    None,
                    item.voiced_ms,
                    item.audio_bytes,
                );
            }
            "hot_window" => {
                let action = clean_enum_label(
                    item.action.as_deref(),
                    &[
                        "opened",
                        "extended",
                        "expired",
                        "cleared_refresh",
                        "cleared_mode_switch",
                        "cleared_hangup",
                    ],
                    "opened",
                );
                let chime_status = item.chime_status.as_deref().map(|s| {
                    clean_enum_label(Some(s), &["played", "muted", "failed", "none"], "none")
                });
                state.voice.metrics.record_hot_window_event(
                    action,
                    chime_status,
                    item.remaining_ms,
                );
            }
            _ => {
                return Err(ApiError::bad_request(format!(
                    "unsupported voice telemetry kind: {}",
                    truncate_chars(&item.kind, 40)
                )));
            }
        }
    }
    Ok(Json(json!({ "ok": true, "accepted": input.events.len() })))
}
