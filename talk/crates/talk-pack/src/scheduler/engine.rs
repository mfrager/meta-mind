//! Scheduler service: controlled-clock engine, commands, and boot recovery.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use periodically::{AsyncTask, IntervalSchedule, Scheduler as PeriodicScheduler, TaskIdentifier};
use tokio_util::sync::CancellationToken;

use crate::clock::{system_clock, Clock};
use crate::config::{
    SchedulerConfig, TasksConfig, MISSED_POLICIES, OVERLAP_POLICIES,
};
use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{EnvironmentFiles, SchedulesManage, TaskId, TaskKind, TaskStatus};
use crate::scheduler::commands::{self, SchedCommand};
use crate::scheduler::persistence::{load_schedules, persist_schedules};
use crate::scheduler::recovery::{apply_missed_policy, recalculate};
use crate::scheduler::schedule::{
    format_time, next_cron_after, parse_at, parse_in_duration, parse_timezone, task_kind_for_target,
    Schedule, ScheduleHistoryEntry, ScheduleKind,
};
use crate::tasks::request::RequestTool;
use crate::tasks::request_file::read_request_file;
use crate::tasks::shell::ShellRunner;
use crate::tasks::task::new_schedule_id;
use crate::tasks::TaskRegistry;

/// One occurrence handed to the schedule executor.
pub struct Occurrence<'a> {
    pub task_id: &'a TaskId,
    pub schedule_id: &'a str,
    pub target: &'a str,
    pub task_kind: TaskKind,
    pub model_profile: Option<&'a str>,
}

/// Failure returned by a schedule executor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleExecutionError {
    pub code: String,
    pub message: String,
}

impl ScheduleExecutionError {
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Executes one scheduled target snapshot as a fresh task.
pub trait ScheduleExecutor: Send + Sync {
    fn execute(&self, occurrence: &Occurrence<'_>) -> Result<String, ScheduleExecutionError>;
}

/// Production executor: `.sh` runs through the shell interpreter; `.txt` runs
/// through the bounded request tool.
pub struct RuntimeScheduleExecutor {
    files: Arc<dyn EnvironmentFiles>,
    shell: Arc<ShellRunner>,
    request: Option<Arc<RequestTool>>,
}

impl RuntimeScheduleExecutor {
    #[must_use]
    pub fn new(
        files: Arc<dyn EnvironmentFiles>,
        shell: Arc<ShellRunner>,
        request: Option<Arc<RequestTool>>,
    ) -> Self {
        Self {
            files,
            shell,
            request,
        }
    }
}

impl ScheduleExecutor for RuntimeScheduleExecutor {
    fn execute(&self, occurrence: &Occurrence<'_>) -> Result<String, ScheduleExecutionError> {
        match occurrence.task_kind {
            TaskKind::Shell => match self
                .shell
                .run_with_task(occurrence.task_id, occurrence.target)
            {
                Ok(summary) if summary.status == TaskStatus::Completed => {
                    Ok(summary.result.unwrap_or_default())
                }
                Ok(summary) => Err(ScheduleExecutionError::new(
                    summary.error_code.unwrap_or_else(|| "script_failed".into()),
                    summary.error.unwrap_or_else(|| "shell task failed".into()),
                )),
                Err(error) => Err(ScheduleExecutionError::new("script_failed", error.to_string())),
            },
            TaskKind::Request => {
                let Some(request_tool) = &self.request else {
                    return Err(ScheduleExecutionError::new(
                        "request_failed",
                        "request tool is not available for scheduled request files",
                    ));
                };
                let mut spec = read_request_file(&self.files, occurrence.target)
                    .map_err(|error| ScheduleExecutionError::new("request_failed", error))?;
                if spec.model.is_none() {
                    spec.model = occurrence.model_profile.map(str::to_string);
                }
                let timeout = spec.timeout();
                let result =
                    request_tool.run_existing_task(occurrence.task_id, &spec, 0, timeout);
                if result.ok {
                    Ok(result.stdout)
                } else {
                    Err(ScheduleExecutionError::new(
                        "request_failed",
                        result.error,
                    ))
                }
            }
            other => Err(ScheduleExecutionError::new(
                "schedule_failed",
                format!("unsupported scheduled task kind `{}`", other.as_str()),
            )),
        }
    }
}

struct PendingAction {
    schedule_id: String,
    task_id: TaskId,
    target: String,
    task_kind: TaskKind,
    model_profile: Option<String>,
}

/// Scheduler service with one injectable clock and a persisted definition set.
pub struct SchedulerService {
    rdf: Arc<RdfStore>,
    tasks: Arc<TaskRegistry>,
    config: SchedulerConfig,
    tasks_config: TasksConfig,
    files: Option<Arc<dyn EnvironmentFiles>>,
    clock: Arc<dyn Clock>,
    executor: Option<Arc<dyn ScheduleExecutor>>,
    state: Mutex<Vec<Schedule>>,
}

impl std::fmt::Debug for SchedulerService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SchedulerService")
            .field("config", &self.config)
            .field("tasks_config", &self.tasks_config)
            .finish_non_exhaustive()
    }
}

