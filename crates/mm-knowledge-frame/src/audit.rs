//! Support auditing (P8 acceptance: "audit tooling reports fully-supported
//! share"; §13.18 P8 gate: the unsupported-unit audit uses Q7).
//!
//! Two paths: the in-memory model (used while learning) and the RDF graph
//! (used after a reload). Both must agree — a model whose support cannot be
//! recomputed from the graph is not auditable.

use std::collections::BTreeSet;

use cubecast::core::model::Quad;
use serde::{Deserialize, Serialize};

use crate::model::SourceModel;
use crate::source::SourceIndex;
use crate::unit::normalize;

/// One unit that failed the support audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFinding {
    /// Unit id.
    pub unit_id: String,
    /// Why support failed.
    pub reason: String,
}

/// Fully-supported share of a model's units.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportAudit {
    /// Units audited.
    pub units: usize,
    /// Units with a live, matching citation.
    pub supported: usize,
    /// Units that failed.
    pub unsupported: Vec<AuditFinding>,
}

impl SupportAudit {
    /// Share of units that are fully supported.
    #[must_use]
    pub fn fully_supported_share(&self) -> f64 {
        if self.units == 0 {
            return 0.0;
        }
        self.supported as f64 / self.units as f64
    }

    /// Share of units that failed the audit.
    #[must_use]
    pub fn unsupported_share(&self) -> f64 {
        if self.units == 0 {
            return 0.0;
        }
        self.unsupported.len() as f64 / self.units as f64
    }
}

/// Audit a model against its source index.
#[must_use]
pub fn audit(model: &SourceModel, index: &SourceIndex) -> SupportAudit {
    let mut unsupported = Vec::new();
    for unit in &model.units {
        if unit.citations.is_empty() {
            unsupported.push(AuditFinding {
                unit_id: unit.id.clone(),
                reason: "no citation".into(),
            });
            continue;
        }
        let mut failure = None;
        for citation in &unit.citations {
            match index.span(&citation.span_id) {
                None => {
                    failure = Some(format!("unknown span `{}`", citation.span_id));
                    break;
                }
                Some(span) => {
                    if !normalize(&span.text).contains(&normalize(&citation.quote)) {
                        failure = Some(format!("quote drifted from `{}`", span.id));
                        break;
                    }
                }
            }
        }
        if let Some(reason) = failure {
            unsupported.push(AuditFinding {
                unit_id: unit.id.clone(),
                reason,
            });
        }
    }
    SupportAudit {
        units: model.units.len(),
        supported: model.units.len() - unsupported.len(),
        unsupported,
    }
}

/// Audit a model through the graph's Q7 citation chain.
#[must_use]
pub fn audit_from_quads(quads: &[Quad], span_ids: &BTreeSet<String>) -> SupportAudit {
    let unsupported_ids = crate::rdf::q7_unsupported_units(quads, span_ids);
    let units = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:unitId")
        .count();
    SupportAudit {
        units,
        supported: units.saturating_sub(unsupported_ids.len()),
        unsupported: unsupported_ids
            .into_iter()
            .map(|unit_id| AuditFinding {
                unit_id,
                reason: "citation chain does not reach a live span".into(),
            })
            .collect(),
    }
}
