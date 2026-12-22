//! In-memory hierarchical data tree with working-copy validation.

use std::collections::BTreeMap;

use crate::runtime::DataNodeKind;

/// Fixed discovery descriptions for the pre-created roots in Section 4.1.
pub const ROOT_DESCRIPTIONS: &[(&str, &str)] = &[
    ("user", "User identity and personal profile."),
    ("assistant", "Assistant identity and profile."),
    ("conversation", "Current conversation context, topic, and activity."),
    ("personality", "Assistant personality and behavioral style."),
    ("behavior", "Behavioral policies and interaction rules."),
    ("relationship", "User relationship and collaboration context."),
    ("goals", "Active and long-term goals."),
    ("knowledge", "Persistent knowledge and learned facts."),
    ("projects", "Project details, decisions, and requirements."),
    ("scripts", "Saved shell scripts."),
    ("requests", "Saved request definitions."),
];

/// One node in the semantic data tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub kind: DataNodeKind,
    pub value: Option<String>,
    pub datatype: String,
    pub description: Option<String>,
    pub order: Option<i64>,
    pub revision: u64,
    pub protected: bool,
}

impl TreeNode {
    #[must_use]
    pub fn root() -> Self {
        Self {
            kind: DataNodeKind::Directory,
            value: None,
            datatype: String::new(),
            description: None,
            order: None,
            revision: 0,
            protected: true,
        }
    }

    #[must_use]
    pub fn directory(revision: u64, description: Option<String>) -> Self {
        Self {
            kind: DataNodeKind::Directory,
            value: None,
            datatype: String::new(),
            description,
            order: None,
            revision,
            protected: false,
        }
    }

    #[must_use]
    pub fn value(value: impl Into<String>, revision: u64) -> Self {
        Self {
            kind: DataNodeKind::Value,
            value: Some(value.into()),
            datatype: "xsd:string".into(),
            description: None,
            order: None,
            revision,
            protected: false,
        }
    }

    #[must_use]
    pub fn is_directory(&self) -> bool {
        self.kind == DataNodeKind::Directory
    }

    #[must_use]
    pub fn is_value(&self) -> bool {
        self.kind == DataNodeKind::Value
    }
}

/// Complete semantic data tree. The empty path `""` is the internal root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataTree {
    nodes: BTreeMap<String, TreeNode>,
}

impl Default for DataTree {
    fn default() -> Self {
        Self::new()
    }
}

impl DataTree {
    #[must_use]
    pub fn new() -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(String::new(), TreeNode::root());
        Self { nodes }
    }

    #[must_use]
    pub fn get(&self, path: &str) -> Option<&TreeNode> {
        self.nodes.get(path)
    }

    pub fn insert(&mut self, path: String, node: TreeNode) {
        self.nodes.insert(path, node);
    }

    #[must_use]
    pub fn nodes(&self) -> &BTreeMap<String, TreeNode> {
        &self.nodes
    }

    /// True when any child exists under `path`.
    #[must_use]
    pub fn has_children(&self, path: &str) -> bool {
        if path.is_empty() {
            return self.nodes.keys().any(|key| !key.is_empty());
        }
        let prefix = format!("{path}.");
        self.nodes.keys().any(|key| key.starts_with(&prefix))
    }

    #[must_use]
    pub fn value(&self, path: &str) -> Option<&str> {
        self.nodes
            .get(path)
            .filter(|node| node.is_value())
            .and_then(|node| node.value.as_deref())
    }

    /// Seed the fixed root directories and descriptions.
    pub fn seed_roots(&mut self, revision: u64) -> Result<(), String> {
        let root_node = self.nodes.entry(String::new()).or_insert_with(TreeNode::root);
        root_node.revision = revision;
        for (root, description) in ROOT_DESCRIPTIONS {
            match self.nodes.get_mut(*root) {
                Some(node) if node.is_value() => {
                    return Err(format!(
                        "required data root `{root}` exists as a value"
                    ));
                }
                Some(node) => {
                    if node.description.is_none() {
                        node.description = Some((*description).to_string());
                    }
                }
                None => {
                    self.nodes.insert(
                        (*root).to_string(),
                        TreeNode::directory(revision, Some((*description).to_string())),
                    );
                }
            }
        }
        Ok(())
    }

    /// Apply one ordered `set` operation to this tree. The caller validates
    /// paths, roots, and values before calling.
    pub fn apply_set(
        &mut self,
        path: &str,
        value: &str,
        revision: u64,
    ) -> Result<(), String> {
        let segments: Vec<&str> = path.split('.').collect();
        if segments.is_empty() || segments.iter().any(|segment| segment.is_empty()) {
            return Err(format!("invalid path `{path}`"));
        }
        let mut prefix = String::new();
        for segment in &segments[..segments.len() - 1] {
            if !prefix.is_empty() {
                prefix.push('.');
            }
            prefix.push_str(segment);
            match self.nodes.get(&prefix) {
                Some(node) if node.is_value() => {
                    return Err(format!("parent `{prefix}` is a value"));
                }
                Some(_) => {}
                None => {
                    self.nodes.insert(
                        prefix.clone(),
                        TreeNode::directory(revision, None),
                    );
                }
            }
        }

        match self.nodes.get(path) {
            Some(node) if node.is_directory() => {
                if self.has_children(path) {
                    return Err(format!(
                        "path `{path}` is a non-empty directory"
                    ));
                }
                let description = node.description.clone();
                let order = node.order;
                let mut replacement = TreeNode::value(value, revision);
                replacement.description = description;
                replacement.order = order;
                self.nodes.insert(path.to_string(), replacement);
            }
            Some(node) if node.is_value() => {
                let description = node.description.clone();
                let order = node.order;
                let mut replacement = TreeNode::value(value, revision);
                replacement.description = description;
                replacement.order = order;
                self.nodes.insert(path.to_string(), replacement);
            }
            _ => {
                self.nodes
                    .insert(path.to_string(), TreeNode::value(value, revision));
            }
        }
        Ok(())
    }

    /// Apply one ordered `delete` operation to this tree.
    pub fn apply_delete(&mut self, path: &str) -> Result<(), String> {
        match self.nodes.get(path) {
            None => Err(format!("path `{path}` does not exist")),
            Some(node) if node.is_directory() && self.has_children(path) => {
                Err(format!("path `{path}` is a non-empty directory"))
            }
            Some(_) => {
                self.nodes.remove(path);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_creates_parents_and_replaces_values() {
        let mut tree = DataTree::new();
        tree.apply_set("project.language", "Rust", 1).unwrap();
        assert!(tree.get("project").unwrap().is_directory());
        assert_eq!(tree.value("project.language"), Some("Rust"));
        tree.apply_set("project.language", "RDF", 2).unwrap();
        assert_eq!(tree.value("project.language"), Some("RDF"));
        assert!(tree.apply_set("project.language.child", "x", 3).is_err());
    }

    #[test]
    fn directory_and_delete_rules() {
        let mut tree = DataTree::new();
        tree.seed_roots(1).unwrap();
        tree.apply_set("project.language", "Rust", 2).unwrap();
        assert!(tree.apply_set("project", "value", 3).is_err());
        assert!(tree.apply_delete("project").is_err());
        tree.apply_delete("project.language").unwrap();
        assert!(tree.get("project").unwrap().is_directory());
        tree.apply_delete("project").unwrap();
        assert!(tree.get("project").is_none());
        assert!(tree.apply_delete("project").is_err());
    }
}
