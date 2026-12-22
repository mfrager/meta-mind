//! Stable prompt cache hash and section-diff helper.

use crate::prompt::compiler::CompiledPrompt;

/// Deterministic FNV-1a hash of the stable prompt prefix.
#[must_use]
pub fn stable_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Names of sections whose compiled content changed between two prompts.
/// Stable keys are unqualified; dynamic keys are prefixed `dynamic.`.
#[must_use]
pub fn changed_sections(before: &CompiledPrompt, after: &CompiledPrompt) -> Vec<String> {
    let before = before.sections();
    let after = after.sections();
    let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|key| before.get(*key) != after.get(*key))
        .cloned()
        .collect()
}
