//! Carried tests, disposition ledger, synthesized target tests (§4 P7).
//!
//! Every carried test ends `Retained`, `Rewritten`, or
//! `DroppedDonorSpecific` with a donor-specific justification reviewed by
//! the validator. "It failed" is not a justification — a failing carried
//! test means the adaptation is wrong. Tests run per backend (`rust` via
//! cargo, `node` via the node binary).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One carried test with its backend and command.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CarriedTest {
    /// Stable test name.
    pub name: String,
    /// Backend: `rust` or `node`.
    pub backend: String,
    /// Command argv (no shell), run in the component staging dir.
    pub command: Vec<String>,
}

/// Disposition of one carried test after adaptation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Disposition {
    /// Test name.
    pub test: String,
    /// Outcome class.
    pub kind: DispositionKind,
    /// Donor-specific justification (required for drops).
    pub justification: String,
}

/// Disposition classes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DispositionKind {
    /// Passes unchanged.
    Retained,
    /// Rewritten for the target (e.g. new signatures).
    Rewritten,
    /// Dropped: tested donor-only API surface (justification required).
    DroppedDonorSpecific,
}

/// Ledger failures.
#[derive(Debug, Clone, Error)]
pub enum LedgerError {
    /// A test has no disposition.
    #[error("test `{0}` has no disposition")]
    Missing(String),
    /// A drop without a donor-specific justification.
    #[error("test `{test}` dropped without donor-specific justification: {justification}")]
    UnjustifiedDrop {
        /// Test name.
        test: String,
        /// Supplied justification.
        justification: String,
    },
}

/// Every carried test must resolve to exactly one disposition.
#[derive(Debug, Default)]
pub struct DispositionLedger {
    entries: HashMap<String, Disposition>,
}

impl DispositionLedger {
    /// Empty ledger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one disposition.
    pub fn record(&mut self, disposition: Disposition) {
        self.entries.insert(disposition.test.clone(), disposition);
    }

    /// Validate all `tests` resolve; drops need donor-specific reasons.
    pub fn validate(&self, tests: &[CarriedTest]) -> Result<(), LedgerError> {
        for test in tests {
            let entry = self
                .entries
                .get(&test.name)
                .ok_or_else(|| LedgerError::Missing(test.name.clone()))?;
            if entry.kind == DispositionKind::DroppedDonorSpecific
                && !is_donor_specific(&entry.justification)
            {
                return Err(LedgerError::UnjustifiedDrop {
                    test: test.name.clone(),
                    justification: entry.justification.clone(),
                });
            }
        }
        Ok(())
    }

    /// True when every `tests` entry has a disposition.
    #[must_use]
    pub fn complete_for(&self, tests: &[CarriedTest]) -> bool {
        self.validate(tests).is_ok()
    }
}

/// A drop justification must name donor-only surface ("donor",
/// "donor-only", "donor API"); "it failed" / empty never qualifies.
fn is_donor_specific(justification: &str) -> bool {
    let lowered = justification.to_lowercase();
    lowered.contains("donor") && !lowered.trim().is_empty()
}

/// Validate a rewritten test: the new source must exercise the adapted
/// capability (name at least one contract export), otherwise the rewrite
/// is trivial and rejected (adversarial: donor test rewritten to pass
/// without testing anything).
pub fn validate_rewrite(
    contract: &crate::contract::ComponentContract,
    test_name: &str,
    new_source: &str,
) -> Result<(), LedgerError> {
    let names_tested = contract.exports.iter().any(|export| {
        let short = export.rsplit(':').next().unwrap_or(export);
        new_source.contains(short)
    });
    if names_tested {
        Ok(())
    } else {
        Err(LedgerError::UnjustifiedDrop {
            test: test_name.into(),
            justification: "rewritten test names no contract export".into(),
        })
    }
}

/// A test synthesized from execution feedback on the target.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SynthesizedTest {
    /// Test name.
    pub name: String,
    /// Source bytes (written into the target tree).
    pub source: String,
    /// Failure that motivated it.
    pub motivated_by: String,
}

/// One test execution result.
#[derive(Debug, Clone)]
pub struct TestExecution {
    /// Test name.
    pub name: String,
    /// True on exit 0.
    pub passed: bool,
    /// Bounded combined output.
    pub output: String,
}

/// Runs carried tests per backend through a confined worker.
#[derive(Debug)]
pub struct TestRunner {
    /// Toolchain variables passed through the cleared spawn base.
    pub toolchain_env: Vec<String>,
    /// Node binary for `node`-backend tests.
    pub node_bin: String,
    /// Cargo binary for `rust`-backend tests.
    pub cargo_bin: String,
}

impl TestRunner {
    /// Runner with explicit toolchain paths.
    #[must_use]
    pub fn new(toolchain_env: Vec<String>, node_bin: String, cargo_bin: String) -> Self {
        Self {
            toolchain_env,
            node_bin,
            cargo_bin,
        }
    }

    /// Run `tests` in `staging`; unknown backends are infrastructure
    /// failures (never silent passes).
    pub async fn run_all(&self, staging: &PathBuf, tests: &[CarriedTest]) -> Vec<TestExecution> {
        let mut out = Vec::new();
        for test in tests {
            out.push(self.run_one(staging, test).await);
        }
        out
    }

    /// Run one test: resolve the binary, spawn confined, cap output.
    pub async fn run_one(&self, staging: &PathBuf, test: &CarriedTest) -> TestExecution {
        let program = match test.backend.as_str() {
            "rust" => self.cargo_bin.clone(),
            "node" => self.node_bin.clone(),
            _ => {
                return TestExecution {
                    name: test.name.clone(),
                    passed: false,
                    output: format!("unknown backend `{}`", test.backend),
                };
            }
        };
        let mut command = tokio::process::Command::new(program);
        command
            .args(&test.command)
            .current_dir(staging)
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        for name in &self.toolchain_env {
            if let Ok(value) = std::env::var(name) {
                command.env(name, value);
            }
        }
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                return TestExecution {
                    name: test.name.clone(),
                    passed: false,
                    output: format!("spawn: {error}"),
                };
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await;
        match result {
            Ok(Ok(output)) => {
                let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
                combined.push_str(&String::from_utf8_lossy(&output.stderr));
                if combined.len() > 8192 {
                    combined.truncate(8192);
                }
                TestExecution {
                    name: test.name.clone(),
                    passed: output.status.success(),
                    output: combined,
                }
            }
            _ => TestExecution {
                name: test.name.clone(),
                passed: false,
                output: "timeout or wait failure".into(),
            },
        }
    }
}
