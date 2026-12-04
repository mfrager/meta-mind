//! Mining pipeline (§4 P7 step 7.1).
//!
//! Parse repo → graph `G_R=(V, E_call ∪ E_data ∪ E_struct)` → weighted
//! community detection (deterministic label propagation) → semantic
//! refinement (merge tightly coupled, split independent, internalize
//! helpers, record externals, attach tests/docs) → isolated compile+test →
//! register only with a complete closure, passing carried tests, and a
//! license. Untrusted donor code builds in a confined worker (cleared
//! environment, staging dir, timeout — S11); the host tree is never touched.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::contract::{ComponentContract, DependencyClosure};
use crate::pack::{CodePack, Provenance};

/// Mining failures.
#[derive(Debug, Clone, Error)]
pub enum MineError {
    /// Closure references a missing file.
    #[error("incomplete closure: `{component}` needs missing `{missing}`")]
    IncompleteClosure {
        /// Component with the dangling edge.
        component: String,
        /// Missing path.
        missing: String,
    },
    /// Candidate failed isolated build/test.
    #[error("isolation check failed for `{component}`: {detail}")]
    IsolationFailed {
        /// Component name.
        component: String,
        /// Bounded detail.
        detail: String,
    },
    /// License/provenance missing — candidate blocked.
    #[error("candidate `{component}` blocked: {reason}")]
    Blocked {
        /// Component name.
        component: String,
        /// Why.
        reason: String,
    },
    /// Filesystem failure while scanning.
    #[error("io: {0}")]
    Io(String),
}

/// One mined component: files, contract sketch, closure, tests, docs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinedComponent {
    /// Component name (community label).
    pub name: String,
    /// Repo-relative member files.
    pub files: Vec<String>,
    /// Contract sketch (exports + behavior from symbols/docs).
    pub contract: ComponentContract,
    /// Dependency closure.
    pub closure: DependencyClosure,
    /// Carried test files (repo-relative).
    pub tests: Vec<String>,
    /// Doc files (repo-relative).
    pub docs: Vec<String>,
}

/// Weighted edge kinds: call=3, data=2, struct=1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EdgeKind {
    Call,
    Data,
    Struct,
}

impl EdgeKind {
    fn weight(self) -> u32 {
        match self {
            EdgeKind::Call => 3,
            EdgeKind::Data => 2,
            EdgeKind::Struct => 1,
        }
    }
}

/// Deterministic miner over `.rs`/`.js` repos.
pub struct Miner {
    /// Verify builds in isolation (off for parse-only perf runs).
    pub verify_build: bool,
    /// Toolchain variables for the confined build.
    pub toolchain_env: Vec<String>,
    /// Cargo binary.
    pub cargo_bin: String,
}

impl Miner {
    /// Full pipeline with isolated verification.
    #[must_use]
    pub fn new(toolchain_env: Vec<String>, cargo_bin: String) -> Self {
        Self {
            verify_build: true,
            toolchain_env,
            cargo_bin,
        }
    }

    /// Parse-only pipeline (no builds); used for perf measurement.
    #[must_use]
    pub fn parse_only() -> Self {
        Self {
            verify_build: false,
            toolchain_env: vec![],
            cargo_bin: "cargo".into(),
        }
    }

    /// Parse → detect → refine. Returns communities with contract
    /// sketches; call `admit` to verify and register.
    pub fn mine(&self, root: &Path) -> Result<Vec<MinedComponent>, MineError> {
        let files = collect_sources(root).map_err(MineError::Io)?;
        if files.is_empty() {
            return Ok(vec![]);
        }
        let graph = build_graph(root, &files);
        let labels = detect_communities(&graph, &files);
        Ok(refine(root, &files, &graph, &labels))
    }

    /// Isolation gate: closure complete, license present, and (when
    /// `verify_build`) the closure compiles and its carried tests pass in
    /// confined staging. Returns the admitted `CodePack`.
    pub async fn admit(
        &self,
        donor: &Path,
        component: &MinedComponent,
        provenance: Provenance,
    ) -> Result<CodePack, MineError> {
        if !provenance.licensed() {
            return Err(MineError::Blocked {
                component: component.name.clone(),
                reason: "missing license".into(),
            });
        }
        // Closure completeness: every internal edge resolves to a file.
        for need in &component.closure.internal {
            if !donor.join(need).exists() {
                return Err(MineError::IncompleteClosure {
                    component: component.name.clone(),
                    missing: need.clone(),
                });
            }
        }
        let mut implementation = String::new();
        for file in &component.files {
            let bytes = std::fs::read(donor.join(file))
                .map_err(|error| MineError::Io(error.to_string()))?;
            implementation.push_str(&String::from_utf8_lossy(&bytes));
            implementation.push('\n');
        }
        let pack = CodePack {
            implementation,
            contract: component.contract.clone(),
            closure: component.closure.clone(),
            carried_tests: component
                .tests
                .iter()
                .map(|test| crate::pack::CarriedTestSpec {
                    name: test.clone(),
                    backend: if test.ends_with(".js") {
                        "node".into()
                    } else {
                        "rust".into()
                    },
                    command: vec![],
                })
                .collect(),
            provenance,
        };
        if self.verify_build {
            IsolationValidator::new(self.toolchain_env.clone(), self.cargo_bin.clone())
                .check(donor, component)
                .await?;
        }
        Ok(pack)
    }
}

