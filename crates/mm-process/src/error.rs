//! Process-pipeline failures with stable machine-readable codes.

/// A process-pipeline failure.
#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    /// A template or step definition is invalid.
    #[error("TEMPLATE_INVALID: {0}")]
    TemplateInvalid(String),
    /// A plan draft or structure is invalid.
    #[error("PLAN_DECODE_INVALID: {0}")]
    PlanDecodeInvalid(String),
    /// A plan cannot compile to a template.
    #[error("PLAN_STRUCTURE_INVALID: {0}")]
    PlanStructureInvalid(String),
    /// The named template, instance, plan, or queue item is unknown.
    #[error("NOT_FOUND: {0}")]
    NotFound(String),
    /// An instance revision changed under the writer.
    #[error("REVISION_CONFLICT: {0}")]
    RevisionConflict(String),
    /// A queue is at its depth cap.
    #[error("QUEUE_FULL: {0}")]
    QueueFull(String),
    /// A step finished without producing a declared binding.
    #[error("PROCESS_BINDING_MISSING: {0}")]
    BindingMissing(String),
    /// A step exceeded its deadline.
    #[error("PROCESS_STEP_TIMEOUT: {0}")]
    StepTimeout(String),
    /// A step or instance failed.
    #[error("PROCESS_FAILED: {0}")]
    Failed(String),
    /// No backend service runtime exists (a plan non-goal).
    #[error("backend_unavailable: {0}")]
    BackendUnavailable(String),
    /// A supervisor already owns a live lease on the instance.
    #[error("SUPERVISOR_BUSY: {0}")]
    SupervisorBusy(String),
    /// New work is disabled by flag.
    #[error("PROCESS_DISABLED: {0}")]
    Disabled(String),
    /// The event store failed.
    #[error("event store: {0}")]
    Store(#[from] mm_agentstream::StoreError),
    /// The turn pipeline failed.
    #[error("turn: {0}")]
    Turn(#[from] mm_cme::CmeError),
    /// A JSON payload could not be encoded or decoded.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// Filesystem failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// The model call failed.
    #[error("llm: {0}")]
    Llm(#[from] mm_llm::LlmError),
    /// Configuration is invalid.
    #[error("config: {0}")]
    Config(String),
}

impl ProcessError {
    /// A stable machine-readable code.
    pub fn code(&self) -> &'static str {
        match self {
            ProcessError::TemplateInvalid(_) => "TEMPLATE_INVALID",
            ProcessError::PlanDecodeInvalid(_) => "PLAN_DECODE_INVALID",
            ProcessError::PlanStructureInvalid(_) => "PLAN_STRUCTURE_INVALID",
            ProcessError::NotFound(_) => "NOT_FOUND",
            ProcessError::RevisionConflict(_) => "REVISION_CONFLICT",
            ProcessError::QueueFull(_) => "QUEUE_FULL",
            ProcessError::BindingMissing(_) => "PROCESS_BINDING_MISSING",
            ProcessError::StepTimeout(_) => "PROCESS_STEP_TIMEOUT",
            ProcessError::Failed(_) => "PROCESS_FAILED",
            ProcessError::BackendUnavailable(_) => "backend_unavailable",
            ProcessError::SupervisorBusy(_) => "SUPERVISOR_BUSY",
            ProcessError::Disabled(_) => "PROCESS_DISABLED",
            ProcessError::Store(_) => "EVENT_STORE",
            ProcessError::Turn(error) => error.code(),
            ProcessError::Json(_) => "JSON",
            ProcessError::Io(_) => "IO",
            ProcessError::Llm(_) => "LLM",
            ProcessError::Config(_) => "CONFIG",
        }
    }
}

/// Result alias.
pub type Result<T, E = ProcessError> = std::result::Result<T, E>;
