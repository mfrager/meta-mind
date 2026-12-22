//! `.txt` request files: optional front matter, bounded prompt snapshot.

use std::sync::Arc;
use std::time::Duration;

use crate::error::TalkError;
use crate::runtime::EnvironmentFiles;

/// Maximum request/script target text bytes.
pub const MAX_TARGET_BYTES: usize = 32_768;

/// Parsed request file with optional front matter fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSpec {
    pub prompt: String,
    pub model: Option<String>,
    pub output: Option<String>,
    pub timeout_seconds: Option<u64>,
}

impl RequestSpec {
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout_seconds.map(Duration::from_secs)
    }
}

/// Parse a relative duration such as `15m`, `30s`, `1h`, or `2d`.
pub fn parse_duration(text: &str) -> Result<Duration, String> {
    let trimmed = text.trim();
    if trimmed.len() < 2 {
        return Err(format!("invalid duration `{text}`"));
    }
    let (number, suffix) = trimmed.split_at(trimmed.len() - 1);
    let value: u64 = number
        .parse()
        .map_err(|_| format!("invalid duration `{text}`"))?;
    let multiplier = match suffix {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => return Err(format!("invalid duration suffix in `{text}`; use s, m, h, or d")),
    };
    let seconds = value
        .checked_mul(multiplier)
        .ok_or_else(|| format!("duration `{text}` is too large"))?;
    if seconds == 0 {
        return Err("duration must be above zero".into());
    }
    Ok(Duration::from_secs(seconds))
}

/// Parse request file text. Front matter applies only when the first line is
/// exactly `---`. Unknown keys fail the run.
pub fn parse_request_text(text: &str) -> Result<RequestSpec, String> {
    if text.len() > MAX_TARGET_BYTES {
        return Err(format!(
            "request file exceeds {MAX_TARGET_BYTES} bytes ({} bytes)",
            text.len()
        ));
    }
    let normalized = text.replace("\r\n", "\n");
    let mut spec = RequestSpec {
        prompt: String::new(),
        model: None,
        output: None,
        timeout_seconds: None,
    };
    let mut lines = normalized.lines();
    let first = lines.next().unwrap_or("");
    if first == "---" {
        let mut closed = false;
        let mut prompt_lines: Vec<&str> = Vec::new();
        for line in lines.by_ref() {
            if line == "---" {
                closed = true;
                break;
            }
            let Some((key, value)) = line.split_once(':') else {
                return Err(format!("invalid request front matter line `{line}`"));
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "model" => {
                    if value.is_empty() {
                        return Err("request front matter `model` must not be empty".into());
                    }
                    spec.model = Some(value.to_string());
                }
                "output" => {
                    if value.is_empty() {
                        return Err("request front matter `output` must not be empty".into());
                    }
                    spec.output = Some(value.to_string());
                }
                "timeout" => {
                    let duration = parse_duration(value)?;
                    spec.timeout_seconds = Some(duration.as_secs());
                }
                other => {
                    return Err(format!("unknown request front matter key `{other}`"));
                }
            }
        }
        if !closed {
            return Err("request front matter is not closed with `---`".into());
        }
        prompt_lines.extend(lines);
        spec.prompt = prompt_lines.join("\n").trim().to_string();
    } else {
        spec.prompt = normalized.trim().to_string();
    }
    if spec.prompt.is_empty() {
        return Err("request file has no prompt text".into());
    }
    Ok(spec)
}

/// Read and parse one `.txt` request file from the read-only VFS.
pub fn read_request_file(
    files: &Arc<dyn EnvironmentFiles>,
    path: &str,
) -> Result<RequestSpec, String> {
    if !path.starts_with("/requests/") || !path.ends_with(".txt") {
        return Err(format!(
            "request target must be under /requests and end with .txt: {path}"
        ));
    }
    let normalized = crate::vfs::tree::normalize_path(path).map_err(|error| error.to_string())?;
    if normalized != path {
        return Err(format!("invalid request target path: {path}"));
    }
    let stat = files.stat(path).map_err(|error| error.to_string())?;
    if stat.is_dir {
        return Err(format!("request target is a directory: {path}"));
    }
    let bytes = files.read(path).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_TARGET_BYTES {
        return Err(format!(
            "request file exceeds {MAX_TARGET_BYTES} bytes ({} bytes)",
            bytes.len()
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| "request file is not UTF-8 text".to_string())?;
    parse_request_text(&text)
}

/// Snapshot one `.sh` script target from the read-only VFS.
pub fn read_script_file(
    files: &Arc<dyn EnvironmentFiles>,
    path: &str,
) -> Result<String, String> {
    if !path.starts_with("/scripts/") || !path.ends_with(".sh") {
        return Err(format!(
            "script target must be under /scripts and end with .sh: {path}"
        ));
    }
    let normalized = crate::vfs::tree::normalize_path(path).map_err(|error| error.to_string())?;
    if normalized != path {
        return Err(format!("invalid script target path: {path}"));
    }
    let stat = files.stat(path).map_err(|error| error.to_string())?;
    if stat.is_dir {
        return Err(format!("script target is a directory: {path}"));
    }
    let bytes = files.read(path).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_TARGET_BYTES {
        return Err(format!(
            "script file exceeds {MAX_TARGET_BYTES} bytes ({} bytes)",
            bytes.len()
        ));
    }
    String::from_utf8(bytes).map_err(|_| "script file is not UTF-8 text".to_string())
}

/// True when the target path is a valid shell script target.
#[must_use]
pub fn is_script_target(path: &str) -> bool {
    path.starts_with("/scripts/") && path.ends_with(".sh")
}

/// True when the target path is a valid request file target.
#[must_use]
pub fn is_request_target(path: &str) -> bool {
    path.starts_with("/requests/") && path.ends_with(".txt")
}

/// Runtime error for a bad request or script target.
pub fn target_error(message: impl Into<String>) -> TalkError {
    TalkError::Task(message.into())
}
