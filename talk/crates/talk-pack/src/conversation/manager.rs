//! Frame manager: active frame, bounded suspended stack, archive, and modes.

use std::collections::BTreeMap;
use std::fmt;

use crate::conversation::frame::{
    new_frame_id, same_goal, validate_fields, ConversationFrame, FrameLimits, FrameStatus,
    NextAction, MAX_CONTEXT_REFS,
};
use crate::conversation::planner::{FrameMode, FrameUpdate};
use crate::conversation::questions::{self, AnswerContext};
use crate::conversation::transitions;

/// Frame validation, lookup, and stack errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    Invalid(String),
    NotFound(String),
    StackFull(String),
}

impl fmt::Display for FrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Invalid(message) | FrameError::NotFound(message) => {
                formatter.write_str(message)
            }
            FrameError::StackFull(message) => write!(formatter, "suspended stack is full: {message}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Frame state for one session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFrames {
    pub active: Option<ConversationFrame>,
    pub suspended: Vec<ConversationFrame>,
    pub archive: Vec<ConversationFrame>,
}

/// All frame state keyed by session ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameState {
    pub sessions: BTreeMap<String, SessionFrames>,
}

impl FrameState {
    #[must_use]
    pub fn session(&self, session_id: &str) -> Option<&SessionFrames> {
        self.sessions.get(session_id)
    }

    #[must_use]
    pub fn active(&self, session_id: &str) -> Option<&ConversationFrame> {
        self.sessions.get(session_id).and_then(|s| s.active.as_ref())
    }

    #[must_use]
    pub fn suspended(&self, session_id: &str) -> Vec<&ConversationFrame> {
        self.sessions
            .get(session_id)
            .map(|s| s.suspended.iter().collect())
            .unwrap_or_default()
    }

    #[must_use]
    pub fn archive(&self, session_id: &str) -> Vec<&ConversationFrame> {
        self.sessions
            .get(session_id)
            .map(|s| s.archive.iter().collect())
            .unwrap_or_default()
    }

    /// Every frame in active, suspended, and archive lists.
    #[must_use]
    pub fn all_frames(&self) -> Vec<&ConversationFrame> {
        let mut frames = Vec::new();
        for session in self.sessions.values() {
            if let Some(active) = &session.active {
                frames.push(active);
            }
            frames.extend(session.suspended.iter());
            frames.extend(session.archive.iter());
        }
        frames
    }

    #[must_use]
    pub fn find_frame(&self, frame_id: &str) -> Option<&ConversationFrame> {
        self.all_frames().into_iter().find(|frame| frame.id == frame_id)
    }

    /// Mutable frame lookup across active, suspended, and archive lists.
    pub fn find_frame_mut(&mut self, frame_id: &str) -> Option<&mut ConversationFrame> {
        for session in self.sessions.values_mut() {
            if let Some(active) = &mut session.active {
                if active.id == frame_id {
                    return Some(active);
                }
            }
            if let Some(frame) = session.suspended.iter_mut().find(|frame| frame.id == frame_id) {
                return Some(frame);
            }
            if let Some(frame) = session.archive.iter_mut().find(|frame| frame.id == frame_id) {
                return Some(frame);
            }
        }
        None
    }

    /// Apply one parsed update to a copy of the session state. The stored state
    /// changes only when the whole update validates.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        session_id: &str,
        update: &FrameUpdate,
        limits: &FrameLimits,
        archive_enabled: bool,
        now: u64,
        answers: &AnswerContext,
        context_refs: &[String],
    ) -> Result<ConversationFrame, FrameError> {
        let mut session = self.sessions.get(session_id).cloned().unwrap_or_default();

        // A terminal frame can never be updated again.
        if let Some(frame_id) = &update.frame_id {
            let in_archive = session.archive.iter().any(|frame| frame.id == *frame_id);
            let known_live = session
                .active
                .as_ref()
                .is_some_and(|frame| frame.id == *frame_id)
                || session.suspended.iter().any(|frame| frame.id == *frame_id);
            if in_archive && !known_live {
                return Err(FrameError::Invalid(format!(
                    "frame {frame_id} is terminal and cannot return to active"
                )));
            }
        }

        let mut changed = match update.mode {
            FrameMode::NewFrame => new_frame(
                &mut session,
                session_id,
                update,
                limits,
                archive_enabled,
                now,
                answers,
            )?,
            FrameMode::ContinueFrame => {
                continue_frame(&mut session, update, limits, archive_enabled, now, answers)?
            }
            FrameMode::InterruptFrame => interrupt_frame(
                &mut session,
                session_id,
                update,
                limits,
                archive_enabled,
                now,
                answers,
            )?,
        };
        let bounded: Vec<String> = context_refs
            .iter()
            .rev()
            .take(MAX_CONTEXT_REFS)
            .rev()
            .cloned()
            .collect();
        changed.context_refs = bounded.clone();
        for frame in session
            .active
            .iter_mut()
            .chain(session.suspended.iter_mut())
            .chain(session.archive.iter_mut())
            .filter(|frame| frame.id == changed.id)
        {
            frame.context_refs = bounded.clone();
        }
        self.sessions.insert(session_id.to_string(), session);
        Ok(changed)
    }
}

