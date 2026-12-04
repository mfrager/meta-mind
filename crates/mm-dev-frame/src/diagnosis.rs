//! Diagnosis: the non-mutating model receives the issue, the activation
//! record, the modified repo, and the evidence — and returns `φ=(e,c,u)`
//! with direct/suspected labels. Diagnosis never overrides a
//! compile/test failure: a failing check stays failing; only attribution
//! and guidance are the diagnoser's output (P6 design 6).

use std::collections::HashMap;

/// One diagnosed failure: what broke, who is implicated, what to do.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DiagnosedFailure {
    /// Failing check (`build`, `tests`, ...).
    pub criterion: String,
    /// Artifact/component under test.
    pub artifact: String,
    /// Direct (error names the producer) or suspected (ranked candidate).
    pub certainty: String,
    /// Why this component (or ranking) was chosen.
    pub rationale: String,
    /// Ranked candidate producers for suspected failures.
    pub candidates: Vec<String>,
    /// Machine-usable guidance (`Reactivate`, `Replan`, ...).
    pub guidance_action: String,
    /// Guidance targets.
    pub guidance_targets: Vec<String>,
}

/// Diagnosis `φ` for one round: failures with component attribution.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DevDiagnosis {
    /// Implicated components with certainty labels.
    pub failures: Vec<DiagnosedFailure>,
    /// Preservation note: subjects the evidence clears.
    pub cleared: Vec<String>,
}

/// Diagnoser failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiagnosisError {
    /// No evidence to diagnose from.
    #[error("no evidence")]
    NoEvidence,
}

/// Evidence-attributed diagnoser over an index snapshot.
#[derive(Debug)]
pub struct Diagnoser {
    /// Component path → owning primitive id (for attribution targets).
    pub producers: HashMap<String, mm_primitive_core::PrimitiveId>,
}

impl Diagnoser {
    /// Diagnoser with producer identities.
    #[must_use]
    pub fn new(producers: HashMap<String, mm_primitive_core::PrimitiveId>) -> Self {
        Self { producers }
    }

    /// Diagnose `evidence` against the modified repo: attribute each
    /// failure to the component set with direct/suspected labels and emit
    /// guidance. Pure and non-mutating; never flips a failing check.
    pub fn diagnose(
        &self,
        index: &crate::index::RepositoryIndex,
        commands: &[crate::harness::CommandEvidence],
        issue: &str,
    ) -> Result<DevDiagnosis, DiagnosisError> {
        if commands.is_empty() {
            return Err(DiagnosisError::NoEvidence);
        }
        let mut failures = Vec::new();
        let mut cleared = Vec::new();
        for command in commands {
            let error = format!("{}; {}", command.stderr, command.stdout);
            // The artifact under test is the one the error names when it
            // names exactly one component path, else the command-implied
            // subject (mirrors the P4 engine's primary-artifact rule).
            let artifact = primary_artifact(&error, index, &command.command);
            if command.passed {
                cleared.push(artifact);
                continue;
            }
            let edges: Vec<(String, String)> = index
                .components
                .values()
                .flat_map(|component| {
                    component
                        .dependencies
                        .iter()
                        .map(|dependency| (component.path.clone(), dependency.clone()))
                })
                .collect();
            let observed = mm_primitive_verify::attribution::attribute_failure(
                &criterion_of(&command.command),
                &artifact,
                &error,
                &self.producers,
                &edges,
            );
            let guidance = mm_primitive_verify::build_guidance(&observed);
            let mut candidates: Vec<String> = observed
                .candidates
                .iter()
                .map(|id| id.as_string())
                .collect();
            candidates.sort();
            failures.push(DiagnosedFailure {
                criterion: observed.criterion.clone(),
                artifact: observed.artifact.clone(),
                certainty: match observed.certainty {
                    mm_primitive_verify::attribution::Certainty::Direct => "direct".into(),
                    mm_primitive_verify::attribution::Certainty::Suspected => "suspected".into(),
                },
                rationale: format!("{}: {}", issue, observed.rationale),
                candidates,
                guidance_action: guidance.action.clone(),
                guidance_targets: guidance.targets.clone(),
            });
        }
        failures.sort_by(|a, b| {
            a.criterion
                .cmp(&b.criterion)
                .then(a.artifact.cmp(&b.artifact))
        });
        cleared.sort();
        cleared.dedup();
        Ok(DevDiagnosis { failures, cleared })
    }
}

/// Criterion from a command line (`cargo test` → `tests`, ...).
fn criterion_of(command: &str) -> String {
    if command.contains("cargo test") || command.contains("test") {
        "tests".into()
    } else if command.contains("build")
        || command.contains("rustc")
        || command.contains("cargo check")
    {
        "build".into()
    } else if command.contains("clippy") || command.contains("lint") {
        "lint".into()
    } else {
        "resource_state".into()
    }
}

/// Artifact under test: the single component path named by the error
/// text, else the command-implied subject.
fn primary_artifact(error: &str, index: &crate::index::RepositoryIndex, command: &str) -> String {
    let lowered = error.to_lowercase();
    let mut named: Vec<&String> = index
        .components
        .keys()
        .filter(|path| {
            let needle = path.to_lowercase();
            !needle.is_empty() && lowered.contains(&needle)
        })
        .collect();
    named.sort();
    named.dedup();
    if named.len() == 1 {
        return named[0].clone();
    }
    command_subject(command)
}

/// Command-implied subject: the first path-like token, else the command's
/// first word.
fn command_subject(command: &str) -> String {
    for token in command.split_whitespace() {
        if token.ends_with(".rs") || token.contains('/') && !token.starts_with('-') {
            return token.to_string();
        }
    }
    command
        .split_whitespace()
        .next()
        .unwrap_or(command)
        .to_string()
}
