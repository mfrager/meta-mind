//! Failure attribution: direct vs suspected (O9-inputs).
//!
//! Direct: the failing artifact is produced by exactly one activated
//! primitive and the error names it (compiler error in a generated file).
//! Suspected: integration/runtime failures with multiple candidate
//! producers; ranked candidates with rationale, never a bare guess.

use std::collections::HashMap;

use mm_primitive_core::{ImplicatedPrimitive, PrimitiveId};

/// Attribution certainty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// Error names the single producing artifact.
    Direct,
    /// Ranked candidates with rationale.
    Suspected,
}

/// One observed failure: criterion, artifact, error, producer graph.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ObservedFailure {
    /// Failing check (`tests`, `build`, `resource_state`, ...).
    pub criterion: String,
    /// Artifact/component under test.
    pub artifact: String,
    /// Error text (truncated at collection).
    pub error: String,
    /// Producing primitive when directly identified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer: Option<PrimitiveId>,
    /// Consumer artifacts downstream of the failure.
    #[serde(default)]
    pub consumers: Vec<String>,
    /// Producer→consumer edges touching the failure.
    #[serde(default)]
    pub edges: Vec<(String, String)>,
    /// Direct or suspected.
    pub certainty: Certainty,
    /// Why this producer (or ranking) was chosen.
    pub rationale: String,
    /// Ranked candidate producers for suspected failures.
    #[serde(default)]
    pub candidates: Vec<PrimitiveId>,
}

impl ObservedFailure {
    /// Project onto the core implicated-primitive record (Phase 5 reads).
    #[must_use]
    pub fn implicated(&self) -> Vec<ImplicatedPrimitive> {
        match self.certainty {
            Certainty::Direct => self
                .producer
                .as_ref()
                .map(|producer| {
                    vec![ImplicatedPrimitive {
                        id: *producer,
                        certainty: "direct".into(),
                        rationale: self.rationale.clone(),
                    }]
                })
                .unwrap_or_default(),
            Certainty::Suspected => self
                .candidates
                .iter()
                .enumerate()
                .map(|(rank, candidate)| ImplicatedPrimitive {
                    id: *candidate,
                    certainty: "suspected".into(),
                    rationale: format!("rank {rank}: {}", self.rationale),
                })
                .collect(),
        }
    }
}

/// Attribute one failure.
///
/// `producers` maps artifact subject → producing primitive; `edges` are
/// (upstream, downstream) artifact pairs. The error is matched against
/// artifact names case-insensitively; a single named artifact with one
/// producer is direct, anything else is ranked-suspected.
#[must_use]
pub fn attribute_failure(
    criterion: &str,
    artifact: &str,
    error: &str,
    producers: &HashMap<String, PrimitiveId>,
    edges: &[(String, String)],
) -> ObservedFailure {
    let lowered = error.to_lowercase();
    let mut named: Vec<&String> = producers
        .keys()
        .filter(|subject| {
            let needle = subject.to_lowercase();
            !needle.is_empty() && lowered.contains(&needle)
        })
        .collect();
    named.sort();
    named.dedup();
    let consumers: Vec<String> = edges
        .iter()
        .filter(|(upstream, _)| upstream == artifact)
        .map(|(_, downstream)| downstream.clone())
        .collect();
    let touching: Vec<(String, String)> = edges
        .iter()
        .filter(|(upstream, downstream)| upstream == artifact || downstream == artifact)
        .cloned()
        .collect();
    if named.len() == 1 && named[0] == artifact {
        if let Some(producer) = producers.get(artifact) {
            return ObservedFailure {
                criterion: criterion.into(),
                artifact: artifact.into(),
                error: truncate(error),
                producer: Some(*producer),
                consumers,
                edges: touching,
                certainty: Certainty::Direct,
                rationale: format!("error names `{artifact}`, produced by exactly one primitive"),
                candidates: vec![],
            };
        }
    }
    let candidates: Vec<PrimitiveId> = if named.is_empty() {
        let mut all: Vec<PrimitiveId> = producers.values().copied().collect();
        all.sort_by_key(|id| id.as_string());
        all.dedup_by(|left, right| left.as_string() == right.as_string());
        all
    } else {
        named
            .iter()
            .filter_map(|subject| producers.get(*subject))
            .cloned()
            .collect()
    };
    ObservedFailure {
        criterion: criterion.into(),
        artifact: artifact.into(),
        error: truncate(error),
        producer: None,
        consumers,
        edges: touching,
        certainty: Certainty::Suspected,
        rationale: if named.is_empty() {
            format!(
                "error names no single artifact; {} candidate producers ranked",
                candidates.len()
            )
        } else {
            format!(
                "error names {} artifacts; ranked by mention order",
                named.len()
            )
        },
        candidates,
    }
}

/// Bound error text kept on a failure (2 KiB).
fn truncate(error: &str) -> String {
    const LIMIT: usize = 2048;
    if error.len() <= LIMIT {
        error.into()
    } else {
        format!("{}…[truncated]", &error[..LIMIT])
    }
}
