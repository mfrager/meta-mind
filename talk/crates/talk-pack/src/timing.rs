//! High-resolution request timing logs for the Talk server.

use std::future::Future;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

tokio::task_local! {
    static REQUEST_START: Instant;
}

/// Bind the request start instant to every future in `future`.
pub async fn scope_request_start<F: Future>(start: Instant, future: F) -> F::Output {
    REQUEST_START.scope(start, future).await
}

/// The request start instant of the current task, when one is bound.
#[must_use]
pub fn current_request_start() -> Option<Instant> {
    REQUEST_START.try_with(|start| *start).ok()
}

/// Print one timing line to stderr with a UTC timestamp and elapsed time
/// since `start`.
pub fn log_at(start: Instant, step: &str, detail: impl AsRef<str>) {
    let timestamp = utc_timestamp_now();
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "[{timestamp} +{elapsed_ms:.3}ms] {step}{}",
        format_detail(detail.as_ref())
    );
}

/// Print one timing line using the task-local request start, or `Instant::now`
/// when the caller is not inside a request scope.
pub fn log_current(step: &str, detail: impl AsRef<str>) {
    let start = current_request_start().unwrap_or_else(Instant::now);
    log_at(start, step, detail);
}

/// Collapse line breaks into spaces so a log line stays on one line.
pub fn single_line(text: &str) -> String {
    text.replace('\n', " ").replace('\r', " ").trim().to_string()
}

/// One-line excerpt of `text` with at most `limit` characters.
pub fn excerpt(text: &str, limit: usize) -> String {
    let flat = single_line(text);
    if flat.chars().count() <= limit {
        return flat;
    }
    let mut clipped: String = flat.chars().take(limit).collect();
    clipped.push_str("...");
    clipped
}

fn format_detail(detail: &str) -> String {
    if detail.is_empty() {
        String::new()
    } else {
        format!(" {detail}")
    }
}

fn utc_timestamp_now() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_utc(duration.as_secs(), duration.subsec_nanos())
}

fn format_utc(secs: u64, nanos: u32) -> String {
    let days = (secs / 86_400) as i64;
    let secs_of_day = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{nanos:09}Z"
    )
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_and_excerpt_remove_line_breaks_and_clip() {
        assert_eq!(single_line("a\nb\r\nc\r"), "a b  c");
        assert_eq!(excerpt("one\ntwo", 20), "one two");
        assert_eq!(excerpt("abcdef", 3), "abc...");
    }

    #[test]
    fn formats_utc_timestamp_with_nanoseconds() {
        assert_eq!(format_utc(0, 1), "1970-01-01T00:00:00.000000001Z");
        assert_eq!(format_utc(1_700_000_000, 123_456_789), "2023-11-14T22:13:20.123456789Z");
        assert_eq!(format_utc(1_735_689_600, 0), "2025-01-01T00:00:00.000000000Z");
    }
}
