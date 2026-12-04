//! Library admission (§4 P10 design 8, build 10.7): a contract enters only
//! when its scaffold compiles, its worked example is valid and compiles,
//! its obligations are explicit, and its source is cheat-free. Versions are
//! immutable once admitted.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::cheat::{scan, CheatKind};
use crate::config::MathConfig;
use crate::contract::MethodContract;
use crate::lean::{LeanRunner, StubLeanRunner};

/// Why admission was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AdmissionError {
    /// Scaffold did not compile.
    #[error("scaffold does not compile: {0}")]
    ScaffoldRejected(String),
    /// Worked example invalid or not compiling.
    #[error("worked example invalid")]
    ExampleInvalid,
    /// An obligation statement is empty.
    #[error("obligation {0} is not explicit")]
    ObligationImplicit(usize),
    /// Forbidden tokens present (NC1).
    #[error("cheat detected: {0:?}")]
    Cheat(Vec<CheatKind>),
}

/// Admission record: what compiled, with which hashes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionRecord {
    /// Contract id.
    pub contract_id: String,
    /// Version admitted.
    pub version: String,
    /// Scaffold artifact hash.
    pub scaffold_hash: String,
    /// Checks run (`scaffold_compile`, `example_compile`, `obligations`, …).
    pub checks: Vec<String>,
    /// All passed.
    pub passed: bool,
}

/// One library entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEntry {
    /// The contract.
    pub contract: MethodContract,
    /// Worked example source.
    pub worked_example: String,
    /// Admitted (immutable afterwards).
    pub admitted: bool,
}

/// The contract library (82 contracts in the paper; fixtures here are small).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    /// Entries in admission order.
    pub entries: Vec<LibraryEntry>,
}

impl Library {
    /// Empty library.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// All admitted contracts.
    #[must_use]
    pub fn contracts(&self) -> Vec<MethodContract> {
        self.entries
            .iter()
            .filter(|entry| entry.admitted)
            .map(|entry| entry.contract.clone())
            .collect()
    }
}

/// Admit one entry: scaffold compiles, example valid + compiles, obligations
/// explicit, no cheat. The scaffold and example compile through the same
/// runner the prover uses so admission predicts task-time success.
pub async fn admit<R: LeanRunner>(
    runner: &mut R,
    config: &MathConfig,
    entry: &mut LibraryEntry,
) -> Result<AdmissionRecord, AdmissionError> {
    let cheats = scan(&entry.contract.scaffold_source, &config.allowed_axioms);
    if !cheats.is_empty() {
        return Err(AdmissionError::Cheat(cheats));
    }
    let example_cheats = scan(&entry.worked_example, &config.allowed_axioms);
    if !example_cheats.is_empty() {
        return Err(AdmissionError::Cheat(example_cheats));
    }
    if !entry.contract.worked_example_valid(&entry.worked_example) {
        return Err(AdmissionError::ExampleInvalid);
    }
    for (index, obligation) in entry.contract.obligations.iter().enumerate() {
        if obligation.statement.trim().is_empty() {
            return Err(AdmissionError::ObligationImplicit(index));
        }
    }
    let scaffold = runner
        .compile(&entry.contract.id, &entry.contract.scaffold_source)
        .await
        .map_err(|error| AdmissionError::ScaffoldRejected(error.to_string()))?;
    if !scaffold.success {
        return Err(AdmissionError::ScaffoldRejected(
            scaffold
                .diagnostics
                .first()
                .map(|diagnostic| diagnostic.message.clone())
                .unwrap_or_else(|| "unknown error".into()),
        ));
    }
    let example_name = format!("{}-example", entry.contract.id);
    let example = runner
        .compile(&example_name, &entry.worked_example)
        .await
        .map_err(|error| AdmissionError::ScaffoldRejected(error.to_string()))?;
    if !example.success {
        return Err(AdmissionError::ExampleInvalid);
    }
    entry.admitted = true;
    Ok(AdmissionRecord {
        contract_id: entry.contract.id.clone(),
        version: entry.contract.version.clone(),
        scaffold_hash: entry.contract.scaffold.hash.clone(),
        checks: vec![
            "scaffold_compile".into(),
            "example_compile".into(),
            "obligations".into(),
            "cheat_scan".into(),
        ],
        passed: true,
    })
}

/// Admit with the accepting stub (fixture path when no toolchain exists).
pub async fn admit_with_stub(
    config: &MathConfig,
    entry: &mut LibraryEntry,
) -> Result<AdmissionRecord, AdmissionError> {
    let mut runner = StubLeanRunner::accepting();
    admit(&mut runner, config, entry).await
}
