//! Validation and publishing (§4 P12 12c, Eq. 7).
//!
//! Candidate → domain checks → `ValidationReport` → immutable version +
//! compatibility note. Task success never auto-publishes. Provenance and
//! license required. Registry keeps prior versions; historical tasks resolve
//! the exact version used.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Family of the candidate (drives domain checks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    /// Tool.
    Tool,
    /// Code.
    Code,
    /// Math.
    Math,
    /// Knowledge.
    Knowledge,
    /// Harness.
    Harness,
    /// Dev.
    Dev,
}

/// One domain check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainCheck {
    /// Check name.
    pub name: String,
    /// Passed.
    pub passed: bool,
}

/// Validation report: checks, verdict, provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Candidate id.
    pub candidate: String,
    /// Domain checks.
    pub checks: Vec<DomainCheck>,
    /// Verdict (`pass` / `fail`).
    pub verdict: String,
    /// Provenance actor (service identity).
    pub provenance: String,
    /// License declared.
    pub license: String,
}

/// Required domain checks per family (§4 P12 12c).
#[must_use]
pub fn required_checks(family: Family) -> Vec<String> {
    match family {
        Family::Tool => vec!["schema".into(), "live_or_recorded_run".into()],
        Family::Code => vec!["compile".into(), "carried_tests".into(), "closure".into()],
        Family::Math => vec![
            "scaffold_compile".into(),
            "example_compile".into(),
            "obligations".into(),
        ],
        Family::Knowledge => vec!["citation_support".into(), "preservation".into()],
        Family::Harness => vec![
            "mechanism_tests".into(),
            "matched_delta".into(),
            "scope_contract".into(),
        ],
        Family::Dev => vec!["compile".into(), "import_checks".into()],
    }
    .into_iter()
    .collect()
}

/// A publish candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishCandidate {
    /// Candidate id.
    pub id: String,
    /// Family.
    pub family: Family,
    /// Check outcomes by name.
    pub evidence: BTreeMap<String, bool>,
    /// Provenance actor (empty = missing).
    pub provenance: String,
    /// License (empty = missing).
    pub license: String,
    /// Human approver for the online path (None = offline mining path).
    pub approver: Option<String>,
}

/// Why publication was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PublishError {
    /// A domain check failed or is missing evidence.
    #[error("domain check failed: {0}")]
    CheckFailed(String),
    /// Provenance missing.
    #[error("provenance required")]
    ProvenanceMissing,
    /// License missing.
    #[error("license required")]
    LicenseMissing,
    /// Independent validation missing (task success is not evidence).
    #[error("independent validation required; task success never auto-publishes")]
    NoIndependentValidation,
    /// Online path without a recorded human approval.
    #[error("online publish requires a human approval")]
    ReviewRequired,
    /// Version IRI already published (immutability).
    #[error("version {0} already published and immutable")]
    AlreadyPublished(String),
}

/// One published version (immutable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedVersion {
    /// Candidate id.
    pub id: String,
    /// Version string.
    pub version: String,
    /// Compatibility note.
    pub compatibility: String,
    /// Approver (`miner` or human identity).
    pub approver: String,
}

/// The registry: published versions by (id, version). No overwrite path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    versions: BTreeMap<(String, String), PublishedVersion>,
}

impl Registry {
    /// Empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolve the exact version a historical task used.
    #[must_use]
    pub fn resolve(&self, id: &str, version: &str) -> Option<&PublishedVersion> {
        self.versions.get(&(id.to_string(), version.to_string()))
    }

    /// Publish: validate → assign version → record immutably. Returns the
    /// report and the published version. `independent` must be true: a task
    /// success never auto-publishes.
    pub fn publish(
        &mut self,
        candidate: &PublishCandidate,
        independent: bool,
        online: bool,
        next_version: &str,
    ) -> Result<(ValidationReport, PublishedVersion), PublishError> {
        if candidate.provenance.trim().is_empty() {
            return Err(PublishError::ProvenanceMissing);
        }
        if candidate.license.trim().is_empty() {
            return Err(PublishError::LicenseMissing);
        }
        if !independent {
            return Err(PublishError::NoIndependentValidation);
        }
        let mut checks = Vec::new();
        for name in required_checks(candidate.family) {
            let passed = candidate.evidence.get(&name).copied().unwrap_or(false);
            if !passed {
                return Err(PublishError::CheckFailed(name.clone()));
            }
            checks.push(DomainCheck { name, passed });
        }
        let approver = if online {
            match &candidate.approver {
                Some(approver) => approver.clone(),
                None => return Err(PublishError::ReviewRequired),
            }
        } else {
            "miner".into()
        };
        let key = (candidate.id.clone(), next_version.to_string());
        if self.versions.contains_key(&key) {
            return Err(PublishError::AlreadyPublished(format!(
                "{} {next_version}",
                candidate.id
            )));
        }
        let report = ValidationReport {
            candidate: candidate.id.clone(),
            checks,
            verdict: "pass".into(),
            provenance: candidate.provenance.clone(),
            license: candidate.license.clone(),
        };
        let published = PublishedVersion {
            id: candidate.id.clone(),
            version: next_version.into(),
            compatibility: format!("compatible with {} {next_version}", candidate.id),
            approver,
        };
        self.versions.insert(key, published.clone());
        Ok((report, published))
    }
}
