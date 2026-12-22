//! Schedule definitions, parsing, and next-run computation.

use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::config::{MISSED_POLICIES, OVERLAP_POLICIES};
use crate::error::TalkError;
use crate::runtime::{TaskId, TaskKind};
use crate::tasks::request_file::parse_duration;

/// Schedule trigger kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleKind {
    Cron,
    At,
    In,
}

impl ScheduleKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ScheduleKind::Cron => "cron",
            ScheduleKind::At => "at",
            ScheduleKind::In => "in",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "cron" => ScheduleKind::Cron,
            "at" => ScheduleKind::At,
            "in" => ScheduleKind::In,
            _ => return None,
        })
    }
}

/// One bounded execution history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleHistoryEntry {
    pub task_id: Option<String>,
    pub status: String,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub error_code: Option<String>,
    pub error: Option<String>,
}

/// One persisted schedule definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub id: String,
    pub kind: ScheduleKind,
    /// Cron expression, original at datetime, or duration text.
    pub expression: String,
    pub timezone: String,
    pub target: String,
    pub task_kind: TaskKind,
    pub model_profile: Option<String>,
    pub enabled: bool,
    pub overlap: String,
    pub missed_policy: String,
    pub next_run: Option<u64>,
    pub last_run: Option<u64>,
    pub last_task_id: Option<TaskId>,
    pub queued: u32,
    pub history: Vec<ScheduleHistoryEntry>,
}

impl Schedule {
    /// Validate enum and timezone values.
    pub fn validate(&self) -> Result<(), TalkError> {
        let malformed = |detail: String| {
            TalkError::Schedule(format!("malformed persisted schedule {}: {detail}", self.id))
        };
        if self.id.trim().is_empty() {
            return Err(TalkError::Schedule(
                "malformed persisted schedule: empty schedule id".into(),
            ));
        }
        if self.timezone.parse::<Tz>().is_err() {
            return Err(malformed(format!("unknown timezone `{}`", self.timezone)));
        }
        if !OVERLAP_POLICIES.contains(&self.overlap.as_str()) {
            return Err(malformed(format!("invalid overlap policy `{}`", self.overlap)));
        }
        if !MISSED_POLICIES.contains(&self.missed_policy.as_str()) {
            return Err(malformed(format!(
                "invalid missed policy `{}`",
                self.missed_policy
            )));
        }
        if !matches!(self.task_kind, TaskKind::Shell | TaskKind::Request) {
            return Err(malformed(format!(
                "invalid task kind `{}`",
                self.task_kind.as_str()
            )));
        }
        match self.kind {
            ScheduleKind::Cron => {
                normalize_cron(&self.expression)?;
            }
            ScheduleKind::At | ScheduleKind::In => {}
        }
        Ok(())
    }
}

/// Normalize a 5-field cron expression to six fields with seconds = 0.
pub fn normalize_cron(expression: &str) -> Result<String, TalkError> {
    let trimmed = expression.trim();
    let fields: Vec<&str> = trimmed.split_whitespace().collect();
    let normalized = match fields.len() {
        5 => format!("0 {}", fields.join(" ")),
        6 | 7 => fields.join(" "),
        _ => {
            return Err(TalkError::Schedule(format!(
                "cron expression needs 5 or 6 fields, got {}",
                fields.len()
            )))
        }
    };
    cron::Schedule::from_str(&normalized)
        .map_err(|error| TalkError::Schedule(format!("invalid cron expression: {error}")))?;
    Ok(normalized)
}

/// Parse one timezone name from the validated IANA list.
pub fn parse_timezone(name: &str) -> Result<Tz, TalkError> {
    name.trim()
        .parse::<Tz>()
        .map_err(|_| TalkError::Schedule(format!("unknown timezone `{name}`")))
}

/// Next cron occurrence strictly after `after_secs`.
pub fn next_cron_after(
    expression: &str,
    timezone: &str,
    after_secs: u64,
) -> Result<Option<u64>, TalkError> {
    let normalized = normalize_cron(expression)?;
    let schedule = cron::Schedule::from_str(&normalized)
        .map_err(|error| TalkError::Schedule(format!("invalid cron expression: {error}")))?;
    let tz = parse_timezone(timezone)?;
    let utc = DateTime::<Utc>::from_timestamp(after_secs as i64, 0)
        .ok_or_else(|| TalkError::Schedule("timestamp out of range".into()))?;
    let local = utc.with_timezone(&tz);
    Ok(schedule
        .after(&local)
        .next()
        .map(|next| next.timestamp().max(0) as u64))
}

/// Parse an `at` datetime. Accepts RFC 3339 or local `YYYY-MM-DD HH:MM[:SS]`
/// in the configured timezone. Returns Unix seconds in UTC.
pub fn parse_at(text: &str, default_timezone: &str) -> Result<u64, TalkError> {
    let trimmed = text.trim();
    if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(parsed.timestamp().max(0) as u64);
    }
    let tz = parse_timezone(default_timezone)?;
    for format in ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, format) {
            let local = tz
                .from_local_datetime(&naive)
                .earliest()
                .ok_or_else(|| TalkError::Schedule(format!("invalid local datetime `{text}`")))?;
            return Ok(local.timestamp().max(0) as u64);
        }
    }
    Err(TalkError::Schedule(format!(
        "invalid at datetime `{text}`; use RFC 3339 or `YYYY-MM-DD HH:MM`"
    )))
}

/// Parse an `in` duration such as `15m`.
pub fn parse_in_duration(text: &str) -> Result<Duration, TalkError> {
    parse_duration(text).map_err(TalkError::Schedule)
}

/// Choose the task kind from the target extension.
pub fn task_kind_for_target(target: &str) -> Result<TaskKind, TalkError> {
    if target.starts_with("/scripts/") && target.ends_with(".sh") {
        Ok(TaskKind::Shell)
    } else if target.starts_with("/requests/") && target.ends_with(".txt") {
        Ok(TaskKind::Request)
    } else {
        Err(TalkError::Schedule(format!(
            "schedule target must be under /scripts (.sh) or /requests (.txt): {target}"
        )))
    }
}

/// Format a timestamp for schedule views.
#[must_use]
pub fn format_time(seconds: u64) -> String {
    DateTime::<Utc>::from_timestamp(seconds as i64, 0)
        .map(|value| value.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|| seconds.to_string())
}
