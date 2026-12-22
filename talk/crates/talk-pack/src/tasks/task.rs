//! Task record value and identifier helpers.

use crate::runtime::{TaskId, TaskKind, TaskStatus, TaskSummary};

/// One bounded task record held by the registry and task history graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    pub id: TaskId,
    pub kind: TaskKind,
    pub status: TaskStatus,
    pub name: String,
    pub session_id: Option<String>,
    pub parent_id: Option<TaskId>,
    pub schedule_id: Option<String>,
    pub model_profile: Option<String>,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub updated_at: u64,
    pub result: Option<String>,
    pub error_code: Option<String>,
    pub error: Option<String>,
    pub protected: bool,
    pub stage: Option<String>,
    pub cancel_reason: Option<String>,
}

impl TaskRecord {
    #[must_use]
    pub fn summary(&self) -> TaskSummary {
        TaskSummary {
            id: self.id.clone(),
            kind: self.kind,
            status: self.status,
            name: self.name.clone(),
            session_id: self.session_id.clone(),
            parent_id: self.parent_id.clone(),
            schedule_id: self.schedule_id.clone(),
            model_profile: self.model_profile.clone(),
            created_at: self.created_at,
            started_at: self.started_at,
            finished_at: self.finished_at,
            result: self.result.clone(),
            error_code: self.error_code.clone(),
            error: self.error.clone(),
            protected: self.protected,
            stage: self.stage.clone(),
            cancel_reason: self.cancel_reason.clone(),
        }
    }

    #[must_use]
    pub fn cancelable(&self) -> bool {
        !self.protected && self.status.is_active()
    }
}

/// Format a fresh task identifier: `T` followed by a lowercase ULID.
#[must_use]
pub fn new_task_id() -> TaskId {
    TaskId::new(format!("T{}", fresh_ulid()))
}

/// Format a fresh schedule identifier: `S` followed by a lowercase ULID.
#[must_use]
pub fn new_schedule_id() -> String {
    format!("S{}", fresh_ulid())
}

fn fresh_ulid() -> String {
    let mut generator = ulid::Generator::new();
    generator
        .generate()
        .unwrap_or_else(|_| ulid::Ulid::from_datetime(std::time::SystemTime::now()))
        .to_string()
        .to_ascii_lowercase()
}
