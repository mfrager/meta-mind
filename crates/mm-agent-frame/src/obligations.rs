//! Obligation → test traceability (§4 §8): every O1–O17 has a
//! machine-checked test. This table is the machine-checked index: each entry
//! names its primary test target, and the `obligations` test asserts every
//! referenced file exists with no undocumented exceptions.

use serde::{Deserialize, Serialize};

/// One obligation entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Obligation {
    /// `O1`..`O17`.
    pub id: String,
    /// Short name.
    pub name: String,
    /// Crate owning the primary test.
    pub owning_crate: String,
    /// Test file (relative to crate).
    pub test_file: String,
    /// Test name (or gate script).
    pub test: String,
}

/// The O1–O17 index. Paths must exist in the repo; the test asserts it.
#[must_use]
pub fn obligations() -> Vec<Obligation> {
    let entry =
        |id: &str, name: &str, owning_crate: &str, test_file: &str, test: &str| Obligation {
            id: id.into(),
            name: name.into(),
            owning_crate: owning_crate.into(),
            test_file: test_file.into(),
            test: test.into(),
        };
    vec![
        entry(
            "O1",
            "competence with resource",
            "workspace",
            "scripts/check-descriptor-isolation.sh",
            "search/inspect open zero blobs",
        ),
        entry(
            "O2",
            "NL→typed",
            "mm-harness-frame",
            "tests/golden.rs",
            "golden_compiled_plan",
        ),
        entry(
            "O3",
            "grounded values",
            "mm-math-frame",
            "tests/adversarial.rs",
            "proposal_grounded_on_different_subterm_demoted",
        ),
        entry(
            "O4",
            "carried validation",
            "mm-math-frame",
            "tests/adversarial.rs",
            "sorry_scaffold_never_admitted_nc1",
        ),
        entry(
            "O5",
            "directed messages",
            "mm-agent-frame",
            "tests/patterns.rs",
            "voting_transcript_is_only_evidence",
        ),
        entry(
            "O6",
            "activation choice",
            "mm-agent-frame",
            "tests/eval_joint.rs",
            "mandatory_graph_penalty_holds",
        ),
        entry(
            "O7",
            "assessment proposal",
            "mm-math-frame",
            "tests/gate.rs",
            "gate_keeps_supported_main",
        ),
        entry(
            "O8",
            "evidence authority",
            "mm-agent-frame",
            "tests/verification.rs",
            "flattering_critic_fails",
        ),
        entry(
            "O9",
            "selective revision",
            "mm-agent-frame",
            "tests/property.rs",
            "revision_preserves_unimplicated_by_hash",
        ),
        entry(
            "O10",
            "publish separation",
            "mm-agent-frame",
            "tests/admission.rs",
            "task_success_never_auto_publishes",
        ),
        entry(
            "O11",
            "library growth bounded",
            "mm-harness-frame",
            "tests/eval_v4.rs",
            "library_sweep_monotone",
        ),
        entry(
            "O12",
            "decisions with model",
            "mm-agent-frame",
            "tests/property.rs",
            "autonomy_never_changes_verdicts",
        ),
        entry(
            "O13",
            "host boundaries",
            "mm-harness-frame",
            "tests/adversarial.rs",
            "actor_chmod_rm_on_protected_files_defeated",
        ),
        entry(
            "O14",
            "one model path",
            "workspace",
            "scripts/check-no-latent.sh",
            "no provider clients in frames",
        ),
        entry(
            "O15",
            "one loop, one tool",
            "workspace",
            "scripts/check-single-tool.sh",
            "exactly one model tool",
        ),
        entry(
            "O16",
            "runtime substitutability",
            "mm-runtime-node",
            "tests/parity.rs",
            "node_python_parity",
        ),
        entry(
            "O17",
            "files not interpreter memory",
            "mm-agent-frame",
            "tests/runtime_pins.rs",
            "restore_with_fresh_view_reproduces",
        ),
    ]
}
