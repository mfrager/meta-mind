//! Editable transcript + meter footer (Freehand Appendix B, Phase 3).
//!
//! After each turn the host serializes the native message array to
//! `transcript.json`; the model may edit it (prune, shorten, reorganize,
//! insert native image blocks) and the edited array is what gets sent next.
//! Malformed edits revert to the last good version with error feedback.
//! Every turn also appends the one-line status footer:
//! `[harness] turn <t> | context <c> tokens | total in <i> (cached <k>)
//! out <o> | $<d> | <m> min elapsed`.

use std::path::{Path, PathBuf};

/// Session transcript location under the server data dir.
/// The prompt shows the logical `$FREEHAND_SESSION` path
/// (`/freehand/<session>/transcript.json`); this is the host-side file it
/// maps to.
#[must_use]
pub fn transcript_path(data_dir: &Path, session_id: &str) -> PathBuf {
    data_dir
        .join("transcripts")
        .join(session_id)
        .join("transcript.json")
}

/// Logical path shown to the model for one session.
#[must_use]
pub fn transcript_logical_path(session_id: &str) -> String {
    format!("/freehand/{session_id}/transcript.json")
}

/// Render the one-line status footer (Freehand Appendix B §3).
#[must_use]
pub fn render_footer(
    turn: &str,
    context_tokens: u64,
    total_in: u64,
    cached: u64,
    total_out: u64,
    cost_micros: i64,
    elapsed_min: f64,
) -> String {
    format!(
        "[harness] turn {turn} | context {context_tokens} tokens | total in {total_in} (cached {cached}) out {total_out} | ${:.3} | {elapsed_min:.1} min elapsed",
        cost_micros.max(0) as f64 / 1_000_000.0,
    )
}

/// Estimate context tokens from message texts (chars/4, documented estimate).
#[must_use]
pub fn estimate_context_tokens(texts: &[&str]) -> u64 {
    let chars: usize = texts.iter().map(|text| text.chars().count()).sum::<usize>() + 16;
    (chars / 4) as u64
}

/// Read the transcript file, adopting the model edit when valid.
///
/// - Missing file: returns `fallback` (nothing to adopt yet).
/// - Valid JSON array: returns the edited array (adopted).
/// - Malformed or non-array: rewrites `fallback`, returns `Err(feedback)`
///   the caller surfaces to the model.
pub fn adopt_transcript(
    path: &Path,
    fallback: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(fallback.clone());
        }
        Err(error) => return Err(format!("transcript.json unreadable: {error}")),
    };
    match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(value) if value.is_array() => Ok(value),
        _ => {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(
                path,
                serde_json::to_string_pretty(fallback).unwrap_or_default(),
            );
            Err(
                "transcript.json malformed: reverted to the last good version; simplify and retry"
                    .into(),
            )
        }
    }
}

/// Persist the native message array for one session.
pub fn write_transcript(path: &Path, messages: &serde_json::Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(messages).unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_shape_matches_freehand() {
        let footer = render_footer("t1", 18450, 80, 0, 98, 0, 0.0);
        assert!(footer.starts_with("[harness] turn t1"));
        assert!(footer.contains("context 18450 tokens"));
        assert!(footer.contains("total in 80 (cached 0) out 98"));
        assert!(footer.contains("$0.000"));
        assert!(footer.contains("min elapsed"));
    }

    #[test]
    fn missing_transcript_returns_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript.json");
        let fallback = serde_json::json!([{"role": "user"}]);
        assert_eq!(adopt_transcript(&path, &fallback).unwrap(), fallback);
    }

    #[test]
    fn valid_edit_is_adopted_and_malformed_reverts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript.json");
        let fallback = serde_json::json!([{"role": "user", "text": "hi"}]);
        write_transcript(
            &path,
            &serde_json::json!([{"role": "user", "text": "trimmed"}]),
        )
        .unwrap();
        let adopted = adopt_transcript(&path, &fallback).unwrap();
        assert_eq!(
            adopted,
            serde_json::json!([{"role": "user", "text": "trimmed"}])
        );
        std::fs::write(&path, "{oops").unwrap();
        let error = adopt_transcript(&path, &fallback).unwrap_err();
        assert!(error.contains("reverted"));
        // Reverted on disk.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&raw).unwrap(),
            fallback
        );
    }

    #[test]
    fn transcript_paths_are_session_scoped() {
        let path = transcript_path(Path::new("data/core"), "s1");
        assert_eq!(
            path,
            PathBuf::from("data/core/transcripts/s1/transcript.json")
        );
        assert_eq!(
            transcript_logical_path("s1"),
            "/freehand/s1/transcript.json"
        );
    }
}
