//! Shared task registry: active work, bounded history, cancellation tree.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use crate::clock::{system_clock, Clock};
use crate::config::{TasksConfig, PS_SCOPES};
use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{TaskId, TaskKind, TaskStatus, TaskSummary, TasksManage};
use crate::tasks::persistence::{load_tasks, persist_tasks};
use crate::tasks::task::{new_task_id, TaskRecord};

struct RegistryState {
    records: BTreeMap<String, TaskRecord>,
    tokens: HashMap<String, CancellationToken>,
}

/// One shared task registry for turns, requests, schedules, and shell work.
pub struct TaskRegistry {
    rdf: Arc<RdfStore>,
    config: TasksConfig,
    clock: Arc<dyn Clock>,
    state: Mutex<RegistryState>,
}

impl std::fmt::Debug for TaskRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskRegistry")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl TaskRegistry {
    /// Open the registry with the system clock.
    pub fn open(rdf: Arc<RdfStore>, config: &TasksConfig) -> Result<Self, TalkError> {
        Self::open_with_clock(rdf, config, system_clock())
    }

    /// Open with an injected clock. Running tasks from a previous process
    /// become `Interrupted`. Malformed records fail boot.
    pub fn open_with_clock(
        rdf: Arc<RdfStore>,
        config: &TasksConfig,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, TalkError> {
        let now = clock.now_secs();
        let loaded = load_tasks(rdf.as_ref())?;
        let mut records: BTreeMap<String, TaskRecord> = BTreeMap::new();
        let tokens = HashMap::new();
        for mut record in loaded {
            if record.status.is_active() {
                record.status = TaskStatus::Interrupted;
                record.finished_at = Some(now);
                record.updated_at = now;
                record.error_code = Some("interrupted".into());
                record.error = Some("task was running when the process stopped".into());
            }
            records.insert(record.id.as_str().to_string(), record);
        }
        trim_history(&mut records, &config, now);
        let list: Vec<TaskRecord> = records.values().cloned().collect();
        persist_tasks(rdf.as_ref(), &list)?;
        Ok(Self {
            rdf,
            config: config.clone(),
            clock,
            state: Mutex::new(RegistryState { records, tokens }),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, RegistryState>, TalkError> {
        self.state
            .lock()
            .map_err(|_| TalkError::Task("task registry lock is poisoned".into()))
    }

    fn active_count(records: &BTreeMap<String, TaskRecord>) -> usize {
        records
            .values()
            .filter(|record| record.status.is_active())
            .count()
    }

    fn commit(
        &self,
        state: &mut RegistryState,
        mut records: BTreeMap<String, TaskRecord>,
    ) -> Result<(), TalkError> {
        let now = self.clock.now_secs();
        trim_history(&mut records, &self.config, now);
        let list: Vec<TaskRecord> = records.values().cloned().collect();
        persist_tasks(self.rdf.as_ref(), &list)?;
        state.records = records;
        state.tokens.retain(|id, _| state.records.contains_key(id));
        Ok(())
    }

    /// Create one task with common metadata.
    #[allow(clippy::too_many_arguments)]
    pub fn create_full(
        &self,
        kind: TaskKind,
        name: impl Into<String>,
        session_id: Option<&str>,
        parent_id: Option<&TaskId>,
        schedule_id: Option<&str>,
        model_profile: Option<&str>,
        protected: bool,
    ) -> Result<TaskId, TalkError> {
        let mut state = self.lock()?;
        let now = self.clock.now_secs();
        if Self::active_count(&state.records) >= self.config.max_active_tasks {
            return Err(TalkError::Task(format!(
                "active task limit reached ({})",
                self.config.max_active_tasks
            )));
        }
        if let Some(parent) = parent_id {
            if !state.records.contains_key(parent.as_str()) {
                return Err(TalkError::NotFound(format!("parent task {parent}")));
            }
        }
        let mut id = new_task_id();
        while state.records.contains_key(id.as_str()) {
            id = new_task_id();
        }
        let record = TaskRecord {
            id: id.clone(),
            kind,
            status: TaskStatus::Queued,
            name: name.into(),
            session_id: session_id.map(str::to_string),
            parent_id: parent_id.cloned(),
            schedule_id: schedule_id.map(str::to_string),
            model_profile: model_profile.map(str::to_string),
            created_at: now,
            started_at: None,
            finished_at: None,
            updated_at: now,
            result: None,
            error_code: None,
            error: None,
            protected,
            stage: None,
            cancel_reason: None,
        };
        let mut next = state.records.clone();
        next.insert(record.id.as_str().to_string(), record);
        trim_history(&mut next, &self.config, now);
        self.commit(&mut state, next)?;
        state.tokens.insert(id.as_str().to_string(), CancellationToken::new());
        Ok(id)
    }

    /// Create a protected runtime task. Protected tasks reject ordinary kill.
    pub fn create_protected(
        &self,
        kind: TaskKind,
        name: impl Into<String>,
        session_id: Option<&str>,
    ) -> Result<TaskId, TalkError> {
        self.create_full(kind, name, session_id, None, None, None, true)
    }

    /// Create a task owned by one schedule occurrence.
    pub fn create_scheduled(
        &self,
        kind: TaskKind,
        name: impl Into<String>,
        schedule_id: &str,
        model_profile: Option<&str>,
    ) -> Result<TaskId, TalkError> {
        self.create_full(kind, name, None, None, Some(schedule_id), model_profile, false)
    }

    /// Mark a queued task as running.
    pub fn start(&self, id: &TaskId) -> Result<(), TalkError> {
        let mut state = self.lock()?;
        let Some(current) = state.records.get(id.as_str()).cloned() else {
            return Err(TalkError::NotFound(format!("task {id}")));
        };
        if current.status != TaskStatus::Queued {
            if current.status == TaskStatus::Cancelled {
                return Err(TalkError::Task(format!("task {id} is cancelled")));
            }
            return Ok(());
        }
        let now = self.clock.now_secs();
        let mut next = state.records.clone();
        if let Some(record) = next.get_mut(id.as_str()) {
            record.status = TaskStatus::Running;
            record.started_at = Some(now);
            record.updated_at = now;
        }
        self.commit(&mut state, next)
    }

    /// Complete one task. Late output after cancellation is discarded.
    pub fn complete(&self, id: &TaskId, result: &str) -> Result<(), TalkError> {
        let mut state = self.lock()?;
        let Some(current) = state.records.get(id.as_str()) else {
            return Err(TalkError::NotFound(format!("task {id}")));
        };
        if current.status.is_terminal() {
            return Ok(());
        }
        let now = self.clock.now_secs();
        let mut next = state.records.clone();
        if let Some(record) = next.get_mut(id.as_str()) {
            record.status = TaskStatus::Completed;
            record.finished_at = Some(now);
            record.updated_at = now;
            record.result = Some(result.to_string());
            record.stage = Some("done".into());
        }
        self.commit(&mut state, next)?;
        Ok(())
    }

    /// Fail one task with a stable code and message.
    pub fn fail(&self, id: &TaskId, code: &str, message: &str) -> Result<(), TalkError> {
        let mut state = self.lock()?;
        let Some(current) = state.records.get(id.as_str()) else {
            return Err(TalkError::NotFound(format!("task {id}")));
        };
        if current.status.is_terminal() {
            return Ok(());
        }
        let now = self.clock.now_secs();
        let mut next = state.records.clone();
        if let Some(record) = next.get_mut(id.as_str()) {
            record.status = TaskStatus::Failed;
            record.finished_at = Some(now);
            record.updated_at = now;
            record.error_code = Some(code.to_string());
            record.error = Some(message.to_string());
            record.stage = Some("failed".into());
        }
        self.commit(&mut state, next)?;
        Ok(())
    }

    /// Return one task summary.
    pub fn get(&self, id: &TaskId) -> Result<Option<TaskSummary>, TalkError> {
        let state = self.lock()?;
        Ok(state.records.get(id.as_str()).map(TaskRecord::summary))
    }

    /// Return a cancellation token for one active task.
    #[must_use]
    pub fn token(&self, id: &TaskId) -> Option<CancellationToken> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.tokens.get(id.as_str()).cloned())
    }

    /// True when cancellation was requested for this task.
    #[must_use]
    pub fn is_cancelled(&self, id: &TaskId) -> bool {
        self.token(id).is_some_and(|token| token.is_cancelled())
    }

    /// Cancel one task and every active child. Protected tasks reject kill.
    pub fn cancel_with_reason(&self, id: &TaskId, reason: Option<&str>) -> Result<(), TalkError> {
        let mut state = self.lock()?;
        let Some(target) = state.records.get(id.as_str()) else {
            return Err(TalkError::NotFound(format!("task {id}")));
        };
        if target.protected {
            return Err(TalkError::Task(format!(
                "task {id} is protected and cannot be killed"
            )));
        }
        let targets = collect_descendants(&state.records, id.as_str());
        let now = self.clock.now_secs();
        let mut next = state.records.clone();
        let mut tokens_to_cancel = Vec::new();
        for target_id in targets {
            let Some(record) = next.get_mut(&target_id) else {
                continue;
            };
            if record.protected && target_id != id.as_str() {
                continue;
            }
            if record.status.is_terminal() {
                continue;
            }
            record.status = TaskStatus::Cancelled;
            record.finished_at = Some(now);
            record.updated_at = now;
            record.cancel_reason = reason.map(str::to_string);
            record.stage = Some("cancelled".into());
            tokens_to_cancel.push(target_id);
        }
        if tokens_to_cancel.is_empty() {
            return Ok(());
        }
        self.commit(&mut state, next)?;
        for target_id in tokens_to_cancel {
            if let Some(token) = state.tokens.get(&target_id) {
                token.cancel();
            }
        }
        Ok(())
    }

    /// Cancel all active work (shutdown hook). Protected tasks are skipped.
    pub fn cancel_all(&self, reason: &str) -> Result<(), TalkError> {
        let ids: Vec<TaskId> = {
            let state = self.lock()?;
            state
                .records
                .values()
                .filter(|record| record.status.is_active() && !record.protected)
                .map(|record| record.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.cancel_with_reason(&id, Some(reason));
        }
        Ok(())
    }

    /// All records ordered by creation.
    pub fn all_records(&self) -> Result<Vec<TaskSummary>, TalkError> {
        let state = self.lock()?;
        let mut records: Vec<TaskRecord> = state.records.values().cloned().collect();
        records.sort_by(|left, right| (left.created_at, left.id.as_str()).cmp(&(right.created_at, right.id.as_str())));
        Ok(records.iter().map(TaskRecord::summary).collect())
    }

    /// Replace the task stage label when it is non-terminal.
    pub fn set_stage(&self, id: &TaskId, stage: &str) -> Result<(), TalkError> {
        let mut state = self.lock()?;
        let Some(current) = state.records.get(id.as_str()) else {
            return Err(TalkError::NotFound(format!("task {id}")));
        };
        if current.status.is_terminal() {
            return Ok(());
        }
        let now = self.clock.now_secs();
        let mut next = state.records.clone();
        if let Some(record) = next.get_mut(id.as_str()) {
            record.stage = Some(stage.to_string());
            record.updated_at = now;
        }
        self.commit(&mut state, next)
    }

    fn visible_for_session(&self, session_id: Option<&str>) -> Result<Vec<TaskSummary>, TalkError> {
        let state = self.lock()?;
        let records: Vec<&TaskRecord> = state.records.values().collect();
        let session_match = |record: &TaskRecord| -> bool {
            if self.config.ps_scope != "session" {
                return true;
            }
            match session_id {
                None => true,
                Some(session) => {
                    if record.session_id.as_deref() == Some(session) {
                        return true;
                    }
                    let mut parent = record.parent_id.as_ref();
                    let mut guard = 0;
                    while let Some(parent_id) = parent {
                        guard += 1;
                        if guard > 32 {
                            break;
                        }
                        let Some(parent_record) = state.records.get(parent_id.as_str()) else {
                            break;
                        };
                        if parent_record.session_id.as_deref() == Some(session) {
                            return true;
                        }
                        parent = parent_record.parent_id.as_ref();
                    }
                    false
                }
            }
        };
        let mut visible: Vec<TaskRecord> = records
            .into_iter()
            .filter(|record| session_match(record))
            .cloned()
            .collect();
        visible.sort_by(|left, right| (left.created_at, left.id.as_str()).cmp(&(right.created_at, right.id.as_str())));
        Ok(visible.iter().map(TaskRecord::summary).collect())
    }

    fn format_elapsed(start: Option<u64>, end: Option<u64>, now: u64) -> String {
        let Some(start) = start else {
            return "--".into();
        };
        let end = end.unwrap_or(now);
        let seconds = end.saturating_sub(start);
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }

    fn format_ps_lines(tasks: &[TaskSummary], full: bool, now: u64) -> String {
        if tasks.is_empty() {
            return "no tasks\n".into();
        }
        let mut out = String::new();
        if !full {
            out.push_str("PID\tTYPE\tSTATE\tELAPSED\tNAME\n");
            for task in tasks {
                out.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\n",
                    task.id,
                    task.kind.as_str(),
                    task.status.as_str(),
                    Self::format_elapsed(task.started_at.or(Some(task.created_at)), task.finished_at, now),
                    clip_name(&task.name)
                ));
            }
        } else {
            for task in tasks {
                out.push_str(&format!("ID: {}\n", task.id));
                out.push_str(&format!("TYPE: {}\n", task.kind.as_str()));
                out.push_str(&format!("STATE: {}\n", task.status.as_str()));
                out.push_str(&format!("NAME: {}\n", clip_name(&task.name)));
                if let Some(model) = &task.model_profile {
                    out.push_str(&format!("MODEL: {model}\n"));
                }
                if let Some(schedule) = &task.schedule_id {
                    out.push_str(&format!("SCHEDULE: {schedule}\n"));
                }
                if let Some(started) = task.started_at.or(Some(task.created_at)) {
                    out.push_str(&format!(
                        "ELAPSED: {}\n",
                        Self::format_elapsed(Some(started), task.finished_at, now)
                    ));
                }
                if let Some(stage) = &task.stage {
                    out.push_str(&format!("STAGE: {stage}\n"));
                }
                if let Some(parent) = &task.parent_id {
                    out.push_str(&format!("PARENT: {parent}\n"));
                }
                out.push_str(&format!(
                    "CANCELABLE: {}\n",
                    if task.protected { "no" } else if task.status.is_active() { "yes" } else { "no" }
                ));
                if let Some(code) = &task.error_code {
                    out.push_str(&format!("ERROR_CODE: {code}\n"));
                }
                out.push('\n');
            }
        }
        out
    }

    /// Render a VFS read-only process view.
    pub fn render_view(&self, view: &str) -> Result<String, TalkError> {
        match view {
            "active" => {
                let state = self.lock()?;
                let now = self.clock.now_secs();
                let tasks: Vec<TaskSummary> = state
                    .records
                    .values()
                    .filter(|record| record.status.is_active())
                    .map(TaskRecord::summary)
                    .collect();
                Ok(Self::format_ps_lines(&tasks, false, now))
            }
            "completed" => {
                let state = self.lock()?;
                let now = self.clock.now_secs();
                let tasks: Vec<TaskSummary> = state
                    .records
                    .values()
                    .filter(|record| record.status == TaskStatus::Completed)
                    .map(TaskRecord::summary)
                    .collect();
                Ok(Self::format_ps_lines(&tasks, false, now))
            }
            "failed" => {
                let state = self.lock()?;
                let now = self.clock.now_secs();
                let tasks: Vec<TaskSummary> = state
                    .records
                    .values()
                    .filter(|record| {
                        matches!(
                            record.status,
                            TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::Interrupted
                        )
                    })
                    .map(TaskRecord::summary)
                    .collect();
                Ok(Self::format_ps_lines(&tasks, false, now))
            }
            "stats" => {
                let state = self.lock()?;
                let mut queued = 0usize;
                let mut running = 0usize;
                let mut completed = 0usize;
                let mut failed = 0usize;
                let mut cancelled = 0usize;
                let mut interrupted = 0usize;
                for record in state.records.values() {
                    match record.status {
                        TaskStatus::Queued => queued += 1,
                        TaskStatus::Running => running += 1,
                        TaskStatus::Completed => completed += 1,
                        TaskStatus::Failed => failed += 1,
                        TaskStatus::Cancelled => cancelled += 1,
                        TaskStatus::Interrupted => interrupted += 1,
                    }
                }
                Ok(format!(
                    "active: {}\nrunning: {}\nqueued: {}\ncompleted: {}\nfailed: {}\ncancelled: {}\ninterrupted: {}\ntotal: {}\n",
                    queued + running,
                    running,
                    queued,
                    completed,
                    failed,
                    cancelled,
                    interrupted,
                    state.records.len()
                ))
            }
            other => Err(TalkError::NotFound(format!("process view {other}"))),
        }
    }
}

