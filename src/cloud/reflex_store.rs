//! Per-user persistent reflex rule packs, trainer state, evolution ledger,
//! pain-point snapshots, and one-time legacy JSON -> SQLite migration.
//!
//! All user-scoped Reflex state lives directly inside each user's
//! `<user_id>.sqlite3` database alongside `history_records` — zero sidecar JSON
//! files are created or written during normal operation.

use super::reflex::mine::{CandidateVerification, PainPointCluster};
use super::reflex::pack::{
    CompiledPack, Condition, DecisionGate, MetricField, PackError, ReflexPack, ReflexRule,
};
use super::reflex::protocol::PROTOCOL_VERSION;
use super::reflex_bayesian::BayesianRuleState;
use super::reflex_eval::{
    EVAL_LEDGER_VERSION, UserReflexEvalLedger, insert_eval_ledger_entry_in_tx,
};
use super::reflex_scan_cache::{SCAN_CACHE_VERSION, UserReflexScanCache, upsert_thread_scan_in_tx};
use super::*;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) const STORE_VERSION: u32 = 1;
pub(super) const MAX_EVOLUTION_LOG: usize = 50;
pub(super) const MAX_PAIN_POINT_SNAPSHOTS: usize = 6;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuleOrigin {
    Builtin,
    Learned,
}

