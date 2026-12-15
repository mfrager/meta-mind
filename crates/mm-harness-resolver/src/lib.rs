//! `mm-harness-resolver` — Phase 2 overlays and order (plan §Phase 2).
//!
//! Merges default, persistent, and session configs.
//! Session wins over persistent over default.
//! Orders plugin start by provides/requires.
//! Diffs wish state versus live state.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use mm_harness_config::{FileConfig, PluginEntry};
use mm_harness_graph::{EdgeKind, HarnessGraph, NodeKind};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResolverError {
    #[error("missing provider for: {0}")]
    MissingProvider(String),
    #[error("dep cycle: {0}")]
    Cycle(String),
    #[error("unknown plugin: {0}")]
    UnknownPlugin(String),
}

/// Merge `over` onto `base`. `over` wins on flags and config values.
#[must_use]
pub fn overlay(mut base: FileConfig, over: &FileConfig) -> FileConfig {
    let mut map: BTreeMap<String, PluginEntry> = base
        .plugins
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();
    for p in &over.plugins {
        map.insert(p.id.clone(), p.clone());
    }
    base = FileConfig {
        harness: over.harness.clone(),
        plugins: map.into_values().collect(),
    };
    base.normalize();
    base
}

/// Merge three layers. Session wins over persistent over default.
#[must_use]
pub fn overlay_all(default: &FileConfig, persistent: &FileConfig, session: &FileConfig) -> FileConfig {
    let both = overlay(default.clone(), persistent);
    overlay(both, session)
}

/// Start order from provides/requires. Providers start first.
pub fn resolve_start_order(graph: &HarnessGraph) -> Result<Vec<String>, ResolverError> {
    let plugins: Vec<String> = graph
        .nodes_of_kind(NodeKind::Plugin)
        .into_iter()
        .map(|n| n.label.clone())
        .collect();

    // Resource -> provider plugins.
    let mut providers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in graph.edges_of_kind(EdgeKind::Provides) {
        let (Some(from), Some(to)) = (graph.get(&e.from), graph.get(&e.to)) else { continue };
        if from.kind != NodeKind::Plugin || to.kind != NodeKind::Resource {
            continue;
        }
        providers.entry(to.label.clone()).or_default().push(from.label.clone());
    }
    for list in providers.values_mut() {
        list.sort();
        list.dedup();
    }

    // Plugin -> deps (provider plugin names).
    let mut deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in &plugins {
        deps.entry(p.clone()).or_default();
    }
    for e in graph.edges_of_kind(EdgeKind::Requires) {
        let (Some(from), Some(to)) = (graph.get(&e.from), graph.get(&e.to)) else { continue };
        if from.kind != NodeKind::Plugin || to.kind != NodeKind::Resource {
            continue;
        }
        let Some(list) = providers.get(&to.label) else {
            return Err(ResolverError::MissingProvider(to.label.clone()));
        };
        for prov in list {
            if prov != &from.label {
                deps.get_mut(&from.label).expect("plugin made").insert(prov.clone());
            }
        }
    }

    // Kahn sort, names sorted for stable output.
    let mut order: Vec<String> = vec![];
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut rest: BTreeSet<String> = plugins.into_iter().collect();
    while !rest.is_empty() {
        let ready: Vec<String> = rest
            .iter()
            .filter(|p| deps[*p].iter().all(|d| done.contains(d)))
            .cloned()
            .collect();
        if ready.is_empty() {
            let mut cycle: Vec<String> = rest.into_iter().collect();
            cycle.sort();
            return Err(ResolverError::Cycle(cycle.join(", ")));
        }
        for p in ready {
            rest.remove(&p);
            done.insert(p.clone());
            order.push(p);
        }
    }
    Ok(order)
}

/// Wish-vs-live diff. Lists adds, drops, and changed entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub adds: Vec<String>,
    pub drops: Vec<String>,
    pub changed: Vec<String>,
}

impl Diff {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.adds.is_empty() && self.drops.is_empty() && self.changed.is_empty()
    }
}