fn collect_descendants(records: &BTreeMap<String, TaskRecord>, root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = vec![root.to_string()];
    seen.insert(root.to_string());
    while let Some(current) = queue.pop() {
        out.push(current.clone());
        for record in records.values() {
            let is_child = record
                .parent_id
                .as_ref()
                .is_some_and(|parent| parent.as_str() == current);
            if is_child && seen.insert(record.id.as_str().to_string()) {
                queue.push(record.id.as_str().to_string());
            }
        }
    }
    out
}

fn trim_history(
    records: &mut BTreeMap<String, TaskRecord>,
    config: &TasksConfig,
    now: u64,
) {
    // Age retention.
    let cutoff = now.saturating_sub(config.history_retention_seconds);
    records.retain(|_, record| {
        if record.status.is_active() {
            return true;
        }
        let end = record.finished_at.unwrap_or(record.updated_at);
        end >= cutoff
    });
    // Count retention: keep active tasks and newest terminal records.
    let terminal_ids: Vec<(u64, String)> = records
        .values()
        .filter(|record| !record.status.is_active())
        .map(|record| {
            (
                record.finished_at.unwrap_or(record.updated_at),
                record.id.as_str().to_string(),
            )
        })
        .collect();
    let mut terminal_ids = terminal_ids;
    terminal_ids.sort_by(|left, right| right.cmp(left));
    for (_, id) in terminal_ids.into_iter().skip(config.history_max_entries) {
        records.remove(&id);
    }
}

