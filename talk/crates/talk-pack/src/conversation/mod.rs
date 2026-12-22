//! Conversational Frame Engine: frame model, planner, transitions, manager,
//! question helpers, and RDF frame store.

pub mod frame;
pub mod manager;
pub mod planner;
pub mod questions;
pub mod store;
pub mod transitions;

use std::sync::{Arc, Mutex};

pub use frame::{ConversationFrame, FrameStatus, NextAction};

use crate::config::FramesConfig;
use crate::conversation::frame::{now_secs, FrameLimits};
use crate::conversation::manager::{FrameError, FrameState};
use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{
    ConversationHistory, DataStore, FrameViewInfo, FramesManage, TaskKind, TaskStatus, TasksManage,
};

/// Conversation frame service over the RDF frame graph.
pub struct FrameService {
    rdf: Arc<RdfStore>,
    config: FramesConfig,
    limits: FrameLimits,
    state: Mutex<FrameState>,
    last_diagnostic: Mutex<Option<String>>,
    data: Option<Arc<dyn DataStore>>,
    history: Option<Arc<dyn ConversationHistory>>,
    tasks: Mutex<Option<Arc<dyn TasksManage>>>,
}

impl FrameService {
    /// Open the frame service at the current time. A malformed persisted frame
    /// record fails boot with a clear error.
    pub fn open(rdf: Arc<RdfStore>, config: &FramesConfig) -> Result<Self, TalkError> {
        Self::open_at(rdf, config, now_secs())
    }

    /// Open at a supplied time. Used by retention tests.
    pub fn open_at(
        rdf: Arc<RdfStore>,
        config: &FramesConfig,
        now: u64,
    ) -> Result<Self, TalkError> {
        let limits = FrameLimits::from(config);
        let mut state = FrameState::default();
        let mut purged = false;
        if config.enabled {
            let frames = store::load_frames(rdf.as_ref())?;
            for frame in frames {
                let retained = if frame.status.is_terminal() {
                    config.archive_completed
                        && now.saturating_sub(frame.updated_at) <= config.completed_retention_seconds
                } else {
                    true
                };
                if !retained {
                    purged = true;
                    continue;
                }
                place_loaded_frame(&mut state, frame, config)?;
            }
            for session in state.sessions.values_mut() {
                session
                    .suspended
                    .sort_by(|left, right| (left.updated_at, &left.id).cmp(&(right.updated_at, &right.id)));
            }
        }
        let service = Self {
            rdf,
            config: config.clone(),
            limits,
            state: Mutex::new(state),
            last_diagnostic: Mutex::new(None),
            data: None,
            history: None,
            tasks: Mutex::new(None),
        };
        if purged {
            service.persist()?;
        }
        Ok(service)
    }

    /// Attach the data tree and conversation history faces so question helpers
    /// can avoid asking facts that are already known in those sources.
    #[must_use]
    pub fn with_sources(
        mut self,
        data: Option<Arc<dyn DataStore>>,
        history: Option<Arc<dyn ConversationHistory>>,
    ) -> Self {
        self.data = data;
        self.history = history;
        self
    }

    /// Attach the task registry so `delegate` creates a linked request task.
    #[must_use]
    pub fn with_tasks(self, tasks: Arc<dyn TasksManage>) -> Self {
        self.attach_tasks(tasks);
        self
    }

    /// Attach the task registry after construction (plugin order support).
    pub fn attach_tasks(&self, tasks: Arc<dyn TasksManage>) {
        if let Ok(mut slot) = self.tasks.lock() {
            *slot = Some(tasks);
        }
    }


    fn refresh_task_links(&self) -> Result<(), TalkError> {
        let tasks = self
            .tasks
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        let Some(tasks) = tasks else {
            return Ok(());
        };
        let now = now_secs();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        let mut next = guard.clone();
        let mut changed = false;
        for session in next.sessions.values_mut() {
            for frame in session
                .active
                .iter_mut()
                .chain(session.suspended.iter_mut())
                .chain(session.archive.iter_mut())
            {
                if frame.task_ids.is_empty() {
                    continue;
                }
                for task_id in &frame.task_ids {
                    let Ok(Some(task)) = tasks.get_task(&crate::runtime::TaskId::new(task_id.clone())) else {
                        continue;
                    };
                    if !task.status.is_terminal() {
                        continue;
                    }
                    let result = match task.status {
                        TaskStatus::Completed => task
                            .result
                            .clone()
                            .or_else(|| Some("completed".into())),
                        TaskStatus::Failed => Some(
                            task.error
                                .clone()
                                .or(task.error_code.clone())
                                .unwrap_or_else(|| "failed".into()),
                        ),
                        TaskStatus::Cancelled => Some(
                            task.cancel_reason
                                .clone()
                                .unwrap_or_else(|| "cancelled".into()),
                        ),
                        TaskStatus::Interrupted => Some(
                            task.error
                                .clone()
                                .unwrap_or_else(|| "interrupted".into()),
                        ),
                        _ => None,
                    };
                    if let Some(result) = result {
                        if frame.result.as_deref() != Some(result.as_str()) {
                            frame.result = Some(result);
                            changed = true;
                        }
                    }
                    if frame.status == FrameStatus::Executing {
                        frame.status = FrameStatus::Active;
                        changed = true;
                    }
                    frame.updated_at = now;
                }
            }
        }
        if changed {
            self.persist_state(&next)?;
            *guard = next;
        }
        Ok(())
    }

