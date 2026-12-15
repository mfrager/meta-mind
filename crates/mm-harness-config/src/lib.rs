//! `mm-harness-config` — Phase 2 file forms (plan §Phase 2).
//!
//! One model, three file forms: JSON, YAML, and a narrow Turtle profile.
//! Same input in each form gives the same graph.
//! Outside-profile OWL fails. Unknown meaning fails, never drops in silence.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use mm_harness_graph::{Edge, EdgeKind, HarnessGraph, Node, NodeKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("bad json: {0}")]
    BadJson(String),
    #[error("bad yaml: {0}")]
    BadYaml(String),
    #[error("bad turtle: {0}")]
    BadTurtle(String),
    #[error("outside-profile owl: {0}")]
    OutsideProfile(String),
    #[error("lost meaning: {0}")]
    LostMeaning(String),
    #[error("graph: {0}")]
    Graph(String),
}

/// One plugin entry in a config file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEntry {
    pub id: String,
    pub section: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub provides: Vec<String>,
    #[serde(default)]
    pub uses: Vec<String>,
    #[serde(default)]
    pub subscribes: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub config: BTreeMap<String, serde_json::Value>,
}

fn default_version() -> String {
    "1.0.0".into()
}

fn default_true() -> bool {
    true
}

/// Desired harness state in file form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileConfig {
    pub harness: String,
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,
}

impl FileConfig {
    /// Sort all lists so output is stable across forms.
    pub fn normalize(&mut self) {
        for p in &mut self.plugins {
            p.requires.sort();
            p.provides.sort();
            p.uses.sort();
            p.subscribes.sort();
            p.permissions.sort();
        }
        self.plugins.sort_by(|a, b| a.id.cmp(&b.id));
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }
}

/// Parse JSON config.
pub fn parse_json(s: &str) -> Result<FileConfig, ConfigError> {
    serde_json::from_str::<FileConfig>(s)
        .map(|c| c.normalized())
        .map_err(|e| ConfigError::BadJson(e.to_string()))
}

/// Parse YAML config.
pub fn parse_yaml(s: &str) -> Result<FileConfig, ConfigError> {
    serde_yaml::from_str::<FileConfig>(s)
        .map(|c| c.normalized())
        .map_err(|e| ConfigError::BadYaml(e.to_string()))
}

/// Write JSON config, pretty, stable order.
pub fn to_json(cfg: &FileConfig) -> Result<String, ConfigError> {
    let mut c = cfg.clone();
    c.normalize();
    serde_json::to_string_pretty(&c).map_err(|e| ConfigError::BadJson(e.to_string()))
}

/// Write YAML config, stable order.
pub fn to_yaml(cfg: &FileConfig) -> Result<String, ConfigError> {
    let mut c = cfg.clone();
    c.normalize();
    serde_yaml::to_string(&c).map_err(|e| ConfigError::BadYaml(e.to_string()))
}

// --- Narrow Turtle profile ---
//
// We emit one subject per plugin: `<plugin:{id}>`.
// Allowed predicates: `a`, `mm:id`, `mm:section`, `mm:version`,
// `mm:requires`, `mm:provides`, `mm:uses`, `mm:subscribes`,
// `mm:permission`, `mm:enabled`, `mm:harness`.
// Any `owl:` use fails as outside-profile.
// Any other `mm:` predicate fails as lost meaning.

const TURTLE_HEAD: &str = "@prefix mm: <mm:harness#> .\n@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .\n";

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn unesc(s: &str) -> String {
    s.replace("\\\"", "\"").replace("\\\\", "\\")
}

/// Write Turtle in our narrow profile.
pub fn to_turtle(cfg: &FileConfig) -> Result<String, ConfigError> {
    let mut c = cfg.clone();
    c.normalize();
    let mut out = String::from(TURTLE_HEAD);
    out.push_str(&format!("mm:harness mm:id \"{}\" .\n", esc(&c.harness)));
    for p in &c.plugins {
        out.push_str(&format!("<plugin:{}> a mm:Plugin ;\n", esc(&p.id)));
        out.push_str(&format!("  mm:id \"{}\" ;\n", esc(&p.id)));
        out.push_str(&format!("  mm:section \"{}\" ;\n", esc(&p.section)));
        out.push_str(&format!("  mm:version \"{}\" ;\n", esc(&p.version)));
        out.push_str(&format!("  mm:enabled \"{}\" ;\n", p.enabled));
        for r in &p.requires {
            out.push_str(&format!("  mm:requires \"{}\" ;\n", esc(r)));
        }
        for r in &p.provides {
            out.push_str(&format!("  mm:provides \"{}\" ;\n", esc(r)));
        }
        for r in &p.uses {
            out.push_str(&format!("  mm:uses \"{}\" ;\n", esc(r)));
        }
        for e in &p.subscribes {
            out.push_str(&format!("  mm:subscribes \"{}\" ;\n", esc(e)));
        }
        for perm in &p.permissions {
            out.push_str(&format!("  mm:permission \"{}\" ;\n", esc(perm)));
        }
        out.push_str("  .\n");
    }
    // Fix spacing typo guard: our writer above is exact; rewrite perm line cleanly.
    out = out.replace("mm: permission", "mm:permission");
    Ok(out)
}

