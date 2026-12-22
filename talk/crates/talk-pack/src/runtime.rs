//! Typed Talk faces and the immutable runtime snapshot.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use async_trait::async_trait;
use mm_llm::{DeltaSink, LlmError, LlmRequest, LlmResponse, Message, Usage};
use mm_plugin_core::PluginError;
use vfs_projection::VfsError;

use crate::error::TalkError;

/// One VFS stat result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    pub id: String,
    pub size: usize,
    pub media_type: String,
    pub version: String,
    pub is_dir: bool,
}

/// One stored message in the agent graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    pub id: String,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub seq: u64,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
}

/// One tool result in the model-facing shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub ok: bool,
    pub stdout: String,
    pub error: String,
}

impl ToolResult {
    #[must_use]
    pub fn success(stdout: impl Into<String>) -> Self {
        Self {
            ok: true,
            stdout: stdout.into(),
            error: String::new(),
        }
    }

    #[must_use]
    pub fn failure(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            stdout: String::new(),
            error: error.into(),
        }
    }

    #[must_use]
    pub fn model_content(&self) -> String {
        if self.ok {
            serde_json::json!({"ok": true, "stdout": self.stdout}).to_string()
        } else {
            serde_json::json!({"ok": false, "error": self.error}).to_string()
        }
    }
}

/// A model-facing dotted data path. RDF identifiers stay internal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataPath(String);

impl DataPath {
    #[must_use]
    pub fn new(path: impl Into<String>) -> Self {
        Self(path.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for DataPath {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// One item in a `data` batch. The model sees only `key` and `value`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataBatchItem {
    Set { key: String, value: String },
    Delete { key: String },
}

/// A value node with its update revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataValue {
    pub path: DataPath,
    pub value: String,
    pub revision: u64,
}

/// A data node kind: directory or value, never both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataNodeKind {
    Directory,
    Value,
}

/// One data node in a tree listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataNode {
    pub path: DataPath,
    pub kind: DataNodeKind,
    pub description: Option<String>,
}

/// A read-only view of the whole data tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DataSnapshot {
    pub revision: u64,
    pub nodes: Vec<DataNode>,
    pub values: Vec<DataValue>,
}

/// Result of one atomic data batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataApplyResult {
    pub revision: u64,
    pub ok: bool,
    pub failed_index: Option<usize>,
    pub path: Option<String>,
    pub error: Option<String>,
}

/// Task identifier. The registry owns the value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TaskId(String);

impl TaskId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TaskId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Task kind in the shared task registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskKind {
    Turn,
    Request,
    Schedule,
    Shell,
}

impl TaskKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Turn => "turn",
            TaskKind::Request => "request",
            TaskKind::Schedule => "schedule",
            TaskKind::Shell => "shell",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "turn" => TaskKind::Turn,
            "request" => TaskKind::Request,
            "schedule" => TaskKind::Schedule,
            "shell" => TaskKind::Shell,
            _ => return None,
        })
    }
}

/// Task lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl TaskStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Queued => "queued",
            TaskStatus::Running => "running",
            TaskStatus::Completed => "completed",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "cancelled",
            TaskStatus::Interrupted => "interrupted",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "queued" => TaskStatus::Queued,
            "running" => TaskStatus::Running,
            "completed" => TaskStatus::Completed,
            "failed" => TaskStatus::Failed,
            "cancelled" => TaskStatus::Cancelled,
            "interrupted" => TaskStatus::Interrupted,
            _ => return None,
        })
    }

    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskStatus::Completed
                | TaskStatus::Failed
                | TaskStatus::Cancelled
                | TaskStatus::Interrupted
        )
    }

    #[must_use]
    pub fn is_active(self) -> bool {
        matches!(self, TaskStatus::Queued | TaskStatus::Running)
    }
}

/// Task view returned by the task face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSummary {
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
    pub result: Option<String>,
    pub error_code: Option<String>,
    pub error: Option<String>,
    pub protected: bool,
    pub stage: Option<String>,
    pub cancel_reason: Option<String>,
}

/// Stable error codes for the Talk faces and protocol mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TalkErrorCode {
    DataFailed,
    ContextTooLarge,
    FrameInvalid,
    TaskFailed,
    ScheduleFailed,
    Persistence,
    NotProvided,
}

