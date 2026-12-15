//! `vfs-templates` — Phase 6 reusable trees (design §4.8).
//!
//! Templates grow whole trees from typed params.
//! Context freezes per grow. Static nodes land at once.
//! Hybrid leaves land on first access or list.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TemplateError {
    #[error("missing param: {0}")]
    MissingParam(String),
    #[error("bad param: {0}")]
    BadParam(String),
    #[error("unknown template: {0}")]
    UnknownTemplate(String),
    #[error("too deep: {0}")]
    TooDeep(String),
}

/// Param forms from the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamKind {
    Required,
    Optional,
    WithDefault,
    List,
    Map,
    ResourceLink,
}

/// One typed param of a template.
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub default: Option<Value>,
}

/// One file in a template. `body` set means static.
/// `body` empty means hybrid leaf, made on access.
/// `user_data` marks files the user owns.
/// `merge` marks join files like `AGENTS.md`.
#[derive(Debug, Clone)]
pub struct TemplateFile {
    pub path: String,
    pub media_type: String,
    pub body: Option<String>,
    pub user_data: bool,
    pub merge: bool,
}

/// One dir in a template. Dynamic dirs list live leaves.
#[derive(Debug, Clone)]
pub struct TemplateDir {
    pub path: String,
    pub dynamic: bool,
}

/// One nested template use. Grows at `at` with its own params.
#[derive(Debug, Clone)]
pub struct NestedUse {
    pub template: String,
    pub at: String,
    pub params: BTreeMap<String, Value>,
}

/// One reusable subtree. Roots hold top names.
#[derive(Debug, Clone)]
pub struct TemplateDef {
    pub id: String,
    pub version: String,
    pub roots: Vec<String>,
    pub dirs: Vec<TemplateDir>,
    pub files: Vec<TemplateFile>,
    pub nested: Vec<NestedUse>,
    pub params: Vec<Param>,
}

/// Frozen values for one grow. No edits after `new`.
#[derive(Debug, Clone)]
pub struct TemplateContext {
    values: BTreeMap<String, Value>,
}

impl TemplateContext {
    /// Freeze values. Required params must exist. Links must name a resource.
    pub fn new(def: &TemplateDef, values: BTreeMap<String, Value>) -> Result<Self, TemplateError> {
        for p in &def.params {
            match &p.kind {
                ParamKind::Required => {
                    if !values.contains_key(&p.name) {
                        return Err(TemplateError::MissingParam(p.name.clone()));
                    }
                }
                ParamKind::ResourceLink => {
                    if let Some(v) = values.get(&p.name) {
                        if v.as_str().map(|s| s.is_empty()).unwrap_or(true) {
                            return Err(TemplateError::BadParam(p.name.clone()));
                        }
                    } else if p.default.is_none() {
                        return Err(TemplateError::MissingParam(p.name.clone()));
                    }
                }
                ParamKind::List => {
                    if let Some(v) = values.get(&p.name) {
                        if !v.is_array() {
                            return Err(TemplateError::BadParam(p.name.clone()));
                        }
                    }
                }
                ParamKind::Map => {
                    if let Some(v) = values.get(&p.name) {
                        if !v.is_object() {
                            return Err(TemplateError::BadParam(p.name.clone()));
                        }
                    }
                }
                ParamKind::Optional | ParamKind::WithDefault => {}
            }
        }
        Ok(Self { values })
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }
}

/// One grown node. `live` false means made on access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrownNode {
    pub path: String,
    pub is_dir: bool,
    pub live: bool,
    pub bytes: Vec<u8>,
    pub media_type: String,
}

/// One grown tree. Paths stay stable across grows.
#[derive(Debug, Clone, Default)]
pub struct GrownTree {
    pub nodes: Vec<GrownNode>,
}

impl GrownTree {
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.nodes.iter().map(|n| n.path.clone()).collect();
        out.sort();
        out
    }
}

const MAX_DEPTH: usize = 8;

/// Grow a template with frozen values. Nested templates grow under `at`.
pub fn grow(
    def: &TemplateDef,
    ctx: &TemplateContext,
    registry: &BTreeMap<String, TemplateDef>,
) -> Result<GrownTree, TemplateError> {
    grow_at(def, ctx, registry, "", 0)
}