    /// Effective frame limits.
    #[must_use]
    pub fn limits(&self) -> &FrameLimits {
        &self.limits
    }

    /// True when `[frames] enabled = true`.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Typed active frame for one session.
    pub fn active_frame_model(
        &self,
        session_id: &str,
    ) -> Result<Option<ConversationFrame>, TalkError> {
        self.refresh_task_links()?;
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        Ok(state.active(session_id).cloned())
    }

    /// Typed suspended stack for one session.
    pub fn suspended_frames_model(
        &self,
        session_id: &str,
    ) -> Result<Vec<ConversationFrame>, TalkError> {
        self.refresh_task_links()?;
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        Ok(state
            .suspended(session_id)
            .into_iter()
            .cloned()
            .collect())
    }

    /// Typed archived frames (completed or cancelled) for one session.
    pub fn archive_model(
        &self,
        session_id: &str,
    ) -> Result<Vec<ConversationFrame>, TalkError> {
        self.refresh_task_links()?;
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        Ok(state.archive(session_id).into_iter().cloned().collect())
    }

    /// All frames in state, used by tests and diagnostics.
    pub fn all_frames(&self) -> Result<Vec<ConversationFrame>, TalkError> {
        self.refresh_task_links()?;
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        Ok(state.all_frames().into_iter().cloned().collect())
    }

    fn set_diagnostic(&self, diagnostic: Option<String>) {
        if let Ok(mut slot) = self.last_diagnostic.lock() {
            *slot = diagnostic;
        }
    }

    fn answer_context(&self, session_id: &str) -> questions::AnswerContext {
        let mut context = questions::AnswerContext::default();
        if let Some(data) = &self.data {
            if let Ok(snapshot) = data.snapshot() {
                context.data_keys = snapshot
                    .values
                    .into_iter()
                    .map(|value| value.path.as_str().to_string())
                    .collect();
            }
        }
        if let Some(history) = &self.history {
            if let Ok(messages) = history.recent_messages(session_id, 8) {
                for message in messages {
                    if message.role == "user" {
                        context.user_history.push_str(&message.content);
                        context.user_history.push('\n');
                    }
                }
            }
        }
        context
    }

    fn persist_state(&self, state: &FrameState) -> Result<(), TalkError> {
        let mut frames: Vec<&ConversationFrame> = Vec::new();
        for session in state.sessions.values() {
            if let Some(active) = &session.active {
                frames.push(active);
            }
            if self.config.persist_suspended {
                frames.extend(session.suspended.iter());
            }
            if self.config.archive_completed {
                frames.extend(session.archive.iter());
            }
        }
        store::persist_frames(self.rdf.as_ref(), &frames)
    }
}

/// Bounded CCR fold IDs recorded for one session's frames.
fn context_refs_for_session(rdf: &RdfStore, session_id: &str) -> Vec<String> {
    let Ok(ledger) = crate::context::ccr::load_ledger(rdf) else {
        return Vec::new();
    };
    let mut refs: Vec<String> = ledger
        .into_values()
        .filter(|entry| entry.session_id == session_id)
        .map(|entry| entry.id)
        .collect();
    refs.sort();
    if refs.len() > crate::conversation::frame::MAX_CONTEXT_REFS {
        refs = refs.split_off(refs.len() - crate::conversation::frame::MAX_CONTEXT_REFS);
    }
    refs
}

fn place_loaded_frame(
    state: &mut FrameState,
    frame: ConversationFrame,
    config: &FramesConfig,
) -> Result<(), TalkError> {
    let session = state.sessions.entry(frame.session_id.clone()).or_default();
    match frame.status {
        FrameStatus::Active | FrameStatus::Waiting | FrameStatus::Ready | FrameStatus::Executing => {
            if let Some(existing) = &session.active {
                return Err(TalkError::Frame(format!(
                    "malformed persisted frames: session {} has two active frames ({} and {})",
                    frame.session_id, existing.id, frame.id
                )));
            }
            session.active = Some(frame);
        }
        FrameStatus::Suspended => {
            if config.persist_suspended {
                if session.suspended.len() >= config.max_suspended {
                    return Err(TalkError::Frame(format!(
                        "malformed persisted frames: suspended stack for session {} exceeds {}",
                        frame.session_id, config.max_suspended
                    )));
                }
                session.suspended.push(frame);
            }
        }
        FrameStatus::Completed | FrameStatus::Cancelled => {
            if config.archive_completed {
                session.archive.push(frame);
            }
        }
    }
    Ok(())
}