fn clip_name(name: &str) -> String {
    let one_line = name.replace(['\n', '\r'], " ");
    let trimmed = one_line.trim();
    if trimmed.chars().count() <= 80 {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(77).collect();
        out.push_str("...");
        out
    }
}

fn shell_tokens(input: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        if let Some(mark) = quote {
            if ch == mark {
                quote = None;
            } else {
                current.push(ch);
            }
            in_token = true;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                in_token = true;
            }
            ch if ch.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            _ => {
                current.push(ch);
                in_token = true;
            }
        }
    }
    if quote.is_some() {
        return Err("unclosed quote".into());
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Parse `ps` arguments and render one report.
pub fn ps_report(
    registry: &TaskRegistry,
    arguments: &str,
    session_id: Option<&str>,
) -> Result<String, TalkError> {
    let tokens = shell_tokens(arguments).map_err(TalkError::Task)?;
    let mut all = false;
    let mut running = false;
    let mut schedules = false;
    let mut full = false;
    let mut single: Option<String> = None;
    let mut kind: Option<TaskKind> = None;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = tokens[index].as_str();
        match token {
            "-a" => all = true,
            "-r" => running = true,
            "-s" => schedules = true,
            "-f" => full = true,
            "-p" => {
                index += 1;
                let Some(id) = tokens.get(index) else {
                    return Err(TalkError::Task("ps -p needs a task ID".into()));
                };
                single = Some(id.clone());
            }
            "-t" => {
                index += 1;
                let Some(kind_text) = tokens.get(index) else {
                    return Err(TalkError::Task("ps -t needs a task kind".into()));
                };
                kind = Some(
                    TaskKind::parse(kind_text)
                        .ok_or_else(|| TalkError::Task(format!("unknown task kind `{kind_text}`")))?,
                );
            }
            other => {
                return Err(TalkError::Task(format!(
                    "unknown ps argument `{other}`"
                )))
            }
        }
        index += 1;
    }
    let now = registry.clock.now_secs();
    if let Some(id) = single {
        let summary = registry
            .get(&TaskId::new(id))?
            .ok_or_else(|| TalkError::NotFound("task".into()))?;
        return Ok(TaskRegistry::format_ps_lines(&[summary], true, now));
    }
    let visible = registry.visible_for_session(session_id)?;
    let mut selected: Vec<TaskSummary> = visible
        .into_iter()
        .filter(|task| {
            if let Some(kind) = kind {
                if task.kind != kind {
                    return false;
                }
            }
            if schedules {
                return task.kind == TaskKind::Schedule || task.schedule_id.is_some();
            }
            if all {
                return true;
            }
            if running {
                return task.status == TaskStatus::Running;
            }
            task.status.is_active()
        })
        .collect();
    selected.sort_by(|left, right| (left.created_at, left.id.as_str()).cmp(&(right.created_at, right.id.as_str())));
    Ok(TaskRegistry::format_ps_lines(&selected, full, now))
}

