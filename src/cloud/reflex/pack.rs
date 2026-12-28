use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;

pub const DEFAULT_MAX_RULES: usize = 64;
pub const DEFAULT_MAX_PROMPT_CHARS: usize = 600;
pub const DEFAULT_MAX_LAG: u64 = 1;
pub const DEFAULT_REFRACTORY_EVENTS: u64 = 8;
pub const DEFAULT_DECISION_GATE_THRESHOLD: f64 = 0.65;
pub const MIN_SEQUENCE_STEPS: usize = 2;
pub const MAX_SEQUENCE_STEPS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackError {
    UnsupportedVersion(String),
    EmptyPackId,
    TooManyRules {
        count: usize,
        max: usize,
    },
    DuplicateRuleId(String),
    EmptyRuleId,
    EmptyPrompt(String),
    PromptTooLong {
        rule_id: String,
        chars: usize,
        max: usize,
    },
    InvalidRegex {
        rule_id: String,
        pattern: String,
        message: String,
    },
    InvalidThreshold {
        rule_id: String,
        message: String,
    },
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::UnsupportedVersion(v) => write!(f, "unsupported pack schema_version: {v}"),
            PackError::EmptyPackId => write!(f, "pack_id must not be empty"),
            PackError::TooManyRules { count, max } => {
                write!(
                    f,
                    "rule count {count} exceeds complexity budget max_rules={max}"
                )
            }
            PackError::DuplicateRuleId(id) => write!(f, "duplicate rule id: {id}"),
            PackError::EmptyRuleId => write!(f, "rule id must not be empty"),
            PackError::EmptyPrompt(id) => write!(f, "rule {id} prompt must not be empty"),
            PackError::PromptTooLong {
                rule_id,
                chars,
                max,
            } => {
                write!(
                    f,
                    "rule {rule_id} prompt length {chars} exceeds max_prompt_chars={max}"
                )
            }
            PackError::InvalidRegex {
                rule_id,
                pattern,
                message,
            } => {
                write!(f, "rule {rule_id} invalid regex `{pattern}`: {message}")
            }
            PackError::InvalidThreshold { rule_id, message } => {
                write!(f, "rule {rule_id} invalid threshold: {message}")
            }
        }
    }
}

impl std::error::Error for PackError {}

fn default_schema_version() -> String {
    super::protocol::PROTOCOL_VERSION.to_string()
}

fn default_max_rules() -> usize {
    DEFAULT_MAX_RULES
}

fn default_max_prompt_chars() -> usize {
    DEFAULT_MAX_PROMPT_CHARS
}

fn default_max_lag() -> u64 {
    DEFAULT_MAX_LAG
}

fn default_refractory() -> u64 {
    DEFAULT_REFRACTORY_EVENTS
}

fn default_max_fires() -> u32 {
    1
}

