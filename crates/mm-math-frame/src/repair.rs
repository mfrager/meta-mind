//! Lean repair loop (§4 P10 design 6, build 10.5): whole-proof repair
//! within `max_compilations`. The kernel is the authority; a `Fail` carries
//! the best partial proof, diagnostics, and ranked alternatives.

use serde::{Deserialize, Serialize};

use crate::cheat::{scan, CheatKind};
use crate::config::MathConfig;
use crate::lean::{LeanDiagnostic, LeanError, LeanRunner};

/// Outcome of one proof attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofAttempt {
    /// Kernel accepted within budget with no cheat.
    pub success: bool,
    /// Compilations spent (always ≤ budget, timeouts counted).
    pub compilations: u32,
    /// Final source (best partial proof on failure).
    pub final_source: String,
    /// Last diagnostics.
    pub diagnostics: Vec<LeanDiagnostic>,
    /// Cheats found in the final source.
    pub cheats: Vec<CheatKind>,
}

/// Instantiate-then-repair: compile `initial`, and on failure hand the
/// diagnostics to `repair` for a whole-proof rewrite. Cheat findings reject
/// immediately without spending further budget on an accepted verdict.
pub async fn prove_with_repair<R: LeanRunner>(
    runner: &mut R,
    config: &MathConfig,
    name: &str,
    initial: &str,
    mut repair: impl FnMut(&str, &[LeanDiagnostic]) -> String,
) -> Result<ProofAttempt, LeanError> {
    let budget = config.max_compilations.max(1);
    let mut source = initial.to_string();
    let mut compilations = 0u32;
    let mut last_diagnostics = Vec::new();
    for _ in 0..budget {
        // A cheated source can never prove, whatever the kernel says.
        let cheats = scan(&source, &config.allowed_axioms);
        if config.forbid_sorry && !cheats.is_empty() {
            return Ok(ProofAttempt {
                success: false,
                compilations,
                final_source: source,
                diagnostics: last_diagnostics,
                cheats,
            });
        }
        let result = runner.compile(name, &source).await?;
        compilations += 1;
        last_diagnostics.clone_from(&result.diagnostics);
        if result.success {
            let cheats = scan(&source, &config.allowed_axioms);
            return Ok(ProofAttempt {
                success: cheats.is_empty(),
                compilations,
                final_source: source,
                diagnostics: last_diagnostics,
                cheats,
            });
        }
        if compilations >= budget {
            break;
        }
        source = repair(&source, &result.diagnostics);
    }
    let cheats = scan(&source, &config.allowed_axioms);
    Ok(ProofAttempt {
        success: false,
        compilations,
        final_source: source,
        diagnostics: last_diagnostics,
        cheats,
    })
}
