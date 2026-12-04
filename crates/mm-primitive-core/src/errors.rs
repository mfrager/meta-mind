//! `PrimitiveError`: every failure maps to a `ResultEnvelope` status
//! and a CLI exit code; none is silently swallowed (§2.9).

/// What can go wrong in or around a primitive.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PrimitiveError {
    /// Unknown primitive id.
    #[error("primitive not found: {0}")]
    NotFound(String),
    /// Descriptor/version mismatch.
    #[error("version mismatch: {0}")]
    VersionMismatch(String),
    /// Resource blob missing after a committed descriptor.
    #[error("resource unavailable: {0}")]
    ResourceUnavailable(String),
    /// Request failed validation.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// Schema/contract check failed.
    #[error("schema violation: {0}")]
    SchemaViolation(String),
    /// Needs a clarification answer (resumable).
    #[error("clarification required: {0}")]
    ClarificationRequired(String),
    /// Caller lacks the grant.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// Budget exhausted.
    #[error("budget exhausted: {0}")]
    BudgetExhausted(String),
    /// Backend execution failed (infrastructure).
    #[error("execution failed: {0}")]
    ExecutionFailed(String),
    /// Independent validation rejected the candidate.
    #[error("validation failed: {0}")]
    ValidationFailed(String),
    /// Contract wiring failed.
    #[error("contract violation: {0}")]
    ContractViolation(String),
    /// Dependency cycle detected.
    #[error("cycle detected: {0}")]
    CycleDetected(String),
    /// Graph deadlock (all remaining nodes blocked).
    #[error("deadlock: {0}")]
    Deadlock(String),
    /// Catch-all.
    #[error("internal: {0}")]
    Internal(String),
}

impl PrimitiveError {
    /// CLI exit code (§2.5): 0 ok, 2 usage, 3 clarification, 4 auth,
    /// 5 verification fail, 6 budget, 7 unavailable.
    #[must_use]
    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::NotFound(_)
            | Self::VersionMismatch(_)
            | Self::ResourceUnavailable(_)
            | Self::CycleDetected(_)
            | Self::Deadlock(_)
            | Self::Internal(_) => 7,
            Self::InvalidRequest(_) | Self::SchemaViolation(_) | Self::ContractViolation(_) => 2,
            Self::ClarificationRequired(_) => 3,
            Self::Unauthorized(_) => 4,
            Self::ValidationFailed(_) | Self::ExecutionFailed(_) => 5,
            Self::BudgetExhausted(_) => 6,
        }
    }

    /// Envelope status for this error.
    #[must_use]
    pub const fn envelope(&self) -> crate::envelope::ResultEnvelope {
        use crate::envelope::ResultEnvelope as E;
        match self {
            Self::ClarificationRequired(_) => E::Clarification,
            Self::Unauthorized(_) => E::Unauthorized,
            Self::NotFound(_)
            | Self::VersionMismatch(_)
            | Self::ResourceUnavailable(_)
            | Self::InvalidRequest(_)
            | Self::SchemaViolation(_)
            | Self::ValidationFailed(_)
            | Self::ContractViolation(_)
            | Self::ExecutionFailed(_)
            | Self::CycleDetected(_)
            | Self::Deadlock(_)
            | Self::Internal(_) => E::Failed,
            Self::BudgetExhausted(_) => E::Failed,
        }
    }
}