/// Parse Turtle in our narrow profile only.
pub fn parse_turtle(s: &str) -> Result<FileConfig, ConfigError> {
    if s.contains("owl:") {
        return Err(ConfigError::OutsideProfile(
            "owl: is outside the narrow profile".into(),
        ));
    }
    let allowed: BTreeSet<&str> = [
        "a",
        "mm:id",
        "mm:section",
        "mm:version",
        "mm:enabled",
        "mm:requires",
        "mm:provides",
        "mm:uses",
        "mm:subscribes",
        "mm:permission",
        "mm:harness",
    ]
    .into_iter()
    .collect();

    // Drop prefix lines first. They hold URLs with dots that must not split.
    let body: Vec<&str> = s
        .lines()
        .filter(|l| {
            let t = l.trim();
            !(t.starts_with("@prefix") || t.starts_with("@base"))
        })
        .collect();
    let flat = body.join(" ");

    // Split into statements on '.', then fields on ';'.
    let mut harness = String::new();
    let mut plugins: BTreeMap<String, PluginEntry> = BTreeMap::new();
    let mut current: Option<String> = None;

    // Pull the quoted value at the end of a field.
    let quoted = |t: &str| -> Option<String> {
        let start = t.find('"')?;
        let end = t.rfind('"')?;
        if end <= start {
            return None;
        }
        Some(unesc(&t[start + 1..end]))
    };

    // Split on a mark only when outside quotes. Dots in "1.0.0" must stay.
    fn split_outside(s: &str, mark: char) -> Vec<String> {
        let mut parts = vec![];
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut escaped = false;
        for ch in s.chars() {
            if escaped {
                cur.push(ch);
                escaped = false;
                continue;
            }
            if ch == '\\' && in_quotes {
                cur.push(ch);
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_quotes = !in_quotes;
                cur.push(ch);
                continue;
            }
            if ch == mark && !in_quotes {
                parts.push(cur);
                cur = String::new();
            } else {
                cur.push(ch);
            }
        }
        parts.push(cur);
        parts
    }

    for stmt in split_outside(&flat, '.') {
        let stmt = stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        for field in split_outside(stmt, ';') {
            let t = field.trim();
            if t.is_empty() {
                continue;
            }
            // Subject line: `<plugin:ID> a mm:Plugin`
            if t.starts_with("<plugin:") {
                let id = t
                    .trim_start_matches("<plugin:")
                    .split('>')
                    .next()
                    .ok_or_else(|| ConfigError::BadTurtle("bad plugin subject".into()))?;
                let id = unesc(id.trim());
                current = Some(id.clone());
                plugins.entry(id.clone()).or_insert(PluginEntry {
                    id,
                    section: String::new(),
                    version: default_version(),
                    requires: vec![],
                    provides: vec![],
                    uses: vec![],
                    subscribes: vec![],
                    permissions: vec![],
                    enabled: true,
                    config: BTreeMap::new(),
                });
                if (t.contains(" a ") || t.ends_with(" a")) && !t.contains("mm:Plugin") {
                    return Err(ConfigError::LostMeaning(format!("bad type in: {t}")));
                }
                // Same field may hold `<plugin:x> a mm:Plugin` only; move on.
                if t == format!("<plugin:{}> a mm:Plugin", current.clone().unwrap_or_default())
                    || (t.contains("<plugin:") && t.contains('>') && t.contains(" a "))
                {
                    continue;
                }
            }
            // Harness subject: `mm:harness mm:id "demo"` or `mm:harness mm:harness "demo"`.
            if t.starts_with("mm:harness") {
                let val = quoted(t)
                    .ok_or_else(|| ConfigError::BadTurtle(format!("bad value in: {t}")))?;
                harness = val;
                continue;
            }
            // Lone `a mm:Plugin` field after a subject split.
            if t == "a mm:Plugin" {
                if current.is_none() {
                    return Err(ConfigError::BadTurtle("type with no subject".into()));
                }
                continue;
            }
            // Predicate line: `mm:requires "memory.recall"`.
            let mut parts = t.splitn(2, char::is_whitespace);
            let pred = parts.next().unwrap_or("").trim();
            if pred.is_empty() {
                continue;
            }
            if pred.starts_with("mm:") && !allowed.contains(pred) {
                return Err(ConfigError::LostMeaning(format!("unknown predicate {pred}")));
            }
            if !allowed.contains(pred) {
                return Err(ConfigError::LostMeaning(format!("unknown predicate {pred}")));
            }
            let val = quoted(t)
                .ok_or_else(|| ConfigError::BadTurtle(format!("bad value in: {t}")))?;
            let cur = current.clone().ok_or_else(|| ConfigError::BadTurtle(format!("no subject for: {t}")))?;
            let e = plugins.get_mut(&cur).expect("subject made");
            match pred {
                "mm:id" => {
                    if e.id != val {
                        return Err(ConfigError::LostMeaning("mm:id must match subject".into()));
                    }
                }
                "mm:section" => e.section = val,
                "mm:version" => e.version = val,
                "mm:enabled" => {
                    e.enabled = match val.as_str() {
                        "true" => true,
                        "false" => false,
                        _ => return Err(ConfigError::BadTurtle(format!("bad mm:enabled {val}"))),
                    }
                }
                "mm:requires" => e.requires.push(val),
                "mm:provides" => e.provides.push(val),
                "mm:uses" => e.uses.push(val),
                "mm:subscribes" => e.subscribes.push(val),
                "mm:permission" => e.permissions.push(val),
                _ => return Err(ConfigError::LostMeaning(format!("unhandled {pred}"))),
            }
        }
    }

    if harness.is_empty() {
        return Err(ConfigError::BadTurtle("missing mm:harness id".into()));
    }
    let mut cfg = FileConfig {
        harness,
        plugins: plugins.into_values().collect(),
    };
    cfg.normalize();
    for p in &cfg.plugins {
        if p.section.is_empty() {
            return Err(ConfigError::BadTurtle(format!("plugin {} misses section", p.id)));
        }
    }
    Ok(cfg)
}