impl SchedulerService {
    /// Open with the system clock and no executor yet.
    pub fn open(
        rdf: Arc<RdfStore>,
        tasks: Arc<TaskRegistry>,
        config: &SchedulerConfig,
        tasks_config: &TasksConfig,
        files: Option<Arc<dyn EnvironmentFiles>>,
    ) -> Result<Self, TalkError> {
        Self::open_with_clock(
            rdf,
            tasks,
            config,
            tasks_config,
            files,
            system_clock(),
            None,
        )
    }

    /// Open with an injected clock and optional executor. Performs boot
    /// recovery, next-run recalculation, and missed-run policy application.
    pub fn open_with_clock(
        rdf: Arc<RdfStore>,
        tasks: Arc<TaskRegistry>,
        config: &SchedulerConfig,
        tasks_config: &TasksConfig,
        files: Option<Arc<dyn EnvironmentFiles>>,
        clock: Arc<dyn Clock>,
        executor: Option<Arc<dyn ScheduleExecutor>>,
    ) -> Result<Self, TalkError> {
        let service = Self {
            rdf,
            tasks,
            config: config.clone(),
            tasks_config: tasks_config.clone(),
            files,
            clock,
            executor,
            state: Mutex::new(Vec::new()),
        };
        if !config.enabled {
            return Ok(service);
        }
        let mut schedules = load_schedules(service.rdf.as_ref())?;
        schedules.sort_by(|left, right| left.id.cmp(&right.id));
        let now = service.clock.now_secs();
        let mut missed_once = Vec::new();
        for schedule in &mut schedules {
            if !schedule.enabled {
                continue;
            }
            schedule.validate()?;
            let missed = recalculate(schedule, now)?;
            if apply_missed_policy(schedule, now, missed) {
                missed_once.push(schedule.id.clone());
            }
            trim_history(schedule, service.config.max_history_per_schedule);
        }
        persist_schedules(service.rdf.as_ref(), &schedules)?;
        *service
            .state
            .lock()
            .map_err(|_| TalkError::Schedule("scheduler state lock is poisoned".into()))? = schedules;
        if !missed_once.is_empty() && service.executor.is_some() {
            for id in missed_once {
                service.run_missed_once(&id, now)?;
            }
        }
        Ok(service)
    }

