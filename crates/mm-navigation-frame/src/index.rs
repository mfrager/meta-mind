//! Out-of-process indexing (P9 runtime increment: retrieval/index scripts; no
//! new backend). The space manifest is staged, `nav_index.py` runs through the
//! runtime plane, and the result is an artifact *path plus hash* — stdout
//! carries counts only, never document text. The script reproduces the Rust
//! partitioner and WorkerCard generator exactly; parity is tested.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mm_runtime_manager::{
    FilesystemEntry, FilesystemError, FilesystemMetadata, RuntimeBackend, RuntimeContext,
    RuntimeFilesystem, RuntimeId, RuntimeLimits, RuntimeRequest,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::card::WorkerCard;
use crate::config::NavConfig;
use crate::space::{Space, Territory};
use crate::text::hash_bytes;

/// The script staged into `scripts/nav_index.py`.
pub const INDEX_SCRIPT: &str = include_str!("../scripts/nav_index.py");

/// Workspace-relative space directory.
pub const SPACE_DIR: &str = "space";
/// Artifact path.
pub const ARTIFACT_PATH: &str = "artifacts/nav_index.json";
/// Script path.
pub const SCRIPT_PATH: &str = "scripts/nav_index.py";

/// A produced index artifact (a reference, never the bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexArtifact {
    /// Workspace-relative path.
    pub path: String,
    /// Content hash (`sha256:`).
    pub sha256: String,
    /// Territories found.
    pub territories: usize,
    /// Cards found.
    pub cards: usize,
}

/// One backend execution of the index job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexRun {
    /// Artifact reference.
    pub artifact: IndexArtifact,
    /// Bounded stdout preview (counts only).
    pub stdout_preview: String,
    /// Backend that ran it.
    pub runtime: String,
    /// Runtime version.
    pub runtime_version: String,
}

/// Indexing failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IndexError {
    /// Workspace I/O failed.
    #[error("index io: {0}")]
    Io(String),
    /// The backend failed as infrastructure.
    #[error("index runtime: {0}")]
    Runtime(String),
    /// The script exited nonzero.
    #[error("index script failed (exit {exit}): {stderr}")]
    Script {
        /// Exit code.
        exit: i32,
        /// Bounded stderr.
        stderr: String,
    },
    /// The script succeeded but wrote no artifact.
    #[error("index artifact `{0}` is missing")]
    MissingArtifact(String),
    /// The artifact did not parse.
    #[error("index artifact is invalid: {0}")]
    InvalidArtifact(String),
}

/// The parsed artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexDump {
    /// Space id.
    pub space_id: String,
    /// Space version.
    pub version: String,
    /// Territories, in map order.
    pub territories: Vec<Territory>,
    /// Cards, in map order.
    pub cards: Vec<WorkerCard>,
}

/// Stage the space manifest.
pub fn stage_space(workspace: &Path, space: &Space) -> Result<(), IndexError> {
    let dir = workspace.join(SPACE_DIR);
    std::fs::create_dir_all(&dir).map_err(|error| IndexError::Io(error.to_string()))?;
    let manifest =
        serde_json::to_vec_pretty(space).map_err(|error| IndexError::Io(error.to_string()))?;
    std::fs::write(dir.join("manifest.json"), manifest)
        .map_err(|error| IndexError::Io(error.to_string()))?;
    Ok(())
}

/// Write the index script; returns its workspace-relative path.
pub fn write_script(workspace: &Path) -> Result<String, IndexError> {
    let path = workspace.join(SCRIPT_PATH);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| IndexError::Io(error.to_string()))?;
    }
    std::fs::write(&path, INDEX_SCRIPT).map_err(|error| IndexError::Io(error.to_string()))?;
    Ok(SCRIPT_PATH.into())
}

/// Run the index job through `backend`.
pub async fn run_index(
    backend: &dyn RuntimeBackend,
    workspace: &Path,
    space: &Space,
    config: &NavConfig,
) -> Result<IndexRun, IndexError> {
    stage_space(workspace, space)?;
    let script = write_script(workspace)?;
    let source = std::fs::read_to_string(workspace.join(&script))
        .map_err(|error| IndexError::Io(error.to_string()))?;
    let request = RuntimeRequest {
        runtime: backend.id(),
        source,
        filename: Some("nav_index.py".into()),
        args: vec![
            SPACE_DIR.into(),
            ARTIFACT_PATH.into(),
            config.max_territory_size.to_string(),
            config.max_territory_depth.to_string(),
        ],
        cwd: ".".into(),
        env: Vec::new(),
        timeout: Duration::from_millis(config.index_timeout_ms),
        stdin: None,
        mode: mm_runtime_manager::ExecutionMode::Worker,
    };
    let ctx = RuntimeContext {
        filesystem: Arc::new(WorkspaceFs::new(workspace)),
        cancellation: CancellationToken::new(),
        limits: RuntimeLimits::default(),
        execution_id: format!("nav-index-{}", ulid_like(std::time::SystemTime::now())),
    };
    let output = backend
        .execute(request, ctx)
        .await
        .map_err(|error| IndexError::Runtime(error.to_string()))?;
    if output.exit_code != 0 {
        return Err(IndexError::Script {
            exit: output.exit_code,
            stderr: String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(2000)
                .collect(),
        });
    }
    let artifact_path = workspace.join(ARTIFACT_PATH);
    let bytes = std::fs::read(&artifact_path)
        .map_err(|_| IndexError::MissingArtifact(ARTIFACT_PATH.into()))?;
    let dump = parse_dump(&bytes)?;
    Ok(IndexRun {
        artifact: IndexArtifact {
            path: ARTIFACT_PATH.into(),
            sha256: hash_bytes(&bytes),
            territories: dump.territories.len(),
            cards: dump.cards.len(),
        },
        stdout_preview: String::from_utf8_lossy(&output.stdout)
            .chars()
            .take(200)
            .collect(),
        runtime: output.runtime.0.clone(),
        runtime_version: output.runtime_version.clone(),
    })
}