fn new_frame(
    session: &mut SessionFrames,
    session_id: &str,
    update: &FrameUpdate,
    limits: &FrameLimits,
    archive_enabled: bool,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    let goal = update
        .goal
        .as_deref()
        .ok_or_else(|| FrameError::Invalid("new_frame requires a non-empty goal".into()))?;
    if update
        .status
        .is_some_and(|status| status.is_terminal() || status == FrameStatus::Suspended)
    {
        return Err(FrameError::Invalid(
            "new_frame cannot start in a terminal or suspended state".into(),
        ));
    }
    if let Some(active) = &session.active {
        if same_goal(&active.goal, goal) {
            // The same objective updates the existing active frame.
            return update_active(session, update, limits, archive_enabled, now, answers);
        }
        suspend_active(session, limits, now)?;
    }
    start_new(session, session_id, update, limits, now, answers)
}

fn continue_frame(
    session: &mut SessionFrames,
    update: &FrameUpdate,
    limits: &FrameLimits,
    archive_enabled: bool,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    if let Some(frame_id) = &update.frame_id {
        match &session.active {
            Some(active) if active.id == *frame_id => {}
            Some(active) => {
                return Err(FrameError::Invalid(format!(
                    "active frame is {}, not {frame_id}",
                    active.id
                )));
            }
            None => {
                return Err(FrameError::Invalid(format!(
                    "no active frame matches {frame_id}"
                )));
            }
        }
    }
    update_active(session, update, limits, archive_enabled, now, answers)
}

#[allow(clippy::too_many_arguments)]
fn interrupt_frame(
    session: &mut SessionFrames,
    session_id: &str,
    update: &FrameUpdate,
    limits: &FrameLimits,
    archive_enabled: bool,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    let wants_cancel = update.status == Some(FrameStatus::Cancelled)
        || update.next == Some(NextAction::Cancel);
    if wants_cancel {
        return cancel_target(session, update, archive_enabled, now);
    }
    let wants_complete = update.status == Some(FrameStatus::Completed)
        || update.next == Some(NextAction::Complete);
    if wants_complete {
        return complete_active(session, update, limits, archive_enabled, now, answers);
    }

    let resume_target = update
        .next
        .as_ref()
        .and_then(NextAction::resume_target)
        .map(str::to_string)
        .or_else(|| {
            let frame_id = update.frame_id.as_deref()?;
            let suspended = session.suspended.iter().any(|frame| frame.id == frame_id);
            (suspended
                && (update.status == Some(FrameStatus::Active)
                    || update.goal.is_none() && update.status.is_none()))
            .then(|| frame_id.to_string())
        });
    if let Some(target) = resume_target {
        return resume_frame(session, &target, update, limits, now, answers);
    }

    if let Some(goal) = update.goal.as_deref() {
        let differs = session
            .active
            .as_ref()
            .is_some_and(|active| !same_goal(&active.goal, goal));
        if session.active.is_none() || differs {
            if session.active.is_some() {
                suspend_active(session, limits, now)?;
            }
            let mut next_update = update.clone();
            next_update.mode = FrameMode::NewFrame;
            return new_frame(
                session,
                session_id,
                &next_update,
                limits,
                archive_enabled,
                now,
                answers,
            );
        }
    }

    if update.status == Some(FrameStatus::Suspended) || update.next.is_none() && update.goal.is_none() && update.status.is_none() {
        if session.active.is_none() {
            return Err(FrameError::Invalid("no active frame to suspend".into()));
        }
    }

    update_active(session, update, limits, archive_enabled, now, answers)
}

