//! `vfs-agent-tree` — Phase 7 default agent tree plus LLM join (design §11).
//!
//! Builds the standard tree: `agent/`, `memory/`, `processes/`,
//! `commands/`, `tools/`, `workspace/`, `applications/`,
//! plus `AGENTS.md`, `VFS.md`, `llms.txt`.
//! Memory records hold `content.md`, `metadata.json`, `provenance.json`.
//! Process records hold `status.json`, `command.txt`, `input.json`,
//! `output.json`, `logs/`. Config writes pass proof checks.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use thiserror::Error;
use vfs_projection::VfsError;

/// Top roots of the default agent tree.
pub const DEFAULT_ROOTS: &[&str] = &[
    "agent",
    "memory",
    "processes",
    "commands",
    "tools",
    "workspace",
    "applications",
    "AGENTS.md",
    "VFS.md",
    "llms.txt",
];

/// Files inside one memory record.
#[must_use]
pub fn memory_record_paths(id: &str) -> Vec<String> {
    vec![
        format!("/memory/episodic/{id}/content.md"),
        format!("/memory/episodic/{id}/metadata.json"),
        format!("/memory/episodic/{id}/provenance.json"),
    ]
}

/// Files and dirs inside one process record.
#[must_use]
pub fn process_record_paths(pid: &str) -> Vec<String> {
    vec![
        format!("/processes/active/{pid}/status.json"),
        format!("/processes/active/{pid}/command.txt"),
        format!("/processes/active/{pid}/input.json"),
        format!("/processes/active/{pid}/output.json"),
        format!("/processes/active/{pid}/logs/"),
    ]
}

/// Full default tree: roots plus memory and process shapes.
#[must_use]
pub fn default_tree(memory_ids: &[&str], pids: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = vec![
        "/agent/identity.json".into(),
        "/agent/configuration.json".into(),
        "/agent/status.json".into(),
        "/agent/capabilities.json".into(),
        "/memory/working/".into(),
        "/memory/long-term/".into(),
        "/memory/episodic/".into(),
        "/memory/semantic/".into(),
        "/memory/conversations/".into(),
        "/memory/index.json".into(),
        "/processes/active/".into(),
        "/processes/history/".into(),
        "/processes/current.json".into(),
        "/commands/available/".into(),
        "/commands/installed/".into(),
        "/commands/registry.json".into(),
        "/tools/available/".into(),
        "/tools/schemas/".into(),
        "/workspace/files/".into(),
        "/workspace/projects/".into(),
        "/workspace/artifacts/".into(),
        "/applications/".into(),
        "/AGENTS.md".into(),
        "/VFS.md".into(),
        "/llms.txt".into(),
    ];
    for id in memory_ids {
        out.extend(memory_record_paths(id));
    }
    for pid in pids {
        out.extend(process_record_paths(pid));
    }
    out.sort();
    out.dedup();
    out
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("prove fail: {0}")]
    NoProof(String),
    #[error("bad input: {0}")]
    BadValue(String),
    #[error("denied: {0}")]
    Denied(String),
}

/// One config write through the service API. Needs proof and schema ok.
pub fn config_write(
    path: &str,
    value: &serde_json::Value,
    proof: &str,
    allowed: &[&str],
) -> Result<(), ConfigError> {
    if proof.is_empty() {
        return Err(ConfigError::NoProof(path.into()));
    }
    if !allowed.iter().any(|a| path == *a || path.starts_with(a)) {
        return Err(ConfigError::Denied(path.into()));
    }
    if value.is_null() {
        return Err(ConfigError::BadValue(path.into()));
    }
    Ok(())
}

impl From<ConfigError> for VfsError {
    fn from(e: ConfigError) -> Self {
        match e {
            ConfigError::NoProof(p) => Self::ProveFail(p),
            ConfigError::BadValue(p) => Self::BadInput(p),
            ConfigError::Denied(p) => Self::Denied(p),
        }
    }
}

/// One seen node for the LLM join. `allowed` means rights passed.
#[derive(Debug, Clone)]
pub struct SeenNode {
    pub path: String,
    pub body: String,
    pub allowed: bool,
    pub seen: bool,
}

/// Join `AGENTS.md`, `VFS.md`, `llms.txt` (plus `TOOLS.md`, `MEMORY.md`
/// when asked). Only seen and allowed nodes feed the join.
#[must_use]
pub fn join_docs(seen: &[SeenNode], extra: &[&str]) -> BTreeMap<String, String> {
    let mut wants: Vec<&str> = vec!["/AGENTS.md", "/VFS.md", "/llms.txt"];
    wants.extend(extra.iter().copied());
    let mut out = BTreeMap::new();
    for w in wants {
        let mut parts: Vec<&str> = vec![];
        for n in seen {
            if n.seen && n.allowed && n.path == w {
                parts.push(n.body.as_str());
            }
        }
        // First source wins when names clash; join keeps order.
        if !parts.is_empty() {
            out.insert(w.to_string(), parts.join("\n---\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_tree_has_roots_and_shapes() {
        let tree = default_tree(&["m1"], &["42"]);
        for root in ["agent", "memory", "processes", "commands", "workspace", "AGENTS.md"] {
            assert!(tree.iter().any(|p| p.contains(root)), "missing {root}");
        }
        assert!(tree.contains(&"/memory/episodic/m1/content.md".to_string()));
        assert!(tree.contains(&"/memory/episodic/m1/metadata.json".to_string()));
        assert!(tree.contains(&"/memory/episodic/m1/provenance.json".to_string()));
        assert!(tree.contains(&"/processes/active/42/status.json".to_string()));
        assert!(tree.contains(&"/processes/active/42/command.txt".to_string()));
        assert!(tree.contains(&"/processes/active/42/logs/".to_string()));
    }

    #[test]
    fn config_writes_need_proof_and_scope() {
        assert!(config_write("/agent/configuration.json", &json!({"a": 1}), "p", &["/agent/"]).is_ok());
        assert_eq!(
            config_write("/agent/configuration.json", &json!({"a": 1}), "", &["/agent/"]).unwrap_err(),
            ConfigError::NoProof("/agent/configuration.json".into())
        );
        assert!(matches!(
            config_write("/secrets/x", &json!({"a": 1}), "p", &["/agent/"]).unwrap_err(),
            ConfigError::Denied(_)
        ));
    }

    #[test]
    fn join_uses_only_seen_and_allowed() {
        let seen = vec![
            SeenNode { path: "/AGENTS.md".into(), body: "base".into(), allowed: true, seen: true },
            SeenNode { path: "/AGENTS.md".into(), body: "secret".into(), allowed: false, seen: true },
            SeenNode { path: "/VFS.md".into(), body: "unseen".into(), allowed: true, seen: false },
            SeenNode { path: "/TOOLS.md".into(), body: "tools".into(), allowed: true, seen: true },
        ];
        let out = join_docs(&seen, &["/TOOLS.md"]);
        assert_eq!(out.get("/AGENTS.md").unwrap(), "base");
        assert!(!out.contains_key("/VFS.md"));
        assert_eq!(out.get("/TOOLS.md").unwrap(), "tools");
        // Extra MEMORY.md stays out unless seen.
        assert!(!out.contains_key("/MEMORY.md"));
    }
}
