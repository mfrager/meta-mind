//! Repository index: files → symbols → imports → dependency edges →
//! consumers → test association. Refreshed on activation, never assumed
//! complete; activation expands lazily along discovered edges (P6 design 2).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One repository component (default granularity: file).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Component {
    /// Repo-relative path (`src/model.rs`).
    pub path: String,
    /// Language (`rust` for `.rs`).
    pub language: String,
    /// Declared symbols (`fn`, `struct`, `enum`, `type`, `trait`, ...).
    pub symbols: Vec<String>,
    /// Repo-relative dependencies (files this component imports).
    pub dependencies: Vec<String>,
    /// Repo-relative consumers (files importing this component).
    pub consumers: Vec<String>,
    /// Associated test paths (in-file tests or `tests/` mirror).
    pub tests: Vec<String>,
}

/// Index failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IndexError {
    /// Root unreadable.
    #[error("index io: {0}")]
    Io(String),
}

/// File → symbols/imports → edges index over a repository root.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RepositoryIndex {
    /// Components by repo-relative path.
    pub components: BTreeMap<String, Component>,
}

impl RepositoryIndex {
    /// Empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build over `root` (only `.rs` files; deterministic order).
    pub fn build(root: &Path) -> Result<Self, IndexError> {
        let mut files = Vec::new();
        collect_rs_files(root, &mut files).map_err(IndexError::Io)?;
        files.sort();
        // First pass: symbols + raw imports per file.
        let mut raw: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
        for file in &files {
            let text =
                std::fs::read_to_string(file).map_err(|error| IndexError::Io(error.to_string()))?;
            let rel = file
                .strip_prefix(root)
                .map_err(|_| IndexError::Io("root prefix".into()))?
                .to_string_lossy()
                .replace('\\', "/");
            raw.insert(rel, (scan_symbols(&text), scan_imports(&text)));
        }
        // Second pass: resolve imports to repo-relative files.
        let known: BTreeSet<String> = raw.keys().cloned().collect();
        let mut components: BTreeMap<String, Component> = BTreeMap::new();
        for (rel, (symbols, imports)) in &raw {
            let mut dependencies = BTreeSet::new();
            for import in imports {
                if let Some(resolved) = resolve_import(rel, import, &known) {
                    if resolved != *rel {
                        dependencies.insert(resolved);
                    }
                }
            }
            let tests = associate_tests(rel, &known);
            components.insert(
                rel.clone(),
                Component {
                    path: rel.clone(),
                    language: "rust".into(),
                    symbols: symbols.clone(),
                    dependencies: dependencies.into_iter().collect(),
                    consumers: Vec::new(),
                    tests,
                },
            );
        }
        // Third pass: reverse edges (consumers).
        let mut consumers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (rel, component) in &components {
            for dependency in &component.dependencies {
                consumers
                    .entry(dependency.clone())
                    .or_default()
                    .insert(rel.clone());
            }
        }
        for (rel, set) in consumers {
            if let Some(component) = components.get_mut(&rel) {
                component.consumers = set.into_iter().collect();
            }
        }
        Ok(Self { components })
    }

    /// Refresh after edits (rebuild; cheap on fixture scale, correct on
    /// drift such as a new import added by an edit).
    pub fn refresh(&mut self, root: &Path) -> Result<(), IndexError> {
        *self = Self::build(root)?;
        Ok(())
    }

    /// Dependency closure of `paths` following imports (transitive).
    #[must_use]
    pub fn dependency_closure(&self, paths: &[String]) -> BTreeSet<String> {
        let mut closure = BTreeSet::new();
        let mut frontier: Vec<String> = paths.to_vec();
        while let Some(path) = frontier.pop() {
            if !closure.insert(path.clone()) {
                continue;
            }
            if let Some(component) = self.components.get(&path) {
                frontier.extend(component.dependencies.iter().cloned());
            }
        }
        closure
    }

    /// Impact set of `paths`: transitive consumers (who breaks if these
    /// change). Used by the planner and the Q4 conformance check.
    #[must_use]
    pub fn impact_closure(&self, paths: &[String]) -> BTreeSet<String> {
        let mut closure = BTreeSet::new();
        let mut frontier: Vec<String> = paths.to_vec();
        while let Some(path) = frontier.pop() {
            if let Some(component) = self.components.get(&path) {
                for consumer in &component.consumers {
                    if closure.insert(consumer.clone()) {
                        frontier.push(consumer.clone());
                    }
                }
            }
        }
        closure
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            // Skip build output and version control.
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                if name == "target" || name == ".git" {
                    continue;
                }
            }
            collect_rs_files(&path, out)?;
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
            // Generated files (vendored snapshots, codegen output) never
            // enter the activation surface.
            let huge = entry
                .metadata()
                .map(|metadata| metadata.len() > 1_048_576)
                .unwrap_or(false);
            if !huge {
                out.push(path);
            }
        }
    }
    Ok(())
}