impl TalkErrorCode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            TalkErrorCode::DataFailed => "data_failed",
            TalkErrorCode::ContextTooLarge => "context_too_large",
            TalkErrorCode::FrameInvalid => "frame_invalid",
            TalkErrorCode::TaskFailed => "task_failed",
            TalkErrorCode::ScheduleFailed => "schedule_failed",
            TalkErrorCode::Persistence => "persistence",
            TalkErrorCode::NotProvided => "not_provided",
        }
    }
}

/// Typed events for one Talk turn.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnEvent {
    TurnStarted {
        session_id: String,
        turn_id: String,
    },
    TextDelta {
        delta: String,
    },
    ToolStarted {
        call_id: String,
        name: String,
        command: String,
    },
    ToolFinished {
        call_id: String,
        ok: bool,
        output: Option<String>,
        error: Option<String>,
    },
    TurnCompleted {
        text: String,
        finish_reason: String,
        steps: usize,
        usage: Option<Usage>,
    },
    TurnFailed {
        code: String,
        message: String,
    },
    TurnCancelled {
        reason: String,
    },
}

impl TurnEvent {
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            TurnEvent::TurnStarted { .. } => "turn.started",
            TurnEvent::TextDelta { .. } => "text.delta",
            TurnEvent::ToolStarted { .. } => "tool.started",
            TurnEvent::ToolFinished { .. } => "tool.finished",
            TurnEvent::TurnCompleted { .. } => "turn.completed",
            TurnEvent::TurnFailed { .. } => "turn.failed",
            TurnEvent::TurnCancelled { .. } => "turn.cancelled",
        }
    }
}

/// Convert Talk usage into the OpenAI token-usage JSON shape.
#[must_use]
pub fn openai_usage_json(usage: Option<Usage>) -> Option<serde_json::Value> {
    usage.map(|usage| {
        serde_json::json!({
            "prompt_tokens": usage.tokens_in,
            "completion_tokens": usage.tokens_out,
            "total_tokens": usage.tokens_in.saturating_add(usage.tokens_out),
        })
    })
}

/// One message supplied by a client or read from the context store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptMessage {
    pub role: String,
    pub content: String,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
}

impl PromptMessage {
    /// A plain message with no tool metadata.
    #[must_use]
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            tool_call_id: None,
            tool_name: None,
        }
    }
}

/// One turn input for the agent loop.
#[derive(Debug, Clone, Default)]
pub struct AgentTurnInput {
    pub message: String,
    pub history: Option<Vec<PromptMessage>>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
}

impl AgentTurnInput {
    #[must_use]
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }
}

/// User profile face.
pub trait IdentityService: Send + Sync {
    fn read_name(&self) -> Result<Option<String>, TalkError>;
    fn write_name(&self, name: &str) -> Result<(), TalkError>;
    fn profile_turtle(&self) -> Result<String, TalkError>;
    fn graph_revision(&self) -> u64;
}

/// Session and message history face.
pub trait ConversationHistory: Send + Sync {
    fn create_session(&self) -> Result<String, TalkError>;
    fn ensure_session(&self, session_id: &str) -> Result<(), TalkError>;
    fn append_message(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        tool_call_id: Option<&str>,
        tool_name: Option<&str>,
    ) -> Result<StoredMessage, TalkError>;
    fn session_exists(&self, session_id: &str) -> Result<bool, TalkError>;
    fn recent_messages(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, TalkError>;
    fn list_sessions(&self) -> Result<Vec<String>, TalkError>;
    fn read_transcript_turtle(&self, session_id: &str) -> Result<String, TalkError>;
}

/// Options for the read-only `lsinfo` discovery command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LsInfoOptions {
    pub long: bool,
    pub recursive: bool,
    pub depth: Option<usize>,
    pub all: bool,
}

/// VFS file face. The semantic VFS is read-only for the model; writes change
/// persistent data only through the `data` tool.
pub trait EnvironmentFiles: Send + Sync {
    fn list(&self, path: &str) -> Result<Vec<String>, VfsError>;
    fn stat(&self, path: &str) -> Result<FileStat, VfsError>;
    fn read(&self, path: &str) -> Result<Vec<u8>, VfsError>;
    fn write(&self, path: &str, data: &[u8]) -> Result<(), VfsError>;
    fn remove(&self, path: &str) -> Result<(), VfsError>;
    fn rename(&self, from: &str, to: &str) -> Result<(), VfsError>;
    fn copy(&self, from: &str, to: &str) -> Result<(), VfsError>;

