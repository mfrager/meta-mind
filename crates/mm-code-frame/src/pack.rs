//! Five-field resource + provenance (§4 P7 design step 1).
//!
//! `a_i = (C_i, I_i, D_i, V_i, X_i)`: implementation artifact,
//! `ComponentContract` (exports, behavior, module path), dependency closure
//! (internal + external), carried tests, configuration, docs, provenance
//! (donor repo, commit, license).

use serde::{Deserialize, Serialize};

use crate::contract::{ComponentContract, DependencyClosure};

/// One carried test: name plus the command that runs it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CarriedTestSpec {
    /// Stable test name.
    pub name: String,
    /// Backend that runs it (`rust` or `node`).
    pub backend: String,
    /// Command argv (no shell).
    pub command: Vec<String>,
}

/// The adaptable resource: all five fields travel together.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodePack {
    /// Implementation source bytes (never shown to the caller, O1).
    pub implementation: String,
    /// What the component promises.
    pub contract: ComponentContract,
    /// What the component needs.
    pub closure: DependencyClosure,
    /// Tests that must keep passing (or be dispositioned).
    pub carried_tests: Vec<CarriedTestSpec>,
    /// Provenance back to the donor.
    pub provenance: Provenance,
}

/// Donor provenance: missing license blocks the candidate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provenance {
    /// Donor repository (URL or path).
    pub donor_repo: String,
    /// Donor commit hash.
    pub commit: String,
    /// SPDX license expression; empty blocks admission.
    pub license: String,
}

impl Provenance {
    /// True when the license field names a license.
    #[must_use]
    pub fn licensed(&self) -> bool {
        !self.license.trim().is_empty() && self.license.trim() != "UNKNOWN"
    }
}

/// A link from a pack field to its stored artifact (RDF increment P7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceLink {
    /// Field name (`implementation`, `contract`, `closure`, `tests`, `provenance`).
    pub field: String,
    /// Content hash of the linked bytes.
    pub hash: String,
}

impl CodePack {
    /// Content links for all five fields (hashes recomputed, never trusted).
    #[must_use]
    pub fn resource_links(&self) -> Vec<ResourceLink> {
        let contract_bytes = serde_json::to_vec(&self.contract).expect("contract serializes");
        let closure_bytes = serde_json::to_vec(&self.closure).expect("closure serializes");
        let tests_bytes = serde_json::to_vec(&self.carried_tests).expect("carried tests serialize");
        let provenance_bytes = serde_json::to_vec(&self.provenance).expect("provenance serializes");
        vec![
            ResourceLink {
                field: "implementation".into(),
                hash: hash_bytes(self.implementation.as_bytes()),
            },
            ResourceLink {
                field: "contract".into(),
                hash: hash_bytes(&contract_bytes),
            },
            ResourceLink {
                field: "closure".into(),
                hash: hash_bytes(&closure_bytes),
            },
            ResourceLink {
                field: "tests".into(),
                hash: hash_bytes(&tests_bytes),
            },
            ResourceLink {
                field: "provenance".into(),
                hash: hash_bytes(&provenance_bytes),
            },
        ]
    }
}

/// SHA-256 hex (mirrors the registry artifact store's hashing).
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