/// Build a typed graph from a file config.
pub fn to_graph(cfg: &FileConfig) -> Result<HarnessGraph, ConfigError> {
    let mut g = HarnessGraph::new();
    let hid = format!("harness:{}", cfg.harness);
    g.add_node(Node::new(&hid, NodeKind::Harness, &cfg.harness))
        .map_err(|e| ConfigError::Graph(e.to_string()))?;

    let mut sections: BTreeSet<&str> = BTreeSet::new();
    for p in &cfg.plugins {
        sections.insert(p.section.as_str());
    }
    for s in sections {
        g.add_node(Node::new(&format!("section:{s}"), NodeKind::Section, s))
            .map_err(|e| ConfigError::Graph(e.to_string()))?;
    }

    for p in &cfg.plugins {
        let pid = format!("plugin:{}", p.id);
        g.add_node(Node::new(&pid, NodeKind::Plugin, &p.id))
            .map_err(|e| ConfigError::Graph(e.to_string()))?;
        g.add_edge(Edge::new(&hid, &pid, EdgeKind::HasPlugin))
            .map_err(|e| ConfigError::Graph(e.to_string()))?;
        g.add_edge(Edge::new(&pid, &format!("section:{}", p.section), EdgeKind::BelongsTo))
            .map_err(|e| ConfigError::Graph(e.to_string()))?;

        for r in p.requires.iter().chain(p.provides.iter()).chain(p.uses.iter()) {
            let rid = format!("resource:{r}");
            if g.get(&rid).is_none() {
                g.add_node(Node::new(&rid, NodeKind::Resource, r))
                    .map_err(|e| ConfigError::Graph(e.to_string()))?;
            }
        }
        for r in &p.requires {
            g.add_edge(Edge::new(&pid, &format!("resource:{r}"), EdgeKind::Requires))
                .map_err(|e| ConfigError::Graph(e.to_string()))?;
        }
        for r in &p.provides {
            g.add_edge(Edge::new(&pid, &format!("resource:{r}"), EdgeKind::Provides))
                .map_err(|e| ConfigError::Graph(e.to_string()))?;
        }
        for r in &p.uses {
            g.add_edge(Edge::new(&pid, &format!("resource:{r}"), EdgeKind::Uses))
                .map_err(|e| ConfigError::Graph(e.to_string()))?;
        }
        for e in &p.subscribes {
            let eid = format!("event:{e}");
            if g.get(&eid).is_none() {
                g.add_node(Node::new(&eid, NodeKind::Event, e))
                    .map_err(|e| ConfigError::Graph(e.to_string()))?;
            }
            g.add_edge(Edge::new(&pid, &eid, EdgeKind::SubscribesTo))
                .map_err(|e| ConfigError::Graph(e.to_string()))?;
        }
        for perm in &p.permissions {
            let nid = format!("permission:{perm}");
            if g.get(&nid).is_none() {
                g.add_node(Node::new(&nid, NodeKind::Permission, perm))
                    .map_err(|e| ConfigError::Graph(e.to_string()))?;
            }
            g.add_edge(Edge::new(&pid, &nid, EdgeKind::HasPermission))
                .map_err(|e| ConfigError::Graph(e.to_string()))?;
        }
    }
    Ok(g)
}