    /// Read-only discovery listing with descriptions, caps, and recursion.
    fn lsinfo(&self, path: &str, options: &LsInfoOptions) -> Result<String, VfsError> {
        let _ = (path, options);
        Err(VfsError::Unsupported("lsinfo is not available".into()))
    }

    /// Restricted read-only query over the public graph view.
    fn rdf_query(&self, query: &str) -> Result<String, VfsError> {
        let _ = query;
        Err(VfsError::Unsupported("rdf query is not available".into()))
    }

    /// Read-only relationship traversal for one semantic path.
    fn rdf_traverse(&self, path: &str) -> Result<String, VfsError> {
        let _ = path;
        Err(VfsError::Unsupported("rdf traverse is not available".into()))
    }

    /// Compact read-only description of one semantic path.
    fn rdf_explain(&self, path: &str) -> Result<String, VfsError> {
        let _ = path;
        Err(VfsError::Unsupported("rdf explain is not available".into()))
    }
}

/// Bounded command execution face.
pub trait EnvironmentExec: Send + Sync {
    fn execute(&self, command: &str, deadline: Option<Instant>) -> ToolResult;
}

/// Model tool execution face.
pub trait ToolsExecute: Send + Sync {
    fn execute(&self, name: &str, arguments: &str, deadline: Option<Instant>) -> ToolResult;
}

/// Prompt assembly face.
pub trait PromptAssemble: Send + Sync {
    fn assemble(&self, session_id: &str, user_message: &str) -> Result<Vec<Message>, TalkError>;
    fn assemble_history(
        &self,
        history: &[PromptMessage],
        user_message: &str,
    ) -> Vec<Message>;

    /// Assemble the prompt from the context conversation without adding a new
    /// user message. Used after messages were pushed to the context face.
    fn assemble_context(&self, session_id: &str) -> Result<Vec<Message>, TalkError> {
        self.assemble(session_id, "")
    }

    /// Assemble from one context key while reading frame state for the real
    /// session ID. Used for client-history turns with an ephemeral context key.
    fn assemble_context_for(
        &self,
        session_id: &str,
        context_key: &str,
    ) -> Result<Vec<Message>, TalkError> {
        let _ = session_id;
        self.assemble_context(context_key)
    }

    /// Current dynamic overlay text for one session. Used to refresh the
    /// overlay after frame changes within one turn.
    fn dynamic_overlay(&self, session_id: &str) -> Option<String> {
        let _ = session_id;
        None
    }
}

/// Semantic data tree face. No service logic lives in this boundary.
pub trait DataStore: Send + Sync {
    fn revision(&self) -> u64;
    fn snapshot(&self) -> Result<DataSnapshot, TalkError>;
    fn get(&self, path: &DataPath) -> Result<Option<DataValue>, TalkError>;
    fn apply(&self, items: &[DataBatchItem]) -> Result<DataApplyResult, TalkError>;
}

/// Conversation context face. Ogham implements this in Phase 4.
#[async_trait]
pub trait ContextManage: Send + Sync {
    async fn push_message(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        tool_call_id: Option<&str>,
        tool_name: Option<&str>,
    ) -> Result<(), TalkError>;
    async fn compact(&self, session_id: &str) -> Result<(), TalkError>;
    fn messages(&self, session_id: &str) -> Result<Vec<PromptMessage>, TalkError>;
    async fn recall_fold(&self, fold_id: &str) -> Result<String, TalkError>;
    fn reset_session(&self, session_id: &str) -> Result<(), TalkError>;

    /// Hydrate a persistent session from the RDF transcript once.
    async fn load_session(&self, session_id: &str) -> Result<(), TalkError> {
        let _ = session_id;
        Ok(())
    }

    /// Build an ephemeral conversation for one client-history turn.
    async fn begin_client_history(
        &self,
        key: &str,
        history: &[PromptMessage],
    ) -> Result<(), TalkError> {
        let _ = (key, history);
        Ok(())
    }

    /// Read-only list of fold IDs available through the VFS.
    fn fold_ids(&self) -> Result<Vec<String>, TalkError> {
        Ok(Vec::new())
    }

    /// Short summary for one fold ID.
    fn fold_summary(&self, fold_id: &str) -> Result<Option<String>, TalkError> {
        let _ = fold_id;
        Ok(None)
    }

