//! `vfs-metadata` — Phase 6 live `.vfs` views (design §4.10).
//!
//! Central `/.vfs/` plus local `<dir>/.vfs/` show ten live files.
//! Same rights checks as normal files. Secrets stay hidden.
//! Views never list `.vfs` itself, so no self loop forms.

#![forbid(unsafe_code)]

use serde_json::{Value, json};
use vfs_projection::{EffectiveIndex, VfsError};

/// The ten live files in every `.vfs` dir.
pub const META_FILES: &[&str] = &[
    "node.json",
    "entries.json",
    "layers.json",
    "provider.json",
    "template.json",
    "provenance.json",
    "access.json",
    "schema.json",
    "graph.ttl",
    "graph.jsonld",
];

/// True when `path` names a `.vfs` file view.
#[must_use]
pub fn is_meta_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [".vfs", _] => true,
        [.., ".vfs", _] if !parts[..parts.len() - 2].contains(&".vfs") => true,
        _ => false,
    }
}

/// Dir that owns a `.vfs` path. `None` means no view, never a loop.
#[must_use]
pub fn meta_dir_of(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [".vfs", _] => Some("/".to_string()),
        [.., ".vfs", _] if !parts[..parts.len() - 2].contains(&".vfs") => {
            let dir = &parts[..parts.len() - 2];
            Some(if dir.is_empty() { "/".to_string() } else { format!("/{}", dir.join("/")) })
        }
        _ => None,
    }
}

/// File name at the end of a `.vfs` path.
#[must_use]
pub fn meta_file_of(path: &str) -> Option<String> {
    if !is_meta_path(path) {
        return None;
    }
    path.split('/').rfind(|p| !p.is_empty()).map(|s| s.to_string())
}

/// Rights for metadata reads. Hidden paths vanish. Denied paths fail loud.
#[derive(Debug, Clone, Default)]
pub struct Rights {
    pub hidden: Vec<String>,
    pub denied: Vec<String>,
}

/// Check rights for one path. Hidden wins over denied.
pub fn check_rights(rights: &Rights, path: &str) -> Result<(), VfsError> {
    if rights.hidden.iter().any(|h| path == h || path.starts_with(&format!("{h}/"))) {
        return Err(VfsError::NotFound(path.into()));
    }
    if rights.denied.iter().any(|d| path == d || path.starts_with(&format!("{d}/"))) {
        return Err(VfsError::Denied(path.into()));
    }
    Ok(())
}

/// Facts about one dir from the live view.
#[derive(Debug, Clone, Default)]
pub struct DirFacts {
    pub provider: Option<String>,
    pub template: Option<String>,
    pub provenance: String,
    pub access: String,
}

/// Full context for one dir view. Built from the same index the resolver sees.
#[derive(Debug, Clone)]
pub struct MetaCtx {
    pub node_id: String,
    pub node_name: String,
    pub entries: Vec<String>,
    pub layers: Vec<String>,
    pub facts: DirFacts,
    pub schema: String,
    pub ttl: String,
    pub jsonld: String,
}

/// Build a view context for one dir id from the live index.
#[must_use]
pub fn context_for(
    index: &EffectiveIndex,
    dir_id: &str,
    entries: Vec<String>,
    layers: &[String],
    facts: DirFacts,
) -> Option<MetaCtx> {
    let node = index.node(dir_id)?;
    Some(MetaCtx {
        node_id: node.id.0.clone(),
        node_name: node.name.clone(),
        entries,
        layers: layers.to_vec(),
        facts,
        schema: "vfs-1.0".into(),
        ttl: format!("<{}> <vfs:name> \"{}\" .", node.id.0, node.name),
        jsonld: format!(
            "[{{\"@id\":\"{}\",\"vfs:name\":\"{}\"}}]",
            node.id.0, node.name
        ),
    })
}

