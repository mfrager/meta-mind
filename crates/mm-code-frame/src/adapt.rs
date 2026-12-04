//! `adapt`: rewrite the component for the target (§4 P7 step 3).
//!
//! Input: own pack, requirement, narrow target context (≤8 files),
//! prior diagnostics, incoming messages. Output: replacement
//! implementation, updated contract/closure, outgoing requirements,
//! per-test dispositions, execution log. Output validation enforces
//! capability preservation: the capability name survives, required exports
//! are covered, the implementation is non-empty.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::assess::TargetContext;
use crate::contract::{ComponentContract, DependencyClosure};
use crate::pack::CodePack;
use crate::testing::Disposition;

/// What adaptation was asked to do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdaptRequest {
    /// Required behavior keywords (the capability, unchanged by adapt).
    pub requirement: Vec<String>,
    /// Narrow target context.
    pub target: TargetContext,
    /// Prior diagnostics (e.g. build errors naming this component).
    pub diagnostics: Vec<String>,
    /// Incoming cross-component requirements.
    pub incoming: Vec<String>,
}

/// A requirement for a consumer that must follow an interface change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutgoingRequirement {
    /// Consumer module path.
    pub consumer: String,
    /// What changed.
    pub change: String,
}

/// Adaptation failures (typed, never silent wrong code).
#[derive(Debug, Clone, Error)]
pub enum AdaptError {
    /// Strict-schema violation in the request.
    #[error("invalid adapt request: {0}")]
    InvalidRequest(String),
    /// Too much context supplied (host cap).
    #[error("context too large: {files} files, max {max}")]
    ContextTooLarge {
        /// Files supplied.
        files: usize,
        /// Host cap.
        max: usize,
    },
}

/// The trait the resident model implements. Tests script it; the loop
/// would call the model behind the single `bash` tool.
#[async_trait::async_trait]
pub trait Adapter: Send + Sync {
    /// Rewrite `pack` for `request`.
    async fn adapt(
        &self,
        pack: &CodePack,
        request: &AdaptRequest,
    ) -> Result<AdaptOutput, AdaptError>;
}

/// Complete adaptation output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdaptOutput {
    /// Replacement implementation source.
    pub implementation: String,
    /// Updated contract (exports may grow, never drop required ones).
    pub contract: ComponentContract,
    /// Updated dependency closure.
    pub closure: DependencyClosure,
    /// Requirements for consumers that must follow.
    pub outgoing: Vec<OutgoingRequirement>,
    /// Disposition per carried test.
    pub dispositions: Vec<Disposition>,
    /// Execution log lines (commands run, results).
    pub execution_log: Vec<String>,
}

impl AdaptOutput {
    /// Output validation: capability preserved, contract covers the
    /// requirement, implementation non-empty.
    pub fn validate(
        &self,
        requirement: &[String],
        required_exports: &[String],
    ) -> Result<(), AdaptError> {
        if self.implementation.trim().is_empty() {
            return Err(AdaptError::InvalidRequest("empty implementation".into()));
        }
        if !requirement
            .iter()
            .all(|need| self.contract.behavior.iter().any(|have| have == need))
        {
            return Err(AdaptError::InvalidRequest(format!(
                "capability not preserved: needs {requirement:?}, offers {:?}",
                self.contract.behavior
            )));
        }
        for export in required_exports {
            if !self
                .contract
                .exports
                .iter()
                .any(|offered| offered == export)
            {
                return Err(AdaptError::InvalidRequest(format!(
                    "required export `{export}` dropped from contract"
                )));
            }
        }
        Ok(())
    }
}

/// Render the exact prompt the resident model sees: requirement, narrow
/// target context, diagnostics, incoming messages. Never the whole repo,
/// never the native suite, never the global plan (adaptation contract).
#[must_use]
pub fn render_adapt_prompt(pack: &CodePack, request: &AdaptRequest) -> String {
    let mut prompt = String::new();
    prompt.push_str("ADAPT the component below for the target module.\n");
    prompt.push_str(&format!(
        "REQUIREMENT: {}\n",
        request.requirement.join(", ")
    ));
    prompt.push_str(&format!("TARGET MODULE: {}\n", request.target.module_path));
    prompt.push_str(&format!(
        "REQUIRED EXPORTS: {}\n",
        request.target.required_exports.join(", ")
    ));
    prompt.push_str(&format!(
        "CURRENT CONTRACT: {}\n",
        crate::contract::CompatibilityChecker::canonical_pretty(&pack.contract)
    ));
    if !request.diagnostics.is_empty() {
        prompt.push_str(&format!(
            "DIAGNOSTICS: {}\n",
            request.diagnostics.join(" | ")
        ));
    }
    if !request.incoming.is_empty() {
        prompt.push_str(&format!("INCOMING: {}\n", request.incoming.join(" | ")));
    }
    prompt.push_str("SIBLING SIGNATURES:\n");
    for sibling in &request.target.sibling_signatures {
        prompt.push_str(&format!("- {sibling}\n"));
    }
    prompt.push_str("CURRENT IMPLEMENTATION:\n");
    prompt.push_str(&pack.implementation);
    prompt
}

/// Strict-schema request check before any model call.
pub fn check_request(request: &AdaptRequest, max_context_files: usize) -> Result<(), AdaptError> {
    if request.requirement.is_empty() {
        return Err(AdaptError::InvalidRequest("empty requirement".into()));
    }
    if request.target.module_path.trim().is_empty() {
        return Err(AdaptError::InvalidRequest("empty module path".into()));
    }
    if request.target.sibling_signatures.len() > max_context_files {
        return Err(AdaptError::ContextTooLarge {
            files: request.target.sibling_signatures.len(),
            max: max_context_files,
        });
    }
    Ok(())
}