/// Execute one `kill` command.
pub fn kill_command(
    registry: &TaskRegistry,
    arguments: &str,
    session_id: Option<&str>,
) -> Result<String, TalkError> {
    let tokens = shell_tokens(arguments).map_err(TalkError::Task)?;
    let mut target: Option<String> = None;
    let mut all = false;
    let mut force = false;
    let mut reason: Option<String> = None;
    let mut kind: Option<TaskKind> = None;
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "--all" => all = true,
            "--force" => force = true,
            "--reason" => {
                index += 1;
                let Some(value) = tokens.get(index) else {
                    return Err(TalkError::Task("kill --reason needs text".into()));
                };
                reason = Some(value.clone());
            }
            "--type" => {
                index += 1;
                let Some(value) = tokens.get(index) else {
                    return Err(TalkError::Task("kill --type needs a kind".into()));
                };
                kind = Some(
                    TaskKind::parse(value)
                        .ok_or_else(|| TalkError::Task(format!("unknown task kind `{value}`")))?,
                );
            }
            other if other.starts_with('-') => {
                return Err(TalkError::Task(format!(
                    "unknown kill argument `{other}`"
                )))
            }
            other => {
                if target.is_some() {
                    return Err(TalkError::Task("kill accepts one task ID".into()));
                }
                target = Some(other.to_string());
            }
        }
        index += 1;
    }
    if all {
        let visible = registry.visible_for_session(session_id)?;
        let mut cancelled = 0usize;
        let mut skipped = 0usize;
        for task in visible {
            if !task.status.is_active() {
                continue;
            }
            if let Some(kind) = kind {
                if task.kind != kind {
                    continue;
                }
            }
            if task.protected {
                skipped += 1;
                continue;
            }
            match registry.cancel_with_reason(&task.id, reason.as_deref()) {
                Ok(()) => cancelled += 1,
                Err(_) => skipped += 1,
            }
        }
        return Ok(format!(
            "cancelled {cancelled} task(s), skipped {skipped}; force={force}\n"
        ));
    }
    let Some(target) = target else {
        return Err(TalkError::Task(
            "usage: kill TASK_ID [--force] [--reason TEXT] | kill --all [--type KIND]".into(),
        ));
    };
    if kind.is_some() {
        return Err(TalkError::Task(
            "kill --type is only valid with --all".into(),
        ));
    }
    let id = TaskId::new(target);
    let Some(summary) = registry.get(&id)? else {
        return Err(TalkError::NotFound(format!("task {id}")));
    };
    if summary.protected {
        return Err(TalkError::Task(format!(
            "task {id} is protected and cannot be killed"
        )));
    }
    if summary.status.is_terminal() {
        return Ok(format!("task {id} is already {}; nothing changed\n", summary.status.as_str()));
    }
    registry.cancel_with_reason(&id, reason.as_deref())?;
    Ok(format!("cancelled task {id}\n"))
}