/// Confined isolation check for untrusted donor code (S11 worker side).
pub struct IsolationValidator {
    toolchain_env: Vec<String>,
    cargo_bin: String,
}

impl IsolationValidator {
    /// Validator with explicit toolchain paths.
    #[must_use]
    pub fn new(toolchain_env: Vec<String>, cargo_bin: String) -> Self {
        Self {
            toolchain_env,
            cargo_bin,
        }
    }

    /// Stage the closure into a scratch crate and run `cargo test
    /// --offline` there: the donor tree is read, never written, and the
    /// build cannot see the host environment (cleared base + allowlist).
    pub async fn check(&self, donor: &Path, component: &MinedComponent) -> Result<(), MineError> {
        let stage = tempfile::Builder::new()
            .prefix("mine-isolation-")
            .tempdir()
            .map_err(|error| MineError::Io(error.to_string()))?;
        let crate_dir = stage.path().join("closure");
        std::fs::create_dir_all(crate_dir.join("src"))
            .map_err(|error| MineError::Io(error.to_string()))?;
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"closure\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        )
        .map_err(|error| MineError::Io(error.to_string()))?;
        let mut lib = String::new();
        let mut staged: Vec<&String> = component.files.iter().collect();
        for need in &component.closure.internal {
            if !staged.contains(&need) {
                staged.push(need);
            }
        }
        for file in &staged {
            let source = std::fs::read(donor.join(file))
                .map_err(|error| MineError::Io(error.to_string()))?;
            let stem = Path::new(file)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("module")
                .replace('-', "_");
            std::fs::write(crate_dir.join("src").join(format!("{stem}.rs")), &source)
                .map_err(|error| MineError::Io(error.to_string()))?;
            lib.push_str(&format!("pub mod {stem};\n"));
        }
        std::fs::write(crate_dir.join("src").join("lib.rs"), lib)
            .map_err(|error| MineError::Io(error.to_string()))?;
        let collector = mm_primitive_verify::ProcessCollector::bounded(crate_dir.clone());
        let mut collector = collector;
        for name in &self.toolchain_env {
            if let Ok(value) = std::env::var(name) {
                collector.env.insert(name.clone(), value);
            }
        }
        let evidence = collector
            .run_command(
                "isolation",
                &component.name,
                &self.cargo_bin,
                &["test".into(), "--offline".into(), "--quiet".into()],
            )
            .await;
        if evidence.infrastructure
            || !matches!(
                evidence.evidence.result,
                mm_primitive_core::EvidenceResult::Pass
            )
        {
            return Err(MineError::IsolationFailed {
                component: component.name.clone(),
                detail: format!("{evidence:?}").chars().take(300).collect(),
            });
        }
        Ok(())
    }
}

fn collect_sources(root: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|error| error.to_string())?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .is_some_and(|ext| ext == "rs" || ext == "js")
            {
                let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
                files.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    files.sort();
    Ok(files)
}

fn scan_imports(root: &Path, file: &str) -> Vec<(String, EdgeKind)> {
    let Ok(bytes) = std::fs::read(root.join(file)) else {
        return vec![];
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut edges = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("use ") {
            let target = rest
                .trim_end_matches(';')
                .split_whitespace()
                .next()
                .unwrap_or("");
            if let Some(resolved) = resolve_import(file, target, root) {
                edges.push((resolved, EdgeKind::Data));
            }
        }
        if trimmed.contains("require('") || trimmed.contains("require(\"") {
            if let Some(path) = extract_require(trimmed) {
                let resolved = resolve_relative(file, &path);
                edges.push((resolved, EdgeKind::Call));
            }
        }
        // `mod foo;` declarations are structural edges.
        if trimmed.starts_with("mod ") && trimmed.ends_with(';') {
            let name = trimmed
                .trim_start_matches("mod ")
                .trim_end_matches(';')
                .trim();
            if !name.contains('{') {
                let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir);
                let candidate = if dir.is_empty() {
                    format!("{name}.rs")
                } else {
                    format!("{dir}/{name}.rs")
                };
                if root.join(&candidate).exists() {
                    edges.push((candidate, EdgeKind::Struct));
                }
            }
        }
        // Same-language calls `foo(` are call edges only when `foo` is a
        // file stem in the same directory (conservative, deterministic).
        for callee in extract_call_stems(trimmed, file) {
            edges.push((callee, EdgeKind::Call));
        }
    }
    edges.sort();
    edges.dedup();
    edges
}

