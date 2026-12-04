//! Induced library: every persistent file is a candidate primitive. A
//! file created during the task registers as a new `DevFrame` with
//! provenance `created in task X` — recorded but *unpublished* (P10:
//! publishing requires independent VALIDATE; P12 owns the publish path).

/// One induced candidate: recorded, never auto-published.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InducedRecord {
    /// Repo-relative path.
    pub path: String,
    /// Task that created it.
    pub task: String,
    /// Symbols declared.
    pub symbols: Vec<String>,
    /// Provenance (`created in task <id>`).
    pub provenance: String,
    /// Always false until the P12 publish path admits it.
    pub published: bool,
}

/// Induced-library registry (task-local candidates).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InducedLibrary {
    records: Vec<InducedRecord>,
}

impl InducedLibrary {
    /// Empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a created file as a candidate (unpublished by construction).
    pub fn register(
        &mut self,
        path: &str,
        task: &mm_primitive_core::TaskId,
        symbols: Vec<String>,
    ) -> &InducedRecord {
        self.records.push(InducedRecord {
            path: path.into(),
            task: task.as_string(),
            symbols,
            provenance: format!("created in task {}", task.as_string()),
            published: false,
        });
        self.records.last().expect("pushed")
    }

    /// All candidates.
    #[must_use]
    pub fn records(&self) -> &[InducedRecord] {
        &self.records
    }

    /// True when every record is still unpublished.
    #[must_use]
    pub fn none_published(&self) -> bool {
        self.records.iter().all(|record| !record.published)
    }
}
