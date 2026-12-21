//! Shared Talk protocol wire types and pure conversions.

#![forbid(unsafe_code)]

pub mod error;
pub mod event;
pub mod ids;
pub mod openai;
pub mod request;
pub mod result;
pub mod sse;

pub use error::{
    default_retryable, normalize_code, status_for_code, ApiError, ErrorEnvelope,
    INVALID_REQUEST,
};
pub use event::*;
pub use ids::is_lowercase_ulid;
pub use request::{
    validate_request, Input, PromptMessage, RawRequest, ValidatedRequest, MAX_HISTORY_BYTES,
    MAX_MESSAGE_BYTES,
};
pub use result::{ToolSummary, TurnResult, Usage};
