//! Verification profiles (§4 P4): per-family required evidence.
//!
//! Config keys mirror the plan: `verify.required_evidence.<profile>`,
//! `verify.inconclusive_policy=block|warn`, `verify.hidden_checks=true`,
//! `verify.mandatory.<task_class>`.

use std::collections::HashMap;

/// Check identifier within a profile (`build`, `tests`, `lint`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct CheckId(pub String);

/// Verification profile: which checks are required for a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// Build, tests, lints, repro script, diff scope.
    Software,
    /// Response schema, status semantics, resource read-back, idempotency.
    Api,
    /// Kernel acceptance only, plus forbidden-token scan.
    Math,
    /// Citation support, preservation, contradiction scan.
    Knowledge,
    /// Need status with evidence ids, residual list, support matrix.
    Navigation,
    /// End-state predicates over declared artifacts.
    Workflow,
    /// Graph structural validity + guard integrity at termination.
    Harness,
    /// Diff scope + task-visible tests.
    RepoChange,
}

impl Profile {
    /// Parse from CLI/config text.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "software" => Some(Self::Software),
            "api" => Some(Self::Api),
            "math" => Some(Self::Math),
            "knowledge" => Some(Self::Knowledge),
            "navigation" => Some(Self::Navigation),
            "workflow" => Some(Self::Workflow),
            "harness" => Some(Self::Harness),
            "repo-change" | "repo_change" => Some(Self::RepoChange),
            _ => None,
        }
    }

    /// CLI/config name.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Api => "api",
            Self::Math => "math",
            Self::Knowledge => "knowledge",
            Self::Navigation => "navigation",
            Self::Workflow => "workflow",
            Self::Harness => "harness",
            Self::RepoChange => "repo-change",
        }
    }
}

/// Required checks per profile (`verify.required_evidence.<profile>`).
#[must_use]
pub fn required_checks(profile: Profile) -> Vec<CheckId> {
    let checks: &[&str] = match profile {
        Profile::Software => &["build", "tests", "lint", "repro", "diff_scope"],
        Profile::Api => &[
            "response_schema",
            "status_semantics",
            "resource_state",
            "idempotency",
        ],
        Profile::Math => &["kernel_accept", "forbidden_tokens"],
        Profile::Knowledge => &["citation_support", "preservation", "contradiction_scan"],
        Profile::Navigation => &["need_status", "residual_list", "support_matrix"],
        Profile::Workflow => &["end_state_predicates"],
        Profile::Harness => &["structural_validity", "guard_integrity"],
        Profile::RepoChange => &["diff_scope", "task_tests"],
    };
    checks
        .iter()
        .map(|check| CheckId((*check).into()))
        .collect()
}

/// Missing-required-evidence policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InconclusivePolicy {
    /// A missing check blocks downstream use (default).
    Block,
    /// A missing check warns but the report still lands.
    Warn,
}

/// Host-owned verify configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VerifyConfig {
    /// Per-profile required checks (defaults = [`required_checks`]).
    #[serde(default)]
    pub required_evidence: HashMap<String, Vec<String>>,
    /// `verify.inconclusive_policy`.
    pub inconclusive_policy: InconclusivePolicy,
    /// `verify.hidden_checks`: hidden stronger checks run in evaluation.
    pub hidden_checks: bool,
    /// `verify.mandatory.<task_class>`: always-run checks per task class.
    #[serde(default)]
    pub mandatory: HashMap<String, Vec<String>>,
}

impl Default for VerifyConfig {
    fn default() -> Self {
        Self {
            required_evidence: HashMap::new(),
            inconclusive_policy: InconclusivePolicy::Block,
            hidden_checks: true,
            mandatory: HashMap::new(),
        }
    }
}

impl VerifyConfig {
    /// Required checks for a profile (override or plan default).
    #[must_use]
    pub fn checks_for(&self, profile: Profile) -> Vec<CheckId> {
        if let Some(checks) = self.required_evidence.get(profile.name()) {
            return checks.iter().map(|check| CheckId(check.clone())).collect();
        }
        required_checks(profile)
    }

    /// Mandatory checks for a task class (host-owned, model cannot clear).
    #[must_use]
    pub fn mandatory_for(&self, task_class: &str) -> Vec<CheckId> {
        // Built-in mandatory set always applies; task-class extras add on.
        let mut checks = vec![CheckId("secret_scan".into())];
        if let Some(extra) = self.mandatory.get(task_class) {
            checks.extend(extra.iter().map(|check| CheckId(check.clone())));
        }
        checks
    }
}
