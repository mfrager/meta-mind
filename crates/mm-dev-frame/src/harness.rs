//! Execution harness: apply staged edits to a snapshot, then run
//! build/test/lint/repro commands and record evidence with exit codes and
//! truncated outputs. Held-out evaluation tests stay hidden where the
//! benchmark requires it: reads through the harness are denied with
//! `Unauthorized`, while grading runs them out of band (P6 design 5).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Files the model may not read (held-out evaluation tests).
#[derive(Debug, Clone, Default)]
pub struct HoldoutSet {
    paths: Vec<String>,
}

impl HoldoutSet {
    /// Held-out repo-relative paths.
    #[must_use]
    pub fn new(paths: Vec<String>) -> Self {
        Self { paths }
    }

    /// True when `path` is held out.
    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        self.paths.iter().any(|held| held == path)
    }
}

/// Harness failures (infrastructure, never verdicts).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HarnessError {
    /// Filesystem failure.
    #[error("harness io: {0}")]
    Io(String),
    /// Held-out read denied.
    #[error("unauthorized: `{0}` is a held-out evaluation test")]
    Unauthorized(String),
}

/// One command outcome recorded as evidence.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandEvidence {
    /// Command run.
    pub command: String,
    /// Exit code (`None` on spawn/timeout failure).
    pub exit_code: Option<i32>,
    /// Pass/fail from the exit code.
    pub passed: bool,
    /// Truncated stdout.
    pub stdout: String,
    /// Truncated stderr.
    pub stderr: String,
    /// True when the command did not finish normally.
    pub infrastructure: bool,
}

/// Task result: per-command evidence plus the post-run snapshot hashes.
#[derive(Debug, Clone)]
pub struct TaskResult {
    /// Evidence per command, in run order.
    pub commands: Vec<CommandEvidence>,
    /// File hashes after the run (`path` → `sha256:...`).
    pub hashes: HashMap<String, String>,
    /// True when every command passed.
    pub passed: bool,
}

/// Execution harness over a workspace snapshot directory.
#[derive(Debug)]
pub struct ExecutionHarness {
    /// Snapshot root (staged edits land here).
    pub root: PathBuf,
    holdout: HoldoutSet,
    collector: mm_primitive_verify::ProcessCollector,
}

impl ExecutionHarness {
    /// Harness over `root` with `holdout` hidden paths.
    #[must_use]
    pub fn new(root: &Path, holdout: HoldoutSet) -> Self {
        Self {
            root: root.to_path_buf(),
            holdout,
            collector: mm_primitive_verify::ProcessCollector::bounded(root.to_path_buf()),
        }
    }

    /// Pass parent-environment variables through the cleared spawn base
    /// (P1 `env_allowlist` precedent: the model names values, the host
    /// approves the names; toolchain paths are needed to run builds).
    #[must_use]
    pub fn passthrough(mut self, names: &[&str]) -> Self {
        for name in names {
            if let Ok(value) = std::env::var(name) {
                self.collector.env.insert((*name).into(), value);
            }
        }
        self
    }

    /// Read a file through the harness (held-out reads denied).
    pub fn read_file(&self, path: &str) -> Result<String, HarnessError> {
        if self.holdout.contains(path) {
            return Err(HarnessError::Unauthorized(path.into()));
        }
        std::fs::read_to_string(self.root.join(path))
            .map_err(|error| HarnessError::Io(error.to_string()))
    }

    /// Stage one edit (ownership already enforced by the editor).
    pub fn stage_edit(&self, path: &str, content: &str) -> Result<(), HarnessError> {
        if self.holdout.contains(path) {
            return Err(HarnessError::Unauthorized(path.into()));
        }
        let full = self.root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| HarnessError::Io(error.to_string()))?;
        }
        std::fs::write(&full, content).map_err(|error| HarnessError::Io(error.to_string()))
    }

    /// Run `commands` (`program + args` each) and collect evidence.
    pub async fn run_commands(
        &self,
        task: mm_primitive_core::TaskId,
        round: u32,
        commands: &[Vec<String>],
    ) -> TaskResult {
        let mut out = Vec::new();
        for command in commands {
            let (program, args) = command
                .split_first()
                .map(|(first, rest)| (first.as_str(), rest.to_vec()))
                .unwrap_or(("", Vec::new()));
            let collected = self
                .collector
                .run_command("dev", &command.join(" "), program, &args)
                .await;
            let evidence = CommandEvidence {
                command: command.join(" "),
                exit_code: collected.evidence.exit_code,
                passed: collected.evidence.exit_code == Some(0) && !collected.infrastructure,
                stdout: collected.stdout,
                stderr: collected.stderr,
                infrastructure: collected.infrastructure,
            };
            let _ = (task, round);
            out.push(evidence);
        }
        let passed = out.iter().all(|evidence| evidence.passed);
        TaskResult {
            commands: out,
            hashes: hash_tree(&self.root),
            passed,
        }
    }
}

/// Hash every file under `root` (`path` → `sha256:...`), skipping build
/// output so hashes compare across runs.
#[must_use]
pub fn hash_tree(root: &Path) -> HashMap<String, String> {
    use sha2::{Digest, Sha256};
    let mut hashes = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    if name == "target" || name == ".git" {
                        continue;
                    }
                }
                stack.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                let rel = path
                    .strip_prefix(root)
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let digest = Sha256::digest(&bytes);
                hashes.insert(rel, format!("sha256:{digest:x}"));
            }
        }
    }
    hashes
}
