//! Workspace initializer: the §2.4 + §14.9 layout (§10.5).
//!
//! The first ten entries are projections or task records; `memory/` and
//! `runtime/` are runtime-owned surfaces the model reads/writes only
//! through the shell.

use std::path::Path;

use thiserror::Error;

/// Workspace failures.
#[derive(Debug, Error)]
pub enum WorkspaceError {
    /// Filesystem failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// JSON failure.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

/// Expected layout (files + directories).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceLayout {
    /// Workspace root.
    pub root: std::path::PathBuf,
}

/// Initialize (or verify) a task workspace. Idempotent: existing files are
/// kept, missing ones are created with minimal valid content.
pub fn init_workspace(root: &Path) -> Result<WorkspaceLayout, WorkspaceError> {
    for dir in [
        "mailbox",
        "artifacts",
        "evidence",
        "scripts",
        "logs",
        "checkpoints",
        "memory",
        "runtime",
    ] {
        std::fs::create_dir_all(root.join(dir))?;
    }
    write_if_missing(&root.join("task.json"), r#"{"version":1}"#)?;
    write_if_missing(&root.join("transcript.json"), "[]")?;
    write_if_missing(&root.join("state.json"), r#"{"version":1,"pins":{}}"#)?;
    write_if_missing(
        &root.join("graph.json"),
        r#"{"version":1,"nodes":[],"edges":[]}"#,
    )?;
    write_if_missing(
        &root.join("memory/working.md"),
        "# Working notes\n\nModel-owned notes. Never evidence.\n",
    )?;
    write_if_missing(&root.join("runtime/meter"), "Session elapsed: 00:00\n")?;
    Ok(WorkspaceLayout {
        root: root.to_path_buf(),
    })
}

fn write_if_missing(path: &Path, content: &str) -> Result<(), WorkspaceError> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializer_creates_full_layout_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        init_workspace(&root).unwrap();
        for rel in [
            "task.json",
            "transcript.json",
            "state.json",
            "graph.json",
            "memory/working.md",
            "runtime/meter",
            "mailbox",
            "artifacts",
            "evidence",
            "scripts",
            "logs",
            "checkpoints",
        ] {
            assert!(root.join(rel).exists(), "missing {rel}");
        }
        // Second run keeps model-owned notes.
        std::fs::write(root.join("memory/working.md"), "# mine\n").unwrap();
        init_workspace(&root).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("memory/working.md")).unwrap(),
            "# mine\n"
        );
        // JSON files stay valid.
        for rel in ["task.json", "transcript.json", "state.json", "graph.json"] {
            let text = std::fs::read_to_string(root.join(rel)).unwrap();
            let _: serde_json::Value = serde_json::from_str(&text).unwrap();
        }
    }
}