    /// Disabled scheduler error.
    fn disabled_error(&self) -> TalkError {
        TalkError::Schedule("scheduler is disabled; sched commands are not available".into())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Vec<Schedule>>, TalkError> {
        self.state
            .lock()
            .map_err(|_| TalkError::Schedule("scheduler state lock is poisoned".into()))
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Snapshot of all schedule definitions.
    pub fn schedules(&self) -> Result<Vec<Schedule>, TalkError> {
        let state = self.lock()?;
        Ok(state.clone())
    }

    /// Look up one schedule.
    pub fn schedule(&self, id: &str) -> Result<Option<Schedule>, TalkError> {
        let state = self.lock()?;
        Ok(state.iter().find(|schedule| schedule.id == id).cloned())
    }

    /// Next run in Unix seconds.
    pub fn next_run_secs(&self, id: &str) -> Result<Option<u64>, TalkError> {
        let state = self.lock()?;
        let schedule = state
            .iter()
            .find(|schedule| schedule.id == id)
            .ok_or_else(|| TalkError::NotFound(format!("schedule {id}")))?;
        Ok(schedule.next_run)
    }

    fn commit(&self, mut next: Vec<Schedule>) -> Result<(), TalkError> {
        next.sort_by(|left, right| left.id.cmp(&right.id));
        persist_schedules(self.rdf.as_ref(), &next)?;
        *self.lock()? = next;
        Ok(())
    }

    fn validate_target(&self, target: &str) -> Result<(), TalkError> {
        let _ = task_kind_for_target(target)?;
        let Some(files) = &self.files else {
            return Ok(());
        };
        let stat = files
            .stat(target)
            .map_err(|error| TalkError::Schedule(format!("schedule target `{target}`: {error}")))?;
        if stat.is_dir {
            return Err(TalkError::Schedule(format!(
                "schedule target is a directory: {target}"
            )));
        }
        Ok(())
    }

    /// Add one schedule definition. Returns its ID and next run.
    #[allow(clippy::too_many_arguments)]
    pub fn add_schedule(
        &self,
        kind: ScheduleKind,
        expression: &str,
        target: &str,
        model: Option<&str>,
        timezone: Option<&str>,
        overlap: Option<&str>,
        missed: Option<&str>,
    ) -> Result<(String, Option<u64>), TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        let timezone = timezone.unwrap_or(&self.config.default_timezone).to_string();
        parse_timezone(&timezone)?;
        let overlap = overlap.unwrap_or(&self.config.max_overlap).to_string();
        if !OVERLAP_POLICIES.contains(&overlap.as_str()) {
            return Err(TalkError::Schedule(format!(
                "overlap policy must be one of {}",
                OVERLAP_POLICIES.join(", ")
            )));
        }
        let missed_policy = missed.unwrap_or(&self.config.missed_policy).to_string();
        if !MISSED_POLICIES.contains(&missed_policy.as_str()) {
            return Err(TalkError::Schedule(format!(
                "missed policy must be one of {}; got `{missed_policy}`",
                MISSED_POLICIES.join(", ")
            )));
        }
        let task_kind = task_kind_for_target(target)?;
        self.validate_target(target)?;
        let now = self.clock.now_secs();
        let next_run = match kind {
            ScheduleKind::Cron => {
                let next = next_cron_after(expression, &timezone, now)?
                    .ok_or_else(|| TalkError::Schedule("cron expression has no future run".into()))?;
                Some(next)
            }
            ScheduleKind::At => {
                let due = parse_at(expression, &timezone)?;
                if due <= now {
                    return Err(TalkError::Schedule(
                        "at datetime must be in the future".into(),
                    ));
                }
                Some(due)
            }
            ScheduleKind::In => {
                let duration = parse_in_duration(expression)?;
                Some(now.saturating_add(duration.as_secs()))
            }
        };
        let state = self.lock()?;
        if state.len() >= self.tasks_config.max_schedules {
            return Err(TalkError::Schedule(format!(
                "schedule limit reached ({})",
                self.tasks_config.max_schedules
            )));
        }
        let mut id = new_schedule_id();
        while state.iter().any(|schedule| schedule.id == id) {
            id = new_schedule_id();
        }
        let schedule = Schedule {
            id: id.clone(),
            kind,
            expression: expression.trim().to_string(),
            timezone,
            target: target.to_string(),
            task_kind,
            model_profile: model.map(str::to_string),
            enabled: true,
            overlap,
            missed_policy,
            next_run,
            last_run: None,
            last_task_id: None,
            queued: 0,
            history: Vec::new(),
        };
        schedule.validate()?;
        let mut next = state.clone();
        next.push(schedule);
        drop(state);
        self.commit(next)?;
        Ok((id, next_run))
    }

    /// Set enabled state for one schedule and recompute its next run.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        let now = self.clock.now_secs();
        let state = self.lock()?;
        let mut next = state.clone();
        let schedule = next
            .iter_mut()
            .find(|schedule| schedule.id == id)
            .ok_or_else(|| TalkError::NotFound(format!("schedule {id}")))?;
        if enabled {
            let next_run = match schedule.kind {
                ScheduleKind::Cron => {
                    next_cron_after(&schedule.expression, &schedule.timezone, now)?
                }
                ScheduleKind::At => Some(parse_at(&schedule.expression, &schedule.timezone)?),
                ScheduleKind::In => {
                    let duration = parse_in_duration(&schedule.expression)?;
                    Some(now.saturating_add(duration.as_secs()))
                }
            };
            if let Some(due) = next_run {
                if matches!(schedule.kind, ScheduleKind::At | ScheduleKind::In) && due <= now {
                    return Err(TalkError::Schedule(
                        "cannot enable a one-shot schedule whose time has passed".into(),
                    ));
                }
            }
            schedule.enabled = true;
            schedule.next_run = next_run;
        } else {
            schedule.enabled = false;
            schedule.next_run = None;
        }
        drop(state);
        self.commit(next)
    }

