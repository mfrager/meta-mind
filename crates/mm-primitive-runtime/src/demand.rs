//! Demand accounting (Prop. 3.1 premises): `|A_q| ≤ K(q) ≤ ρD(q)`.
//!
//! Every activation records the routing that caused it (`need_id`,
//! `routing_index`). The offline checker reads those records — never logs
//! — so the bound is measured on the same structure the scheduler ran.

/// Per-need routing record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DemandRecord {
    /// Unresolved need id.
    pub need_id: String,
    /// Routings used for this need.
    pub routings: u32,
    /// Activations caused by those routings.
    pub activations: u32,
}

/// Demand audit over one task run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DemandAudit {
    /// Distinct needs `D(q)`.
    pub needs: u32,
    /// Total routings `K(q)`.
    pub routings: u32,
    /// Total activations `|A_q|`.
    pub activations: u32,
    /// Per-need routing cap `ρ`.
    pub rho: u32,
}

/// Prop. 3.1 violation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DemandViolation {
    /// More activations than routings.
    #[error("activations {0} exceed routings {1}")]
    ActivationsExceedRoutings(u32, u32),
    /// More routings than `ρD`.
    #[error("routings {0} exceed rho*needs {1}*{2}")]
    RoutingsExceedCap(u32, u32, u32),
}

/// Check `|A_q| ≤ K(q) ≤ ρD(q)` exactly (V3: per-run assertion, exact).
pub fn check_demand(audit: &DemandAudit) -> Result<(), DemandViolation> {
    if audit.activations > audit.routings {
        return Err(DemandViolation::ActivationsExceedRoutings(
            audit.activations,
            audit.routings,
        ));
    }
    if audit.routings > audit.rho.saturating_mul(audit.needs) {
        return Err(DemandViolation::RoutingsExceedCap(
            audit.routings,
            audit.rho,
            audit.needs,
        ));
    }
    Ok(())
}

/// Build an audit from per-need records.
#[must_use]
pub fn audit(records: &[DemandRecord], rho: u32) -> DemandAudit {
    DemandAudit {
        needs: records.len() as u32,
        routings: records.iter().map(|record| record.routings).sum(),
        activations: records.iter().map(|record| record.activations).sum(),
        rho,
    }
}

/// Derive per-need records from a graph's activations.
#[must_use]
pub fn from_activations(activations: &[mm_primitive_core::Activation]) -> Vec<DemandRecord> {
    let mut by_need: std::collections::BTreeMap<String, (u32, u32)> =
        std::collections::BTreeMap::new();
    for activation in activations {
        if activation.need_id.is_empty() {
            continue;
        }
        let entry = by_need.entry(activation.need_id.clone()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = entry.1.max(activation.routing_index + 1);
    }
    by_need
        .into_iter()
        .map(|(need_id, (activations, routings))| DemandRecord {
            need_id,
            routings,
            activations,
        })
        .collect()
}
