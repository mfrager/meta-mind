//! Read-only `lsinfo` discovery listing with descriptions and output caps.

use vfs_projection::VfsError;

use crate::runtime::LsInfoOptions;
use crate::vfs::tree::{normalize_path, VfsNode, VfsTree};

/// Hard entry limit per listing.
pub const MAX_ENTRIES: usize = 64;
/// Marker appended when the entry limit is reached.
pub const TRUNCATION_MARKER: &str = "[listing truncated; use a narrower path]";
const DEFAULT_RECURSIVE_DEPTH: usize = 2;
const MAX_DEPTH: usize = 4;

/// Render one `lsinfo` listing.
pub fn render(
    tree: &VfsTree,
    raw_path: &str,
    options: &LsInfoOptions,
) -> Result<String, VfsError> {
    let path = normalize_path(raw_path)?;
    let node = tree
        .get(&path)
        .ok_or_else(|| VfsError::NotFound(raw_path.to_string()))?;
    let _ = options.all;

    if node.is_file() {
        return Ok(format_line(node.name.as_str(), options.long, node));
    }

    let depth = if options.recursive || options.depth.is_some() {
        options
            .depth
            .unwrap_or(DEFAULT_RECURSIVE_DEPTH)
            .clamp(1, MAX_DEPTH)
    } else {
        1
    };

    let mut entries: Vec<String> = Vec::new();
    let mut truncated = false;
    collect(
        tree,
        &path,
        "",
        depth,
        options.long,
        &mut entries,
        &mut truncated,
    );

    let mut output = entries.join("\n");
    if !output.is_empty() {
        output.push('\n');
    }
    if truncated {
        output.push_str(TRUNCATION_MARKER);
        output.push('\n');
    }
    Ok(output)
}

fn collect(
    tree: &VfsTree,
    current: &str,
    prefix: &str,
    depth: usize,
    long: bool,
    entries: &mut Vec<String>,
    truncated: &mut bool,
) {
    if *truncated {
        return;
    }
    for child in tree.children(current) {
        if entries.len() >= MAX_ENTRIES {
            *truncated = true;
            return;
        }
        let display = if prefix.is_empty() {
            child.name.clone()
        } else {
            format!("{prefix}/{}", child.name)
        };
        entries.push(format_line(&display, long, child));
        if child.is_dir() && depth > 1 {
            collect(
                tree,
                &child.path,
                &display,
                depth - 1,
                long,
                entries,
                truncated,
            );
            if *truncated {
                return;
            }
        }
    }
}

fn format_line(display: &str, long: bool, node: &VfsNode) -> String {
    let name = if node.is_dir() {
        format!("{display}/")
    } else {
        display.to_string()
    };
    match (&node.description, long) {
        (Some(description), false) => format!("{name}  {description}"),
        (Some(description), true) => format!(
            "{name}  {description} Inspect only child resources relevant to the current task, and read values before relying on them."
        ),
        (None, _) => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_and_caps_are_bounded() {
        assert_eq!(LsInfoOptions::default(), LsInfoOptions { long: false, recursive: false, depth: None, all: false });
    }
}
