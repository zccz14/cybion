//! Per-user persistent incremental scan cache and watermarks for Reflex.
//!
//! Persists user-level `MAX(history_records.id)` watermarks in
//! `reflex_trainer_state` and per-thread materialized audit/mining summaries
//! in `reflex_thread_scans` inside `<user_id>.sqlite3` — enabling O(1)
//! single-thread point upserts instead of full-file JSON rewrites.
//!
//! Settled historical threads are scanned at most once per `(pack_hash,
//! max_record_id)` and reused across both background trainer patrols and
//! `/api/reflex/audit` requests.

use super::reflex::audit::AuditConfig;
use super::reflex::mine::{MineConfig, MineReport, PainPointCluster, mine_tapes};
use super::reflex::pack::CompiledPack;
use super::reflex::protocol::Event;
use super::reflex_audit_rollup::{ThreadAuditSummary, evaluate_thread_audit_summary};
use super::reflex_runtime::{
    AUDIT_MAX_THREADS, AUDIT_RECENT_EVENTS_LIMIT, RecentReflexEvent, build_audit_tape,
    thread_has_reflex_feedback,
};
use super::reflex_store::{ensure_user_reflex_initialized, run_in_tx};
use super::*;
use std::collections::{BTreeMap, HashSet};

pub(super) const SCAN_CACHE_VERSION: u32 = 1;
pub(super) const CACHE_RETENTION_SECS: i64 = 35 * 86_400;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CachedThreadPainPoint {
    pub(super) cluster_id: String,
    pub(super) tool: String,
    pub(super) exit_code: i32,
    pub(super) error_sig: String,
    pub(super) normalized_error: String,
    pub(super) occurrences: usize,
    pub(super) repeat_occurrences: usize,
    pub(super) uncovered_repeats: usize,
    pub(super) sample_args: Vec<String>,
    pub(super) sample_stderr: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(super) struct ThreadMineSummary {
    pub(super) analyzed: bool,
    pub(super) total_errors: usize,
    pub(super) uncovered_repeat_events: usize,
    pub(super) clusters: Vec<CachedThreadPainPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ThreadScanEntry {
    pub(super) thread_id: String,
    pub(super) title: String,
    pub(super) updated_at: i64,
    #[serde(default)]
    pub(super) audit_scanned_record_id: Option<i64>,
    #[serde(default)]
    pub(super) mine_scanned_record_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) audit: Option<ThreadAuditSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mine: Option<ThreadMineSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(super) struct UserReflexScanCache {
    pub(super) version: u32,
    pub(super) pack_hash: String,
    #[serde(default)]
    pub(super) last_trainer_history_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) next_cooldown_due_at: Option<i64>,
    #[serde(default)]
    pub(super) threads: BTreeMap<String, ThreadScanEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ScanSyncStats {
    pub(super) short_circuited: bool,
    pub(super) audit_threads_scanned: usize,
    pub(super) mine_threads_scanned: usize,
    pub(super) dirty: bool,
    pub(super) pack_reset: bool,
    pub(super) dirty_thread_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct WindowThreadWatermark {
    pub(super) thread_id: String,
    pub(super) title: String,
    pub(super) updated_at: i64,
    pub(super) max_record_id: i64,
}

impl UserReflexScanCache {
    pub(super) fn reset_if_pack_mismatch(&mut self, pack_hash: &str) -> bool {
        if self.version == SCAN_CACHE_VERSION && self.pack_hash == pack_hash {
            return false;
        }
        self.version = SCAN_CACHE_VERSION;
        self.pack_hash = pack_hash.to_owned();
        self.last_trainer_history_id = None;
        self.next_cooldown_due_at = None;
        self.threads.clear();
        true
    }

    pub(super) fn can_short_circuit_trainer(
        &self,
        pack_hash: &str,
        max_history_id: i64,
        now_ts: i64,
    ) -> bool {
        self.version == SCAN_CACHE_VERSION
            && self.pack_hash == pack_hash
            && self.last_trainer_history_id == Some(max_history_id)
            && self.next_cooldown_due_at.is_none_or(|due| now_ts < due)
    }

    pub(super) fn prune_older_than(&mut self, now_ts: i64) -> bool {
        let cutoff = now_ts.saturating_sub(CACHE_RETENTION_SECS);
        let before = self.threads.len();
        self.threads.retain(|_, entry| entry.updated_at >= cutoff);
        self.threads.len() != before
    }

    pub(super) fn collect_recent_events(&self, thread_ids: &[String]) -> Vec<RecentReflexEvent> {
        let mut recent = Vec::new();
        for tid in thread_ids {
            if let Some(entry) = self.threads.get(tid)
                && let Some(audit) = entry.audit.as_ref()
            {
                recent.extend(audit.recent_events.iter().cloned());
            }
        }
        recent.sort_by_key(|a| std::cmp::Reverse((a.created_at, a.record_id)));
        recent.truncate(AUDIT_RECENT_EVENTS_LIMIT);
        recent
    }

    pub(super) fn audit_summaries_for<'a>(
        &'a self,
        thread_ids: &'a [String],
    ) -> Vec<(&'a str, &'a ThreadAuditSummary)> {
        let mut out = Vec::with_capacity(thread_ids.len());
        for tid in thread_ids {
            if let Some(entry) = self.threads.get(tid)
                && let Some(audit) = entry.audit.as_ref()
            {
                out.push((tid.as_str(), audit));
            }
        }
        out
    }

    pub(super) fn mine_summaries_for<'a>(
        &'a self,
        thread_ids: &'a [String],
    ) -> Vec<(&'a str, &'a ThreadMineSummary)> {
        let mut out = Vec::with_capacity(thread_ids.len());
        for tid in thread_ids {
            if let Some(entry) = self.threads.get(tid)
                && let Some(mine) = entry.mine.as_ref()
            {
                out.push((tid.as_str(), mine));
            }
        }
        out
    }
}

/// O(1) single-thread point upsert into `reflex_thread_scans`.
pub(super) fn upsert_thread_scan_in_tx(
    tx: &Connection,
    pack_hash: &str,
    entry: &ThreadScanEntry,
) -> Result<(), ApiError> {
    let audit_summary_json = entry
        .audit
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let mine_summary_json = entry
        .mine
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    tx.execute(
        "INSERT INTO reflex_thread_scans (
           thread_id, title, updated_at, pack_hash,
           audit_scanned_record_id, mine_scanned_record_id,
           audit_summary_json, mine_summary_json
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(thread_id) DO UPDATE SET
           title = excluded.title,
           updated_at = excluded.updated_at,
           pack_hash = excluded.pack_hash,
           audit_scanned_record_id = excluded.audit_scanned_record_id,
           mine_scanned_record_id = excluded.mine_scanned_record_id,
           audit_summary_json = excluded.audit_summary_json,
           mine_summary_json = excluded.mine_summary_json",
        params![
            entry.thread_id,
            entry.title,
            entry.updated_at,
            pack_hash,
            entry.audit_scanned_record_id,
            entry.mine_scanned_record_id,
            audit_summary_json,
            mine_summary_json,
        ],
    )?;
    Ok(())
}

pub(super) fn load_user_scan_cache_from_db(
    connection: &Connection,
    data_dir: &Path,
    user_id: &str,
    default_shadow_rate: f64,
) -> Result<UserReflexScanCache, ApiError> {
    ensure_user_reflex_initialized(connection, data_dir, user_id, default_shadow_rate)?;

    let (pack_hash, last_trainer_history_id, next_cooldown_due_at): (
        String,
        Option<i64>,
        Option<i64>,
    ) = connection
        .query_row(
            "SELECT pack_hash, last_trainer_history_id, next_cooldown_due_at
             FROM reflex_trainer_state
             WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .unwrap_or_else(|| (String::new(), None, None));

    let mut threads = BTreeMap::new();
    if !pack_hash.is_empty() {
        let mut stmt = connection.prepare(
            "SELECT thread_id, title, updated_at, audit_scanned_record_id,
                    mine_scanned_record_id, audit_summary_json, mine_summary_json
             FROM reflex_thread_scans
             WHERE pack_hash = ?1",
        )?;
        let rows = stmt.query_map([&pack_hash], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        for row in rows {
            let (
                thread_id,
                title,
                updated_at,
                audit_scanned_record_id,
                mine_scanned_record_id,
                audit_json,
                mine_json,
            ) = row?;
            let audit = audit_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<ThreadAuditSummary>(raw).ok());
            let mine = mine_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<ThreadMineSummary>(raw).ok());
            threads.insert(
                thread_id.clone(),
                ThreadScanEntry {
                    thread_id,
                    title,
                    updated_at,
                    audit_scanned_record_id,
                    mine_scanned_record_id,
                    audit,
                    mine,
                },
            );
        }
    }

    Ok(UserReflexScanCache {
        version: SCAN_CACHE_VERSION,
        pack_hash,
        last_trainer_history_id,
        next_cooldown_due_at,
        threads,
    })
}

/// Persists only the changed thread scan rows (O(dirty threads)) plus optional
/// pack-hash reset, trainer watermarks, and retention pruning inside one
/// transaction.
pub(super) fn save_scan_cache_delta_to_db(
    connection: &Connection,
    pack_hash: &str,
    pack_reset: bool,
    dirty_entries: &[&ThreadScanEntry],
    trainer_watermarks: Option<(Option<i64>, Option<i64>)>,
    prune_before_ts: Option<i64>,
) -> Result<(), ApiError> {
    run_in_tx(connection, |tx| {
        if pack_reset {
            tx.execute(
                "DELETE FROM reflex_thread_scans WHERE pack_hash != ?1",
                [pack_hash],
            )?;
            tx.execute(
                "INSERT INTO reflex_trainer_state (id, pack_hash, last_trainer_history_id, next_cooldown_due_at)
                 VALUES (1, ?1, NULL, NULL)
                 ON CONFLICT(id) DO UPDATE SET
                   pack_hash = excluded.pack_hash,
                   last_trainer_history_id = NULL,
                   next_cooldown_due_at = NULL",
                [pack_hash],
            )?;
        }
        for entry in dirty_entries {
            upsert_thread_scan_in_tx(tx, pack_hash, entry)?;
        }
        if let Some((last_trainer_history_id, next_cooldown_due_at)) = trainer_watermarks {
            tx.execute(
                "INSERT INTO reflex_trainer_state (id, pack_hash, last_trainer_history_id, next_cooldown_due_at)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET
                   pack_hash = excluded.pack_hash,
                   last_trainer_history_id = excluded.last_trainer_history_id,
                   next_cooldown_due_at = excluded.next_cooldown_due_at",
                params![pack_hash, last_trainer_history_id, next_cooldown_due_at],
            )?;
        }
        if let Some(cutoff) = prune_before_ts {
            tx.execute(
                "DELETE FROM reflex_thread_scans WHERE updated_at < ?1 OR pack_hash != ?2",
                params![cutoff, pack_hash],
            )?;
        }
        Ok(())
    })
}

/// O(1) rightmost B-tree lookup on `history_records(id)`.
pub(super) fn query_max_history_record_id(connection: &Connection) -> Result<i64, ApiError> {
    Ok(connection.query_row(
        "SELECT COALESCE(MAX(id), 0) FROM history_records",
        [],
        |row| row.get(0),
    )?)
}

/// Lightweight O(1) freshness fingerprint for `/api/reflex/audit` response caching
/// (covers history records, reasoning audits, worker calls, and running thread count).
pub(super) fn query_audit_freshness_key(
    connection: &Connection,
) -> Result<(i64, i64, i64, i64), ApiError> {
    Ok(connection.query_row(
        "SELECT
           COALESCE((SELECT MAX(id) FROM history_records), 0),
           COALESCE((SELECT MAX(rowid) FROM reasoning_audits), 0),
           COALESCE((SELECT MAX(rowid) FROM worker_calls), 0),
           COALESCE((SELECT MAX(updated_at) FROM threads), 0)",
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        },
    )?)
}

