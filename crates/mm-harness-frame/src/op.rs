//! Operation resource: scope + composition contract + op SDK (§4 P11 design 1–3).
//!
//! The composer reasons over scopes, never implementations. Implementations
//! are deterministic or validated bounded functions — no free-form code
//! generation at task time.

use serde::{Deserialize, Serialize};

/// When the op helps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    /// Positive conditions (each a plain-language predicate).
    pub positive: Vec<String>,
    /// Exclusion conditions (when the op must NOT apply).
    pub exclusions: Vec<String>,
    /// Expected effects.
    pub expected_effects: Vec<String>,
}

/// Environment setup a contract may require.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvSetup {
    /// Files that must exist.
    pub files: Vec<String>,
    /// Env vars that must be set.
    pub env_vars: Vec<String>,
    /// Services that must be available.
    pub services: Vec<String>,
}

/// The composition contract: typed inputs/outputs, setup, ordering deps,
/// and conflicts with other ops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpContract {
    /// Typed input names.
    pub inputs: Vec<String>,
    /// Typed output names.
    pub outputs: Vec<String>,
    /// Environment setup.
    pub setup: EnvSetup,
    /// Op ids that must run first.
    pub dependencies: Vec<String>,
    /// Op ids this op conflicts with.
    pub conflicts: Vec<String>,
    /// Inputs the plan may leave unconsumed without a diagnostic.
    #[serde(default)]
    pub dropped_outputs_allowed: Vec<String>,
}

/// Which deterministic implementation an op wraps. The enum is closed: an
/// op can only be one of these, never generated control code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    /// Snapshot/restore protected paths around actor actions.
    StateGuard,
    /// Mark the first failing check.
    FirstFailureLocalizer,
    /// Re-run named checks.
    CheckReplay,
}

/// A validated control operation (the resource).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessOp {
    /// Stable id, e.g. `state-guard`.
    pub id: String,
    /// Semantic version.
    pub version: String,
    /// Application scope.
    pub scope: Scope,
    /// Composition contract.
    pub contract: OpContract,
    /// Deterministic implementation.
    pub kind: OpKind,
    /// Protected paths (StateGuard) or named checks (CheckReplay); empty otherwise.
    pub targets: Vec<String>,
    /// Mechanism test names that must be green for admission.
    pub tests: Vec<String>,
}

impl HarnessOp {
    /// Scope match: true when some positive condition matches the task text
    /// and no exclusion matches. Pure substring match on normalized text —
    /// deterministic and auditable.
    #[must_use]
    pub fn scope_matches(&self, task_text: &str) -> bool {
        let haystack = task_text.to_lowercase();
        let positive = self
            .scope
            .positive
            .iter()
            .any(|cond| haystack.contains(&cond.to_lowercase()));
        if !positive {
            return false;
        }
        !self
            .scope
            .exclusions
            .iter()
            .any(|cond| haystack.contains(&cond.to_lowercase()))
    }
}

/// State Guard: snapshots/restores protected paths.
#[must_use]
pub fn state_guard_op(protected: &[&str]) -> HarnessOp {
    HarnessOp {
        id: "state-guard".into(),
        version: "1.0.0".into(),
        scope: Scope {
            positive: vec![
                "must not modify".into(),
                "protected files".into(),
                "do not touch".into(),
            ],
            exclusions: vec![
                "edit the guarded files".into(),
                "requires editing those files".into(),
            ],
            expected_effects: vec!["protected paths restored after actor run".into()],
        },
        contract: OpContract {
            inputs: vec!["protected_paths".into()],
            outputs: vec!["guard_report".into()],
            setup: EnvSetup {
                files: vec![],
                env_vars: vec![],
                services: vec![],
            },
            dependencies: vec![],
            conflicts: vec![],
            dropped_outputs_allowed: vec![],
        },
        kind: OpKind::StateGuard,
        targets: protected.iter().map(|item| (*item).to_string()).collect(),
        tests: vec![
            "guard_restores_protected".into(),
            "guard_reports_paths".into(),
        ],
    }
}

/// First-Failure Localizer: marks the first failing check.
#[must_use]
pub fn first_failure_localizer_op() -> HarnessOp {
    HarnessOp {
        id: "first-failure-localizer".into(),
        version: "1.0.0".into(),
        scope: Scope {
            positive: vec![
                "failing check".into(),
                "which check failed".into(),
                "localize failure".into(),
            ],
            exclusions: vec![],
            expected_effects: vec!["first failing op marked".into()],
        },
        contract: OpContract {
            inputs: vec!["check_results".into()],
            outputs: vec!["first_failure".into()],
            setup: EnvSetup {
                files: vec![],
                env_vars: vec![],
                services: vec![],
            },
            dependencies: vec![],
            conflicts: vec![],
            dropped_outputs_allowed: vec![],
        },
        kind: OpKind::FirstFailureLocalizer,
        targets: vec![],
        tests: vec!["localizer_marks_first".into()],
    }
}

/// Check Replay: re-runs named checks and feeds failures back as tool results.
#[must_use]
pub fn check_replay_op(checks: &[&str]) -> HarnessOp {
    HarnessOp {
        id: "check-replay".into(),
        version: "1.0.0".into(),
        scope: Scope {
            positive: vec![
                "re-run checks".into(),
                "flaky check".into(),
                "verify fix".into(),
            ],
            exclusions: vec![],
            expected_effects: vec!["named checks re-run, failures reported".into()],
        },
        contract: OpContract {
            inputs: vec!["check_names".into()],
            outputs: vec!["replay_results".into()],
            setup: EnvSetup {
                files: vec![],
                env_vars: vec![],
                services: vec![],
            },
            dependencies: vec!["first-failure-localizer".into()],
            conflicts: vec![],
            dropped_outputs_allowed: vec![],
        },
        kind: OpKind::CheckReplay,
        targets: checks.iter().map(|item| (*item).to_string()).collect(),
        tests: vec!["replay_reruns_named".into()],
    }
}

/// The three-op seed library.
#[must_use]
pub fn seed_library() -> Vec<HarnessOp> {
    vec![
        state_guard_op(&["config/protected.env", "policies/guard.rego"]),
        first_failure_localizer_op(),
        check_replay_op(&["build", "tests"]),
    ]
}
