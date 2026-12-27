//! Per-user persistent reflex rule packs and evolution ledger.
//!
//! Stores each user's active, trial (`candidate`), and automatically pruned
//! reflex rules alongside trainer state and evolution history in
//! `<data_dir>/users/<user_id>.reflex-pack.json` using atomic rename writes —
//! requiring zero SQLite schema migrations.

use super::reflex_bayesian::BayesianRuleState;
use super::*;
use ::reflex::mine::{CandidateVerification, PainPointCluster};
use ::reflex::pack::{CompiledPack, Condition, ReflexPack, ReflexRule};
use ::reflex::protocol::PROTOCOL_VERSION;
use std::collections::{BTreeMap, HashMap};

pub(super) const STORE_VERSION: u32 = 1;
pub(super) const CANDIDATE_SHADOW_RATE: f64 = 0.50;
pub(super) const MAX_EVOLUTION_LOG: usize = 50;
pub(super) const MAX_PAIN_POINT_SNAPSHOTS: usize = 6;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuleOrigin {
    Builtin,
    Learned,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum RuleStage {
    Active,
    Candidate,
    Pruned,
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
    pub(super) stage: RuleStage,
    pub(super) shadow_rate: f64,
    pub(super) created_at: i64,
    pub(super) updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) source_cluster_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) offline_replay: Option<CandidateReplaySummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) pruned_reason: Option<String>,
    #[serde(default)]
    pub(super) bayesian: BayesianRuleState,
}

impl ManagedReflexRule {
    pub(super) fn effective_apply_prob(&self) -> f64 {
        if self.stage == RuleStage::Pruned {
            0.0
        } else {
            self.bayesian.apply_prob()
        }
    }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub(super) trainer: TrainerState,
    #[serde(default)]
    pub(super) evolution_log: Vec<EvolutionEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) decision_model: Option<String>,
}

