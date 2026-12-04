//! Library growth from verified construction runs (§4 P7 step 7.6).
//!
//! Harvested components are *candidates*, never auto-published (O10):
//! `publish` is a separate, explicit step the tests never call implicitly.

use serde::{Deserialize, Serialize};

use crate::pack::CodePack;

/// One library candidate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateRecord {
    /// Candidate id.
    pub id: String,
    /// The harvested pack.
    pub pack: CodePack,
    /// Task that produced it.
    pub provenance_task: String,
    /// Explicitly published (default false; tests assert it stays false
    /// unless `publish` is called).
    pub published: bool,
}

/// Candidate library: register from verified runs, publish explicitly.
#[derive(Debug, Default)]
pub struct CandidateLibrary {
    records: Vec<CandidateRecord>,
}

impl CandidateLibrary {
    /// Empty library.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a candidate from a verified construction run.
    pub fn register(&mut self, id: &str, pack: CodePack, task: &str) -> &CandidateRecord {
        self.records.push(CandidateRecord {
            id: id.into(),
            pack,
            provenance_task: task.into(),
            published: false,
        });
        self.records.last().expect("just pushed")
    }

    /// Explicit publish step (operator action, audited elsewhere).
    pub fn publish(&mut self, id: &str) -> bool {
        if let Some(record) = self.records.iter_mut().find(|record| record.id == id) {
            record.published = true;
            true
        } else {
            false
        }
    }

    /// True when nothing was published behind the caller's back.
    #[must_use]
    pub fn none_published(&self) -> bool {
        self.records.iter().all(|record| !record.published)
    }

    /// All candidates.
    #[must_use]
    pub fn candidates(&self) -> &[CandidateRecord] {
        &self.records
    }
}
