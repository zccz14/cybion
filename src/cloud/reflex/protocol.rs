use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const PROTOCOL_VERSION: &str = "reflex/v0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    #[serde(default)]
    pub ts_ms: u64,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum EventKind {
    SessionStart {
        #[serde(default)]
        goal: String,
        #[serde(default)]
        cwd: String,
        #[serde(default)]
        meta: BTreeMap<String, String>,
    },
    UserMessage {
        text: String,
    },
    AssistantTurn {
        #[serde(default)]
        text_tail: String,
        #[serde(default)]
        tool_calls: Vec<String>,
    },
    ToolCall {
        #[serde(default)]
        call_id: String,
        tool: String,
        #[serde(default)]
        args: String,
        #[serde(default)]
        target: Option<String>,
    },
    ToolResult {
        #[serde(default)]
        call_id: String,
        tool: String,
        exit_code: i32,
        #[serde(default)]
        stdout_tail: String,
        #[serde(default)]
        stderr_tail: String,
        #[serde(default)]
        duration_ms: u64,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        call_args: String,
        #[serde(default)]
        args_bytes: usize,
    },
    Compaction {},
    TurnMetrics {
        #[serde(default)]
        subthread_count: u32,
        #[serde(default)]
        preset_counts: BTreeMap<String, u32>,
        #[serde(default)]
        compaction_count: u32,
        #[serde(default)]
        turn_cost_usd_nanos: u64,
    },
    HintFeedback {
        hint_id: String,
        reflex_id: String,
        status: HintFeedbackStatus,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HintFeedbackStatus {
    Delivered,
    DroppedStale,
    ShadowWithheld,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hint {
    pub hint_id: String,
    pub reflex_id: String,
    pub based_on_seq: u64,
    pub max_lag: u64,
    pub prompt: String,
}

impl Hint {
    pub fn is_fresh_at(&self, current_seq: u64) -> bool {
        current_seq.saturating_sub(self.based_on_seq) <= self.max_lag
    }
}

pub fn should_shadow_withhold_session(root_session_key: &str, shadow_rate: f64) -> bool {
    if !shadow_rate.is_finite() || shadow_rate <= 0.0 {
        return false;
    }
    if shadow_rate >= 1.0 {
        return true;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"session::");
    hasher.update(root_session_key.as_bytes());
    let digest = hasher.finalize();
    let sample = u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    let unit = (sample as f64) / (u64::MAX as f64);
    unit < shadow_rate
}

impl EventKind {
    pub fn kind_name(&self) -> &'static str {
        match self {
            EventKind::SessionStart { .. } => "session_start",
            EventKind::UserMessage { .. } => "user_message",
            EventKind::AssistantTurn { .. } => "assistant_turn",
            EventKind::ToolCall { .. } => "tool_call",
            EventKind::ToolResult { .. } => "tool_result",
            EventKind::Compaction {} => "compaction",
            EventKind::TurnMetrics { .. } => "turn_metrics",
            EventKind::HintFeedback { .. } => "hint_feedback",
        }
    }

    pub fn text_body(&self) -> String {
        match self {
            EventKind::SessionStart { goal, cwd, .. } => format!("{goal} {cwd}"),
            EventKind::UserMessage { text } => text.clone(),
            EventKind::AssistantTurn { text_tail, .. } => text_tail.clone(),
            EventKind::ToolCall { tool, args, .. } => format!("{tool} {args}"),
            EventKind::ToolResult {
                tool,
                stdout_tail,
                stderr_tail,
                ..
            } => format!("{tool} {stdout_tail} {stderr_tail}"),
            EventKind::Compaction {}
            | EventKind::TurnMetrics { .. }
            | EventKind::HintFeedback { .. } => String::new(),
        }
    }
}
