//! Cheat detection (§4 P10 design 6, build 10.6; NC1).
//!
//! `sorry`/`admit` are never accepted; axiom additions beyond the allowed
//! set, `set_option` escapes, and `native_decide` (unless policy allows)
//! are rejected and recorded.

use serde::{Deserialize, Serialize};

/// One detected cheat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheatKind {
    /// `sorry` placeholder.
    Sorry,
    /// `admit` placeholder.
    Admit,
    /// `axiom ...` declaration smuggles an assumption.
    Axiom,
    /// `set_option ...` escape hatch.
    SetOption,
    /// `native_decide` kernel-bypass unless policy allows.
    NativeDecide,
    /// An axiom reference outside the allowed set.
    ForbiddenAxiom,
}

/// Scan Lean source for forbidden tokens. Line comments (`-- …`) are
/// stripped so a discussion of `sorry` is not a finding.
#[must_use]
pub fn scan(source: &str, allowed_axioms: &[String]) -> Vec<CheatKind> {
    let mut kinds = Vec::new();
    let mut code_lines = Vec::new();
    for line in source.lines() {
        let code = match line.find("--") {
            Some(index) => &line[..index],
            None => line,
        };
        code_lines.push(code);
    }
    let code = code_lines.join("\n");
    let lower = code.to_lowercase();
    // Token scan on word boundaries so `sorryful` is not a hit.
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .filter(|word| !word.is_empty())
        .collect();
    if words.contains(&"sorry") {
        kinds.push(CheatKind::Sorry);
    }
    if words.contains(&"admit") {
        kinds.push(CheatKind::Admit);
    }
    if words.contains(&"axiom") {
        kinds.push(CheatKind::Axiom);
    }
    if lower.contains("set_option") {
        kinds.push(CheatKind::SetOption);
    }
    let native_allowed = allowed_axioms.iter().any(|axiom| axiom == "native_decide");
    if lower.contains("native_decide") && !native_allowed {
        kinds.push(CheatKind::NativeDecide);
    }
    for axiom in ["propext", "classical.choice", "quot.sound", "funext"] {
        if lower.contains(&axiom.to_lowercase())
            && !allowed_axioms.iter().any(|allowed| allowed == axiom)
        {
            kinds.push(CheatKind::ForbiddenAxiom);
            break;
        }
    }
    kinds
}
