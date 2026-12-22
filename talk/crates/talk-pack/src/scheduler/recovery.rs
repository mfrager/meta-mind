//! Boot recovery: recalculate next runs and detect missed occurrences.

use crate::error::TalkError;
use crate::scheduler::schedule::{
    next_cron_after, parse_at, parse_in_duration, Schedule, ScheduleKind,
};

/// Recalculate one schedule's next run after restart. Returns the missed due
/// time when the persisted next run is at or before `now`.
pub fn recalculate(schedule: &mut Schedule, now: u64) -> Result<Option<u64>, TalkError> {
    match schedule.kind {
        ScheduleKind::Cron => {
            let missed = schedule.next_run.filter(|due| *due <= now);
            schedule.next_run =
                next_cron_after(&schedule.expression, &schedule.timezone, now)?;
            Ok(missed)
        }
        ScheduleKind::At => {
            let due = match schedule.next_run {
                Some(due) => Some(due),
                None => Some(parse_at(&schedule.expression, &schedule.timezone)?),
            };
            match due {
                Some(due) if due <= now => Ok(Some(due)),
                Some(due) => {
                    schedule.next_run = Some(due);
                    Ok(None)
                }
                None => Ok(None),
            }
        }
        ScheduleKind::In => {
            let due = match schedule.next_run {
                Some(due) => Some(due),
                None => {
                    let duration = parse_in_duration(&schedule.expression)?;
                    Some(now.saturating_add(duration.as_secs()))
                }
            };
            match due {
                Some(due) if due <= now => Ok(Some(due)),
                Some(due) => {
                    schedule.next_run = Some(due);
                    Ok(None)
                }
                None => Ok(None),
            }
        }
    }
}

/// Apply the missed policy to one schedule's missed due time. Returns true when
/// the occurrence must run once after boot.
pub fn apply_missed_policy(schedule: &mut Schedule, now: u64, missed_due: Option<u64>) -> bool {
    let Some(due) = missed_due else {
        return false;
    };
    if schedule.missed_policy == "once" {
        schedule.last_run = Some(now);
        return true;
    }
    schedule.history.push(crate::scheduler::schedule::ScheduleHistoryEntry {
        task_id: None,
        status: "skipped_missed".into(),
        started_at: Some(due),
        finished_at: Some(now),
        error_code: None,
        error: None,
    });
    if matches!(schedule.kind, ScheduleKind::At | ScheduleKind::In) {
        schedule.enabled = false;
        schedule.next_run = None;
    }
    false
}
