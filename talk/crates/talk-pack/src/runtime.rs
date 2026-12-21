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

/// One message supplied by a client for prompt assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptMessage {
    pub role: String,
    pub content: String,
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

/// VFS file face.
pub trait EnvironmentFiles: Send + Sync {
    fn list(&self, path: &str) -> Result<Vec<String>, VfsError>;
    fn stat(&self, path: &str) -> Result<FileStat, VfsError>;
    fn read(&self, path: &str) -> Result<Vec<u8>, VfsError>;
    fn write(&self, path: &str, data: &[u8]) -> Result<(), VfsError>;
    fn remove(&self, path: &str) -> Result<(), VfsError>;
    fn rename(&self, from: &str, to: &str) -> Result<(), VfsError>;
    fn copy(&self, from: &str, to: &str) -> Result<(), VfsError>;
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
            model,
            host,
            graph_path,
        })
    }
}