    /// Cancel one schedule definition and optionally its running instances.
    pub fn cancel_schedule_running(&self, id: &str, cancel_running: bool) -> Result<(), TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        let state = self.lock()?;
        let Some(position) = state.iter().position(|schedule| schedule.id == id) else {
            return Err(TalkError::NotFound(format!("schedule {id}")));
        };
        let mut next = state.clone();
        next.remove(position);
        drop(state);
        self.commit(next)?;
        if cancel_running {
            self.cancel_schedule_tasks(id)?;
        }
        Ok(())
    }

    fn cancel_schedule_tasks(&self, id: &str) -> Result<(), TalkError> {
        let tasks = self.tasks.all_records()?;
        for task in tasks {
            if task.schedule_id.as_deref() == Some(id) && task.status.is_active() && !task.protected {
                let _ = self.tasks.cancel_with_reason(&task.id, Some("schedule cancelled"));
            }
        }
        Ok(())
    }

    /// Render one schedule detail view.
    pub fn render_schedule(&self, id: &str) -> Result<String, TalkError> {
        let schedule = self
            .schedule(id)?
            .ok_or_else(|| TalkError::NotFound(format!("schedule {id}")))?;
        Ok(render_schedule_detail(&schedule))
    }

    /// Render a read-only VFS scheduler view.
    pub fn render_view(&self, view: &str) -> Result<String, TalkError> {
        if !self.config.enabled {
            return Ok("scheduler: disabled\n".into());
        }
        let state = self.lock()?;
        match view {
            "entries" => {
                let mut out = String::new();
                for schedule in state.iter() {
                    out.push_str(&format!(
                        "{}  {}  enabled={}  next={}  {}  {}\n",
                        schedule.id,
                        schedule.kind.as_str(),
                        schedule.enabled,
                        schedule
                            .next_run
                            .map(format_time)
                            .unwrap_or_else(|| "--".into()),
                        schedule.task_kind.as_str(),
                        schedule.target
                    ));
                }
                if out.is_empty() {
                    out.push_str("no schedules\n");
                }
                Ok(out)
            }
            "history" => {
                let mut out = String::new();
                for schedule in state.iter() {
                    for entry in schedule.history.iter().rev() {
                        out.push_str(&format!(
                            "{}  {}  task={}  started={}  finished={}",
                            schedule.id,
                            entry.status,
                            entry.task_id.as_deref().unwrap_or("--"),
                            entry
                                .started_at
                                .map(format_time)
                                .unwrap_or_else(|| "--".into()),
                            entry
                                .finished_at
                                .map(format_time)
                                .unwrap_or_else(|| "--".into())
                        ));
                        if let Some(code) = &entry.error_code {
                            out.push_str(&format!("  error={code}"));
                        }
                        out.push('\n');
                    }
                }
                if out.is_empty() {
                    out.push_str("no schedule history\n");
                }
                Ok(out)
            }
            "status" => {
                let enabled = state.iter().filter(|schedule| schedule.enabled).count();
                let next = state
                    .iter()
                    .filter_map(|schedule| schedule.next_run)
                    .min()
                    .map(format_time)
                    .unwrap_or_else(|| "--".into());
                Ok(format!(
                    "scheduler: enabled\nschedules: {}\nenabled: {}\nnext_run: {next}\n",
                    state.len(),
                    enabled
                ))
            }
            other => Err(TalkError::NotFound(format!("scheduler view {other}"))),
        }
    }

    /// Execute one `sched ...` command body.
    pub fn execute_sched(&self, input: &str) -> Result<String, TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        match commands::parse(input)? {
            SchedCommand::Add {
                kind,
                expression,
                target,
                model,
                timezone,
                overlap,
                missed,
            } => {
                let (id, next_run) = self.add_schedule(
                    kind,
                    &expression,
                    &target,
                    model.as_deref(),
                    timezone.as_deref(),
                    overlap.as_deref(),
                    missed.as_deref(),
                )?;
                Ok(format!(
                    "added {id} next_run={}\n",
                    next_run
                        .map(format_time)
                        .unwrap_or_else(|| "--".into())
                ))
            }
            SchedCommand::List { all } => {
                let state = self.lock()?;
                let mut out = String::new();
                for schedule in state.iter() {
                    if !all && !schedule.enabled {
                        continue;
                    }
                    out.push_str(&format!(
                        "{}  {}  {}  {}  {}\n",
                        schedule.id,
                        schedule.kind.as_str(),
                        schedule
                            .next_run
                            .map(format_time)
                            .unwrap_or_else(|| "--".into()),
                        schedule.task_kind.as_str(),
                        schedule.target
                    ));
                }
                if out.is_empty() {
                    out.push_str("no schedules\n");
                }
                Ok(out)
            }
            SchedCommand::Show { id } => self.render_schedule(&id),
            SchedCommand::Cancel { id, all, running } => {
                if all {
                    let ids: Vec<String> = self
                        .lock()?
                        .iter()
                        .map(|schedule| schedule.id.clone())
                        .collect();
                    let mut next = Vec::new();
                    let _ = &mut next;
                    self.commit(next)?;
                    if running {
                        for id in &ids {
                            self.cancel_schedule_tasks(id)?;
                        }
                    }
                    Ok(format!("cancelled {} schedule(s)\n", ids.len()))
                } else {
                    let id = id.expect("parser checked the id");
                    self.cancel_schedule_running(&id, running)?;
                    Ok(format!("cancelled {id}\n"))
                }
            }
            SchedCommand::Enable { id } => {
                self.set_enabled(&id, true)?;
                Ok(format!("enabled {id}\n"))
            }
            SchedCommand::Disable { id } => {
                self.set_enabled(&id, false)?;
                Ok(format!("disabled {id}\n"))
            }
        }
    }

    fn next_schedule_time(
        schedule: &mut Schedule,
        now: u64,
    ) -> Result<(), TalkError> {
        schedule.next_run = match schedule.kind {
            ScheduleKind::Cron => {
                next_cron_after(&schedule.expression, &schedule.timezone, now)?
            }
            ScheduleKind::At | ScheduleKind::In => {
                schedule.enabled = false;
                None
            }
        };
        Ok(())
    }

    fn push_history(schedule: &mut Schedule, entry: ScheduleHistoryEntry, limit: usize) {
        schedule.history.push(entry);
        trim_history(schedule, limit);
    }

    fn start_occurrence(
        &self,
        schedule: &mut Schedule,
        now: u64,
        _trigger: &str,
    ) -> Result<PendingAction, TalkError> {
        let task_id = self.tasks.create_scheduled(
            schedule.task_kind,
            schedule.target.clone(),
            &schedule.id,
            schedule.model_profile.as_deref(),
        )?;
        let _ = self.tasks.start(&task_id);
        schedule.last_task_id = Some(task_id.clone());
        schedule.last_run = Some(now);
        Self::push_history(
            schedule,
            ScheduleHistoryEntry {
                task_id: Some(task_id.as_str().to_string()),
                status: "running".into(),
                started_at: Some(now),
                finished_at: None,
                error_code: None,
                error: None,
            },
            self.config.max_history_per_schedule,
        );
        Self::next_schedule_time(schedule, now)?;
        Ok(PendingAction {
            schedule_id: schedule.id.clone(),
            task_id,
            target: schedule.target.clone(),
            task_kind: schedule.task_kind,
            model_profile: schedule.model_profile.clone(),
        })
    }

    fn execute_actions(&self, actions: Vec<PendingAction>) -> Result<Vec<String>, TalkError> {
        let mut started = Vec::new();
        for action in actions {
            let occurrence = Occurrence {
                task_id: &action.task_id,
                schedule_id: &action.schedule_id,
                target: &action.target,
                task_kind: action.task_kind,
                model_profile: action.model_profile.as_deref(),
            };
            let outcome = match &self.executor {
                Some(executor) => executor.execute(&occurrence),
                None => Err(ScheduleExecutionError::new(
                    "schedule_failed",
                    "scheduler executor is not available",
                )),
            };
            match outcome {
                Ok(result) => {
                    let summary = self.tasks.get(&action.task_id)?;
                    if summary.as_ref().is_some_and(|task| task.status.is_active()) {
                        let _ = self.tasks.complete(&action.task_id, &result);
                    }
                }
                Err(error) => {
                    let summary = self.tasks.get(&action.task_id)?;
                    if summary.as_ref().is_some_and(|task| task.status.is_active()) {
                        let _ = self.tasks.fail(&action.task_id, &error.code, &error.message);
                    }
                }
            }
            started.push(action.task_id.as_str().to_string());
            self.finish_history(&action.schedule_id, &action.task_id)?;
        }
        Ok(started)
    }

    fn finish_history(&self, schedule_id: &str, task_id: &TaskId) -> Result<(), TalkError> {
        let summary = self.tasks.get(task_id)?;
        let state = self.lock()?;
        let mut next = state.clone();
        let Some(schedule) = next
            .iter_mut()
            .find(|schedule| schedule.id == schedule_id)
        else {
            return Ok(());
        };
        let now = self.clock.now_secs();
        if let Some(entry) = schedule
            .history
            .iter_mut()
            .rev()
            .find(|entry| entry.task_id.as_deref() == Some(task_id.as_str()))
        {
            entry.status = summary
                .as_ref()
                .map(|task| task.status.as_str().to_string())
                .unwrap_or_else(|| "failed".into());
            entry.finished_at = Some(now);
            entry.error_code = summary.as_ref().and_then(|task| task.error_code.clone());
            entry.error = summary.as_ref().and_then(|task| task.error.clone());
        }
        trim_history(schedule, self.config.max_history_per_schedule);
        drop(state);
        self.commit(next)
    }

    fn run_missed_once(&self, id: &str, now: u64) -> Result<(), TalkError> {
        let action = {
            let state = self.lock()?;
            let mut next = state.clone();
            let Some(schedule) = next.iter_mut().find(|schedule| schedule.id == id) else {
                return Ok(());
            };
            if !schedule.enabled {
                return Ok(());
            }
            // The schedule was recalculated already; a missed once run fires
            // immediately and advances the next run again.
            let action = self.start_occurrence(schedule, now, "missed")?;
            drop(state);
            self.commit(next)?;
            action
        };
        let _ = self.execute_actions(vec![action])?;
        Ok(())
    }

    /// Advance the controlled clock to one schedule occurrence and run all due
    /// schedules. Returns started task IDs. Never sleeps or uses wall time.
    pub fn tick(&self) -> Result<Vec<String>, TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        let now = self.clock.now_secs();
        let mut actions = Vec::new();
        {
            let state = self.lock()?;
            let mut next = state.clone();
            let mut changed = false;
            for schedule in &mut next {
                if !schedule.enabled {
                    continue;
                }
                // Queue policy: start the next queued occurrence once the
                // previous instance is terminal.
                if schedule.queued > 0 {
                    let previous_active = schedule
                        .last_task_id
                        .as_ref()
                        .map(|id| self.tasks.get(id))
                        .transpose()?
                        .flatten()
                        .is_some_and(|task| task.status.is_active());
                    if !previous_active {
                        let action = self.start_occurrence(schedule, now, "queued")?;
                        schedule.queued -= 1;
                        actions.push(action);
                        changed = true;
                        continue;
                    }
                }
                let Some(due) = schedule.next_run else {
                    continue;
                };
                if due > now {
                    continue;
                }
                // Missed run under a controlled tick: skip or run once.
                if now > due {
                    if schedule.missed_policy == "skip" {
                        Self::push_history(
                            schedule,
                            ScheduleHistoryEntry {
                                task_id: None,
                                status: "skipped_missed".into(),
                                started_at: Some(due),
                                finished_at: Some(now),
                                error_code: None,
                                error: None,
                            },
                            self.config.max_history_per_schedule,
                        );
                        if matches!(schedule.kind, ScheduleKind::At | ScheduleKind::In) {
                            schedule.enabled = false;
                            schedule.next_run = None;
                        } else {
                            schedule.next_run = next_cron_after(
                                &schedule.expression,
                                &schedule.timezone,
                                now,
                            )?;
                        }
                        changed = true;
                        continue;
                    }
                }
                let previous_active = schedule
                    .last_task_id
                    .as_ref()
                    .map(|id| self.tasks.get(id))
                    .transpose()?
                    .flatten()
                    .is_some_and(|task| task.status.is_active());
                if previous_active {
                    match schedule.overlap.as_str() {
                        "skip" => {
                            Self::push_history(
                                schedule,
                                ScheduleHistoryEntry {
                                    task_id: None,
                                    status: "skipped_overlap".into(),
                                    started_at: Some(now),
                                    finished_at: Some(now),
                                    error_code: None,
                                    error: None,
                                },
                                self.config.max_history_per_schedule,
                            );
                            Self::next_schedule_time(schedule, now)?;
                            changed = true;
                            continue;
                        }
                        "queue" => {
                            schedule.queued = schedule.queued.saturating_add(1);
                            Self::push_history(
                                schedule,
                                ScheduleHistoryEntry {
                                    task_id: None,
                                    status: "queued".into(),
                                    started_at: Some(now),
                                    finished_at: Some(now),
                                    error_code: None,
                                    error: None,
                                },
                                self.config.max_history_per_schedule,
                            );
                            Self::next_schedule_time(schedule, now)?;
                            changed = true;
                            continue;
                        }
                        "replace" => {
                            if let Some(previous) = &schedule.last_task_id {
                                let _ = self.tasks.cancel_with_reason(
                                    previous,
                                    Some("replaced by schedule overlap policy"),
                                );
                            }
                        }
                        _ => {}
                    }
                }
                let action = self.start_occurrence(schedule, now, "due")?;
                actions.push(action);
                changed = true;
            }
            if changed {
                drop(state);
                self.commit(next)?;
            }
        }
        self.execute_actions(actions)
    }
}