impl TasksManage for TaskRegistry {
    fn create_task(
        &self,
        kind: TaskKind,
        session_id: Option<&str>,
        parent_id: Option<&TaskId>,
    ) -> Result<TaskId, TalkError> {
        self.create_full(kind, kind.as_str(), session_id, parent_id, None, None, false)
    }

    fn cancel_task(&self, id: &TaskId) -> Result<(), TalkError> {
        self.cancel_with_reason(id, None)
    }

    fn list_tasks(&self, scope: &str) -> Result<Vec<TaskSummary>, TalkError> {
        let state = self.lock()?;
        let mut selected: Vec<TaskSummary> = state
            .records
            .values()
            .filter(|record| match scope {
                "active" => record.status.is_active(),
                "completed" => record.status == TaskStatus::Completed,
                "failed" => record.status == TaskStatus::Failed,
                "queued" => record.status == TaskStatus::Queued,
                "running" => record.status == TaskStatus::Running,
                "cancelled" => record.status == TaskStatus::Cancelled,
                "interrupted" => record.status == TaskStatus::Interrupted,
                "all" | "global" => true,
                "ps" | "session" => {
                    if PS_SCOPES.contains(&scope) || scope == "ps" {
                        record.status.is_active() || record.status == TaskStatus::Completed
                    } else {
                        true
                    }
                }
                _ => true,
            })
            .map(TaskRecord::summary)
            .collect();
        selected.sort_by(|left, right| (left.created_at, left.id.as_str()).cmp(&(right.created_at, right.id.as_str())));
        Ok(selected)
    }

    fn get_task(&self, id: &TaskId) -> Result<Option<TaskSummary>, TalkError> {
        self.get(id)
    }

    fn start_task(&self, id: &TaskId) -> Result<(), TalkError> {
        self.start(id)
    }

    fn complete_task(&self, id: &TaskId, result: &str) -> Result<(), TalkError> {
        self.complete(id, result)
    }

    fn fail_task(&self, id: &TaskId, code: &str, message: &str) -> Result<(), TalkError> {
        self.fail(id, code, message)
    }

    fn ps_report(&self, arguments: &str, session_id: Option<&str>) -> Result<String, TalkError> {
        ps_report(self, arguments, session_id)
    }

    fn kill_command(&self, arguments: &str, session_id: Option<&str>) -> Result<String, TalkError> {
        kill_command(self, arguments, session_id)
    }

    fn process_view(&self, view: &str) -> Result<String, TalkError> {
        self.render_view(view)
    }
}
