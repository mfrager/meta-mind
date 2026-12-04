//! Method Contract (§4 P10 design 1–2): selection side vs execution side.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One formal precondition `Pre_c` conjunct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormalCondition {
    /// Predicate head, e.g. `prime`.
    pub predicate: String,
    /// Arguments as rendered terms.
    pub args: Vec<String>,
}

/// The goal pattern the contract claims (`G_c`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormalStatement {
    /// Rendered statement text.
    pub text: String,
    /// Head symbol used by the domain pre-filter.
    pub head: String,
    /// Subterms the gate matches against the actual goal.
    pub subterms: Vec<String>,
}

/// The concrete proof operation (`Action_c`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofAction {
    /// Tactic or procedure name, e.g. `induction`.
    pub tactic: String,
    /// Arguments, e.g. `["n"]`.
    pub args: Vec<String>,
}

impl ProofAction {
    /// A concrete operation names a real tactic; vague placeholders fail.
    #[must_use]
    pub fn is_concrete(&self) -> bool {
        let tactic = self.tactic.trim().to_lowercase();
        !(tactic.is_empty()
            || matches!(
                tactic.as_str(),
                "auto" | "solve" | "do_it" | "magic" | "prove_it" | "trivial"
            ))
    }
}

/// Reference to a compiled Lean scaffold artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeanArtifactRef {
    /// Content-addressed path.
    pub path: String,
    /// Lowercase hex sha256 of the bytes.
    pub hash: String,
    /// Byte size.
    pub byte_size: usize,
    /// Media type, always `text/x-lean`.
    pub media_type: String,
}

impl LeanArtifactRef {
    /// Build a ref by hashing bytes (hashes are recomputed, never trusted).
    #[must_use]
    pub fn from_bytes(path: &str, bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        Self {
            path: path.into(),
            hash: format!("{:x}", hasher.finalize()),
            byte_size: bytes.len(),
            media_type: "text/x-lean".into(),
        }
    }
}

/// One residual obligation `Obl_c` the scaffold leaves explicit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormalObligation {
    /// Rendered obligation statement (must be non-empty to admit).
    pub statement: String,
}

/// One verified-material citation the gate can check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedMaterial {
    /// Stable id cited by proposals.
    pub id: String,
    /// One-line summary.
    pub summary: String,
}

/// A proof-method contract. Invariant:
/// `Pre_c(θ) ∧ Obl_c(θ) ⇒^{Action_c} G_c(θ)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodContract {
    /// Stable id, e.g. `induction-nat`.
    pub id: String,
    /// Human name.
    pub name: String,
    /// One-paragraph explanation.
    pub description: String,
    /// Parameter names the proposal instantiates.
    pub parameters: Vec<String>,
    /// Typical target description (selection side).
    pub typical_target: String,
    /// When the method applies (selection side).
    pub applicability: String,
    /// When it must not apply (selection side).
    pub exclusions: String,
    /// Declared domains, e.g. `["nat", "arith"]`.
    pub domains: Vec<String>,
    /// `true` when the domain tag is uncertain (pre-filter must keep).
    pub domain_uncertain: bool,
    /// Formal preconditions.
    pub preconditions: Vec<FormalCondition>,
    /// Claimed goal pattern.
    pub target: FormalStatement,
    /// Proof operation.
    pub action: ProofAction,
    /// Execution-side scaffold (never shown to the selector).
    pub scaffold: LeanArtifactRef,
    /// Raw scaffold source (execution side only; not serialized to selector).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scaffold_source: String,
    /// Residual obligations (must all be explicit to admit).
    pub obligations: Vec<FormalObligation>,
    /// Verified material the gate checks citations against.
    pub verified_material: Vec<VerifiedMaterial>,
    /// Verification record id (e.g. `vr-induction-nat-01`).
    pub verification_record: String,
    /// Other contract ids this one builds on (Q3 closure).
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Semantic version string `major.minor.patch`.
    pub version: String,
}

/// Selection side: everything the batched advertisement may see.
///
/// The selector never sees Lean source (`scaffold_source`), the scaffold
/// artifact path, or the ranking rationale (§4 P10 design 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionView {
    /// Contract id.
    pub id: String,
    /// Human name.
    pub name: String,
    /// Explanation.
    pub description: String,
    /// Typical target.
    pub typical_target: String,
    /// When it applies.
    pub applicability: String,
    /// When it does not.
    pub exclusions: String,
    /// Declared domains.
    pub domains: Vec<String>,
    /// Material ids citable as evidence.
    pub verified_material: Vec<String>,
    /// Target head + subterms for grounding.
    pub target_head: String,
    /// Target subterms.
    pub target_subterms: Vec<String>,
}

impl MethodContract {
    /// Project the selection side.
    #[must_use]
    pub fn selection_view(&self) -> SelectionView {
        SelectionView {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            typical_target: self.typical_target.clone(),
            applicability: self.applicability.clone(),
            exclusions: self.exclusions.clone(),
            domains: self.domains.clone(),
            verified_material: self
                .verified_material
                .iter()
                .map(|material| material.id.clone())
                .collect(),
            target_head: self.target.head.clone(),
            target_subterms: self.target.subterms.clone(),
        }
    }

    /// The worked example is valid when it states a theorem/example and the
    /// scaffold source is non-empty; kernel acceptance is checked by admission.
    #[must_use]
    pub fn worked_example_valid(&self, example: &str) -> bool {
        if self.scaffold_source.trim().is_empty() || example.trim().is_empty() {
            return false;
        }
        let lower = example.to_lowercase();
        lower.contains("theorem") || lower.contains("example") || lower.contains("lemma")
    }
}