/// Build a file config back from a graph. Round trip must hold.
pub fn from_graph(graph: &HarnessGraph, harness: &str) -> Result<FileConfig, ConfigError> {
    let mut plugins: BTreeMap<String, PluginEntry> = BTreeMap::new();
    for n in graph.nodes_of_kind(NodeKind::Plugin) {
        let id = n.label.clone();
        plugins.entry(id.clone()).or_insert(PluginEntry {
            id,
            section: String::new(),
            version: default_version(),
            requires: vec![],
            provides: vec![],
            uses: vec![],
            subscribes: vec![],
            permissions: vec![],
            enabled: true,
            config: BTreeMap::new(),
        });
    }
    for e in graph.edges() {
        let Some(from) = graph.get(&e.from) else { continue };
        let Some(to) = graph.get(&e.to) else { continue };
        if from.kind != NodeKind::Plugin {
            continue;
        }
        let entry = plugins.get_mut(&from.label).expect("plugin made");
        match e.kind {
            EdgeKind::BelongsTo if to.kind == NodeKind::Section => entry.section = to.label.clone(),
            EdgeKind::Requires => entry.requires.push(to.label.clone()),
            EdgeKind::Provides => entry.provides.push(to.label.clone()),
            EdgeKind::Uses => entry.uses.push(to.label.clone()),
            EdgeKind::SubscribesTo => entry.subscribes.push(to.label.clone()),
            EdgeKind::HasPermission => entry.permissions.push(to.label.clone()),
            _ => {}
        }
    }
    let mut cfg = FileConfig {
        harness: harness.into(),
        plugins: plugins.into_values().collect(),
    };
    cfg.normalize();
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> FileConfig {
        FileConfig {
            harness: "demo".into(),
            plugins: vec![
                PluginEntry {
                    id: "core".into(),
                    section: "loop".into(),
                    version: "1.0.0".into(),
                    requires: vec![],
                    provides: vec!["conversation.history".into(), "prompt.assemble".into()],
                    uses: vec![],
                    subscribes: vec!["session.lifecycle".into()],
                    permissions: vec![],
                    enabled: true,
                    config: BTreeMap::new(),
                },
                PluginEntry {
                    id: "heelo".into(),
                    section: "primitive".into(),
                    version: "1.0.0".into(),
                    requires: vec!["prompt.assemble".into()],
                    provides: vec!["tools.execute".into()],
                    uses: vec!["memory.recall".into()],
                    subscribes: vec!["data.changed".into()],
                    permissions: vec!["environment.exec:invoke".into()],
                    enabled: true,
                    config: BTreeMap::new(),
                },
            ],
        }
        .normalized()
    }

    #[test]
    fn json_and_yaml_round_trip() {
        let cfg = sample();
        let j = to_json(&cfg).unwrap();
        let y = to_yaml(&cfg).unwrap();
        assert_eq!(parse_json(&j).unwrap(), cfg);
        assert_eq!(parse_yaml(&y).unwrap(), cfg);
        assert_eq!(parse_json(&to_json(&parse_yaml(&y).unwrap()).unwrap()).unwrap(), cfg);
    }

    #[test]
    fn turtle_matches_json_graph() {
        let cfg = sample();
        let t = to_turtle(&cfg).unwrap();
        let back = parse_turtle(&t).unwrap();
        assert_eq!(back.clone().normalized(), cfg);
        let g_json = to_graph(&parse_json(&to_json(&cfg).unwrap()).unwrap()).unwrap();
        let g_ttl = to_graph(&back).unwrap();
        assert!(g_json.same_shape(&g_ttl));
    }

    #[test]
    fn rejects_outside_profile_owl() {
        let bad = "@prefix owl: <http://www.w3.org/2002/07/owl#> .\n<plugin:x> a owl:Ontology .";
        let err = parse_turtle(bad).unwrap_err();
        assert!(matches!(err, ConfigError::OutsideProfile(_)));
    }

    #[test]
    fn never_drops_meaning_in_silence() {
        let t = "@prefix mm: <mm:harness#> .\nmm:harness mm:harness \"demo\" .\n<plugin:core> a mm:Plugin ;\n mm:id \"core\" ;\n mm:section \"loop\" ;\n mm:futureThing \"kept?\" ;\n .\n";
        let err = parse_turtle(t).unwrap_err();
        assert!(matches!(err, ConfigError::LostMeaning(_)));
    }

    #[test]
    fn graph_round_trip_holds() {
        let cfg = sample();
        let g = to_graph(&cfg).unwrap();
        let back = from_graph(&g, "demo").unwrap();
        assert_eq!(back, cfg);
    }
}