impl UserReflexStore {
    pub(super) fn from_pack(pack: ReflexPack, origin: RuleOrigin, shadow_rate: f64) -> Self {
        let ts = now();
        let rules = pack
            .rules
            .into_iter()
            .map(|rule| ManagedReflexRule {
                rule,
                origin,
                stage: RuleStage::Active,
                shadow_rate: shadow_rate.clamp(0.0, 1.0),
                created_at: ts,
                updated_at: ts,
                source_cluster_id: None,
                offline_replay: None,
                pruned_reason: None,
                bayesian: BayesianRuleState::default(),
            })
            .collect();
        Self {
            version: STORE_VERSION,
            pack_id: pack.pack_id,
            rules,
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

    pub(super) fn active_pack_and_rates(&self) -> (ReflexPack, HashMap<String, f64>) {
        let mut active_rules = Vec::new();
        let mut shadow_rates = HashMap::new();
        for managed in &self.rules {
            if managed.stage == RuleStage::Pruned {
                continue;
            }
            active_rules.push(managed.rule.clone());
            shadow_rates.insert(managed.rule.id.clone(), managed.shadow_rate.clamp(0.0, 1.0));
        }
        let pack = ReflexPack {
            schema_version: PROTOCOL_VERSION.to_owned(),
            pack_id: self.pack_id.clone(),
            max_rules: 64,
            max_prompt_chars: 600,
            rules: active_rules,
        };
        (pack, shadow_rates)
    }

    pub(super) fn compile_active(
        &self,
    ) -> Result<(ReflexPack, CompiledPack, HashMap<String, f64>), ::reflex::pack::PackError> {
        let (pack, shadow_rates) = self.active_pack_and_rates();
        let compiled = pack.compile()?;
        Ok((pack, compiled, shadow_rates))
    }

    /// Deterministic fingerprint of everything in `UserReflexStore` that affects
    /// online session evaluation (`pack_hash`, rule stages, and per-rule shadow
    /// rates). Trainer-only metadata (`last_run_at`, `uncovered_pain_points`,
    /// watermarks) is intentionally excluded so metadata refreshes never evict
    /// live `AsyncReflexWorker` sessions.
    pub(super) fn apply_probs(&self) -> HashMap<String, f64> {
        self.rules
            .iter()
            .map(|r| (r.rule.id.clone(), r.effective_apply_prob()))
            .collect()
    }

    pub(super) fn runtime_policy_fingerprint(&self) -> Result<String, ::reflex::pack::PackError> {
        let (_pack, compiled, _rates) = self.compile_active()?;
        let mut entries: Vec<(&str, RuleStage, u64, u64)> = self
            .rules
            .iter()
            .map(|r| {
                (
                    r.rule.id.as_str(),
                    r.stage,
                    r.shadow_rate.clamp(0.0, 1.0).to_bits(),
                    (r.effective_apply_prob() * 10_000.0).round() as u64,
                )
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        Ok(format!("{}|{entries:?}", compiled.pack_hash))
    }

    pub(super) fn stage_counts(&self) -> (usize, usize, usize, usize) {
        let mut active = 0usize;
        let mut candidate = 0usize;
        let mut pruned = 0usize;
        let mut learned = 0usize;
        for item in &self.rules {
            match item.stage {
                RuleStage::Active => active += 1,
                RuleStage::Candidate => candidate += 1,
                RuleStage::Pruned => pruned += 1,
            }
            if item.origin == RuleOrigin::Learned {
                learned += 1;
            }
        }
        (active, candidate, pruned, learned)
    }
}

pub(super) fn user_store_path(data_dir: &Path, user_id: &str) -> PathBuf {
    data_dir
        .join("users")
        .join(format!("{user_id}.reflex-pack.json"))
}

pub(super) fn load_user_store(
    data_dir: &Path,
    user_id: &str,
    default_shadow_rate: f64,
) -> (UserReflexStore, String) {
    let path = user_store_path(data_dir, user_id);
    if path.exists() {
        match fs::read_to_string(&path)
            .map_err(|err| err.to_string())
            .and_then(|raw| {
                serde_json::from_str::<UserReflexStore>(&raw).map_err(|err| err.to_string())
            })
            .and_then(|store| {
                store
                    .compile_active()
                    .map(|_| store)
                    .map_err(|e| e.to_string())
            }) {
            Ok(store) => {
                let has_learned = store.rules.iter().any(|r| r.origin == RuleOrigin::Learned)
                    || !store.evolution_log.is_empty();
                let source = if has_learned { "evolved" } else { "builtin" };
                return (store, source.to_owned());
            }
            Err(error) => {
                tracing::warn!(
                    user_id,
                    path = %path.display(),
                    %error,
                    "invalid user reflex store; falling back to default pack"
                );
            }
        }
    }

    if let Some(custom_pack) = load_global_custom_pack(data_dir) {
        return (
            UserReflexStore::from_pack(custom_pack, RuleOrigin::Builtin, default_shadow_rate),
            "custom".to_owned(),
        );
    }

    (
        UserReflexStore::from_pack(builtin_pack(), RuleOrigin::Builtin, default_shadow_rate),
        "builtin".to_owned(),
    )
}

pub(super) fn save_user_store_atomic(
    data_dir: &Path,
    user_id: &str,
    store: &UserReflexStore,
) -> Result<(), ApiError> {
    let users_dir = data_dir.join("users");
    fs::create_dir_all(&users_dir).map_err(ApiError::internal)?;
    let path = user_store_path(data_dir, user_id);
    let tmp = users_dir.join(format!(
        "{user_id}.reflex-pack.{}.tmp",
        Uuid::new_v4().simple()
    ));
    let body = serde_json::to_vec_pretty(store).map_err(ApiError::internal)?;
    fs::write(&tmp, body).map_err(ApiError::internal)?;
    fs::rename(&tmp, &path).map_err(ApiError::internal)?;
    Ok(())
}

fn load_global_custom_pack(data_dir: &Path) -> Option<ReflexPack> {
    let custom_path = std::env::var("CYBION_REFLEX_PACK")
        .ok()
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.join("reflex-pack.json"));
    if !custom_path.exists() {
        return None;
    }
    match fs::read_to_string(&custom_path)
        .map_err(|err| err.to_string())
        .and_then(|raw| serde_json::from_str::<ReflexPack>(&raw).map_err(|err| err.to_string()))
        .and_then(|pack| pack.compile().map(|_| pack).map_err(|err| err.to_string()))
    {
        Ok(pack) => Some(pack),
        Err(error) => {
            tracing::warn!(
                path = %custom_path.display(),
                %error,
                "invalid custom Reflex pack; falling back to built-in pack"
            );
            None
        }
    }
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
