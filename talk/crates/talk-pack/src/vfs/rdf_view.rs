//! Explicit read-only RDF views over the semantic VFS tree.
//!
//! These commands never expose internal node IRIs, graph names, protection
//! markers, or session metadata. They cannot write.

use vfs_projection::VfsError;

use crate::runtime::{DataPath, DataStore};
use crate::vfs::tree::{normalize_path, VfsNodeKind, VfsSource, VfsTree};

const MAX_RESULTS: usize = 256;
const TRUNCATION_MARKER: &str = "[results truncated]";

const FORBIDDEN_KEYWORDS: &[&str] = &[
    "INSERT",
    "DELETE",
    "LOAD",
    "CLEAR",
    "CREATE",
    "DROP",
    "COPY",
    "MOVE",
    "ADD",
    "SERVICE",
    "CONSTRUCT",
    "DESCRIBE",
    "ASK",
    "UPDATE",
];

/// Restricted read-only query over the public graph view.
pub fn query(
    tree: &VfsTree,
    data: Option<&dyn DataStore>,
    query: &str,
) -> Result<String, VfsError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(VfsError::BadInput("query must not be empty".into()));
    }
    let upper = trimmed.to_ascii_uppercase();
    for keyword in FORBIDDEN_KEYWORDS {
        if contains_keyword(&upper, keyword) {
            return Err(VfsError::Denied(format!(
                "rdf query is read-only; `{keyword}` is not allowed"
            )));
        }
    }
    if !contains_keyword(&upper, "SELECT") {
        return Err(VfsError::BadInput(
            "rdf query supports only SELECT over the public view".into(),
        ));
    }
    let wants_values = upper.contains("URN:TALK:VALUE") || upper.contains("?VALUE");
    let mut lines: Vec<String> = Vec::new();
    for node in tree.nodes().values() {
        if let VfsSource::Data(data_path) = &node.source {
            if node.kind == VfsNodeKind::File && wants_values {
                let value = match data {
                    Some(store) => store
                        .get(&DataPath::new(data_path.clone()))
                        .map_err(|error| VfsError::BackendDown(error.to_string()))?
                        .map(|value| value.value)
                        .unwrap_or_default(),
                    None => String::new(),
                };
                lines.push(format!("{}\t{}", node.path, value));
            } else {
                let kind = if node.kind == VfsNodeKind::Directory {
                    "directory"
                } else {
                    "file"
                };
                lines.push(format!("{}\t{}", node.path, kind));
            }
        }
    }
    lines.sort();
    Ok(clip_result(lines))
}

/// Follow parent and child relationships for one semantic node.
pub fn traverse(tree: &VfsTree, raw_path: &str) -> Result<String, VfsError> {
    let path = normalize_path(raw_path)?;
    let node = tree
        .get(&path)
        .ok_or_else(|| VfsError::NotFound(raw_path.to_string()))?;
    let mut lines = Vec::new();
    lines.push(format!(
        "{} ({})",
        node.path,
        if node.is_dir() { "directory" } else { "file" }
    ));
    if let Some(description) = &node.description {
        lines.push(format!("description: {description}"));
    }
    if path != "/" {
        let parent = path.rsplit_once('/').map(|(rest, _)| {
            if rest.is_empty() {
                "/"
            } else {
                rest
            }
        });
        if let Some(parent) = parent {
            lines.push(format!("parent: {parent}"));
        }
    }
    if node.is_dir() {
        for child in tree.children(&path) {
            lines.push(format!(
                "child: {}{}",
                child.path,
                if child.is_dir() { "/" } else { "" }
            ));
        }
    } else if let VfsSource::Data(data_path) = &node.source {
        lines.push(format!("value: {data_path}"));
    }
    Ok(lines.join("\n"))
}

/// Compact description of one semantic node and its connections.
pub fn explain(tree: &VfsTree, raw_path: &str) -> Result<String, VfsError> {
    let path = normalize_path(raw_path)?;
    let node = tree
        .get(&path)
        .ok_or_else(|| VfsError::NotFound(raw_path.to_string()))?;
    let mut lines = vec![format!("path: {}", node.path)];
    lines.push(format!(
        "type: {}",
        if node.is_dir() { "directory" } else { "file" }
    ));
    if let Some(description) = &node.description {
        lines.push(format!("description: {description}"));
    }
    lines.push("read_only: true".into());
    match &node.source {
        VfsSource::Data(data_path) => lines.push(format!("source: data {data_path}")),
        VfsSource::NameAlias => lines.push("source: name alias".into()),
        VfsSource::ProfileProjection => lines.push("source: profile projection".into()),
        VfsSource::Transcript(_) => lines.push("source: transcript projection".into()),
        VfsSource::Fold(_) => lines.push("source: conversation fold".into()),
        VfsSource::Frame(_) => lines.push("source: conversation frame".into()),
        VfsSource::Process(_) => lines.push("source: task process view".into()),
        VfsSource::Scheduler(_) => lines.push("source: scheduler view".into()),
        VfsSource::Root | VfsSource::View => lines.push("source: runtime view".into()),
    }
    if node.is_dir() {
        lines.push(format!("children: {}", tree.children(&path).len()));
    }
    Ok(lines.join("\n"))
}

fn contains_keyword(text_upper: &str, keyword: &str) -> bool {
    text_upper
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|word| word == keyword)
}

fn clip_result(lines: Vec<String>) -> String {
    let mut output = String::new();
    let truncated = lines.len() > MAX_RESULTS;
    for line in lines.iter().take(MAX_RESULTS) {
        output.push_str(line);
        output.push('\n');
    }
    if truncated {
        output.push_str(TRUNCATION_MARKER);
        output.push('\n');
    }
    output
}