fn start_new(
    session: &mut SessionFrames,
    session_id: &str,
    update: &FrameUpdate,
    limits: &FrameLimits,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    let goal = update
        .goal
        .clone()
        .ok_or_else(|| FrameError::Invalid("a new frame requires a non-empty goal".into()))?;
    let mut frame = ConversationFrame {
        id: new_frame_id(),
        session_id: session_id.to_string(),
        goal: goal.trim().to_string(),
        status: FrameStatus::Active,
        known: Vec::new(),
        missing: Vec::new(),
        next: NextAction::Wait,
        plan: Vec::new(),
        task_ids: Vec::new(),
        result: None,
        archived: false,
        context_refs: Vec::new(),
        created_at: now,
        updated_at: now,
    };
    apply_fields(&mut frame, update, limits, now, answers)?;
    frame.status = update.status.unwrap_or(FrameStatus::Active);
    frame.updated_at = now;
    validate_fields(&frame, limits).map_err(FrameError::Invalid)?;
    session.active = Some(frame.clone());
    Ok(frame)
}

fn update_active(
    session: &mut SessionFrames,
    update: &FrameUpdate,
    limits: &FrameLimits,
    archive_enabled: bool,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    let current = session
        .active
        .clone()
        .ok_or_else(|| FrameError::Invalid("no active frame".into()))?;
    if let Some(frame_id) = &update.frame_id {
        if current.id != *frame_id {
            return Err(FrameError::Invalid(format!(
                "active frame is {}, not {frame_id}",
                current.id
            )));
        }
    }
    let mut frame = current.clone();
    apply_fields(&mut frame, update, limits, now, answers)?;
    let target_status = update.status.unwrap_or(frame.status);
    if target_status != current.status {
        transitions::validate_transition(current.status, target_status)
            .map_err(FrameError::Invalid)?;
    }
    frame.status = target_status;
    frame.updated_at = now;

    match target_status {
        FrameStatus::Suspended => {
            if session.suspended.len() >= limits.max_suspended {
                return Err(FrameError::StackFull(
                    "cannot suspend frame because the suspended stack is full".into(),
                ));
            }
            validate_fields(&frame, limits).map_err(FrameError::Invalid)?;
            session.suspended.push(frame.clone());
            session.active = None;
        }
        FrameStatus::Completed => {
            frame.plan.clear();
            frame.missing.clear();
            frame.updated_at = now;
            archive_frame(session, &mut frame, archive_enabled);
            session.active = None;
        }
        FrameStatus::Cancelled => {
            frame.next = NextAction::Cancel;
            frame.updated_at = now;
            if archive_enabled && frame.has_durable_content() {
                archive_frame(session, &mut frame, archive_enabled);
            }
            session.active = None;
        }
        _ => {
            validate_fields(&frame, limits).map_err(FrameError::Invalid)?;
            session.active = Some(frame.clone());
        }
    }
    Ok(frame)
}

fn suspend_active(
    session: &mut SessionFrames,
    limits: &FrameLimits,
    now: u64,
) -> Result<(), FrameError> {
    let Some(active) = session.active.as_ref() else {
        return Ok(());
    };
    if session.suspended.len() >= limits.max_suspended {
        return Err(FrameError::StackFull(format!(
            "cannot suspend frame {} because the suspended stack is full",
            active.id
        )));
    }
    let mut frame = active.clone();
    frame.status = FrameStatus::Suspended;
    frame.updated_at = now;
    session.suspended.push(frame);
    session.active = None;
    Ok(())
}

fn resume_frame(
    session: &mut SessionFrames,
    frame_id: &str,
    update: &FrameUpdate,
    limits: &FrameLimits,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    if let Some(active) = &session.active {
        if active.id == frame_id {
            return update_active(session, update, limits, true, now, answers);
        }
    }
    let Some(position) = session
        .suspended
        .iter()
        .position(|frame| frame.id == frame_id)
    else {
        return Err(FrameError::NotFound(format!(
            "suspended frame {frame_id} does not exist"
        )));
    };
    let mut resumed = session.suspended.remove(position);
    transitions::validate_transition(resumed.status, FrameStatus::Active)
        .map_err(FrameError::Invalid)?;

    if let Some(active) = session.active.clone() {
        if session.suspended.len() >= limits.max_suspended {
            return Err(FrameError::StackFull(format!(
                "cannot resume {frame_id} because the suspended stack is full"
            )));
        }
        let mut pushed = active;
        pushed.status = FrameStatus::Suspended;
        pushed.updated_at = now;
        session.suspended.push(pushed);
    }
    session.active = None;

    let effective = FrameUpdate {
        mode: FrameMode::ContinueFrame,
        frame_id: Some(resumed.id.clone()),
        goal: update.goal.clone(),
        status: None,
        known: update.known.clone(),
        missing: update.missing.clone(),
        next: match &update.next {
            Some(NextAction::Resume { .. }) | None => None,
            other => other.clone(),
        },
        plan: update.plan.clone(),
    };
    apply_fields(&mut resumed, &effective, limits, now, answers)?;
    resumed.status = FrameStatus::Active;
    resumed.updated_at = now;
    validate_fields(&resumed, limits).map_err(FrameError::Invalid)?;
    session.active = Some(resumed.clone());
    Ok(resumed)
}