impl RuleOrigin {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Learned => "learned",
        }
    }

    pub(super) fn from_db_str(raw: &str) -> Self {
        match raw {
            "learned" => Self::Learned,
            _ => Self::Builtin,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CandidateReplaySummary {
    pub(super) target_tapes: usize,
    pub(super) target_hits: usize,
    pub(super) hit_rate: f64,
    pub(super) clean_tapes: usize,
    pub(super) clean_fp_tapes: usize,
    pub(super) false_positive_rate: f64,
}

impl From<&CandidateVerification> for CandidateReplaySummary {
    fn from(value: &CandidateVerification) -> Self {
        Self {
            target_tapes: value.target_tapes,
            target_hits: value.target_hits,
            hit_rate: value.hit_rate,
            clean_tapes: value.clean_tapes,
            clean_fp_tapes: value.clean_fp_tapes,
            false_positive_rate: value.false_positive_rate,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ManagedReflexRule {
    pub(super) rule: ReflexRule,
    pub(super) origin: RuleOrigin,
    pub(super) created_at: i64,
    pub(super) updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) source_cluster_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) offline_replay: Option<CandidateReplaySummary>,
    #[serde(default)]
    pub(super) bayesian: BayesianRuleState,
}

impl ManagedReflexRule {
    pub(super) fn effective_apply_prob(&self) -> f64 {
        self.bayesian.apply_prob()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct RetiredReflexRule {
    pub(super) rule_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) source_cluster_id: Option<String>,
    pub(super) retired_at: i64,
    pub(super) reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PainPointSnapshot {
    pub(super) cluster_id: String,
    pub(super) tool: String,
    pub(super) exit_code: i32,
    pub(super) normalized_error: String,
    pub(super) affected_tapes: usize,
    pub(super) uncovered_repeats: usize,
}

impl From<&PainPointCluster> for PainPointSnapshot {
    fn from(cluster: &PainPointCluster) -> Self {
        Self {
            cluster_id: cluster.cluster_id.clone(),
            tool: cluster.tool.clone(),
            exit_code: cluster.exit_code,
            normalized_error: cluster.normalized_error.clone(),
            affected_tapes: cluster.affected_tapes,
            uncovered_repeats: cluster.uncovered_repeats,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct EvolutionEvent {
    pub(super) timestamp: i64,
    pub(super) kind: String,
    pub(super) rule_id: String,
    pub(super) summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct TrainerState {
    pub(super) last_run_at: Option<i64>,
    pub(super) last_consolidate_at: Option<i64>,
    #[serde(default)]
    pub(super) synthesis_timestamps: Vec<i64>,
    #[serde(default)]
    pub(super) cluster_cooldowns: BTreeMap<String, i64>,
    #[serde(default)]
    pub(super) uncovered_pain_points: Vec<PainPointSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct UserReflexStore {
    pub(super) version: u32,
    pub(super) pack_id: String,
    pub(super) rules: Vec<ManagedReflexRule>,
    #[serde(default)]
    pub(super) retired_rules: Vec<RetiredReflexRule>,
    #[serde(default)]
    pub(super) trainer: TrainerState,
    #[serde(default)]
    pub(super) evolution_log: Vec<EvolutionEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) decision_model: Option<String>,
}

impl UserReflexStore {
    pub(super) fn from_pack(pack: ReflexPack, origin: RuleOrigin) -> Self {
        let ts = now();
        let rules = pack
            .rules
            .into_iter()
            .map(|rule| ManagedReflexRule {
                rule,
                origin,
                created_at: ts,
                updated_at: ts,
                source_cluster_id: None,
                offline_replay: None,
                bayesian: BayesianRuleState::default(),
            })
            .collect();
        Self {
            version: STORE_VERSION,
            pack_id: pack.pack_id,
            rules,
            retired_rules: Vec::new(),
            trainer: TrainerState::default(),
            evolution_log: Vec::new(),
            decision_model: None,
        }
    }

    pub(super) fn push_evolution(
        &mut self,
        timestamp: i64,
        kind: &str,
        rule_id: impl Into<String>,
        summary: impl Into<String>,
    ) {
        self.evolution_log.push(EvolutionEvent {
            timestamp,
            kind: kind.to_owned(),
            rule_id: rule_id.into(),
            summary: summary.into(),
        });
        if self.evolution_log.len() > MAX_EVOLUTION_LOG {
            let excess = self.evolution_log.len() - MAX_EVOLUTION_LOG;
            self.evolution_log.drain(0..excess);
        }
    }

    pub(super) fn active_pack(&self) -> ReflexPack {
        ReflexPack {
            schema_version: PROTOCOL_VERSION.to_owned(),
            pack_id: self.pack_id.clone(),
            max_rules: 64,
            max_prompt_chars: 600,
            rules: self.rules.iter().map(|m| m.rule.clone()).collect(),
        }
    }

    pub(super) fn compile_active(&self) -> Result<(ReflexPack, CompiledPack), PackError> {
        let pack = self.active_pack();
        let compiled = pack.compile()?;
        Ok((pack, compiled))
    }

    /// Deterministic fingerprint of everything in `UserReflexStore` that affects
    /// online session evaluation (`pack_hash` and per-rule Bayesian `apply_prob`).
    /// Trainer-only metadata (`last_run_at`, `uncovered_pain_points`, watermarks)
    /// is intentionally excluded so metadata refreshes never evict live
    /// `AsyncReflexWorker` sessions.
    pub(super) fn apply_probs(&self) -> HashMap<String, f64> {
        self.rules
            .iter()
            .map(|r| (r.rule.id.clone(), r.effective_apply_prob()))
            .collect()
    }

    pub(super) fn runtime_policy_fingerprint(&self) -> Result<String, PackError> {
        let (_pack, compiled) = self.compile_active()?;
        let mut entries: Vec<(&str, u64)> = self
            .rules
            .iter()
            .map(|r| {
                (
                    r.rule.id.as_str(),
                    (r.effective_apply_prob() * 10_000.0).round() as u64,
                )
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        Ok(format!("{}|{entries:?}", compiled.pack_hash))
    }

    pub(super) fn rule_counts(&self) -> (usize, usize, usize) {
        let total = self.rules.len();
        let learned = self
            .rules
            .iter()
            .filter(|item| item.origin == RuleOrigin::Learned)
            .count();
        let retired = self.retired_rules.len();
        (total, learned, retired)
    }
}

/// Executes `f` inside a single SQLite `BEGIN IMMEDIATE` transaction when the
/// connection is in autocommit mode, or a nested `SAVEPOINT` if an outer
/// transaction is already active.
pub(super) fn run_in_tx<T, F>(connection: &Connection, f: F) -> Result<T, ApiError>
where
    F: FnOnce(&Connection) -> Result<T, ApiError>,
{
    if connection.is_autocommit() {
        connection.execute_batch("BEGIN IMMEDIATE")?;
        match f(connection) {
            Ok(val) => {
                connection.execute_batch("COMMIT")?;
                Ok(val)
            }
            Err(err) => {
                let _ = connection.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    } else {
        let sp = format!("reflex_sp_{}", Uuid::new_v4().simple());
        connection.execute_batch(&format!("SAVEPOINT {sp}"))?;
        match f(connection) {
            Ok(val) => {
                connection.execute_batch(&format!("RELEASE SAVEPOINT {sp}"))?;
                Ok(val)
            }
            Err(err) => {
                let _ = connection.execute_batch(&format!(
                    "ROLLBACK TO SAVEPOINT {sp}; RELEASE SAVEPOINT {sp}"
                ));
                Err(err)
            }
        }
    }
}

fn legacy_user_store_path(data_dir: &Path, user_id: &str) -> PathBuf {
    data_dir
        .join("users")
        .join(format!("{user_id}.reflex-pack.json"))
}

fn legacy_user_scan_cache_path(data_dir: &Path, user_id: &str) -> PathBuf {
    data_dir
        .join("users")
        .join(format!("{user_id}.reflex-scan-cache.json"))
}

fn legacy_user_eval_ledger_path(data_dir: &Path, user_id: &str) -> PathBuf {
    data_dir
        .join("users")
        .join(format!("{user_id}.reflex-eval-ledger.json"))
}

fn user_reflex_tables_populated(connection: &Connection) -> Result<bool, ApiError> {
    let populated: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM reflex_rules LIMIT 1)
             OR EXISTS(SELECT 1 FROM reflex_trainer_state WHERE id = 1)",
        [],
        |row| row.get(0),
    )?;
    Ok(populated)
}

/// Ensures the user's SQLite database contains initialized Reflex state.
///
/// On first access for a user whose `reflex_rules` table is still empty:
/// - If any legacy sidecar JSON files (`<user_id>.reflex-pack.json`,
///   `<user_id>.reflex-scan-cache.json`, `<user_id>.reflex-eval-ledger.json`)
///   exist on disk, imports all of them atomically inside one SQLite
///   transaction and removes the legacy `.json` files ONLY after `COMMIT`
///   succeeds.
/// - Otherwise seeds the default built-in rules (symmetric `Beta(2, 2)` priors,
///   50% initial `apply_prob`) directly into `<user_id>.sqlite3`.
#[derive(Debug, Deserialize)]
struct LegacyManagedReflexRuleJson {
    rule: ReflexRule,
    origin: RuleOrigin,
    #[serde(default)]
    stage: Option<String>,
    created_at: i64,
    updated_at: i64,
    #[serde(default)]
    source_cluster_id: Option<String>,
    #[serde(default)]
    offline_replay: Option<CandidateReplaySummary>,
    #[serde(default)]
    pruned_reason: Option<String>,
    #[serde(default)]
    bayesian: BayesianRuleState,
}

#[derive(Debug, Deserialize)]
struct LegacyUserReflexStoreJson {
    version: u32,
    pack_id: String,
    rules: Vec<LegacyManagedReflexRuleJson>,
    #[serde(default)]
    retired_rules: Vec<RetiredReflexRule>,
    #[serde(default)]
    trainer: TrainerState,
    #[serde(default)]
    evolution_log: Vec<EvolutionEvent>,
    #[serde(default)]
    decision_model: Option<String>,
}

impl LegacyUserReflexStoreJson {
    fn into_store(self) -> UserReflexStore {
        let now_ts = now();
        let mut rules = Vec::with_capacity(self.rules.len());
        let mut retired_rules = self.retired_rules;
        let mut retired_ids: HashSet<String> =
            retired_rules.iter().map(|r| r.rule_id.clone()).collect();
        for item in self.rules {
            if item.stage.as_deref() == Some("pruned") {
                if retired_ids.insert(item.rule.id.clone()) {
                    let reason = item
                        .pruned_reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("migrated_from_pruned")
                        .to_owned();
                    retired_rules.push(RetiredReflexRule {
                        rule_id: item.rule.id,
                        source_cluster_id: item.source_cluster_id,
                        retired_at: if item.updated_at > 0 {
                            item.updated_at
                        } else {
                            now_ts
                        },
                        reason,
                    });
                }
            } else {
                rules.push(ManagedReflexRule {
                    rule: item.rule,
                    origin: item.origin,
                    created_at: item.created_at,
                    updated_at: item.updated_at,
                    source_cluster_id: item.source_cluster_id,
                    offline_replay: item.offline_replay,
                    bayesian: item.bayesian,
                });
            }
        }
        UserReflexStore {
            version: self.version,
            pack_id: self.pack_id,
            rules,
            retired_rules,
            trainer: self.trainer,
            evolution_log: self.evolution_log,
            decision_model: self.decision_model,
        }
    }
}

pub(super) fn ensure_user_reflex_initialized(
    connection: &Connection,
    data_dir: &Path,
    user_id: &str,
) -> Result<(), ApiError> {
    if user_reflex_tables_populated(connection)? {
        backfill_missing_builtin_rules(connection)?;
        return Ok(());
    }

    let mut legacy_files_to_remove: Vec<PathBuf> = Vec::new();
    let mut legacy_store: Option<UserReflexStore> = None;
    let mut legacy_scan_cache: Option<UserReflexScanCache> = None;
    let mut legacy_eval_ledger: Option<UserReflexEvalLedger> = None;

    if !data_dir.as_os_str().is_empty() && !user_id.is_empty() {
        let pack_path = legacy_user_store_path(data_dir, user_id);
        if pack_path.exists() {
            match fs::read_to_string(&pack_path)
                .map_err(|err| err.to_string())
                .and_then(|raw| {
                    serde_json::from_str::<LegacyUserReflexStoreJson>(&raw)
                        .map(LegacyUserReflexStoreJson::into_store)
                        .map_err(|err| err.to_string())
                })
                .and_then(|store| {
                    store
                        .compile_active()
                        .map(|_| store)
                        .map_err(|err| err.to_string())
                }) {
                Ok(store) => legacy_store = Some(store),
                Err(error) => {
                    tracing::warn!(
                        user_id,
                        path = %pack_path.display(),
                        %error,
                        "invalid legacy user reflex pack JSON during SQLite migration; seeding built-in defaults"
                    );
                }
            }
            legacy_files_to_remove.push(pack_path);
        }

        let scan_path = legacy_user_scan_cache_path(data_dir, user_id);
        if scan_path.exists() {
            match fs::read_to_string(&scan_path)
                .map_err(|err| err.to_string())
                .and_then(|raw| {
                    serde_json::from_str::<UserReflexScanCache>(&raw).map_err(|err| err.to_string())
                }) {
                Ok(cache) if cache.version == SCAN_CACHE_VERSION => {
                    legacy_scan_cache = Some(cache);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        user_id,
                        path = %scan_path.display(),
                        %error,
                        "invalid legacy user reflex scan cache JSON during SQLite migration; ignoring"
                    );
                }
            }
            legacy_files_to_remove.push(scan_path);
        }

        let ledger_path = legacy_user_eval_ledger_path(data_dir, user_id);
        if ledger_path.exists() {
            match fs::read_to_string(&ledger_path)
                .map_err(|err| err.to_string())
                .and_then(|raw| {
                    serde_json::from_str::<UserReflexEvalLedger>(&raw)
                        .map_err(|err| err.to_string())
                }) {
                Ok(ledger) if ledger.version == EVAL_LEDGER_VERSION => {
                    legacy_eval_ledger = Some(ledger);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        user_id,
                        path = %ledger_path.display(),
                        %error,
                        "invalid legacy user reflex eval ledger JSON during SQLite migration; ignoring"
                    );
                }
            }
            legacy_files_to_remove.push(ledger_path);
        }
    }

    let store_to_write = legacy_store
        .unwrap_or_else(|| UserReflexStore::from_pack(builtin_pack(), RuleOrigin::Builtin));
    let autocommit = connection.is_autocommit();
    let initialized = run_in_tx(connection, |tx| {
        if user_reflex_tables_populated(tx)? {
            return Ok(false);
        }
        write_store_in_tx(tx, &store_to_write)?;
        if let Some(cache) = legacy_scan_cache.as_ref() {
            tx.execute(
                "UPDATE reflex_trainer_state
                 SET pack_hash = ?1,
                     last_trainer_history_id = ?2,
                     next_cooldown_due_at = ?3
                 WHERE id = 1",
                params![
                    cache.pack_hash,
                    cache.last_trainer_history_id,
                    cache.next_cooldown_due_at
                ],
            )?;
            for entry in cache.threads.values() {
                upsert_thread_scan_in_tx(tx, &cache.pack_hash, entry)?;
            }
        }
        if let Some(ledger) = legacy_eval_ledger.as_ref() {
            for entry in ledger.entries.values() {
                let _ = insert_eval_ledger_entry_in_tx(tx, entry)?;
            }
        }
        Ok(true)
    })?;

    if initialized && autocommit && !legacy_files_to_remove.is_empty() {
        let mut removed = 0usize;
        for path in &legacy_files_to_remove {
            match fs::remove_file(path) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(
                        user_id,
                        path = %path.display(),
                        %error,
                        "failed to remove migrated legacy reflex JSON file"
                    );
                }
            }
        }
        tracing::info!(
            user_id,
            removed,
            "migrated legacy user reflex JSON files into user SQLite database"
        );
    }

    backfill_missing_builtin_rules(connection)?;
    Ok(())
}

/// Smoothly inserts any newly shipped built-in reflex rules into an existing
/// user's SQLite database with a symmetric `Beta(2, 2)` (50% initial apply_prob)
/// prior, without overwriting, resetting, or resurrecting existing built-in,
/// learned, or pruned rules and their Bayesian posteriors.
pub(super) fn backfill_missing_builtin_rules(connection: &Connection) -> Result<usize, ApiError> {
    let existing_ids: HashSet<String> = {
        let mut stmt = connection.prepare(
            "SELECT id FROM reflex_rules
             UNION
             SELECT rule_id FROM reflex_retired_rules",
        )?;
        stmt.query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?
    };
    let builtin = builtin_pack();
    let missing: Vec<ReflexRule> = builtin
        .rules
        .into_iter()
        .filter(|rule| !existing_ids.contains(&rule.id))
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }
    let ts = now();
    let inserted = run_in_tx(connection, |tx| {
        let mut next_order: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM reflex_rules",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        let mut count = 0usize;
        for rule in &missing {
            let managed = ManagedReflexRule {
                rule: rule.clone(),
                origin: RuleOrigin::Builtin,
                created_at: ts,
                updated_at: ts,
                source_cluster_id: None,
                offline_replay: None,
                bayesian: BayesianRuleState::default(),
            };
            if insert_missing_rule_in_tx(tx, &managed, next_order)? {
                next_order += 1;
                count += 1;
            }
        }
        Ok(count)
    })?;
    Ok(inserted)
}

fn insert_missing_rule_in_tx(
    tx: &Connection,
    managed: &ManagedReflexRule,
    sort_order: i64,
) -> Result<bool, ApiError> {
    let condition_json =
        serde_json::to_string(&managed.rule.condition).map_err(ApiError::internal)?;
    let cancel_if_json = managed
        .rule
        .cancel_if
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let decision_gate_json = managed
        .rule
        .decision_gate
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let offline_replay_json = managed
        .offline_replay
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let bayesian_json = serde_json::to_string(&managed.bayesian).map_err(ApiError::internal)?;
    let apply_prob = managed.effective_apply_prob();
    let changed = tx.execute(
        "INSERT OR IGNORE INTO reflex_rules (
           id, description, condition_json, cancel_if_json, decision_gate_json,
           prompt, max_lag, refractory_events,
           max_fires_per_session, origin, source_cluster_id,
           offline_replay_json, bayesian_json, apply_prob,
           created_at, updated_at, sort_order
         ) VALUES (
           ?1, ?2, ?3, ?4, ?5,
           ?6, ?7, ?8,
           ?9, ?10, ?11,
           ?12, ?13, ?14,
           ?15, ?16, ?17
         )",
        params![
            managed.rule.id,
            managed.rule.description,
            condition_json,
            cancel_if_json,
            decision_gate_json,
            managed.rule.prompt,
            i64::try_from(managed.rule.max_lag).unwrap_or(i64::MAX),
            i64::try_from(managed.rule.refractory_events).unwrap_or(i64::MAX),
            i64::from(managed.rule.max_fires_per_session),
            managed.origin.as_str(),
            managed.source_cluster_id,
            offline_replay_json,
            bayesian_json,
            apply_prob,
            managed.created_at,
            managed.updated_at,
            sort_order,
        ],
    )?;
    Ok(changed > 0)
}

pub(super) fn upsert_managed_rule_in_tx(
    tx: &Connection,
    managed: &ManagedReflexRule,
    sort_order: i64,
) -> Result<(), ApiError> {
    let condition_json =
        serde_json::to_string(&managed.rule.condition).map_err(ApiError::internal)?;
    let cancel_if_json = managed
        .rule
        .cancel_if
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let decision_gate_json = managed
        .rule
        .decision_gate
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let offline_replay_json = managed
        .offline_replay
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(ApiError::internal)?;
    let bayesian_json = serde_json::to_string(&managed.bayesian).map_err(ApiError::internal)?;
    let apply_prob = managed.effective_apply_prob();
    tx.execute(
        "INSERT INTO reflex_rules (
           id, description, condition_json, cancel_if_json, decision_gate_json,
           prompt, max_lag, refractory_events,
           max_fires_per_session, origin, source_cluster_id,
           offline_replay_json, bayesian_json, apply_prob,
           created_at, updated_at, sort_order
         ) VALUES (
           ?1, ?2, ?3, ?4, ?5,
           ?6, ?7, ?8,
           ?9, ?10, ?11,
           ?12, ?13, ?14,
           ?15, ?16, ?17
         )
         ON CONFLICT(id) DO UPDATE SET
           description = excluded.description,
           condition_json = excluded.condition_json,
           cancel_if_json = excluded.cancel_if_json,
           decision_gate_json = excluded.decision_gate_json,
           prompt = excluded.prompt,
           max_lag = excluded.max_lag,
           refractory_events = excluded.refractory_events,
           max_fires_per_session = excluded.max_fires_per_session,
           origin = excluded.origin,
           source_cluster_id = excluded.source_cluster_id,
           offline_replay_json = excluded.offline_replay_json,
           bayesian_json = excluded.bayesian_json,
           apply_prob = excluded.apply_prob,
           created_at = excluded.created_at,
           updated_at = excluded.updated_at,
           sort_order = excluded.sort_order",
        params![
            managed.rule.id,
            managed.rule.description,
            condition_json,
            cancel_if_json,
            decision_gate_json,
            managed.rule.prompt,
            i64::try_from(managed.rule.max_lag).unwrap_or(i64::MAX),
            i64::try_from(managed.rule.refractory_events).unwrap_or(i64::MAX),
            i64::from(managed.rule.max_fires_per_session),
            managed.origin.as_str(),
            managed.source_cluster_id,
            offline_replay_json,
            bayesian_json,
            apply_prob,
            managed.created_at,
            managed.updated_at,
            sort_order,
        ],
    )?;
    Ok(())
}

pub(super) fn delete_managed_rule_in_tx(tx: &Connection, rule_id: &str) -> Result<(), ApiError> {
    tx.execute("DELETE FROM reflex_rules WHERE id = ?1", [rule_id])?;
    Ok(())
}

pub(super) fn insert_retired_rule_in_tx(
    tx: &Connection,
    retired: &RetiredReflexRule,
) -> Result<(), ApiError> {
    tx.execute(
        "INSERT OR IGNORE INTO reflex_retired_rules (rule_id, source_cluster_id, retired_at, reason)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            retired.rule_id,
            retired.source_cluster_id,
            retired.retired_at,
            retired.reason,
        ],
    )?;
    Ok(())
}

pub(super) fn append_evolution_events_in_tx(
    tx: &Connection,
    events: &[EvolutionEvent],
) -> Result<(), ApiError> {
    if events.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare(
        "INSERT INTO reflex_evolution_log (timestamp, kind, rule_id, summary)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for ev in events {
        stmt.execute(params![ev.timestamp, ev.kind, ev.rule_id, ev.summary])?;
    }
    tx.execute(
        "DELETE FROM reflex_evolution_log
         WHERE id NOT IN (
           SELECT id FROM reflex_evolution_log ORDER BY id DESC LIMIT ?1
         )",
        params![i64::try_from(MAX_EVOLUTION_LOG).unwrap_or(50)],
    )?;
    Ok(())
}

fn sync_evolution_log_in_tx(tx: &Connection, events: &[EvolutionEvent]) -> Result<(), ApiError> {
    let mut stmt = tx.prepare(
        "SELECT timestamp, kind, rule_id, summary FROM reflex_evolution_log ORDER BY id ASC",
    )?;
    let existing: Vec<EvolutionEvent> = stmt
        .query_map([], |row| {
            Ok(EvolutionEvent {
                timestamp: row.get(0)?,
                kind: row.get(1)?,
                rule_id: row.get(2)?,
                summary: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if existing == events {
        return Ok(());
    }
    if existing.len() <= events.len() && events.starts_with(&existing) {
        return append_evolution_events_in_tx(tx, &events[existing.len()..]);
    }
    tx.execute("DELETE FROM reflex_evolution_log", [])?;
    append_evolution_events_in_tx(tx, events)
}

pub(super) fn write_store_in_tx(tx: &Connection, store: &UserReflexStore) -> Result<(), ApiError> {
    let synthesis_json =
        serde_json::to_string(&store.trainer.synthesis_timestamps).map_err(ApiError::internal)?;
    tx.execute(
        "INSERT INTO reflex_trainer_state (
           id, pack_id, decision_model, last_run_at, last_consolidate_at,
           synthesis_timestamps, last_error
         ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET
           pack_id = excluded.pack_id,
           decision_model = excluded.decision_model,
           last_run_at = excluded.last_run_at,
           last_consolidate_at = excluded.last_consolidate_at,
           synthesis_timestamps = excluded.synthesis_timestamps,
           last_error = excluded.last_error",
        params![
            store.pack_id,
            store.decision_model,
            store.trainer.last_run_at,
            store.trainer.last_consolidate_at,
            synthesis_json,
            store.trainer.last_error,
        ],
    )?;

    let desired_ids: HashSet<&str> = store.rules.iter().map(|r| r.rule.id.as_str()).collect();
    let existing_ids: Vec<String> = {
        let mut stmt = tx.prepare("SELECT id FROM reflex_rules")?;
        stmt.query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for old_id in existing_ids {
        if !desired_ids.contains(old_id.as_str()) {
            tx.execute("DELETE FROM reflex_rules WHERE id = ?1", [old_id])?;
        }
    }
    for (idx, managed) in store.rules.iter().enumerate() {
        upsert_managed_rule_in_tx(tx, managed, i64::try_from(idx).unwrap_or(0))?;
    }
    for retired in &store.retired_rules {
        insert_retired_rule_in_tx(tx, retired)?;
    }

    tx.execute("DELETE FROM reflex_cluster_cooldowns", [])?;
    if !store.trainer.cluster_cooldowns.is_empty() {
        let mut stmt = tx.prepare(
            "INSERT INTO reflex_cluster_cooldowns (cluster_id, cooldown_until) VALUES (?1, ?2)",
        )?;
        for (cluster_id, cooldown_until) in &store.trainer.cluster_cooldowns {
            stmt.execute(params![cluster_id, cooldown_until])?;
        }
    }

    tx.execute("DELETE FROM reflex_pain_points", [])?;
    if !store.trainer.uncovered_pain_points.is_empty() {
        let mut stmt = tx.prepare(
            "INSERT INTO reflex_pain_points (
               cluster_id, tool, exit_code, normalized_error,
               affected_tapes, uncovered_repeats, sort_order
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (idx, pp) in store.trainer.uncovered_pain_points.iter().enumerate() {
            stmt.execute(params![
                pp.cluster_id,
                pp.tool,
                pp.exit_code,
                pp.normalized_error,
                i64::try_from(pp.affected_tapes).unwrap_or(0),
                i64::try_from(pp.uncovered_repeats).unwrap_or(0),
                i64::try_from(idx).unwrap_or(0),
            ])?;
        }
    }

    sync_evolution_log_in_tx(tx, &store.evolution_log)?;
    Ok(())
}

pub(super) fn save_user_store_to_db(
    connection: &Connection,
    store: &UserReflexStore,
) -> Result<(), ApiError> {
    run_in_tx(connection, |tx| write_store_in_tx(tx, store))
}

pub(super) fn load_user_store_from_db(
    connection: &Connection,
    data_dir: &Path,
    user_id: &str,
) -> Result<(UserReflexStore, String), ApiError> {
    ensure_user_reflex_initialized(connection, data_dir, user_id)?;

    let (
        pack_id,
        decision_model,
        last_run_at,
        last_consolidate_at,
        synthesis_timestamps_raw,
        last_error,
    ): (
        String,
        Option<String>,
        Option<i64>,
        Option<i64>,
        String,
        Option<String>,
    ) = connection
        .query_row(
            "SELECT pack_id, decision_model, last_run_at, last_consolidate_at,
                    synthesis_timestamps, last_error
             FROM reflex_trainer_state
             WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .optional()?
        .unwrap_or_else(|| {
            (
                "cybion-builtin-reflexes-v1".to_owned(),
                None,
                None,
                None,
                "[]".to_owned(),
                None,
            )
        });

    let synthesis_timestamps: Vec<i64> =
        serde_json::from_str(&synthesis_timestamps_raw).unwrap_or_default();

    let mut rule_stmt = connection.prepare(
        "SELECT id, description, condition_json, cancel_if_json, decision_gate_json,
                prompt, max_lag, refractory_events,
                max_fires_per_session, origin, source_cluster_id,
                offline_replay_json, bayesian_json, created_at, updated_at
         FROM reflex_rules
         ORDER BY sort_order ASC, rowid ASC",
    )?;
    let rule_rows = rule_stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, String>(9)?,
            row.get::<_, Option<String>>(10)?,
            row.get::<_, Option<String>>(11)?,
            row.get::<_, String>(12)?,
            row.get::<_, i64>(13)?,
            row.get::<_, i64>(14)?,
        ))
    })?;

    let mut rules = Vec::new();
    for row in rule_rows {
        let (
            id,
            description,
            condition_json,
            cancel_if_json,
            decision_gate_json,
            prompt,
            max_lag,
            refractory_events,
            max_fires_per_session,
            origin_raw,
            source_cluster_id,
            offline_replay_json,
            bayesian_json,
            created_at,
            updated_at,
        ) = row?;
        let condition: Condition = serde_json::from_str(&condition_json).map_err(|err| {
            ApiError::internal(format!(
                "invalid condition_json for reflex rule {id}: {err}"
            ))
        })?;
        let cancel_if: Option<Condition> = cancel_if_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|err| {
                ApiError::internal(format!(
                    "invalid cancel_if_json for reflex rule {id}: {err}"
                ))
            })?;
        let decision_gate: Option<DecisionGate> = decision_gate_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|err| {
                ApiError::internal(format!(
                    "invalid decision_gate_json for reflex rule {id}: {err}"
                ))
            })?;
        let offline_replay: Option<CandidateReplaySummary> = offline_replay_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|err| {
                ApiError::internal(format!(
                    "invalid offline_replay_json for reflex rule {id}: {err}"
                ))
            })?;
        let bayesian: BayesianRuleState = serde_json::from_str(&bayesian_json).unwrap_or_default();
        rules.push(ManagedReflexRule {
            rule: ReflexRule {
                id,
                description,
                condition,
                prompt,
                max_lag: u64::try_from(max_lag).unwrap_or(4),
                refractory_events: u64::try_from(refractory_events).unwrap_or(8),
                max_fires_per_session: u32::try_from(max_fires_per_session).unwrap_or(1),
                cancel_if,
                decision_gate,
            },
            origin: RuleOrigin::from_db_str(&origin_raw),
            created_at,
            updated_at,
            source_cluster_id,
            offline_replay,
            bayesian,
        });
    }

    let mut ret_stmt = connection.prepare(
        "SELECT rule_id, source_cluster_id, retired_at, reason
         FROM reflex_retired_rules
         ORDER BY retired_at ASC, rule_id ASC",
    )?;
    let retired_rules: Vec<RetiredReflexRule> = ret_stmt
        .query_map([], |row| {
            Ok(RetiredReflexRule {
                rule_id: row.get(0)?,
                source_cluster_id: row.get(1)?,
                retired_at: row.get(2)?,
                reason: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut cd_stmt =
        connection.prepare("SELECT cluster_id, cooldown_until FROM reflex_cluster_cooldowns")?;
    let mut cluster_cooldowns = BTreeMap::new();
    for row in cd_stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })? {
        let (cluster_id, until) = row?;
        cluster_cooldowns.insert(cluster_id, until);
    }

    let mut pp_stmt = connection.prepare(
        "SELECT cluster_id, tool, exit_code, normalized_error, affected_tapes, uncovered_repeats
         FROM reflex_pain_points
         ORDER BY sort_order ASC, cluster_id ASC",
    )?;
    let uncovered_pain_points: Vec<PainPointSnapshot> = pp_stmt
        .query_map([], |row| {
            Ok(PainPointSnapshot {
                cluster_id: row.get(0)?,
                tool: row.get(1)?,
                exit_code: row.get(2)?,
                normalized_error: row.get(3)?,
                affected_tapes: usize::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                uncovered_repeats: usize::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut ev_stmt = connection.prepare(
        "SELECT timestamp, kind, rule_id, summary FROM reflex_evolution_log ORDER BY id ASC",
    )?;
    let evolution_log: Vec<EvolutionEvent> = ev_stmt
        .query_map([], |row| {
            Ok(EvolutionEvent {
                timestamp: row.get(0)?,
                kind: row.get(1)?,
                rule_id: row.get(2)?,
                summary: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let store = UserReflexStore {
        version: STORE_VERSION,
        pack_id,
        rules,
        retired_rules,
        trainer: TrainerState {
            last_run_at,
            last_consolidate_at,
            synthesis_timestamps,
            cluster_cooldowns,
            uncovered_pain_points,
            last_error,
        },
        evolution_log,
        decision_model,
    };

    let has_learned = store.rules.iter().any(|r| r.origin == RuleOrigin::Learned)
        || !store.evolution_log.is_empty();
    let source = if has_learned { "evolved" } else { "builtin" };
    Ok((store, source.to_owned()))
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
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "same-error-repeat-stop-retrying".to_owned(),
                description: "Stop repeating the exact same non-zero stderr signature 3+ times (guards against compaction amnesia)".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::StderrRegex {
                            pattern: r"\S".to_owned(),
                        },
                        Condition::RepeatedErrorSignature {
                            min_count: 3,
                            window_events: 24,
                        },
                    ],
                },
                prompt: "The exact same non-zero error signature has recurred 3+ times. Stop repeating the same command or local patch; inspect full stderr/environment state and change approach.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 2,
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "consecutive-tool-failures-reassess".to_owned(),
                description: "Pause and switch hypothesis after 4 consecutive tool failures with stderr diagnostics"
                    .to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::StderrRegex {
                            pattern: r"\S".to_owned(),
                        },
                        Condition::ConsecutiveFailures {
                            min_count: 4,
                            tool: None,
                        },
                    ],
                },
                prompt: "Four consecutive failing tool calls with errors in a row. Pause, verify preconditions and actual outputs, and switch hypothesis instead of retrying blindly.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 2,
                cancel_if: None,
                decision_gate: None,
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
                cancel_if: None,
                decision_gate: None,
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
                cancel_if: None,
                decision_gate: None,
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
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "adversarial-review-3-round-stop".to_owned(),
                description: "Stop expanding adversarial review scope after 3 reviewer rounds and report structural debt tradeoffs".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "turn_metrics".to_owned(),
                        },
                        Condition::MetricGte {
                            field: MetricField::PresetCount {
                                preset: "reviewer".to_owned(),
                            },
                            value: 3.0,
                        },
                    ],
                },
                prompt: "You have dispatched {metric_value} reviewer subthreads. Strictly lock review scope to previous fixes and regression checks, cap at 2-3 rounds, and if issues keep resurfacing stop patching and report structural tradeoffs.".to_owned(),
                max_lag: 4,
                refractory_events: 16,
                max_fires_per_session: 1,
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "long-command-cache-ttl-guard".to_owned(),
                description: "Guard against long blocking bash commands (>180s or watch timeouts) that blow the 5-minute prompt cache TTL".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::Any {
                            conditions: vec![
                                Condition::MetricGte {
                                    field: MetricField::DurationMs,
                                    value: 180_000.0,
                                },
                                Condition::All {
                                    conditions: vec![
                                        Condition::ExitNonZero,
                                        Condition::StderrRegex {
                                            pattern: r"(?i)(timeout|timed out|killed|sigkill|signal 9)".to_owned(),
                                        },
                                        Condition::ArgsRegex {
                                            pattern: r"gh\s+pr\s+checks.*--watch".to_owned(),
                                        },
                                    ],
                                },
                            ],
                        },
                    ],
                },
                prompt: "That bash call ran for {duration_s}s or timed out, risking a 5-minute prompt cache TTL miss. Use non-blocking polling with `delay_seconds` or narrow the test/build target instead of blocking in one long command.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 2,
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "same-file-edit-error-churn".to_owned(),
                description: "Detect repeated edit-and-error thrashing on the same file with recovery auto-cancel and semantic TDD gate".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::StderrRegex {
                            pattern: r"\S".to_owned(),
                        },
                        Condition::TargetChurn {
                            min_touches: 4,
                            window_events: 24,
                        },
                        Condition::Count {
                            condition: Box::new(Condition::All {
                                conditions: vec![
                                    Condition::EventKind {
                                        kind: "tool_result".to_owned(),
                                    },
                                    Condition::ExitNonZero,
                                    Condition::StderrRegex {
                                        pattern: r"\S".to_owned(),
                                    },
                                ],
                            }),
                            min_count: 3,
                            within_events: 10,
                        },
                    ],
                },
                prompt: "Repeated edits and failures ({count} recent errors) are churning on `{target}`. Stop applying incremental local patches; read the full surrounding context and rethink the structure before editing again.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 2,
                cancel_if: Some(Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitCode { code: 0 },
                    ],
                }),
                decision_gate: Some(DecisionGate {
                    question: "Is the agent stuck thrashing in circles on the same target file rather than making productive incremental TDD progress?".to_owned(),
                    threshold: 0.65,
                }),
            },
            ReflexRule {
                id: "cross-compaction-error-recall".to_owned(),
                description: "Catch errors repeating after context compaction that already failed before compaction".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ExitNonZero,
                        Condition::PreCompactionErrorRepeat,
                    ],
                },
                prompt: "Error signature `{error_sig}` already occurred before context compaction. Do not repeat the failed pre-compaction path; inspect the root cause and choose a different approach.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 2,
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "untested-push-ci-guard".to_owned(),
                description: "Remind to run local equivalent checks before git push after code edits or commits".to_owned(),
                condition: Condition::Sequence {
                    steps: vec![
                        Condition::All {
                            conditions: vec![
                                Condition::EventKind {
                                    kind: "tool_call".to_owned(),
                                },
                                Condition::ToolName {
                                    tool: "bash".to_owned(),
                                },
                                Condition::ArgsRegex {
                                    pattern: r"(?i)(git\s+commit|cat\s*<<|tee\s+|sed\s+-i|perl\s+-i|apply_patch|python3?\s+-c)".to_owned(),
                                },
                            ],
                        },
                        Condition::All {
                            conditions: vec![
                                Condition::EventKind {
                                    kind: "tool_call".to_owned(),
                                },
                                Condition::ToolName {
                                    tool: "bash".to_owned(),
                                },
                                Condition::ArgsRegex {
                                    pattern: r"(?i)\bgit\s+push\b".to_owned(),
                                },
                            ],
                        },
                    ],
                    within_events: 15,
                    unless: Some(Box::new(Condition::All {
                        conditions: vec![
                            Condition::EventKind {
                                kind: "tool_call".to_owned(),
                            },
                            Condition::ToolName {
                                tool: "bash".to_owned(),
                            },
                            Condition::ArgsRegex {
                                pattern: r"(?i)\b(cargo\s+(test|check|clippy|fmt)|pnpm\b.*(test|check|build|lint|typecheck)|npm\s+(test|run\s+(test|check|build|lint))|pytest|go\s+test|vitest|jest|sutra\s+check)\b".to_owned(),
                            },
                        ],
                    })),
                },
                prompt: "You ran `git push` without running local equivalent checks (cargo/pnpm/npm/pytest/go test) since your last edit or commit. Run fast local verification before pushing to avoid wasting CI cycles.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 1,
                cancel_if: None,
                decision_gate: None,
            },
            ReflexRule {
                id: "windowed-bash-failure-density".to_owned(),
                description: "Detect dense bash failures (>=3 in 8 events) even when interleaved with exit=0 probes, auto-cancelling on recovery".to_owned(),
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
                            pattern: r"\S".to_owned(),
                        },
                        Condition::Count {
                            condition: Box::new(Condition::All {
                                conditions: vec![
                                    Condition::EventKind {
                                        kind: "tool_result".to_owned(),
                                    },
                                    Condition::ToolName {
                                        tool: "bash".to_owned(),
                                    },
                                    Condition::ExitNonZero,
                                    Condition::StderrRegex {
                                        pattern: r"\S".to_owned(),
                                    },
                                ],
                            }),
                            min_count: 3,
                            within_events: 8,
                        },
                    ],
                },
                prompt: "{count} bash commands have failed within the last 8 events despite intervening probes. Pause, inspect full stderr and preconditions, and change hypothesis instead of trial-and-error.".to_owned(),
                max_lag: 4,
                refractory_events: 12,
                max_fires_per_session: 2,
                cancel_if: Some(Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::ExitCode { code: 0 },
                    ],
                }),
                decision_gate: None,
            },
        ],
    }
}
