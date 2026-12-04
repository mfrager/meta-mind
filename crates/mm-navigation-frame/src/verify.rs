//! Three-valued resolution wired to Phase 4 verification (P9 exit gate).
//!
//! A navigation result is verified under the `Navigation` profile: the three
//! checks the profile already names — `need_status`, `residual_list`,
//! `support_matrix`. The verdict comes from Phase 4's
//! [`combine_verdict`], so a failed or unresolved need can never be reported
//! as a pass, and contradictory evidence fails with both sides kept.

use mm_primitive_core::{EvidenceResult, Verdict};
use mm_primitive_verify::{combine_verdict, CheckId, CheckOutcome};

use crate::need::{NeedGraph, Resolution};
use crate::synthesis::SynthesisReport;

/// The verification result for one navigation run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationVerification {
    /// Phase 4 verdict.
    pub verdict: Verdict,
    /// Per-check outcomes, in profile order.
    pub outcomes: Vec<CheckOutcome>,
}

fn check(name: &str, result: EvidenceResult, conflict: bool) -> CheckOutcome {
    CheckOutcome {
        check: CheckId(name.to_string()),
        required: true,
        result,
        conflict,
    }
}

/// Verify a completed run against its Need Graph and synthesis report.
#[must_use]
pub fn verify_navigation(graph: &NeedGraph, report: &SynthesisReport) -> NavigationVerification {
    let required: Vec<&crate::need::InformationNeed> =
        graph.needs.iter().filter(|need| need.required).collect();

    // Contradictory evidence touching a required need is a hard failure; an
    // open required need is inconclusive (absence of evidence is not a pass).
    let mut conflict = false;
    for need in &required {
        let need_evidence: std::collections::BTreeSet<&str> =
            need.evidence.iter().map(String::as_str).collect();
        if report.conflicts.iter().any(|pair| {
            need_evidence.contains(pair.left.as_str())
                || need_evidence.contains(pair.right.as_str())
        }) {
            conflict = true;
        }
    }
    let open_required = required
        .iter()
        .any(|need| need.resolution != Resolution::Resolved);
    let need_status = if conflict {
        check("need_status", EvidenceResult::Fail, true)
    } else if open_required {
        check("need_status", EvidenceResult::Inconclusive, false)
    } else {
        check("need_status", EvidenceResult::Pass, false)
    };

    // The residual list must be exactly the graph's open needs: nothing open
    // may be missing from the answer's explanation.
    let graph_open: std::collections::BTreeSet<&str> = graph
        .open_needs()
        .into_iter()
        .map(|need| need.id.as_str())
        .collect();
    let report_open: std::collections::BTreeSet<&str> = report
        .open_needs
        .iter()
        .map(|need| need.id.as_str())
        .collect();
    let residual_consistent = graph_open == report_open
        && report
            .refused
            .iter()
            .all(|refused| required.iter().any(|need| need.description == refused.text));
    let residual_list = if residual_consistent {
        check("residual_list", EvidenceResult::Pass, false)
    } else {
        check("residual_list", EvidenceResult::Fail, false)
    };

    // Every claim in the matrix cites evidence and a known need.
    let matrix_ok = report
        .rows
        .iter()
        .all(|row| !row.evidence.is_empty() && graph.need(&row.need).is_some());
    let support_matrix = if matrix_ok {
        check("support_matrix", EvidenceResult::Pass, false)
    } else {
        check("support_matrix", EvidenceResult::Fail, false)
    };

    let outcomes = vec![need_status, residual_list, support_matrix];
    NavigationVerification {
        verdict: combine_verdict(&outcomes),
        outcomes,
    }
}