fn cancel_target(
    session: &mut SessionFrames,
    update: &FrameUpdate,
    archive_enabled: bool,
    now: u64,
) -> Result<ConversationFrame, FrameError> {
    let frame = if let Some(frame_id) = &update.frame_id {
        if session
            .active
            .as_ref()
            .is_some_and(|active| active.id == *frame_id)
        {
            session
                .active
                .take()
                .ok_or_else(|| FrameError::NotFound(format!("frame {frame_id} does not exist")))?
        } else if let Some(position) = session
            .suspended
            .iter()
            .position(|frame| frame.id == *frame_id)
        {
            session.suspended.remove(position)
        } else {
            return Err(FrameError::NotFound(format!(
                "frame {frame_id} does not exist in this session"
            )));
        }
    } else {
        session
            .active
            .take()
            .ok_or_else(|| FrameError::Invalid("no active frame to cancel".into()))?
    };
    transitions::validate_transition(frame.status, FrameStatus::Cancelled)
        .map_err(FrameError::Invalid)?;
    let mut cancelled = frame;
    cancelled.status = FrameStatus::Cancelled;
    cancelled.next = NextAction::Cancel;
    cancelled.updated_at = now;
    if archive_enabled && cancelled.has_durable_content() {
        archive_frame(session, &mut cancelled, archive_enabled);
    }
    Ok(cancelled)
}

fn complete_active(
    session: &mut SessionFrames,
    update: &FrameUpdate,
    limits: &FrameLimits,
    archive_enabled: bool,
    now: u64,
    answers: &AnswerContext,
) -> Result<ConversationFrame, FrameError> {
    let frame = session
        .active
        .clone()
        .ok_or_else(|| FrameError::Invalid("no active frame to complete".into()))?;
    if let Some(frame_id) = &update.frame_id {
        if frame.id != *frame_id {
            return Err(FrameError::Invalid(format!(
                "active frame is {}, not {frame_id}",
                frame.id
            )));
        }
    }
    transitions::validate_transition(frame.status, FrameStatus::Completed)
        .map_err(FrameError::Invalid)?;
    let mut completed = frame;
    apply_fields(&mut completed, update, limits, now, answers)?;
    completed.status = FrameStatus::Completed;
    completed.plan.clear();
    completed.missing.clear();
    if !matches!(completed.next, NextAction::Complete) {
        completed.next = NextAction::Complete;
    }
    completed.updated_at = now;
    validate_fields(&completed, limits).map_err(FrameError::Invalid)?;
    archive_frame(session, &mut completed, archive_enabled);
    session.active = None;
    Ok(completed)
}

fn archive_frame(session: &mut SessionFrames, frame: &mut ConversationFrame, archive_enabled: bool) {
    if !archive_enabled {
        return;
    }
    frame.archived = true;
    if let Some(existing) = session.archive.iter_mut().find(|item| item.id == frame.id) {
        *existing = frame.clone();
    } else {
        session.archive.push(frame.clone());
    }
}

fn apply_fields(
    frame: &mut ConversationFrame,
    update: &FrameUpdate,
    limits: &FrameLimits,
    now: u64,
    answers: &AnswerContext,
) -> Result<(), FrameError> {
    if let Some(goal) = &update.goal {
        if goal.trim().is_empty() {
            return Err(FrameError::Invalid("frame goal must not be empty".into()));
        }
        frame.goal = goal.trim().to_string();
    }
    if let Some(known) = &update.known {
        frame.known = known.clone();
    }
    if let Some(missing) = &update.missing {
        frame.missing = missing.clone();
    }
    if update.known.is_some() && update.missing.is_none() {
        frame.missing =
            questions::unanswered_missing_with(&frame.missing, &frame.known, answers);
    }
    if let Some(plan) = &update.plan {
        frame.plan = plan.clone();
    }
    if let Some(next) = &update.next {
        frame.next = next.clone();
    } else if questions::is_repeated_question_with(&frame.next, &frame.known, answers) {
        frame.next = NextAction::Wait;
    }
    if questions::is_repeated_question_with(&frame.next, &frame.known, answers) {
        if let Some(question) = questions::asked_question(&frame.next) {
            return Err(FrameError::Invalid(format!(
                "frame asks `{question}`, but the answer is already known"
            )));
        }
    }
    frame.updated_at = now;
    validate_fields(frame, limits).map_err(FrameError::Invalid)?;
    Ok(())
}