/// Compare wish config versus live graph. Enabled flag counts.
#[must_use]
pub fn diff_desired_active(desired: &FileConfig, active: &HarnessGraph) -> Diff {
    let mut want: BTreeMap<String, &PluginEntry> = BTreeMap::new();
    for p in &desired.plugins {
        if p.enabled {
            want.insert(p.id.clone(), p);
        }
    }
    let mut live: BTreeSet<String> = BTreeSet::new();
    for n in active.nodes_of_kind(NodeKind::Plugin) {
        live.insert(n.label.clone());
    }

    let mut adds = vec![];
    let mut drops = vec![];
    for id in want.keys() {
        if !live.contains(id) {
            adds.push((*id).clone());
        }
    }
    for id in &live {
        if !want.contains_key(id) {
            drops.push(id.clone());
        }
    }
    // Changed: same id live but entry differs from live shape is out of scope
    // in Phase 2 (no config in graph). Keep empty, hold slot for Phase 3.
    adds.sort();
    drops.sort();
    Diff { adds, drops, changed: vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_harness_config::{parse_json, to_graph};

    fn cfg_json() -> &'static str {
        r#"{"harness":"demo","plugins":[
          {"id":"core","section":"loop","version":"1.0.0","requires":[],"provides":["prompt.assemble"],"uses":[],"subscribes":[],"permissions":[],"enabled":true,"config":{}},
          {"id":"heelo","section":"primitive","version":"1.0.0","requires":["prompt.assemble"],"provides":["tools.execute"],"uses":[],"subscribes":[],"permissions":[],"enabled":true,"config":{}}
        ]}"#
    }

    #[test]
    fn layer_order_is_session_over_persistent_over_default() {
        let base = parse_json(r#"{"harness":"d","plugins":[{"id":"core","section":"loop","version":"1.0.0","enabled":true,"config":{"a":1}}]}"#).unwrap();
        let persist = parse_json(r#"{"harness":"d","plugins":[{"id":"core","section":"loop","version":"1.0.0","enabled":true,"config":{"a":2}}]}"#).unwrap();
        let session = parse_json(r#"{"harness":"d","plugins":[{"id":"heelo","section":"primitive","version":"1.0.0","enabled":true,"config":{}}]}"#).unwrap();
        let merged = overlay_all(&base, &persist, &session);
        assert_eq!(merged.plugins.len(), 2);
        // Session adds heelo; persistent value wins over default for core.
        let core = merged.plugins.iter().find(|p| p.id == "core").unwrap();
        assert_eq!(core.config.get("a").unwrap(), &serde_json::json!(2));
    }

    #[test]
    fn providers_start_first() {
        let cfg = parse_json(cfg_json()).unwrap();
        let g = to_graph(&cfg).unwrap();
        let order = resolve_start_order(&g).unwrap();
        assert_eq!(order, vec!["core".to_string(), "heelo".to_string()]);
    }

    #[test]
    fn diff_lists_adds_and_drops() {
        let desired = parse_json(cfg_json()).unwrap();
        let mut active = to_graph(&parse_json(r#"{"harness":"demo","plugins":[{"id":"core","section":"loop","version":"1.0.0","provides":["prompt.assemble"],"enabled":true}]}"#).unwrap()).unwrap();
        let d = diff_desired_active(&desired, &active);
        assert_eq!(d.adds, vec!["heelo".to_string()]);
        assert!(d.drops.is_empty());
        // Drop case: live has extra plugin.
        active = to_graph(&parse_json(r#"{"harness":"demo","plugins":[{"id":"core","section":"loop","provides":["prompt.assemble"],"enabled":true},{"id":"old","section":"loop","provides":[],"enabled":true}]}"#).unwrap()).unwrap();
        let d2 = diff_desired_active(&desired, &active);
        assert_eq!(d2.adds, vec!["heelo".to_string()]);
        assert_eq!(d2.drops, vec!["old".to_string()]);
    }

    #[test]
    fn missing_provider_fails() {
        let cfg = parse_json(r#"{"harness":"d","plugins":[{"id":"solo","section":"loop","requires":["memory.recall"],"provides":[],"enabled":true}]}"#).unwrap();
        let g = to_graph(&cfg).unwrap();
        assert_eq!(
            resolve_start_order(&g).unwrap_err(),
            ResolverError::MissingProvider("memory.recall".into())
        );
    }
}
