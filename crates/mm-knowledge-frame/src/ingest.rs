//! Out-of-process extraction (P8 runtime increment: extraction scripts in
//! Python; artifacts referenced, not inlined).
//!
//! The corpus is staged into the workspace, the script is written to
//! `scripts/`, and the backend runs it. The result is an artifact *path plus
//! hash*: stdout carries counts only, never the model's material, so a large
//! corpus never enters a prompt through a command result. The script
//! reproduces the Rust partitioner exactly (parity is tested).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mm_runtime_manager::{
    FilesystemEntry, FilesystemError, FilesystemMetadata, RuntimeBackend, RuntimeContext,
    RuntimeFilesystem, RuntimeId, RuntimeLimits, RuntimeRequest,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::config::KnowledgeConfig;
use crate::source::{ContentHash, SourceCorpus};

/// The script staged into `scripts/knowledge_extract.py`.
pub const EXTRACTION_SCRIPT: &str = include_str!("../scripts/knowledge_extract.py");

/// Workspace-relative locations.
pub const SOURCE_DIR: &str = "source";
/// Artifact path.
pub const ARTIFACT_PATH: &str = "artifacts/extraction.json";
/// Script path.
pub const SCRIPT_PATH: &str = "scripts/knowledge_extract.py";

/// A produced extraction artifact (a reference, never the bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionArtifact {
    /// Workspace-relative path.
    pub path: String,
    /// Content hash (`sha256:`).
    pub sha256: String,
    /// Regions found.
    pub regions: usize,
    /// Spans found.
    pub spans: usize,
}

/// One backend execution of the extraction job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionRun {
    /// Artifact reference.
    pub artifact: ExtractionArtifact,
    /// Bounded stdout preview (counts only).
    pub stdout_preview: String,
    /// Backend that ran it.
    pub runtime: String,
    /// Runtime version.
    pub runtime_version: String,
}

/// Ingest failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IngestError {
    /// Workspace I/O failed.
    #[error("ingest io: {0}")]
    Io(String),
    /// The backend failed as infrastructure.
    #[error("ingest runtime: {0}")]
    Runtime(String),
    /// The script exited nonzero.
    #[error("extraction script failed (exit {exit}): {stderr}")]
    Script {
        /// Exit code.
        exit: i32,
        /// Bounded stderr.
        stderr: String,
    },
    /// The script succeeded but wrote no artifact.
    #[error("extraction artifact `{0}` is missing")]
    MissingArtifact(String),
    /// The artifact did not parse.
    #[error("extraction artifact is invalid: {0}")]
    InvalidArtifact(String),
}

/// One span in the Python dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedSpan {
    /// Span id.
    pub id: String,
    /// Document.
    pub doc: String,
    /// Region id.
    pub region_id: String,
    /// Ordinal in region.
    pub ordinal: u32,
    /// Character start.
    pub start: usize,
    /// Character end.
    pub end: usize,
    /// Passage text.
    pub text: String,
}

/// One region in the Python dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedRegion {
    /// Region id.
    pub id: String,
    /// Document.
    pub doc: String,
    /// Title.
    pub title: String,
    /// Ordinal.
    pub ordinal: u32,
    /// Span ids.
    pub span_ids: Vec<String>,
}

/// The parsed artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionDump {
    /// Source id.
    pub source_id: String,
    /// Documents read.
    pub doc_count: usize,
    /// Regions.
    pub regions: Vec<ExtractedRegion>,
    /// Spans.
    pub spans: Vec<ExtractedSpan>,
}

