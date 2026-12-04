//! Shared fixtures: a tiny Rust donor, a JS donor, toolchain helpers.
//!
//! The donor is a miniature "string utils" package: `arith.rs` (plus-one
//! over `types.rs`), `words.rs` (shout over `types.rs`), an unrelated
//! `notes.md`, and a JS `upper.js`. Carried tests live inline
//! (`#[cfg(test)]`) so the isolation validator can run them.

#![allow(dead_code)]

use std::path::Path;

use mm_code_frame::{CodePack, Provenance};

/// Cargo binary (the cleared spawn base has no `PATH`; `CARGO` points at
/// the real binary under `cargo test`).
#[must_use]
pub fn cargo_bin() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
}

/// Node binary with developer-machine fallbacks.
#[must_use]
pub fn node_bin() -> String {
    if let Ok(candidate) = std::env::var("NODE_BIN") {
        return candidate;
    }
    if let Some(dirs) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&dirs) {
            let candidate = dir.join("node");
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        for extra in [".local/bin", "bin"] {
            let candidate = std::path::Path::new(&home).join(extra).join("node");
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    "node".into()
}

/// Toolchain variables the confined build child needs (allowlisted names).
pub const TOOLCHAIN_ENV: &[&str] = &["PATH", "HOME", "CARGO_HOME", "RUSTUP_HOME"];

pub const TYPES_RS: &str = r#"pub type Word = String;

#[cfg(test)]
mod tests {
    #[test]
    fn word_is_string() {
        let _: crate::types::Word = String::new();
    }
}
"#;

pub const ARITH_RS: &str = r#"use crate::types::Word;

pub fn plus_one(word: &Word) -> Word {
    format!("{word}+1")
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds_suffix() {
        assert_eq!(crate::arith::plus_one(&"a".to_string()), "a+1");
    }
}
"#;

pub const WORDS_RS: &str = r#"use crate::types::Word;

pub fn shout(word: &Word) -> Word {
    word.to_uppercase()
}

#[cfg(test)]
mod tests {
    #[test]
    fn shouts() {
        assert_eq!(crate::words::shout(&"a".to_string()), "A");
    }
}
"#;

pub const UPPER_JS: &str = r#"function upper(word) { return word.toUpperCase(); }
module.exports = { upper };
"#;

/// Write the donor repo; return its root.
pub fn write_donor_repo(root: &Path) -> std::path::PathBuf {
    let donor = root.join("donor");
    std::fs::create_dir_all(donor.join("src")).expect("mkdir");
    std::fs::write(donor.join("src").join("types.rs"), TYPES_RS).expect("types");
    std::fs::write(donor.join("src").join("arith.rs"), ARITH_RS).expect("arith");
    std::fs::write(donor.join("src").join("words.rs"), WORDS_RS).expect("words");
    std::fs::write(
        donor.join("Cargo.toml"),
        "[package]\nname = \"donor\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("manifest");
    std::fs::write(donor.join("notes.md"), "# donor notes\n").expect("notes");
    std::fs::write(donor.join("upper.js"), UPPER_JS).expect("js");
    donor
}

/// Donor provenance with a license.
#[must_use]
pub fn licensed() -> Provenance {
    Provenance {
        donor_repo: "donor".into(),
        commit: "abc123".into(),
        license: "MIT".into(),
    }
}

/// Donor provenance without a license (blocked).
#[must_use]
pub fn unlicensed() -> Provenance {
    Provenance {
        donor_repo: "donor".into(),
        commit: "abc123".into(),
        license: String::new(),
    }
}

/// Pack for `arith.rs`: capability `plus-one`.
#[must_use]
pub fn arith_pack(donor: &std::path::Path) -> CodePack {
    let implementation = std::fs::read_to_string(donor.join("src").join("arith.rs")).expect("read");
    CodePack {
        implementation,
        contract: mm_code_frame::ComponentContract {
            exports: vec!["fn:plus_one".into()],
            behavior: vec!["plus-one".into()],
            module_path: "src/arith.rs".into(),
            external: vec![],
        },
        closure: mm_code_frame::DependencyClosure {
            internal: vec!["src/types.rs".into()],
            external: vec![],
        },
        carried_tests: vec![],
        provenance: licensed(),
    }
}

/// Scripted resident adapter: maps module path → replacement source,
/// counts calls (resident-call bound, mirroring P6's O6 script).
pub struct ScriptedAdapter {
    scripts: std::collections::HashMap<String, String>,
    calls: std::sync::Mutex<u32>,
}

impl ScriptedAdapter {
    /// New with one script.
    #[must_use]
    pub fn new() -> Self {
        Self {
            scripts: std::collections::HashMap::new(),
            calls: std::sync::Mutex::new(0),
        }
    }

    /// Script `module_path` → `implementation`.
    #[must_use]
    pub fn script(mut self, module: &str, implementation: &str) -> Self {
        self.scripts.insert(module.into(), implementation.into());
        self
    }

    /// Calls made so far.
    #[must_use]
    pub fn calls(&self) -> u32 {
        *self.calls.lock().expect("lock")
    }
}

impl Default for ScriptedAdapter {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl mm_code_frame::Adapter for ScriptedAdapter {
    async fn adapt(
        &self,
        pack: &CodePack,
        request: &mm_code_frame::AdaptRequest,
    ) -> Result<mm_code_frame::AdaptOutput, mm_code_frame::AdaptError> {
        *self.calls.lock().expect("lock") += 1;
        let implementation = self
            .scripts
            .get(&request.target.module_path)
            .cloned()
            .unwrap_or_else(|| pack.implementation.clone());
        Ok(mm_code_frame::AdaptOutput {
            implementation,
            contract: pack.contract.clone(),
            closure: pack.closure.clone(),
            outgoing: vec![],
            dispositions: vec![],
            execution_log: vec!["scripted adapt".into()],
        })
    }
}
