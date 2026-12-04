//! Representation policy as a versioned artifact (P8 4a/8.5).
//!
//! The policy records *how* the model is represented (unit granularity,
//! indexing keys, activation ordering), never *what* the source says.
//! A TaskLearn run that changes it publishes a new version derived from the
//! previous one with the guidance-task delta as evidence. Activation reads
//! the policy pinned to the model's source version; if the source advanced,
//! the policy is stale and activation refuses (never a silent fallback).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How finely units are represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyGranularity {
    /// One paragraph-level passage per unit (default).
    Span,
    /// One statement per unit.
    Unit,
    /// One region-level summary per unit.
    Region,
}

impl PolicyGranularity {
    /// Wire name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Span => "span",
            Self::Unit => "unit",
            Self::Region => "region",
        }
    }
}

/// Versioned representation policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepresentationPolicy {
    /// Policy version for this source (monotonic).
    pub version: u32,
    /// Unit granularity.
    pub granularity: PolicyGranularity,
    /// Keys the model is indexed by (`entity`, `region`, `condition`, ...).
    pub indexing_keys: Vec<String>,
    /// Order in which unit kinds are presented when answering.
    pub activation_ordering: Vec<String>,
    /// Evidence that justified this version (guidance deltas, audits).
    pub evidence: Vec<String>,
    /// Source version this policy is pinned to.
    pub source_version: String,
    /// Previous policy version (`prov:wasDerivedFrom`).
    pub derived_from: Option<u32>,
    /// Set when the source advanced; blocks activation.
    pub stale: bool,
}

impl RepresentationPolicy {
    /// Version 1 for a source version.
    #[must_use]
    pub fn initial(source_version: &str) -> Self {
        Self {
            version: 1,
            granularity: PolicyGranularity::Unit,
            indexing_keys: vec!["entity".into(), "region".into()],
            activation_ordering: vec![
                "negative".into(),
                "condition".into(),
                "exception".into(),
                "mechanism".into(),
                "property".into(),
                "relation".into(),
            ],
            evidence: Vec::new(),
            source_version: source_version.into(),
            derived_from: None,
            stale: false,
        }
    }

    /// Rank of a kind in the presentation order (unknown kinds last).
    #[must_use]
    pub fn rank(&self, kind: &str) -> usize {
        self.activation_ordering
            .iter()
            .position(|entry| entry == kind)
            .unwrap_or(usize::MAX)
    }
}

/// Guidance-task outcome used to recalibrate the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDelta {
    /// Failing tasks before revision.
    pub failed: usize,
    /// Failing tasks after revision.
    pub fixed: usize,
    /// Regions revised.
    pub revised_regions: usize,
    /// Regions in the model.
    pub total_regions: usize,
}

impl PolicyDelta {
    /// Was the recalibration justified? (progress and broad revision)
    #[must_use]
    pub fn is_improvement(&self) -> bool {
        self.fixed > 0 && self.failed > 0
    }

    /// Broad-revision flag: more than 40% of regions changed.
    #[must_use]
    pub fn broad(&self) -> bool {
        self.total_regions > 0 && self.revised_regions * 10 > self.total_regions * 4
    }
}

/// Derive the next policy version from a TaskLearn delta.
#[must_use]
pub fn recalibrate_policy(old: &RepresentationPolicy, delta: &PolicyDelta) -> RepresentationPolicy {
    let mut next = old.clone();
    next.version = old.version + 1;
    next.derived_from = Some(old.version);
    next.evidence = vec![format!(
        "task_learn: failed={} fixed={} regions_revised={}/{}",
        delta.failed, delta.fixed, delta.revised_regions, delta.total_regions
    )];
    if delta.broad() {
        // Broad misses mean statement-level units hid structure; index by
        // the stronger keys and present conditions first.
        next.granularity = PolicyGranularity::Span;
        for key in ["condition", "exception"] {
            if !next.indexing_keys.iter().any(|entry| entry == key) {
                next.indexing_keys.push(key.into());
            }
        }
        let mut ordering = vec!["condition".to_string(), "exception".to_string()];
        for kind in &next.activation_ordering {
            if !ordering.contains(kind) {
                ordering.push(kind.clone());
            }
        }
        next.activation_ordering = ordering;
    }
    next
}

/// Policy errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    /// No policy for this source.
    #[error("no representation policy for `{0}`")]
    Unknown(String),
    /// The policy predates the current source version (or is marked stale).
    #[error("representation policy for `{0}` is stale (source `{1}`)")]
    Stale(String, String),
    /// A recalibration did not derive from the active version.
    #[error("policy version {0} does not derive from the active version")]
    NonLinear(u32),
}

/// Policies per source, append-only (versions are immutable).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyStore {
    by_source: BTreeMap<String, Vec<RepresentationPolicy>>,
}

impl PolicyStore {
    /// Empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed (or append) a policy version.
    pub fn publish(&mut self, source_id: &str, policy: RepresentationPolicy) {
        let versions = self.by_source.entry(source_id.into()).or_default();
        if let Some(last) = versions.last() {
            if policy.version <= last.version {
                // Versions are immutable: a conflicting version is refused
                // by the caller and never overwrites history.
                return;
            }
        }
        versions.push(policy);
    }

    /// Latest policy version for a source.
    #[must_use]
    pub fn latest(&self, source_id: &str) -> Option<&RepresentationPolicy> {
        self.by_source
            .get(source_id)
            .and_then(|versions| versions.last())
    }

    /// Policy pinned to `source_version`; stale when they disagree.
    pub fn active(
        &self,
        source_id: &str,
        source_version: &str,
    ) -> Result<&RepresentationPolicy, PolicyError> {
        let policy = self
            .latest(source_id)
            .ok_or_else(|| PolicyError::Unknown(source_id.into()))?;
        if policy.stale || policy.source_version != source_version {
            return Err(PolicyError::Stale(source_id.into(), source_version.into()));
        }
        Ok(policy)
    }

    /// Mark every version for a source stale (source advanced).
    pub fn mark_stale(&mut self, source_id: &str) {
        if let Some(versions) = self.by_source.get_mut(source_id) {
            for policy in versions {
                policy.stale = true;
            }
        }
    }

    /// Publish a derived policy; refuses a non-linear version.
    pub fn recalibrate(
        &mut self,
        source_id: &str,
        mut candidate: RepresentationPolicy,
    ) -> Result<RepresentationPolicy, PolicyError> {
        let active = self
            .latest(source_id)
            .ok_or_else(|| PolicyError::Unknown(source_id.into()))?;
        if candidate.version != active.version + 1 || candidate.derived_from != Some(active.version)
        {
            return Err(PolicyError::NonLinear(candidate.version));
        }
        if candidate.granularity != active.granularity {
            // A granularity change re-represents the model, so it cannot
            // silently ride along with an unrelated revision.
            candidate.evidence.push(format!(
                "granularity: {} -> {}",
                active.granularity.as_str(),
                candidate.granularity.as_str()
            ));
        }
        self.publish(source_id, candidate.clone());
        Ok(candidate)
    }

    /// Number of versions for a source.
    #[must_use]
    pub fn versions(&self, source_id: &str) -> usize {
        self.by_source.get(source_id).map_or(0, Vec::len)
    }
}
