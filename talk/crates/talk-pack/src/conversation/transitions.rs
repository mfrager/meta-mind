//! Frame lifecycle transition rules from the design state table.

use crate::conversation::frame::FrameStatus;

/// True when the state table allows a transition from `from` to `to`.
/// Same-state updates are not transitions; callers skip validation when the
/// status does not change.
#[must_use]
pub fn allowed(from: FrameStatus, to: FrameStatus) -> bool {
    if from == to {
        return false;
    }
    match from {
        FrameStatus::Active
        | FrameStatus::Waiting
        | FrameStatus::Ready
        | FrameStatus::Executing => matches!(
            to,
            FrameStatus::Active
                | FrameStatus::Waiting
                | FrameStatus::Ready
                | FrameStatus::Executing
                | FrameStatus::Suspended
                | FrameStatus::Completed
                | FrameStatus::Cancelled
        ),
        FrameStatus::Suspended => matches!(to, FrameStatus::Active | FrameStatus::Cancelled),
        FrameStatus::Completed | FrameStatus::Cancelled => false,
    }
}

/// Same as `allowed`, kept as a named helper for the transition tests.
#[must_use]
pub fn can_transition(from: FrameStatus, to: FrameStatus) -> bool {
    allowed(from, to)
}

/// Validate one state change, returning a clear error message on denial.
/// When `from == to` the status did not change and the check passes.
pub fn validate_transition(from: FrameStatus, to: FrameStatus) -> Result<(), String> {
    if from == to || allowed(from, to) {
        return Ok(());
    }
    Err(format!(
        "invalid frame transition from `{}` to `{}`",
        from.as_str(),
        to.as_str()
    ))
}