/// Lists up to `limit` threads updated since `cutoff` together with each
/// thread's `MAX(history_records.id)` via the `history_records_thread_created`
/// index.
pub(super) fn list_window_thread_watermarks(
    connection: &Connection,
    cutoff: i64,
    limit: i64,
) -> Result<Vec<WindowThreadWatermark>, ApiError> {
    let mut stmt = connection.prepare(
        "SELECT
           t.id,
           t.title,
           t.updated_at,
           COALESCE((SELECT MAX(h.id) FROM history_records h WHERE h.thread_id = t.id), 0)
         FROM threads t
         WHERE t.updated_at >= ?1
         ORDER BY t.updated_at DESC
         LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![cutoff, limit], |row| {
            Ok(WindowThreadWatermark {
                thread_id: row.get::<_, String>(0)?,
                title: row.get::<_, String>(1)?,
                updated_at: row.get::<_, i64>(2)?,
                max_record_id: row.get::<_, i64>(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Evaluates a single thread's mining tape using embedded `reflex::mine::mine_tapes`
/// so its per-thread pain-point counts can be cached and merged incrementally.
pub(super) fn evaluate_thread_mine_summary(
    compiled: &CompiledPack,
    tape: &[Event],
    config: &MineConfig,
) -> Result<ThreadMineSummary, ApiError> {
    if tape.is_empty() {
        return Ok(ThreadMineSummary::default());
    }
    let single_cfg = MineConfig {
        min_tapes: 1,
        min_uncovered_repeats: 0,
        max_clusters: usize::MAX,
        repeat_window_events: config.repeat_window_events,
    };
    let report = mine_tapes(compiled, &[tape.to_vec()], &single_cfg)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    let clusters = report
        .clusters
        .into_iter()
        .map(|c| CachedThreadPainPoint {
            cluster_id: c.cluster_id,
            tool: c.tool,
            exit_code: c.exit_code,
            error_sig: c.error_sig,
            normalized_error: c.normalized_error,
            occurrences: c.occurrences,
            repeat_occurrences: c.repeat_occurrences,
            uncovered_repeats: c.uncovered_repeats,
            sample_args: c.sample_args,
            sample_stderr: c.sample_stderr,
        })
        .collect();
    Ok(ThreadMineSummary {
        analyzed: true,
        total_errors: report.total_errors,
        uncovered_repeat_events: report.uncovered_repeat_events,
        clusters,
    })
}

/// Merges cached per-thread mining summaries into an exact `MineReport` matching
/// `reflex::mine::mine_tapes`.
pub(super) fn aggregate_cached_mine_summaries(
    compiled: &CompiledPack,
    summaries: &[(&str, &ThreadMineSummary)],
    config: &MineConfig,
) -> MineReport {
    struct Acc<'a> {
        cluster_id: String,
        tool: String,
        exit_code: i32,
        error_sig: String,
        normalized_error: String,
        occurrences: usize,
        repeat_occurrences: usize,
        uncovered_repeats: usize,
        tapes: HashSet<&'a str>,
        sample_args: Vec<String>,
        sample_stderr: Vec<String>,
    }

    let mut by_key: BTreeMap<(String, String), Acc<'_>> = BTreeMap::new();
    let mut tapes_analyzed = 0usize;
    let mut total_errors = 0usize;
    let mut uncovered_repeat_events = 0usize;

    for &(thread_id, summary) in summaries {
        if !summary.analyzed {
            continue;
        }
        tapes_analyzed += 1;
        total_errors += summary.total_errors;
        uncovered_repeat_events += summary.uncovered_repeat_events;
        for c in &summary.clusters {
            let key = (c.tool.clone(), c.error_sig.clone());
            let entry = by_key.entry(key).or_insert_with(|| Acc {
                cluster_id: c.cluster_id.clone(),
                tool: c.tool.clone(),
                exit_code: c.exit_code,
                error_sig: c.error_sig.clone(),
                normalized_error: c.normalized_error.clone(),
                occurrences: 0,
                repeat_occurrences: 0,
                uncovered_repeats: 0,
                tapes: HashSet::new(),
                sample_args: Vec::new(),
                sample_stderr: Vec::new(),
            });
            entry.occurrences += c.occurrences;
            entry.repeat_occurrences += c.repeat_occurrences;
            entry.uncovered_repeats += c.uncovered_repeats;
            entry.tapes.insert(thread_id);
            for arg in &c.sample_args {
                if entry.sample_args.len() < 2 && !entry.sample_args.contains(arg) {
                    entry.sample_args.push(arg.clone());
                }
            }
            for err in &c.sample_stderr {
                if entry.sample_stderr.len() < 2 && !entry.sample_stderr.contains(err) {
                    entry.sample_stderr.push(err.clone());
                }
            }
        }
    }

    let mut ranked: Vec<PainPointCluster> = by_key
        .into_values()
        .filter(|acc| {
            acc.tapes.len() >= config.min_tapes
                && acc.uncovered_repeats >= config.min_uncovered_repeats
        })
        .map(|acc| PainPointCluster {
            cluster_id: acc.cluster_id,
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

    MineReport {
        pack_id: compiled.pack_id.clone(),
        pack_hash: compiled.pack_hash.clone(),
        tapes_analyzed,
        total_errors,
        uncovered_repeat_events,
        clusters: ranked,
    }
}

/// Incrementally refreshes audit summaries for the threads in `[cutoff, now]`
/// so already-scanned settled threads are never re-read from `history_records`.
pub(super) fn sync_audit_cache_for_window(
    cache: &mut UserReflexScanCache,
    connection: &Connection,
    compiled: &CompiledPack,
    cutoff: i64,
    config: &AuditConfig,
) -> Result<(Vec<String>, ScanSyncStats), ApiError> {
    let mut stats = ScanSyncStats::default();
    if cache.reset_if_pack_mismatch(&compiled.pack_hash) {
        stats.dirty = true;
        stats.pack_reset = true;
    }

    let watermarks = list_window_thread_watermarks(connection, cutoff, AUDIT_MAX_THREADS)?;
    let mut thread_ids = Vec::with_capacity(watermarks.len());

    for wm in watermarks {
        thread_ids.push(wm.thread_id.clone());
        let needs_audit_scan = match cache.threads.get(&wm.thread_id) {
            Some(entry) => {
                entry.audit_scanned_record_id != Some(wm.max_record_id) || entry.audit.is_none()
            }
            None => true,
        };

        if !needs_audit_scan {
            let mut meta_dirty = false;
            if let Some(entry) = cache.threads.get_mut(&wm.thread_id) {
                if entry.title != wm.title {
                    entry.title = wm.title.clone();
                    if let Some(audit) = entry.audit.as_mut() {
                        for ev in &mut audit.recent_events {
                            ev.thread_title = wm.title.clone();
                        }
                    }
                    meta_dirty = true;
                }
                if entry.updated_at != wm.updated_at {
                    entry.updated_at = wm.updated_at;
                    meta_dirty = true;
                }
            }
            if meta_dirty {
                stats.dirty = true;
                stats.dirty_thread_ids.push(wm.thread_id);
            }
            continue;
        }

        stats.audit_threads_scanned += 1;
        stats.dirty = true;
        stats.dirty_thread_ids.push(wm.thread_id.clone());
        let summary = if thread_has_reflex_feedback(connection, &wm.thread_id)? {
            let (tape, recent) = build_audit_tape(connection, &wm.thread_id, &wm.title)?;
            evaluate_thread_audit_summary(compiled, &tape, recent, config)?
        } else {
            ThreadAuditSummary::default()
        };

        let entry = cache
            .threads
            .entry(wm.thread_id.clone())
            .or_insert_with(|| ThreadScanEntry {
                thread_id: wm.thread_id.clone(),
                title: wm.title.clone(),
                updated_at: wm.updated_at,
                audit_scanned_record_id: None,
                mine_scanned_record_id: None,
                audit: None,
                mine: None,
            });
        entry.title = wm.title;
        entry.updated_at = wm.updated_at;
        entry.audit_scanned_record_id = Some(wm.max_record_id);
        entry.audit = Some(summary);
    }

    Ok((thread_ids, stats))
}