fn default_decision_gate_threshold() -> f64 {
    DEFAULT_DECISION_GATE_THRESHOLD
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflexPack {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    pub pack_id: String,
    #[serde(default = "default_max_rules")]
    pub max_rules: usize,
    #[serde(default = "default_max_prompt_chars")]
    pub max_prompt_chars: usize,
    #[serde(default)]
    pub rules: Vec<ReflexRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DecisionGate {
    pub question: String,
    #[serde(default = "default_decision_gate_threshold")]
    pub threshold: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflexRule {
    pub id: String,
    #[serde(default)]
    pub description: String,
    pub condition: Condition,
    pub prompt: String,
    #[serde(default = "default_max_lag")]
    pub max_lag: u64,
    #[serde(default = "default_refractory")]
    pub refractory_events: u64,
    #[serde(default = "default_max_fires")]
    pub max_fires_per_session: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_if: Option<Condition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_gate: Option<DecisionGate>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LexicalScope {
    Event,
    Window,
    Goal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeightedTerm {
    pub term: String,
    pub weight: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MetricField {
    DurationMs,
    ArgsBytes,
    SubthreadCount,
    PresetCount { preset: String },
    CompactionCount,
    TurnCostUsd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Condition {
    EventKind {
        kind: String,
    },
    ToolName {
        tool: String,
    },
    ExitCode {
        code: i32,
    },
    ExitNonZero,
    ArgsRegex {
        pattern: String,
    },
    StdoutRegex {
        pattern: String,
    },
    StderrRegex {
        pattern: String,
    },
    TextRegex {
        pattern: String,
    },
    CwdRegex {
        pattern: String,
    },
    GoalRegex {
        pattern: String,
    },
    ConsecutiveFailures {
        min_count: u32,
        #[serde(default)]
        tool: Option<String>,
    },
    RepeatedErrorSignature {
        min_count: u32,
        window_events: usize,
    },
    TargetChurn {
        min_touches: u32,
        window_events: usize,
    },
    MinSteps {
        min_events: u64,
    },
    LexicalScore {
        terms: Vec<WeightedTerm>,
        threshold: f32,
        scope: LexicalScope,
    },
    Count {
        condition: Box<Condition>,
        min_count: u32,
        within_events: usize,
    },
    Sequence {
        steps: Vec<Condition>,
        within_events: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unless: Option<Box<Condition>>,
    },
    MetricGte {
        field: MetricField,
        value: f64,
    },
    PreCompactionErrorRepeat,
    All {
        conditions: Vec<Condition>,
    },
    Any {
        conditions: Vec<Condition>,
    },
    Not {
        condition: Box<Condition>,
    },
}

#[derive(Debug, Clone)]
pub enum CompiledCondition {
    EventKind(String),
    ToolName(String),
    ExitCode(i32),
    ExitNonZero,
    ArgsRegex(Regex),
    StdoutRegex(Regex),
    StderrRegex(Regex),
    TextRegex(Regex),
    CwdRegex(Regex),
    GoalRegex(Regex),
    ConsecutiveFailures {
        min_count: u32,
        tool: Option<String>,
    },
    RepeatedErrorSignature {
        min_count: u32,
        window_events: usize,
    },
    TargetChurn {
        min_touches: u32,
        window_events: usize,
    },
    MinSteps(u64),
    LexicalScore {
        terms: Vec<(String, f32)>,
        threshold: f32,
        scope: LexicalScope,
    },
    Count {
        condition: Box<CompiledCondition>,
        min_count: u32,
        within_events: usize,
    },
    Sequence {
        steps: Vec<CompiledCondition>,
        within_events: usize,
        unless: Option<Box<CompiledCondition>>,
    },
    MetricGte {
        field: MetricField,
        value: f64,
    },
    PreCompactionErrorRepeat,
    All(Vec<CompiledCondition>),
    Any(Vec<CompiledCondition>),
    Not(Box<CompiledCondition>),
}

#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub id: String,
    pub prompt: String,
    pub max_lag: u64,
    pub refractory_events: u64,
    pub max_fires_per_session: u32,
    pub condition: CompiledCondition,
    pub cancel_if: Option<CompiledCondition>,
    pub decision_gate: Option<DecisionGate>,
}

#[derive(Debug, Clone)]
pub struct CompiledPack {
    pub pack_id: String,
    pub pack_hash: String,
    pub max_prompt_chars: usize,
    pub rules: Vec<CompiledRule>,
}

impl ReflexPack {
    pub fn compile(&self) -> Result<CompiledPack, PackError> {
        if self.schema_version != super::protocol::PROTOCOL_VERSION {
            return Err(PackError::UnsupportedVersion(self.schema_version.clone()));
        }
        if self.pack_id.trim().is_empty() {
            return Err(PackError::EmptyPackId);
        }
        if self.rules.len() > self.max_rules {
            return Err(PackError::TooManyRules {
                count: self.rules.len(),
                max: self.max_rules,
            });
        }

        let mut seen_ids = HashSet::new();
        let mut compiled_rules = Vec::with_capacity(self.rules.len());
        for rule in &self.rules {
            if rule.id.trim().is_empty() {
                return Err(PackError::EmptyRuleId);
            }
            if !seen_ids.insert(rule.id.clone()) {
                return Err(PackError::DuplicateRuleId(rule.id.clone()));
            }
            if rule.prompt.trim().is_empty() {
                return Err(PackError::EmptyPrompt(rule.id.clone()));
            }
            let prompt_chars = rule.prompt.chars().count();
            if prompt_chars > self.max_prompt_chars {
                return Err(PackError::PromptTooLong {
                    rule_id: rule.id.clone(),
                    chars: prompt_chars,
                    max: self.max_prompt_chars,
                });
            }
            let compiled_condition = compile_condition(&rule.id, &rule.condition)?;
            let compiled_cancel_if = rule
                .cancel_if
                .as_ref()
                .map(|cond| compile_condition(&rule.id, cond))
                .transpose()?;
            if let Some(gate) = rule.decision_gate.as_ref() {
                if gate.question.trim().is_empty() {
                    return Err(PackError::InvalidThreshold {
                        rule_id: rule.id.clone(),
                        message: "decision_gate.question must not be empty".to_string(),
                    });
                }
                if !gate.threshold.is_finite() || gate.threshold <= 0.0 || gate.threshold > 1.0 {
                    return Err(PackError::InvalidThreshold {
                        rule_id: rule.id.clone(),
                        message: "decision_gate.threshold must be finite and within (0.0, 1.0]"
                            .to_string(),
                    });
                }
            }
            compiled_rules.push(CompiledRule {
                id: rule.id.clone(),
                prompt: rule.prompt.clone(),
                max_lag: rule.max_lag,
                refractory_events: rule.refractory_events,
                max_fires_per_session: rule.max_fires_per_session,
                condition: compiled_condition,
                cancel_if: compiled_cancel_if,
                decision_gate: rule.decision_gate.clone(),
            });
        }

        let canonical = serde_json::to_vec(self).unwrap_or_default();
        let digest = Sha256::digest(&canonical);
        let pack_hash = format!("{digest:x}");

        Ok(CompiledPack {
            pack_id: self.pack_id.clone(),
            pack_hash,
            max_prompt_chars: self.max_prompt_chars,
            rules: compiled_rules,
        })
    }
}

fn compile_regex(rule_id: &str, pattern: &str) -> Result<Regex, PackError> {
    Regex::new(pattern).map_err(|err| PackError::InvalidRegex {
        rule_id: rule_id.to_string(),
        pattern: pattern.to_string(),
        message: err.to_string(),
    })
}

fn compile_condition(rule_id: &str, condition: &Condition) -> Result<CompiledCondition, PackError> {
    match condition {
        Condition::EventKind { kind } => Ok(CompiledCondition::EventKind(kind.clone())),
        Condition::ToolName { tool } => Ok(CompiledCondition::ToolName(tool.clone())),
        Condition::ExitCode { code } => Ok(CompiledCondition::ExitCode(*code)),
        Condition::ExitNonZero => Ok(CompiledCondition::ExitNonZero),
        Condition::ArgsRegex { pattern } => Ok(CompiledCondition::ArgsRegex(compile_regex(
            rule_id, pattern,
        )?)),
        Condition::StdoutRegex { pattern } => Ok(CompiledCondition::StdoutRegex(compile_regex(
            rule_id, pattern,
        )?)),
        Condition::StderrRegex { pattern } => Ok(CompiledCondition::StderrRegex(compile_regex(
            rule_id, pattern,
        )?)),
        Condition::TextRegex { pattern } => Ok(CompiledCondition::TextRegex(compile_regex(
            rule_id, pattern,
        )?)),
        Condition::CwdRegex { pattern } => Ok(CompiledCondition::CwdRegex(compile_regex(
            rule_id, pattern,
        )?)),
        Condition::GoalRegex { pattern } => Ok(CompiledCondition::GoalRegex(compile_regex(
            rule_id, pattern,
        )?)),
        Condition::ConsecutiveFailures { min_count, tool } => {
            if *min_count == 0 {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "consecutive_failures.min_count must be >= 1".to_string(),
                });
            }
            Ok(CompiledCondition::ConsecutiveFailures {
                min_count: *min_count,
                tool: tool.clone(),
            })
        }
        Condition::RepeatedErrorSignature {
            min_count,
            window_events,
        } => {
            if *min_count == 0 || *window_events == 0 {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "repeated_error_signature min_count and window_events must be >= 1"
                        .to_string(),
                });
            }
            if *window_events > super::state::MAX_WINDOW_EVENTS {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: format!(
                        "repeated_error_signature.window_events ({window_events}) exceeds MAX_WINDOW_EVENTS ({})",
                        super::state::MAX_WINDOW_EVENTS
                    ),
                });
            }
            Ok(CompiledCondition::RepeatedErrorSignature {
                min_count: *min_count,
                window_events: *window_events,
            })
        }
        Condition::TargetChurn {
            min_touches,
            window_events,
        } => {
            if *min_touches == 0 || *window_events == 0 {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "target_churn min_touches and window_events must be >= 1".to_string(),
                });
            }
            if *window_events > super::state::MAX_WINDOW_EVENTS {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: format!(
                        "target_churn.window_events ({window_events}) exceeds MAX_WINDOW_EVENTS ({})",
                        super::state::MAX_WINDOW_EVENTS
                    ),
                });
            }
            Ok(CompiledCondition::TargetChurn {
                min_touches: *min_touches,
                window_events: *window_events,
            })
        }
        Condition::MinSteps { min_events } => Ok(CompiledCondition::MinSteps(*min_events)),
        Condition::LexicalScore {
            terms,
            threshold,
            scope,
        } => {
            if terms.is_empty() || !threshold.is_finite() {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "lexical_score requires non-empty terms and finite threshold"
                        .to_string(),
                });
            }
            let normalized = terms
                .iter()
                .map(|t| (t.term.to_lowercase(), t.weight))
                .collect();
            Ok(CompiledCondition::LexicalScore {
                terms: normalized,
                threshold: *threshold,
                scope: *scope,
            })
        }
        Condition::Count {
            condition,
            min_count,
            within_events,
        } => {
            if *min_count == 0 || *within_events == 0 {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "count min_count and within_events must be >= 1".to_string(),
                });
            }
            if *within_events > super::state::MAX_WINDOW_EVENTS {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: format!(
                        "count.within_events ({within_events}) exceeds MAX_WINDOW_EVENTS ({})",
                        super::state::MAX_WINDOW_EVENTS
                    ),
                });
            }
            let inner = compile_condition(rule_id, condition)?;
            Ok(CompiledCondition::Count {
                condition: Box::new(inner),
                min_count: *min_count,
                within_events: *within_events,
            })
        }
        Condition::Sequence {
            steps,
            within_events,
            unless,
        } => {
            if steps.len() < MIN_SEQUENCE_STEPS || steps.len() > MAX_SEQUENCE_STEPS {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: format!(
                        "sequence.steps length ({}) must be within {MIN_SEQUENCE_STEPS}..={MAX_SEQUENCE_STEPS}",
                        steps.len()
                    ),
                });
            }
            if *within_events == 0 || *within_events > super::state::MAX_WINDOW_EVENTS {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: format!(
                        "sequence.within_events ({within_events}) must be within 1..={}",
                        super::state::MAX_WINDOW_EVENTS
                    ),
                });
            }
            let mut compiled_steps = Vec::with_capacity(steps.len());
            for step in steps {
                compiled_steps.push(compile_condition(rule_id, step)?);
            }
            let compiled_unless = unless
                .as_deref()
                .map(|cond| compile_condition(rule_id, cond).map(Box::new))
                .transpose()?;
            Ok(CompiledCondition::Sequence {
                steps: compiled_steps,
                within_events: *within_events,
                unless: compiled_unless,
            })
        }
        Condition::MetricGte { field, value } => {
            if !value.is_finite() || *value < 0.0 {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "metric_gte.value must be finite and >= 0".to_string(),
                });
            }
            if let MetricField::PresetCount { preset } = field
                && preset.trim().is_empty()
            {
                return Err(PackError::InvalidThreshold {
                    rule_id: rule_id.to_string(),
                    message: "metric_gte preset_count.preset must not be empty".to_string(),
                });
            }
            Ok(CompiledCondition::MetricGte {
                field: field.clone(),
                value: *value,
            })
        }
        Condition::PreCompactionErrorRepeat => Ok(CompiledCondition::PreCompactionErrorRepeat),
        Condition::All { conditions } => {
            let mut compiled = Vec::with_capacity(conditions.len());
            for item in conditions {
                compiled.push(compile_condition(rule_id, item)?);
            }
            Ok(CompiledCondition::All(compiled))
        }
        Condition::Any { conditions } => {
            let mut compiled = Vec::with_capacity(conditions.len());
            for item in conditions {
                compiled.push(compile_condition(rule_id, item)?);
            }
            Ok(CompiledCondition::Any(compiled))
        }
        Condition::Not { condition } => {
            let inner = compile_condition(rule_id, condition)?;
            Ok(CompiledCondition::Not(Box::new(inner)))
        }
    }
}