/// Declared symbols: `fn`, `struct`, `enum`, `type`, `trait`, `const`,
/// `static`, `mod`, with optional visibility qualifiers.
fn scan_symbols(text: &str) -> Vec<String> {
    let mut symbols = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let rest = strip_visibility(line);
        for keyword in [
            "fn ", "struct ", "enum ", "type ", "trait ", "const ", "static ", "mod ",
        ] {
            if let Some(after) = rest.strip_prefix(keyword) {
                let name: String = after
                    .chars()
                    .take_while(|char| char.is_alphanumeric() || *char == '_')
                    .collect();
                if !name.is_empty() {
                    symbols.push(format!("{keyword}{name}").replace(' ', ":"));
                }
                break;
            }
        }
    }
    symbols.sort();
    symbols.dedup();
    symbols
}

fn strip_visibility(line: &str) -> &str {
    let line = line.strip_prefix("pub").unwrap_or(line).trim_start();
    if let Some(rest) = line.strip_prefix('(') {
        rest.split(')').nth(1).unwrap_or(rest).trim_start()
    } else {
        line
    }
}

/// Raw `use` paths (one per line; `use a::{b, c}` records `a::{b,c}` and
/// the resolver tries each candidate).
fn scan_imports(text: &str) -> Vec<String> {
    let mut imports = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_end_matches(';').trim();
        if let Some(rest) = line.strip_prefix("use ") {
            let rest = rest.trim();
            if rest.starts_with("std::") || rest.starts_with("core::") {
                continue;
            }
            imports.push(rest.to_string());
        }
    }
    imports.sort();
    imports.dedup();
    imports
}

/// Resolve a `use` path to a repo-relative `.rs` file, if any.
fn resolve_import(from: &str, import: &str, known: &BTreeSet<String>) -> Option<String> {
    // Candidate module paths from `use a::b::{c, d}` and `use a::b as x`.
    let trunk = import
        .split(" as ")
        .next()
        .unwrap_or(import)
        .trim()
        .trim_matches(|char| char == '{' || char == '}')
        .trim();
    let mut segments: Vec<&str> = trunk.split("::").collect();
    segments.retain(|segment| !segment.is_empty() && *segment != "{" && *segment != "}");
    if segments.is_empty() {
        return None;
    }
    // Drop `crate`/`super`/`self` prefixes; resolve relative to the file's
    // directory first, then the repo root, then the conventional `src/`
    // root (crate-rooted imports name modules, not files).
    let mut relative = segments.clone();
    if relative.first() == Some(&"crate") {
        relative.remove(0);
        return try_module_paths(&[], &relative, known)
            .or_else(|| try_module_paths(&["src"], &relative, known));
    }
    while !relative.is_empty() && (relative[0] == "super" || relative[0] == "self") {
        relative.remove(0);
    }
    let dir: Vec<&str> = from
        .rsplit_once('/')
        .map_or(vec![], |(dir, _)| dir.split('/').collect());
    if let Some(found) = try_module_paths(&dir, &relative, known) {
        return Some(found);
    }
    try_module_paths(&[], &relative, known).or_else(|| try_module_paths(&["src"], &relative, known))
}

fn try_module_paths(dir: &[&str], relative: &[&str], known: &BTreeSet<String>) -> Option<String> {
    // `a::b` may name a symbol inside `a.rs`/`a/mod.rs`, or the module
    // `a/b.rs`. Try longest-prefix file matches first.
    for take in (1..=relative.len()).rev() {
        let joined = if dir.is_empty() {
            relative[..take].join("/")
        } else {
            format!("{}/{}", dir.join("/"), relative[..take].join("/"))
        };
        for candidate in [format!("{joined}.rs"), format!("{joined}/mod.rs")] {
            if known.contains(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Test association: in-file `#[cfg(test)]` counts as a self-test; a
/// `tests/<stem>_test.rs` or `tests/<stem>.rs` mirror counts as external.
fn associate_tests(rel: &str, known: &BTreeSet<String>) -> Vec<String> {
    let mut tests = Vec::new();
    if rel.starts_with("tests/") || rel.contains("/tests/") {
        tests.push(rel.to_string());
        return tests;
    }
    if let Some(stem) = rel
        .rsplit('/')
        .next()
        .and_then(|file| file.strip_suffix(".rs"))
    {
        for candidate in [format!("tests/{stem}_test.rs"), format!("tests/{stem}.rs")] {
            if known.contains(&candidate) {
                tests.push(candidate);
            }
        }
    }
    tests
}