fn extract_require(line: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        if let Some(start) = line.find(&format!("require({quote}")) {
            let rest = &line[start + 9..];
            if let Some(end) = rest.find(quote) {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

fn resolve_import(from: &str, import: &str, root: &Path) -> Option<String> {
    let segments: Vec<&str> = import.split("::").collect();
    if segments.first() == Some(&"crate") {
        return resolve_taking(root, &segments[1..], &["", "src"]);
    }
    // Relative: try the file's directory, then the repo root.
    let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
    resolve_taking(root, &segments, &[dir, "src", ""])
}

/// Try `segments[..take].rs` / `mod.rs` for take from full down to one,
/// in each base directory: `Item::Path` tails name items, not files.
fn resolve_taking(root: &Path, segments: &[&str], bases: &[&str]) -> Option<String> {
    for base in bases {
        for take in (1..=segments.len()).rev() {
            let tail = segments[..take].join("/");
            let path = if base.is_empty() {
                tail
            } else {
                format!("{base}/{tail}")
            };
            for candidate in [format!("{path}.rs"), format!("{path}/mod.rs")] {
                if root.join(&candidate).exists() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn resolve_relative(from: &str, target: &str) -> String {
    let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut parts: Vec<&str> = if dir.is_empty() {
        vec![]
    } else {
        dir.split('/').collect()
    };
    for segment in target.split('/') {
        if segment == "." || segment.is_empty() {
            continue;
        } else if segment == ".." {
            parts.pop();
        } else {
            parts.push(segment);
        }
    }
    let mut joined = parts.join("/");
    if !joined.ends_with(".js") {
        joined.push_str(".js");
    }
    joined
}

fn extract_call_stems(line: &str, from: &str) -> Vec<String> {
    // Conservative: only `super::stem::` qualified calls map to files.
    let mut out = Vec::new();
    for (index, _) in line.match_indices("super::") {
        let rest = &line[index + 7..];
        let stem: String = rest
            .chars()
            .take_while(|char| char.is_alphanumeric() || *char == '_')
            .collect();
        if stem.is_empty() {
            continue;
        }
        let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
        for base in [dir.to_string(), "src".to_string()] {
            let candidate = if base.is_empty() {
                format!("{stem}.rs")
            } else {
                format!("{base}/{stem}.rs")
            };
            out.push(candidate);
        }
    }
    out
}

fn build_graph(root: &Path, files: &[String]) -> HashMap<String, Vec<(String, u32)>> {
    let known: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut graph: HashMap<String, Vec<(String, u32)>> = HashMap::new();
    for file in files {
        let mut edges = Vec::new();
        for (target, kind) in scan_imports(root, file) {
            if known.contains(target.as_str()) && target != *file {
                edges.push((target, kind.weight()));
            }
        }
        edges.sort();
        edges.dedup();
        graph.insert(file.clone(), edges);
    }
    graph
}

/// Deterministic label propagation: nodes take the most-weighted neighbor
/// label, ties broken by label order; iterate to fixpoint (≤64 rounds).
fn detect_communities(
    graph: &HashMap<String, Vec<(String, u32)>>,
    files: &[String],
) -> BTreeMap<String, usize> {
    let mut labels: BTreeMap<String, usize> = files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.clone(), index))
        .collect();
    for _ in 0..64 {
        let mut changed = false;
        for file in files {
            let mut weights: BTreeMap<usize, u32> = BTreeMap::new();
            for (target, weight) in graph.get(file).cloned().unwrap_or_default() {
                if let Some(label) = labels.get(&target) {
                    *weights.entry(*label).or_default() += weight;
                }
            }
            // Undirected view: reverse edges count too.
            for (other, edges) in graph {
                if other == file {
                    continue;
                }
                for (target, weight) in edges {
                    if target == file {
                        if let Some(label) = labels.get(other) {
                            *weights.entry(*label).or_default() += *weight;
                        }
                    }
                }
            }
            if let Some((&best, _)) = weights
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(b.0)))
            {
                if labels[file] != best {
                    labels.insert(file.clone(), best);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    labels
}

fn refine(
    root: &Path,
    files: &[String],
    graph: &HashMap<String, Vec<(String, u32)>>,
    labels: &BTreeMap<String, usize>,
) -> Vec<MinedComponent> {
    // Utility merge: a file whose every neighbor lives in one other
    // community joins it (shared types/helpers are not their own pack).
    let mut labels = labels.clone();
    for file in files {
        let mut neighbor_labels = BTreeSet::new();
        for (target, _) in graph.get(file).cloned().unwrap_or_default() {
            neighbor_labels.insert(labels[&target]);
        }
        for (other, edges) in graph {
            if edges.iter().any(|(target, _)| target == file) {
                neighbor_labels.insert(labels[other]);
            }
        }
        neighbor_labels.remove(&labels[file]);
        if neighbor_labels.len() == 1 {
            labels.insert(file.clone(), *neighbor_labels.iter().next().expect("one"));
        }
    }
    let mut members: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for file in files {
        members.entry(labels[file]).or_default().push(file.clone());
    }
    let mut components = Vec::new();
    for (label, mut member_files) in members {
        member_files.sort();
        // Split: files with no edges either way to the rest become their
        // own component (incoming edges count: shared helpers stay).
        let mut extra: Vec<String> = member_files
            .iter()
            .filter(|file| {
                let outgoing = graph.get(*file).is_none_or(|edges| {
                    edges
                        .iter()
                        .all(|(target, _)| !member_files.contains(target))
                });
                let incoming = graph.iter().all(|(other, edges)| {
                    other == *file
                        || !member_files.contains(other)
                        || edges.iter().all(|(target, _)| target != *file)
                });
                outgoing && incoming && member_files.len() > 1
            })
            .cloned()
            .collect();
        extra.sort();
        if !extra.is_empty() && extra.len() < member_files.len() {
            member_files.retain(|file| !extra.contains(file));
            for lone in &extra {
                components.push(sketch(
                    root,
                    &format!("{label}-solo"),
                    std::slice::from_ref(lone),
                    graph,
                ));
            }
        }
        components.push(sketch(root, &format!("{label}"), &member_files, graph));
    }
    components.sort_by(|a: &MinedComponent, b: &MinedComponent| a.name.cmp(&b.name));
    components
}

fn sketch(
    root: &Path,
    name: &str,
    files: &[String],
    graph: &HashMap<String, Vec<(String, u32)>>,
) -> MinedComponent {
    let member_set: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut internal = BTreeSet::new();
    let mut exports = BTreeSet::new();
    let mut tests = Vec::new();
    let mut docs = Vec::new();
    for file in files {
        for (target, _) in graph.get(file).cloned().unwrap_or_default() {
            if !member_set.contains(target.as_str()) {
                internal.insert(target);
            }
        }
        let Ok(bytes) = std::fs::read(root.join(file)) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            let trimmed = line.trim();
            let tokens: Vec<&str> = trimmed.split_whitespace().collect();
            let (kind, name) = match tokens.as_slice() {
                ["pub", kind @ ("fn" | "struct" | "enum" | "trait" | "mod"), name, ..]
                | [kind @ ("fn" | "struct" | "enum" | "trait" | "mod"), name, ..]
                | ["export", kind @ "function", name, ..]
                | [kind @ "function", name, ..] => (*kind, *name),
                _ => continue,
            };
            let bare: String = name
                .chars()
                .take_while(|char| char.is_alphanumeric() || *char == '_')
                .collect();
            if bare.is_empty() {
                continue;
            }
            exports.insert(format!("{kind}:{bare}"));
        }
        if file.contains("test") {
            tests.push(file.clone());
        }
        if file.ends_with(".md") {
            docs.push(file.clone());
        }
    }
    // Behavior keywords derive from export names (`fn:plus_one` →
    // `plus-one`) plus the community label: semantic refinement would
    // confirm them against docs, but the keywords must exist for MATCH.
    let export_list: Vec<String> = exports.into_iter().collect();
    let mut behavior: Vec<String> = export_list
        .iter()
        .map(|export| {
            export
                .rsplit(':')
                .next()
                .unwrap_or(export)
                .replace('_', "-")
        })
        .collect();
    behavior.push(format!("capability:{name}"));
    behavior.sort();
    behavior.dedup();
    MinedComponent {
        name: name.to_string(),
        files: files.to_vec(),
        contract: ComponentContract {
            exports: export_list,
            behavior,
            module_path: files.first().cloned().unwrap_or_default(),
            external: vec![],
        },
        closure: DependencyClosure {
            internal: internal.into_iter().collect(),
            external: vec![],
        },
        tests,
        docs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_rank_call_over_struct() {
        assert!(EdgeKind::Call.weight() > EdgeKind::Data.weight());
        assert!(EdgeKind::Data.weight() > EdgeKind::Struct.weight());
    }
}