fn grow_at(
    def: &TemplateDef,
    ctx: &TemplateContext,
    registry: &BTreeMap<String, TemplateDef>,
    prefix: &str,
    depth: usize,
) -> Result<GrownTree, TemplateError> {
    if depth > MAX_DEPTH {
        return Err(TemplateError::TooDeep(def.id.clone()));
    }
    let join = |p: &str| {
        if prefix.is_empty() {
            p.to_string()
        } else {
            format!("{prefix}/{p}")
        }
    };
    let mut tree = GrownTree::default();
    for d in &def.dirs {
        tree.nodes.push(GrownNode {
            path: join(&d.path),
            is_dir: true,
            live: !d.dynamic,
            bytes: vec![],
            media_type: "inode/directory".into(),
        });
    }
    for f in &def.files {
        let (live, bytes) = match &f.body {
            Some(body) => (true, fill(body, ctx)),
            None => (false, vec![]),
        };
        tree.nodes.push(GrownNode {
            path: join(&f.path),
            is_dir: false,
            live,
            bytes,
            media_type: f.media_type.clone(),
        });
    }
    for use_ in &def.nested {
        let sub = registry.get(&use_.template).ok_or_else(|| TemplateError::UnknownTemplate(use_.template.clone()))?;
        // Nested grow gets its own frozen values.
        let sub_ctx = TemplateContext::new(sub, use_.params.clone())?;
        let sub_tree = grow_at(sub, &sub_ctx, registry, &join(&use_.at), depth + 1)?;
        tree.nodes.extend(sub_tree.nodes);
    }
    tree.nodes.sort_by(|a, b| a.path.cmp(&b.path));
    tree.nodes.dedup_by(|a, b| a.path == b.path);
    Ok(tree)
}

/// Fill `{{name}}` marks from frozen values. Unknown marks stay as-is.
fn fill(body: &str, ctx: &TemplateContext) -> Vec<u8> {
    let mut out = body.to_string();
    for (name, value) in &ctx.values {
        let mark = format!("{{{{{name}}}}}");
        let text = match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        out = out.replace(&mark, &text);
    }
    out.into_bytes()
}

/// Fix rules from the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixRule {
    KeepData,
    FixShapeOnly,
    ReplaceMade,
    Merge,
    NeedManualFix,
}

/// One planned fix for one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixAct {
    pub path: String,
    pub rule: FixRule,
}

/// Plan a fix between an old tree and a new template.
/// User data never drops in silence. Made content gets replaced.
#[must_use]
pub fn reconcile(old: &GrownTree, new_def: &TemplateDef) -> Vec<FixAct> {
    let old_paths: Vec<String> = old.paths();
    let mut acts = vec![];
    for f in &new_def.files {
        if old_paths.contains(&f.path) {
            if f.merge {
                acts.push(FixAct { path: f.path.clone(), rule: FixRule::Merge });
            } else if f.user_data {
                acts.push(FixAct { path: f.path.clone(), rule: FixRule::KeepData });
            } else {
                acts.push(FixAct { path: f.path.clone(), rule: FixRule::FixShapeOnly });
            }
        } else {
            acts.push(FixAct { path: f.path.clone(), rule: FixRule::ReplaceMade });
        }
    }
    for d in &new_def.dirs {
        if !old_paths.contains(&d.path) {
            acts.push(FixAct { path: d.path.clone(), rule: FixRule::ReplaceMade });
        }
    }
    // Old paths missing from the new shape need a choice.
    let new_paths: Vec<String> = new_def.files.iter().map(|f| f.path.clone()).chain(new_def.dirs.iter().map(|d| d.path.clone())).collect();
    for p in &old_paths {
        if !new_paths.contains(p) {
            acts.push(FixAct { path: p.clone(), rule: FixRule::NeedManualFix });
        }
    }
    acts.sort_by(|a, b| a.path.cmp(&b.path));
    acts
}

