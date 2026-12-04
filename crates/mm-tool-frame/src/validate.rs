//! Four-criterion validation (3.5): task completion, argument
//! consistency, execution validity, constraint satisfaction. Each criterion
//! yields `Evidence`; the step verdict is `Fail` if any hard criterion fails.

use mm_primitive_core::{
    Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject, TaskId,
};

/// One criterion outcome.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CriterionResult {
    /// Criterion (`completion`, `consistency`, `execution`, `constraint`).
    pub criterion: String,
    /// Whether it passed.
    pub passed: bool,
    /// Hard criteria fail the step; soft ones warn.
    pub hard: bool,
    /// Detail.
    pub detail: String,
}

/// Step validation report.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ValidationReport {
    /// Overall pass.
    pub pass: bool,
    /// Per-criterion results.
    pub criteria: Vec<CriterionResult>,
}

/// Validate one step. `sent` is what was requested; `response` is what the
/// implementation returned; `constraint_ok` is the host policy answer.
#[must_use]
pub fn validate_step(
    task_id: TaskId,
    tool: &str,
    sent: &serde_json::Value,
    response: &crate::executor::ToolResponse,
    constraint_ok: bool,
) -> (ValidationReport, Vec<Evidence>) {
    let mut criteria = Vec::new();
    let mut evidence = Vec::new();

    // (i) Task completion: nonzero status fails the step.
    let completion = response.status == 0;
    criteria.push(CriterionResult {
        criterion: "completion".into(),
        passed: completion,
        hard: true,
        detail: format!("{tool} exited {}", response.status),
    });
    // (ii) Argument consistency: returned fields must not contradict sent args.
    let consistency = arguments_consistent(sent, &response.body);
    criteria.push(CriterionResult {
        criterion: "consistency".into(),
        passed: consistency,
        hard: true,
        detail: if consistency {
            "response consistent with request".into()
        } else {
            "response contradicts the request".into()
        },
    });
    // (iii) Execution validity: shape must be an object (wrong-shape 200 fails).
    let execution = response.body.is_object();
    criteria.push(CriterionResult {
        criterion: "execution".into(),
        passed: execution,
        hard: true,
        detail: if execution {
            "well-shaped body".into()
        } else {
            "malformed body".into()
        },
    });
    // (iv) Constraint satisfaction: policy, rate, quota, side-effect rules.
    criteria.push(CriterionResult {
        criterion: "constraint".into(),
        passed: constraint_ok,
        hard: true,
        detail: if constraint_ok {
            "policy satisfied".into()
        } else {
            "policy denied".into()
        },
    });

    for criterion in &criteria {
        evidence.push(Evidence {
            id: EvidenceId::new(),
            task_id,
            round: 0,
            source: EvidenceSource::SchemaValidator,
            result: if criterion.passed {
                EvidenceResult::Pass
            } else if criterion.hard {
                EvidenceResult::Fail
            } else {
                EvidenceResult::Warning
            },
            subject: EvidenceSubject {
                subject: format!("{}:{}", tool, criterion.criterion),
                kind: "validation".into(),
            },
            command: None,
            exit_code: None,
        });
    }
    let pass = criteria
        .iter()
        .all(|criterion| criterion.passed || !criterion.hard);
    (ValidationReport { pass, criteria }, evidence)
}

/// A response contradicts the request when it echoes a sent scalar field
/// back with a different value.
fn arguments_consistent(sent: &serde_json::Value, body: &serde_json::Value) -> bool {
    let (Some(sent_object), Some(body_object)) = (sent.as_object(), body.as_object()) else {
        return true;
    };
    for (key, sent_value) in sent_object {
        let scalar = sent_value.is_string() || sent_value.is_number() || sent_value.is_boolean();
        if let Some(returned) = body_object.get(key) {
            if scalar && returned != sent_value {
                return false;
            }
        }
    }
    true
}

/// One-line human summary of a step result.
#[must_use]
pub fn summarize(
    tool: &str,
    report: &ValidationReport,
    response: &crate::executor::ToolResponse,
) -> String {
    let verdict = if report.pass { "ok" } else { "FAILED" };
    format!(
        "{tool}: {verdict} (status {}) — {}",
        response.status, response.summary
    )
}