/// Stage the corpus as markdown documents in `source/`.
///
/// A `manifest.json` records the corpus order so out-of-process extraction
/// partitions documents in the same order the in-process index does (region
/// ordinals are part of every span id).
pub fn stage_corpus(workspace: &Path, corpus: &SourceCorpus) -> Result<(), IngestError> {
    let dir = workspace.join(SOURCE_DIR);
    std::fs::create_dir_all(&dir).map_err(|error| IngestError::Io(error.to_string()))?;
    let mut names = Vec::new();
    for doc in &corpus.docs {
        let name = if doc.id.ends_with(".md") {
            doc.id.clone()
        } else {
            format!("{}.md", doc.id)
        };
        std::fs::write(dir.join(&name), &doc.text)
            .map_err(|error| IngestError::Io(error.to_string()))?;
        names.push(name);
    }
    let manifest = serde_json::json!({ "docs": names });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|error| IngestError::Io(error.to_string()))?,
    )
    .map_err(|error| IngestError::Io(error.to_string()))?;
    Ok(())
}

/// Write the extraction script; returns its workspace-relative path.
pub fn write_script(workspace: &Path) -> Result<String, IngestError> {
    let path = workspace.join(SCRIPT_PATH);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| IngestError::Io(error.to_string()))?;
    }
    std::fs::write(&path, EXTRACTION_SCRIPT).map_err(|error| IngestError::Io(error.to_string()))?;
    Ok(SCRIPT_PATH.into())
}

/// Run the extraction job through `backend`.
pub async fn run_extraction(
    backend: &dyn RuntimeBackend,
    workspace: &Path,
    corpus: &SourceCorpus,
    config: &KnowledgeConfig,
) -> Result<ExtractionRun, IngestError> {
    stage_corpus(workspace, corpus)?;
    let script = write_script(workspace)?;
    let source = std::fs::read_to_string(workspace.join(&script))
        .map_err(|error| IngestError::Io(error.to_string()))?;
    let request = RuntimeRequest {
        runtime: backend.id(),
        source,
        filename: Some("knowledge_extract.py".into()),
        args: vec![SOURCE_DIR.into(), ARTIFACT_PATH.into()],
        cwd: ".".into(),
        env: Vec::new(),
        timeout: Duration::from_millis(config.extraction_timeout_ms),
        stdin: None,
        mode: mm_runtime_manager::ExecutionMode::Worker,
    };
    let ctx = RuntimeContext {
        filesystem: Arc::new(WorkspaceFs::new(workspace)),
        cancellation: CancellationToken::new(),
        limits: RuntimeLimits::default(),
        execution_id: format!(
            "extract-{}",
            ulid::Ulid::from_datetime(std::time::SystemTime::now())
        ),
    };
    let output = backend
        .execute(request, ctx)
        .await
        .map_err(|error| IngestError::Runtime(error.to_string()))?;
    if output.exit_code != 0 {
        return Err(IngestError::Script {
            exit: output.exit_code,
            stderr: String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(2000)
                .collect(),
        });
    }
    let artifact_path = workspace.join(ARTIFACT_PATH);
    let bytes = std::fs::read(&artifact_path)
        .map_err(|_| IngestError::MissingArtifact(ARTIFACT_PATH.into()))?;
    let dump = parse_dump(&bytes)?;
    Ok(ExtractionRun {
        artifact: ExtractionArtifact {
            path: ARTIFACT_PATH.into(),
            sha256: ContentHash::of(&bytes),
            regions: dump.regions.len(),
            spans: dump.spans.len(),
        },
        stdout_preview: String::from_utf8_lossy(&output.stdout)
            .chars()
            .take(200)
            .collect(),
        runtime: output.runtime.0.clone(),
        runtime_version: output.runtime_version.clone(),
    })
}

/// Parse an extraction artifact.
pub fn parse_dump(bytes: &[u8]) -> Result<ExtractionDump, IngestError> {
    serde_json::from_slice(bytes).map_err(|error| IngestError::InvalidArtifact(error.to_string()))
}

/// Read a previously written artifact.
pub fn load_dump(workspace: &Path) -> Result<ExtractionDump, IngestError> {
    let bytes = std::fs::read(workspace.join(ARTIFACT_PATH))
        .map_err(|_| IngestError::MissingArtifact(ARTIFACT_PATH.into()))?;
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

/// Default runtime id for the extraction job.
#[must_use]
pub fn extraction_runtime() -> RuntimeId {
    RuntimeId::new("cpython-pyo3")
}
