//! Conversation frame value types and validation limits.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::config::FramesConfig;

/// Frame identifier: `F` followed by a lowercase ULID.
pub type FrameId = String;

/// One working fact held by a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameFact {
    pub key: String,
    pub value: String,
}

/// Lifecycle state of one conversation frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    Active,
    Waiting,
    Ready,
    Executing,
    Suspended,
    Completed,
    Cancelled,
}

impl FrameStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            FrameStatus::Active => "active",
            FrameStatus::Waiting => "waiting",
            FrameStatus::Ready => "ready",
            FrameStatus::Executing => "executing",
            FrameStatus::Suspended => "suspended",
            FrameStatus::Completed => "completed",
            FrameStatus::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "active" => FrameStatus::Active,
            "waiting" => FrameStatus::Waiting,
            "ready" => FrameStatus::Ready,
            "executing" => FrameStatus::Executing,
            "suspended" => FrameStatus::Suspended,
            "completed" => FrameStatus::Completed,
            "cancelled" => FrameStatus::Cancelled,
            _ => return None,
        })
    }

    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(self, FrameStatus::Completed | FrameStatus::Cancelled)
    }
}

/// Best immediate conversational action for a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextAction {
    Ask { question: String },
    Clarify { question: String },
    Confirm { statement: String },
    Inform { topic: String },
    Execute,
    Delegate,
    Wait,
    Resume { frame_id: FrameId },
    Complete,
    Cancel,
}

impl NextAction {
    /// Short human-readable form for the dynamic overlay and VFS views.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            NextAction::Ask { question } => format!("Ask: {question}"),
            NextAction::Clarify { question } => format!("Clarify: {question}"),
            NextAction::Confirm { statement } => format!("Confirm: {statement}"),
            NextAction::Inform { topic } => format!("Inform: {topic}"),
            NextAction::Execute => "Execute".into(),
            NextAction::Delegate => "Delegate".into(),
            NextAction::Wait => "Wait".into(),
            NextAction::Resume { frame_id } => format!("Resume: {frame_id}"),
            NextAction::Complete => "Complete".into(),
            NextAction::Cancel => "Cancel".into(),
        }
    }

    /// Structured JSON form used for RDF persistence.
    #[must_use]
    pub fn to_storage_json(&self) -> Value {
        match self {
            NextAction::Ask { question } => json!({"action": "ask", "question": question}),
            NextAction::Clarify { question } => json!({"action": "clarify", "question": question}),
            NextAction::Confirm { statement } => {
                json!({"action": "confirm", "statement": statement})
            }
            NextAction::Inform { topic } => json!({"action": "inform", "topic": topic}),
            NextAction::Execute => json!({"action": "execute"}),
            NextAction::Delegate => json!({"action": "delegate"}),
            NextAction::Wait => json!({"action": "wait"}),
            NextAction::Resume { frame_id } => {
                json!({"action": "resume", "frame_id": frame_id})
            }
            NextAction::Complete => json!({"action": "complete"}),
            NextAction::Cancel => json!({"action": "cancel"}),
        }
    }

    /// Parse the structured JSON form used for RDF persistence.
    #[must_use]
    pub fn from_storage_json(value: &Value) -> Option<Self> {
        let action = value.get("action")?.as_str()?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Some(match action {
            "ask" => NextAction::Ask {
                question: text("question")?,
            },
            "clarify" => NextAction::Clarify {
                question: text("question")?,
            },
            "confirm" => NextAction::Confirm {
                statement: text("statement")?,
            },
            "inform" => NextAction::Inform {
                topic: text("topic")?,
            },
            "execute" => NextAction::Execute,
            "delegate" => NextAction::Delegate,
            "wait" => NextAction::Wait,
            "resume" => NextAction::Resume {
                frame_id: text("frame_id")?,
            },
            "complete" => NextAction::Complete,
            "cancel" => NextAction::Cancel,
            _ => return None,
        })
    }

    /// Target frame for a resume action, when present.
    #[must_use]
    pub fn resume_target(&self) -> Option<&str> {
        match self {
            NextAction::Resume { frame_id } => Some(frame_id),
            _ => None,
        }
    }
}

/// Maximum number of conversation range or CCR fold references kept per frame.
pub const MAX_CONTEXT_REFS: usize = 16;