/// Handle to one running Tokio scheduler adapter. `stop()` ends the periodic
/// tick loop and leaves persisted schedules intact.
pub struct SchedulerStopHandle {
    stop: CancellationToken,
    scheduler: Mutex<Option<PeriodicScheduler>>,
    task: TaskIdentifier,
}

impl std::fmt::Debug for SchedulerStopHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SchedulerStopHandle")
            .field("stopped", &self.is_stopped())
            .finish_non_exhaustive()
    }
}

impl SchedulerStopHandle {
    /// Stop the periodic driver. Safe to call more than once.
    pub fn stop(&self) {
        self.stop.cancel();
        if let Ok(mut guard) = self.scheduler.lock() {
            if let Some(mut scheduler) = guard.take() {
                let _ = scheduler.cancel_task(self.task);
            }
        }
    }

    /// True once `stop()` or drop cancelled the driver.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stop.is_cancelled()
    }
}

impl Drop for SchedulerStopHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct TickTask {
    service: Arc<SchedulerService>,
    stop: CancellationToken,
}

impl AsyncTask<()> for TickTask {
    async fn run(&self) {
        if self.stop.is_cancelled() {
            return;
        }
        let _ = self.service.tick();
    }
}

impl SchedulerService {
    /// Start the Tokio driver that calls `tick()` every `interval` through
    /// `periodically`. Cron due times still come from the persisted next-run
    /// calculation, and the one injected clock stays authoritative.
    ///
    /// Returns a stop handle. Stopping the driver does not delete schedules.
    pub fn start_driver(
        self: &Arc<Self>,
        interval: Duration,
    ) -> Result<SchedulerStopHandle, TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        if interval.is_zero() {
            return Err(TalkError::Schedule(
                "scheduler driver interval must be non-zero".into(),
            ));
        }
        tokio::runtime::Handle::try_current().map_err(|_| {
            TalkError::Runtime("scheduler driver needs a Tokio runtime".into())
        })?;
        let stop = CancellationToken::new();
        let mut scheduler = PeriodicScheduler::tokio_scheduler_with_current();
        let task = scheduler.add_async_task(
            TickTask {
                service: Arc::clone(self),
                stop: stop.clone(),
            },
            IntervalSchedule::every(interval),
        );
        Ok(SchedulerStopHandle {
            stop,
            scheduler: Mutex::new(Some(scheduler)),
            task,
        })
    }
}