    /// Read the original content of one fold, synchronously for VFS reads.
    fn read_fold(&self, fold_id: &str) -> Result<String, TalkError> {
        Err(TalkError::NotFound(format!("fold {fold_id}")))
    }
}

/// One frame reference for the read-only VFS frame views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameViewInfo {
    pub id: String,
    pub status: String,
}

/// Conversational frame face over RDF frame storage and session state.
pub trait FramesManage: Send + Sync {
    fn active_frame(&self, session_id: &str) -> Result<Option<serde_json::Value>, TalkError>;
    fn suspended_frames(&self, session_id: &str) -> Result<Vec<serde_json::Value>, TalkError>;
    fn apply_update(&self, session_id: &str, update: &str) -> Result<(), TalkError>;
    fn persist(&self) -> Result<(), TalkError>;

    /// All frames visible through the read-only VFS, across sessions.
    fn frame_views(&self) -> Result<Vec<FrameViewInfo>, TalkError> {
        Ok(Vec::new())
    }

    /// Safe read-only text view of one frame.
    fn read_frame(&self, frame_id: &str) -> Result<String, TalkError> {
        let _ = frame_id;
        Err(TalkError::NotFound("frame".into()))
    }

    /// Last compact frame validation diagnostic, if any.
    fn last_diagnostic(&self) -> Option<String> {
        None
    }
}

/// Shared task registry face.
pub trait TasksManage: Send + Sync {
    fn create_task(
        &self,
        kind: TaskKind,
        session_id: Option<&str>,
        parent_id: Option<&TaskId>,
    ) -> Result<TaskId, TalkError>;
    fn cancel_task(&self, id: &TaskId) -> Result<(), TalkError>;
    fn list_tasks(&self, scope: &str) -> Result<Vec<TaskSummary>, TalkError>;

    fn get_task(&self, id: &TaskId) -> Result<Option<TaskSummary>, TalkError> {
        let _ = id;
        Ok(None)
    }

    fn start_task(&self, id: &TaskId) -> Result<(), TalkError> {
        let _ = id;
        Ok(())
    }

    fn complete_task(&self, id: &TaskId, result: &str) -> Result<(), TalkError> {
        let _ = (id, result);
        Ok(())
    }

    fn fail_task(&self, id: &TaskId, code: &str, message: &str) -> Result<(), TalkError> {
        let _ = (id, code, message);
        Ok(())
    }

    fn ps_report(&self, arguments: &str, session_id: Option<&str>) -> Result<String, TalkError> {
        let _ = (arguments, session_id);
        Err(TalkError::Runtime("task process views are not available".into()))
    }

    fn kill_command(&self, arguments: &str, session_id: Option<&str>) -> Result<String, TalkError> {
        let _ = (arguments, session_id);
        Err(TalkError::Runtime("task process commands are not available".into()))
    }

    fn process_view(&self, view: &str) -> Result<String, TalkError> {
        let _ = view;
        Err(TalkError::Runtime("task process views are not available".into()))
    }
}

/// Shutdown hooks for one Talk runtime: cancel task children and stop the
/// scheduler driver. Phase 7 wires these to server shutdown.
pub struct ShutdownHooks {
    tasks: Arc<crate::tasks::TaskRegistry>,
    scheduler: Mutex<Option<Arc<crate::scheduler::SchedulerStopHandle>>>,
}

impl ShutdownHooks {
    #[must_use]
    pub fn new(
        tasks: Arc<crate::tasks::TaskRegistry>,
        scheduler: Option<Arc<crate::scheduler::SchedulerStopHandle>>,
    ) -> Self {
        Self {
            tasks,
            scheduler: Mutex::new(scheduler),
        }
    }

    /// Register the running scheduler stop handle.
    pub fn set_scheduler_stop(
        &self,
        handle: Arc<crate::scheduler::SchedulerStopHandle>,
    ) -> Result<(), TalkError> {
        let mut slot = self
            .scheduler
            .lock()
            .map_err(|_| TalkError::Runtime("shutdown hooks lock is poisoned".into()))?;
        *slot = Some(handle);
        Ok(())
    }

    /// True when the scheduler driver is registered and stopped.
    #[must_use]
    pub fn scheduler_stopped(&self) -> bool {
        self.scheduler
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .is_some_and(|handle| handle.is_stopped())
    }