/// One conversation frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationFrame {
    pub id: FrameId,
    pub session_id: String,
    pub goal: String,
    pub status: FrameStatus,
    pub known: Vec<FrameFact>,
    pub missing: Vec<String>,
    pub next: NextAction,
    pub plan: Vec<String>,
    pub task_ids: Vec<String>,
    pub result: Option<String>,
    pub archived: bool,
    pub context_refs: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl ConversationFrame {
    /// Model-facing public view used by the dynamic overlay and VFS.
    #[must_use]
    pub fn public_json(&self) -> Value {
        json!({
            "id": self.id,
            "session_id": self.session_id,
            "goal": self.goal,
            "status": self.status.as_str(),
            "known": self
                .known
                .iter()
                .map(|fact| json!({"key": fact.key, "value": fact.value}))
                .collect::<Vec<_>>(),
            "missing": self.missing,
            "next": self.next.describe(),
            "plan": self.plan,
            "task_ids": self.task_ids,
            "result": self.result,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        })
    }

    /// Compact safe text shown by read-only VFS frame views.
    #[must_use]
    pub fn safe_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Frame: {}\n", self.id));
        out.push_str(&format!("Goal: {}\n", self.goal));
        out.push_str(&format!("Status: {}\n", self.status.as_str()));
        if !self.known.is_empty() {
            out.push_str("Known:\n");
            for fact in &self.known {
                out.push_str(&format!("- {}: {}\n", fact.key, fact.value));
            }
        }
        if !self.missing.is_empty() {
            out.push_str("Missing:\n");
            for item in &self.missing {
                out.push_str(&format!("- {item}\n"));
            }
        }
        out.push_str(&format!("Next: {}\n", self.next.describe()));
        if !self.plan.is_empty() {
            out.push_str("Plan:\n");
            for milestone in &self.plan {
                out.push_str(&format!("- {milestone}\n"));
            }
        }
        if !self.task_ids.is_empty() {
            out.push_str(&format!("Tasks: {}\n", self.task_ids.join(", ")));
        }
        if let Some(result) = &self.result {
            out.push_str(&format!("Result: {result}\n"));
        }
        if !self.context_refs.is_empty() {
            out.push_str(&format!("Context: {}\n", self.context_refs.join(", ")));
        }
        out
    }

    /// True when the frame holds durable decisions worth archiving.
    #[must_use]
    pub fn has_durable_content(&self) -> bool {
        !self.known.is_empty() || !self.task_ids.is_empty()
    }
}

/// Effective frame limits from `[frames]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLimits {
    pub max_suspended: usize,
    pub max_known: usize,
    pub max_missing: usize,
    pub max_plan: usize,
    pub max_goal_chars: usize,
    pub max_update_bytes: usize,
    pub max_plan_item_chars: usize,
}

impl From<&FramesConfig> for FrameLimits {
    fn from(config: &FramesConfig) -> Self {
        Self {
            max_suspended: config.max_suspended,
            max_known: config.max_known,
            max_missing: config.max_missing,
            max_plan: config.max_plan,
            max_goal_chars: config.max_goal_chars,
            max_update_bytes: config.max_update_bytes,
            max_plan_item_chars: 256,
        }
    }
}

/// Current Unix time in seconds.
#[must_use]
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Generate one new frame identifier.
#[must_use]
pub fn new_frame_id() -> FrameId {
    let mut generator = ulid::Generator::new();
    let id = generator
        .generate()
        .unwrap_or_else(|_| ulid::Ulid::from_datetime(SystemTime::now()));
    format!("F{}", id.to_string().to_ascii_lowercase())
}

/// Validate frame field invariants against configured limits.
pub fn validate_fields(frame: &ConversationFrame, limits: &FrameLimits) -> Result<(), String> {
    if frame.goal.trim().is_empty() {
        return Err("frame goal must not be empty".into());
    }
    if frame.goal.chars().count() > limits.max_goal_chars {
        return Err(format!(
            "frame goal is {} characters (limit {})",
            frame.goal.chars().count(),
            limits.max_goal_chars
        ));
    }
    if frame.known.len() > limits.max_known {
        return Err(format!(
            "frame has {} known facts (limit {})",
            frame.known.len(),
            limits.max_known
        ));
    }
    for fact in &frame.known {
        if fact.key.trim().is_empty() {
            return Err("frame known fact key must not be empty".into());
        }
    }
    if frame.missing.len() > limits.max_missing {
        return Err(format!(
            "frame has {} missing items (limit {})",
            frame.missing.len(),
            limits.max_missing
        ));
    }
    if frame.missing.iter().any(|item| item.trim().is_empty()) {
        return Err("frame missing item must not be empty".into());
    }
    if frame.context_refs.len() > MAX_CONTEXT_REFS {
        return Err(format!(
            "frame has {} context references (limit {MAX_CONTEXT_REFS})",
            frame.context_refs.len()
        ));
    }
    if frame.plan.len() > limits.max_plan {
        return Err(format!(
            "frame plan has {} milestones (limit {})",
            frame.plan.len(),
            limits.max_plan
        ));
    }
    for milestone in &frame.plan {
        if milestone.trim().is_empty() {
            return Err("frame plan milestone must not be empty".into());
        }
        if milestone.chars().count() > limits.max_plan_item_chars {
            return Err(format!(
                "frame plan milestone is {} characters (limit {})",
                milestone.chars().count(),
                limits.max_plan_item_chars
            ));
        }
    }
    Ok(())
}

/// True when two goals describe the same objective.
#[must_use]
pub fn same_goal(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}