fn render_schedule_detail(schedule: &Schedule) -> String {
    let mut out = String::new();
    out.push_str(&format!("ID: {}\n", schedule.id));
    out.push_str(&format!("KIND: {}\n", schedule.kind.as_str()));
    out.push_str(&format!("EXPRESSION: {}\n", schedule.expression));
    out.push_str(&format!("TIMEZONE: {}\n", schedule.timezone));
    out.push_str(&format!("TARGET: {}\n", schedule.target));
    out.push_str(&format!("TASK_KIND: {}\n", schedule.task_kind.as_str()));
    if let Some(model) = &schedule.model_profile {
        out.push_str(&format!("MODEL: {model}\n"));
    }
    out.push_str(&format!("ENABLED: {}\n", schedule.enabled));
    out.push_str(&format!("OVERLAP: {}\n", schedule.overlap));
    out.push_str(&format!("MISSED_POLICY: {}\n", schedule.missed_policy));
    out.push_str(&format!(
        "NEXT_RUN: {}\n",
        schedule
            .next_run
            .map(format_time)
            .unwrap_or_else(|| "--".into())
    ));
    out.push_str(&format!(
        "LAST_RUN: {}\n",
        schedule
            .last_run
            .map(format_time)
            .unwrap_or_else(|| "--".into())
    ));
    if let Some(task) = &schedule.last_task_id {
        out.push_str(&format!("LAST_TASK: {task}\n"));
    }
    if !schedule.history.is_empty() {
        out.push_str("HISTORY:\n");
        for entry in &schedule.history {
            out.push_str(&format!(
                "- {} task={} error={}\n",
                entry.status,
                entry.task_id.as_deref().unwrap_or("--"),
                entry.error_code.as_deref().unwrap_or("--")
            ));
        }
    }
    out
}