    /// Stop the scheduler driver and cancel all active task children. Persisted
    /// schedules stay in the data graph.
    pub fn shutdown(&self, reason: &str) -> Result<(), TalkError> {
        let handle = self
            .scheduler
            .lock()
            .map_err(|_| TalkError::Runtime("shutdown hooks lock is poisoned".into()))?
            .clone();
        if let Some(handle) = handle {
            handle.stop();
        }
        self.tasks.cancel_all(reason)
    }
}

/// Scheduler face.
pub trait SchedulesManage: Send + Sync {
    fn list_schedules(&self) -> Result<Vec<String>, TalkError>;
    fn cancel_schedule(&self, id: &str) -> Result<(), TalkError>;
    fn next_run(&self, id: &str) -> Result<Option<String>, TalkError>;

    fn execute_command(&self, command: &str) -> Result<String, TalkError> {
        let _ = command;
        Err(TalkError::Runtime("scheduler is not available".into()))
    }

    fn show_schedule(&self, id: &str) -> Result<String, TalkError> {
        let _ = id;
        Err(TalkError::Runtime("scheduler is not available".into()))
    }

    fn schedule_view(&self, view: &str) -> Result<String, TalkError> {
        let _ = view;
        Err(TalkError::Runtime("scheduler views are not available".into()))
    }

    fn is_enabled(&self) -> bool {
        true
    }
}

/// LLM streaming face.
#[async_trait]
pub trait LlmComplete: Send + Sync {
    async fn complete_stream(
        &self,
        request: &LlmRequest,
        sink: &mut dyn DeltaSink,
    ) -> Result<LlmResponse, LlmError>;
}

/// Callback for live turn events. The loop calls it as each event happens.
pub type TurnEventFn = Arc<dyn Fn(TurnEvent) + Send + Sync>;

/// Agent turn face.
#[async_trait]
pub trait AgentManage: Send + Sync {
    async fn run_turn(&self, session_id: &str, message: &str) -> Vec<TurnEvent>;
    async fn run_turn_with_cancel(
        &self,
        session_id: &str,
        message: &str,
        cancel: Arc<AtomicBool>,
    ) -> Vec<TurnEvent>;

    /// Run one turn with a caller-chosen turn id and live event callback.
    async fn run_turn_with_events(
        &self,
        session_id: &str,
        turn_id: &str,
        message: &str,
        cancel: Arc<AtomicBool>,
        emit: TurnEventFn,
    ) -> Vec<TurnEvent>;

    /// Run one turn with optional client history and generation options.
    async fn run_turn_with_input(
        &self,
        session_id: &str,
        turn_id: &str,
        input: AgentTurnInput,
        cancel: Arc<AtomicBool>,
        emit: TurnEventFn,
    ) -> Vec<TurnEvent>;
}

/// Non-secret health information from the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeHealth {
    pub model: String,
    pub host: String,
    pub graph_path: PathBuf,
    pub graph_revision: u64,
}

/// Frozen typed faces for one Talk process.
pub struct TalkRuntime {
    pub identity: Arc<dyn IdentityService>,
    pub history: Arc<dyn ConversationHistory>,
    pub files: Arc<dyn EnvironmentFiles>,
    pub exec: Arc<dyn EnvironmentExec>,
    pub prompt: Arc<dyn PromptAssemble>,
    pub llm: Arc<dyn LlmComplete>,
    pub tools: Arc<dyn ToolsExecute>,
    pub agent: Arc<dyn AgentManage>,
    pub data: Arc<dyn DataStore>,
    pub context: Arc<dyn ContextManage>,
    pub frames: Arc<dyn FramesManage>,
    pub tasks: Arc<dyn TasksManage>,
    pub schedules: Arc<dyn SchedulesManage>,
    pub model: String,
    pub host: String,
    pub graph_path: PathBuf,
}

impl TalkRuntime {
    #[must_use]
    pub fn graph_revision(&self) -> u64 {
        self.identity.graph_revision()
    }

    #[must_use]
    pub fn health(&self) -> RuntimeHealth {
        RuntimeHealth {
            model: self.model.clone(),
            host: self.host.clone(),
            graph_path: self.graph_path.clone(),
            graph_revision: self.graph_revision(),
        }
    }
}