/// The standard agent env template from the design.
#[must_use]
pub fn agent_env_template() -> TemplateDef {
    TemplateDef {
        id: "agent-env".into(),
        version: "1.0.0".into(),
        roots: vec![
            "agent".into(),
            "memory".into(),
            "processes".into(),
            "commands".into(),
            "workspace".into(),
            "AGENTS.md".into(),
        ],
        dirs: vec![
            TemplateDir { path: "agent".into(), dynamic: false },
            TemplateDir { path: "memory".into(), dynamic: false },
            TemplateDir { path: "processes".into(), dynamic: true },
            TemplateDir { path: "commands".into(), dynamic: false },
            TemplateDir { path: "workspace".into(), dynamic: false },
        ],
        files: vec![
            TemplateFile {
                path: "agent/identity.json".into(),
                media_type: "application/json".into(),
                body: Some(r#"{"agent":"{{agent}}"}"#.into()),
                user_data: false,
                merge: false,
            },
            TemplateFile {
                path: "AGENTS.md".into(),
                media_type: "text/markdown".into(),
                body: None,
                user_data: false,
                merge: true,
            },
        ],
        nested: vec![],
        params: vec![Param { name: "agent".into(), kind: ParamKind::Required, default: None }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_for(def: &TemplateDef) -> TemplateContext {
        TemplateContext::new(def, BTreeMap::from([("agent".to_string(), Value::String("a1".into()))])).unwrap()
    }

    #[test]
    fn agent_env_grows_six_roots() {
        let def = agent_env_template();
        let tree = grow(&def, &ctx_for(&def), &BTreeMap::new()).unwrap();
        let paths = tree.paths();
        for root in ["agent", "memory", "processes", "commands", "workspace", "AGENTS.md"] {
            assert!(paths.iter().any(|p| p == root || p.starts_with(&format!("{root}/"))), "missing {root}");
        }
        // Hybrid leaf lands on access, not at grow.
        let doc = tree.nodes.iter().find(|n| n.path == "AGENTS.md").unwrap();
        assert!(!doc.live);
        // Static file fills its marks.
        let id = tree.nodes.iter().find(|n| n.path == "agent/identity.json").unwrap();
        assert!(String::from_utf8(id.bytes.clone()).unwrap().contains("a1"));
    }

    #[test]
    fn missing_required_param_fails() {
        let def = agent_env_template();
        let err = TemplateContext::new(&def, BTreeMap::new()).unwrap_err();
        assert_eq!(err, TemplateError::MissingParam("agent".into()));
    }

    #[test]
    fn nested_templates_grow_typed() {
        let inner = TemplateDef {
            id: "inner".into(),
            version: "1.0.0".into(),
            roots: vec!["logs".into()],
            dirs: vec![TemplateDir { path: "logs".into(), dynamic: false }],
            files: vec![],
            nested: vec![],
            params: vec![],
        };
        let outer = TemplateDef {
            id: "outer".into(),
            version: "1.0.0".into(),
            roots: vec!["processes".into()],
            dirs: vec![TemplateDir { path: "processes".into(), dynamic: true }],
            files: vec![],
            nested: vec![NestedUse { template: "inner".into(), at: "processes/active".into(), params: BTreeMap::new() }],
            params: vec![],
        };
        let reg = BTreeMap::from([("inner".to_string(), inner)]);
        let tree = grow(&outer, &TemplateContext::new(&outer, BTreeMap::new()).unwrap(), &reg).unwrap();
        assert!(tree.paths().contains(&"processes/active/logs".to_string()));
    }

    #[test]
    fn reconcile_keeps_user_data() {
        let def = agent_env_template();
        let tree = grow(&def, &ctx_for(&def), &BTreeMap::new()).unwrap();
        let acts = reconcile(&tree, &def);
        // User-owned and merge files keep their own rules.
        assert!(acts.iter().any(|a| a.rule == FixRule::Merge));
        // Dropped paths need a manual choice, never a silent drop.
        let mut changed = def.clone();
        changed.files.clear();
        changed.dirs.clear();
        let acts2 = reconcile(&tree, &changed);
        assert!(acts2.iter().all(|a| a.rule == FixRule::NeedManualFix));
    }
}