impl FramesManage for FrameService {
    fn active_frame(&self, session_id: &str) -> Result<Option<serde_json::Value>, TalkError> {
        Ok(self
            .active_frame_model(session_id)?
            .map(|frame| frame.public_json()))
    }

    fn suspended_frames(&self, session_id: &str) -> Result<Vec<serde_json::Value>, TalkError> {
        Ok(self
            .suspended_frames_model(session_id)?
            .into_iter()
            .map(|frame| frame.public_json())
            .collect())
    }

    fn apply_update(&self, session_id: &str, update: &str) -> Result<(), TalkError> {
        if !self.config.enabled {
            return Ok(());
        }
        let parsed = match planner::parse_update(update, &self.limits) {
            Ok(parsed) => parsed,
            Err(diagnostic) => {
                self.set_diagnostic(Some(diagnostic.clone()));
                return Err(TalkError::Frame(diagnostic));
            }
        };
        let now = now_secs();
        let answers = self.answer_context(session_id);
        let context_refs = context_refs_for_session(self.rdf.as_ref(), session_id);
        let mut guard = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        let mut next_state = guard.clone();
        let mut changed = match next_state.apply(
            session_id,
            &parsed,
            &self.limits,
            self.config.archive_completed,
            now,
            &answers,
            &context_refs,
        ) {
            Ok(frame) => frame,
            Err(error) => {
                let diagnostic = error.to_string();
                self.set_diagnostic(Some(diagnostic.clone()));
                return Err(match error {
                    FrameError::NotFound(_) => TalkError::NotFound(diagnostic),
                    _ => TalkError::Frame(diagnostic),
                });
            }
        };
        if changed.next == crate::conversation::frame::NextAction::Delegate {
            let tasks = self
                .tasks
                .lock()
                .ok()
                .and_then(|slot| slot.clone());
            if let Some(tasks) = tasks {
                if let Ok(task_id) = tasks.create_task(TaskKind::Request, Some(session_id), None) {
                    let task_text = task_id.as_str().to_string();
                    changed.task_ids.push(task_text);
                    if matches!(
                        changed.status,
                        FrameStatus::Active | FrameStatus::Waiting | FrameStatus::Ready
                    ) {
                        changed.status = FrameStatus::Executing;
                    }
                    changed.updated_at = now;
                    if let Some(frame) = next_state.find_frame_mut(&changed.id) {
                        frame.task_ids = changed.task_ids.clone();
                        frame.status = changed.status;
                        frame.updated_at = now;
                    }
                }
            }
        }
        if let Err(error) = self.persist_state(&next_state) {
            let diagnostic = format!("frame persistence failed: {error}");
            self.set_diagnostic(Some(diagnostic.clone()));
            if self.config.strict {
                return Err(TalkError::Persistence(diagnostic));
            }
            // Non-strict mode keeps the last good state and continues.
            return Ok(());
        }
        *guard = next_state;
        self.set_diagnostic(None);
        Ok(())
    }

    fn persist(&self) -> Result<(), TalkError> {
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        self.persist_state(&state)
    }

    fn frame_views(&self) -> Result<Vec<FrameViewInfo>, TalkError> {
        self.refresh_task_links()?;
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        let mut views: Vec<FrameViewInfo> = state
            .all_frames()
            .into_iter()
            .map(|frame| FrameViewInfo {
                id: frame.id.clone(),
                status: frame.status.as_str().to_string(),
            })
            .collect();
        views.sort_by(|left, right| left.id.cmp(&right.id));
        views.dedup_by(|left, right| left.id == right.id);
        Ok(views)
    }

    fn read_frame(&self, frame_id: &str) -> Result<String, TalkError> {
        self.refresh_task_links()?;
        let state = self
            .state
            .lock()
            .map_err(|_| TalkError::Frame("frame state lock is poisoned".into()))?;
        let frame = state
            .find_frame(frame_id)
            .ok_or_else(|| TalkError::NotFound(format!("frame {frame_id}")))?;
        Ok(frame.safe_text())
    }

    fn last_diagnostic(&self) -> Option<String> {
        self.last_diagnostic
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }
}

impl std::fmt::Debug for FrameService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FrameService")
            .field("enabled", &self.config.enabled)
            .field("strict", &self.config.strict)
            .finish_non_exhaustive()
    }
}