#[derive(Default)]
struct BuilderInner {
    identity: Option<Arc<dyn IdentityService>>,
    history: Option<Arc<dyn ConversationHistory>>,
    files: Option<Arc<dyn EnvironmentFiles>>,
    exec: Option<Arc<dyn EnvironmentExec>>,
    prompt: Option<Arc<dyn PromptAssemble>>,
    llm: Option<Arc<dyn LlmComplete>>,
    tools: Option<Arc<dyn ToolsExecute>>,
    agent: Option<Arc<dyn AgentManage>>,
    data_store: Option<Arc<dyn DataStore>>,
    rdf_store: Option<Arc<crate::rdf::RdfStore>>,
    context: Option<Arc<dyn ContextManage>>,
    frames: Option<Arc<dyn FramesManage>>,
    tasks: Option<Arc<dyn TasksManage>>,
    task_registry: Option<Arc<crate::tasks::TaskRegistry>>,
    request_tool: Option<Arc<crate::tasks::request::RequestTool>>,
    schedules: Option<Arc<dyn SchedulesManage>>,
    scheduler_service: Option<Arc<crate::scheduler::SchedulerService>>,
}

/// Collects typed faces during plugin `apply`, then freezes once.
#[derive(Clone, Default)]
pub struct TalkRuntimeBuilder {
    inner: Arc<Mutex<BuilderInner>>,
}