fn trim_history(schedule: &mut Schedule, limit: usize) {
    if schedule.history.len() > limit {
        let drop = schedule.history.len() - limit;
        schedule.history.drain(0..drop);
    }
}

impl SchedulesManage for SchedulerService {
    fn list_schedules(&self) -> Result<Vec<String>, TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        let state = self.lock()?;
        Ok(state.iter().map(|schedule| schedule.id.clone()).collect())
    }

    fn cancel_schedule(&self, id: &str) -> Result<(), TalkError> {
        self.cancel_schedule_running(id, false)
    }

    fn next_run(&self, id: &str) -> Result<Option<String>, TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        Ok(self.next_run_secs(id)?.map(format_time))
    }

    fn execute_command(&self, command: &str) -> Result<String, TalkError> {
        self.execute_sched(command)
    }

    fn show_schedule(&self, id: &str) -> Result<String, TalkError> {
        if !self.config.enabled {
            return Err(self.disabled_error());
        }
        self.render_schedule(id)
    }

    fn schedule_view(&self, view: &str) -> Result<String, TalkError> {
        self.render_view(view)
    }

    fn is_enabled(&self) -> bool {
        self.config.enabled
    }
}

/// Convenience: a one-shot `in` duration default helper for tests.
#[must_use]
pub fn in_duration_seconds(text: &str) -> Result<u64, TalkError> {
    parse_in_duration(text).map(|duration: Duration| duration.as_secs())
}