fn ulid_like(now: std::time::SystemTime) -> String {
    let millis = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    format!("{millis:013}")
}

/// Parse an index artifact.
pub fn parse_dump(bytes: &[u8]) -> Result<IndexDump, IndexError> {
    serde_json::from_slice(bytes).map_err(|error| IndexError::InvalidArtifact(error.to_string()))
}

/// Read a previously written artifact.
pub fn load_dump(workspace: &Path) -> Result<IndexDump, IndexError> {
    let bytes = std::fs::read(workspace.join(ARTIFACT_PATH))
        .map_err(|_| IndexError::MissingArtifact(ARTIFACT_PATH.into()))?;
    parse_dump(&bytes)
}

/// Workspace-rooted filesystem handed to a backend.
#[derive(Debug, Clone)]
pub struct WorkspaceFs {
    root: PathBuf,
}

impl WorkspaceFs {
    /// Root at `root`.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn resolve(&self, path: &str) -> Result<PathBuf, FilesystemError> {
        let joined = self.root.join(path);
        let root = self
            .root
            .canonicalize()
            .map_err(|error| FilesystemError::Io(error.to_string()))?;
        let parent = joined
            .parent()
            .ok_or_else(|| FilesystemError::Io("path has no parent".into()))?;
        let parent = if parent.exists() {
            parent
                .canonicalize()
                .map_err(|error| FilesystemError::Io(error.to_string()))?
        } else {
            parent.to_path_buf()
        };
        if !parent.starts_with(&root) {
            return Err(FilesystemError::Escape(path.into()));
        }
        Ok(joined)
    }
}

#[async_trait::async_trait]
impl RuntimeFilesystem for WorkspaceFs {
    async fn read(&self, path: &str) -> Result<Vec<u8>, FilesystemError> {
        let path = self.resolve(path)?;
        std::fs::read(path).map_err(|error| FilesystemError::Io(error.to_string()))
    }

    async fn write(&self, path: &str, data: &[u8]) -> Result<(), FilesystemError> {
        let path = self.resolve(path)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| FilesystemError::Io(error.to_string()))?;
        }
        std::fs::write(path, data).map_err(|error| FilesystemError::Io(error.to_string()))
    }

    async fn exists(&self, path: &str) -> Result<bool, FilesystemError> {
        Ok(self.resolve(path)?.exists())
    }

    async fn list(&self, path: &str) -> Result<Vec<FilesystemEntry>, FilesystemError> {
        let dir = self.resolve(path)?;
        let path = path.trim_end_matches('/').to_string();
        let entries =
            std::fs::read_dir(dir).map_err(|error| FilesystemError::Io(error.to_string()))?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| FilesystemError::Io(error.to_string()))?;
            let metadata = entry
                .metadata()
                .map_err(|error| FilesystemError::Io(error.to_string()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            };
            out.push(FilesystemEntry {
                path: relative,
                is_dir: metadata.is_dir(),
                size: metadata.len(),
            });
        }
        Ok(out)
    }

    async fn metadata(&self, path: &str) -> Result<FilesystemMetadata, FilesystemError> {
        let path = self.resolve(path)?;
        let metadata =
            std::fs::metadata(path).map_err(|error| FilesystemError::Io(error.to_string()))?;
        Ok(FilesystemMetadata {
            size: metadata.len(),
            is_dir: metadata.is_dir(),
        })
    }

    async fn remove(&self, path: &str) -> Result<(), FilesystemError> {
        let path = self.resolve(path)?;
        std::fs::remove_file(path).map_err(|error| FilesystemError::Io(error.to_string()))
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), FilesystemError> {
        let from = self.resolve(from)?;
        let to = self.resolve(to)?;
        std::fs::rename(from, to).map_err(|error| FilesystemError::Io(error.to_string()))
    }
}

/// Default runtime id for the index job.
#[must_use]
pub fn index_runtime() -> RuntimeId {
    RuntimeId::new("cpython-pyo3")
}