impl TalkRuntimeBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, BuilderInner>, PluginError> {
        self.inner
            .lock()
            .map_err(|_| PluginError::BadConfig("runtime builder lock is poisoned".into()))
    }

    fn set<T: ?Sized>(
        slot: &mut Option<Arc<T>>,
        value: Arc<T>,
        name: &str,
    ) -> Result<(), PluginError> {
        if slot.is_some() {
            return Err(PluginError::BadConfig(format!("{name} is already set")));
        }
        *slot = Some(value);
        Ok(())
    }

    fn get<T: ?Sized>(slot: &Option<Arc<T>>, name: &str) -> Result<Arc<T>, PluginError> {
        slot.clone()
            .ok_or_else(|| PluginError::MissingRequirement(name.to_string()))
    }

    pub fn set_identity(&self, face: Arc<dyn IdentityService>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.identity, face, "identity.service")
    }

    pub fn set_history(&self, face: Arc<dyn ConversationHistory>) -> Result<(), PluginError> {
        Self::set(
            &mut self.lock()?.history,
            face,
            "conversation.history",
        )
    }

    pub fn set_files(&self, face: Arc<dyn EnvironmentFiles>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.files, face, "environment.files")
    }

    pub fn set_exec(&self, face: Arc<dyn EnvironmentExec>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.exec, face, "environment.exec")
    }

    pub fn set_prompt(&self, face: Arc<dyn PromptAssemble>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.prompt, face, "prompt.assemble")
    }

    pub fn set_llm(&self, face: Arc<dyn LlmComplete>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.llm, face, "llm.complete")
    }

    pub fn set_tools(&self, face: Arc<dyn ToolsExecute>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.tools, face, "tools.execute")
    }

    pub fn set_agent(&self, face: Arc<dyn AgentManage>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.agent, face, "agent.manage")
    }

    pub fn set_data_store(&self, face: Arc<dyn DataStore>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.data_store, face, "data.store")
    }

    pub fn set_rdf_store(&self, store: Arc<crate::rdf::RdfStore>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.rdf_store, store, "rdf.store")
    }

    pub fn rdf_store(&self) -> Result<Arc<crate::rdf::RdfStore>, PluginError> {
        Self::get(&self.lock()?.rdf_store, "rdf.store")
    }

    pub fn set_context(&self, face: Arc<dyn ContextManage>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.context, face, "context.manage")
    }

    pub fn set_frames(&self, face: Arc<dyn FramesManage>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.frames, face, "frames.manage")
    }

    pub fn set_tasks(&self, face: Arc<dyn TasksManage>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.tasks, face, "tasks.manage")
    }

    pub fn set_task_registry(
        &self,
        registry: Arc<crate::tasks::TaskRegistry>,
    ) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.task_registry, registry, "tasks.registry")
    }

    pub fn task_registry(&self) -> Result<Arc<crate::tasks::TaskRegistry>, PluginError> {
        Self::get(&self.lock()?.task_registry, "tasks.registry")
    }

    pub fn set_schedules(&self, face: Arc<dyn SchedulesManage>) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.schedules, face, "schedules.manage")
    }

    pub fn set_scheduler_service(
        &self,
        service: Arc<crate::scheduler::SchedulerService>,
    ) -> Result<(), PluginError> {
        Self::set(
            &mut self.lock()?.scheduler_service,
            service,
            "scheduler.service",
        )
    }

    pub fn scheduler_service(
        &self,
    ) -> Result<Arc<crate::scheduler::SchedulerService>, PluginError> {
        Self::get(&self.lock()?.scheduler_service, "scheduler.service")
    }

    pub fn set_request_tool(
        &self,
        tool: Arc<crate::tasks::request::RequestTool>,
    ) -> Result<(), PluginError> {
        Self::set(&mut self.lock()?.request_tool, tool, "request.tool")
    }

    pub fn request_tool(&self) -> Result<Arc<crate::tasks::request::RequestTool>, PluginError> {
        Self::get(&self.lock()?.request_tool, "request.tool")
    }

    pub fn identity(&self) -> Result<Arc<dyn IdentityService>, PluginError> {
        Self::get(&self.lock()?.identity, "identity.service")
    }

    pub fn history(&self) -> Result<Arc<dyn ConversationHistory>, PluginError> {
        Self::get(&self.lock()?.history, "conversation.history")
    }

    pub fn files(&self) -> Result<Arc<dyn EnvironmentFiles>, PluginError> {
        Self::get(&self.lock()?.files, "environment.files")
    }

    pub fn prompt(&self) -> Result<Arc<dyn PromptAssemble>, PluginError> {
        Self::get(&self.lock()?.prompt, "prompt.assemble")
    }

    pub fn llm(&self) -> Result<Arc<dyn LlmComplete>, PluginError> {
        Self::get(&self.lock()?.llm, "llm.complete")
    }

    pub fn tools(&self) -> Result<Arc<dyn ToolsExecute>, PluginError> {
        Self::get(&self.lock()?.tools, "tools.execute")
    }

    pub fn data_store(&self) -> Result<Arc<dyn DataStore>, PluginError> {
        Self::get(&self.lock()?.data_store, "data.store")
    }

    pub fn context(&self) -> Result<Arc<dyn ContextManage>, PluginError> {
        Self::get(&self.lock()?.context, "context.manage")
    }

    pub fn frames(&self) -> Result<Arc<dyn FramesManage>, PluginError> {
        Self::get(&self.lock()?.frames, "frames.manage")
    }

    pub fn tasks(&self) -> Result<Arc<dyn TasksManage>, PluginError> {
        Self::get(&self.lock()?.tasks, "tasks.manage")
    }

    pub fn schedules(&self) -> Result<Arc<dyn SchedulesManage>, PluginError> {
        Self::get(&self.lock()?.schedules, "schedules.manage")
    }

    /// Freeze the builder into one runtime snapshot. Missing faces fail loud.
    pub fn freeze(
        &self,
        model: String,
        host: String,
        graph_path: PathBuf,
    ) -> Result<TalkRuntime, TalkError> {
        let inner = self
            .lock()
            .map_err(|error| TalkError::Runtime(error.to_string()))?;
        let missing = |name: &str| TalkError::Runtime(format!("missing face: {name}"));
        Ok(TalkRuntime {
            identity: inner
                .identity
                .clone()
                .ok_or_else(|| missing("identity.service"))?,
            history: inner
                .history
                .clone()
                .ok_or_else(|| missing("conversation.history"))?,
            files: inner
                .files
                .clone()
                .ok_or_else(|| missing("environment.files"))?,
            exec: inner
                .exec
                .clone()
                .ok_or_else(|| missing("environment.exec"))?,
            prompt: inner
                .prompt
                .clone()
                .ok_or_else(|| missing("prompt.assemble"))?,
            llm: inner
                .llm
                .clone()
                .ok_or_else(|| missing("llm.complete"))?,
            tools: inner
                .tools
                .clone()
                .ok_or_else(|| missing("tools.execute"))?,
            agent: inner
                .agent
                .clone()
                .ok_or_else(|| missing("agent.manage"))?,
            data: inner
                .data_store
                .clone()
                .ok_or_else(|| missing("data.store"))?,
            context: inner
                .context
                .clone()
                .ok_or_else(|| missing("context.manage"))?,
            frames: inner
                .frames
                .clone()
                .ok_or_else(|| missing("frames.manage"))?,
            tasks: inner
                .tasks
                .clone()
                .ok_or_else(|| missing("tasks.manage"))?,
            schedules: inner
                .schedules
                .clone()
                .ok_or_else(|| missing("schedules.manage"))?,
            model,
            host,
            graph_path,
        })
    }
}