/// Render one `.vfs` file. Rights run first. Unknown files miss.
pub fn render(ctx: &MetaCtx, rights: &Rights, dir: &str, file: &str) -> Result<Vec<u8>, VfsError> {
    let path = if dir == "/" { format!("/.vfs/{file}") } else { format!("{dir}/.vfs/{file}") };
    check_rights(rights, &path)?;
    if !META_FILES.contains(&file) {
        return Err(VfsError::NotFound(path));
    }
    let body: Value = match file {
        "node.json" => json!({"id": ctx.node_id, "name": ctx.node_name}),
        "entries.json" => json!(ctx.entries),
        "layers.json" => json!(ctx.layers),
        "provider.json" => json!({"provider": ctx.facts.provider}),
        "template.json" => json!({"template": ctx.facts.template}),
        "provenance.json" => json!({"provenance": ctx.facts.provenance}),
        "access.json" => json!({"access": ctx.facts.access}),
        "schema.json" => json!({"schema": ctx.schema}),
        "graph.ttl" => return Ok(ctx.ttl.as_bytes().to_vec()),
        "graph.jsonld" => return Ok(ctx.jsonld.as_bytes().to_vec()),
        _ => return Err(VfsError::NotFound(path)),
    };
    serde_json::to_vec(&body).map_err(|_| VfsError::SourceFault(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vfs_layers::LayerSet;
    use vfs_namespace::{DynamicBinding, Resolver};
    use vfs_projection::EffectiveIndex;

    fn live() -> (EffectiveIndex, Resolver, LayerSet, String) {
        let mut b = vfs_builder::filesystem("demo");
        let root = b.root();
        let procs = b.directory(&root, "processes", true).unwrap();
        b.enumerate(&procs, "proc-src");
        let agents = b.file(&root, "AGENTS.md", "text/markdown", false).unwrap();
        let _ = agents;
        let def = b.compose().unwrap();
        let index = EffectiveIndex::build(&def);
        let mut r = Resolver::new(EffectiveIndex::build(&def));
        r.add_dynamic(
            &procs,
            DynamicBinding {
                source: "proc-src".into(),
                template: "proc-tpl".into(),
                keys: vec!["1".into()],
                files: vec![],
            },
        );
        (index, r, LayerSet::new(), procs.0.clone())
    }

    #[test]
    fn meta_paths_route_to_dirs() {
        assert_eq!(meta_dir_of("/.vfs/node.json"), Some("/".to_string()));
        assert_eq!(meta_dir_of("/processes/.vfs/entries.json"), Some("/processes".to_string()));
        // No self loop: `.vfs` inside `.vfs` has no view.
        assert_eq!(meta_dir_of("/processes/.vfs/.vfs/node.json"), None);
        assert!(!is_meta_path("/processes/status.json"));
        assert_eq!(meta_file_of("/processes/.vfs/graph.ttl"), Some("graph.ttl".to_string()));
    }

    #[test]
    fn dot_vfs_matches_resolver_view() {
        let (index, mut r, layers, procs) = live();
        // Same entries the resolver sees.
        let entries = r.child_names(&procs);
        let ctx = context_for(
            &index,
            &procs,
            entries.clone(),
            &layers.ids(),
            DirFacts { provider: Some("proc-src".into()), ..Default::default() },
        )
        .unwrap();
        let rights = Rights::default();
        let bytes = render(&ctx, &rights, "/processes", "entries.json").unwrap();
        let back: Vec<String> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back, entries);
        // Ten live files serve. Unknown files miss.
        for file in META_FILES {
            render(&ctx, &rights, "/processes", file).unwrap();
        }
        assert!(render(&ctx, &rights, "/processes", "ghost.json").is_err());
    }

    #[test]
    fn rights_hide_and_deny() {
        let (index, _, layers, procs) = live();
        let ctx = context_for(&index, &procs, vec![], &layers.ids(), DirFacts::default()).unwrap();
        let hidden = Rights { hidden: vec!["/processes".into()], denied: vec![] };
        let err = render(&ctx, &hidden, "/processes", "node.json").unwrap_err();
        assert!(matches!(err, VfsError::NotFound(_)));
        let denied = Rights { hidden: vec![], denied: vec!["/processes".into()] };
        let err = render(&ctx, &denied, "/processes", "node.json").unwrap_err();
        assert!(matches!(err, VfsError::Denied(_)));
    }
}
