//! Read-only semantic VFS tree with node metadata built from data, history,
//! and runtime views.

use std::collections::BTreeMap;

use vfs_projection::VfsError;

use crate::config::{KNOWN_DATA_ROOTS, PROTECTED_DATA_ROOTS};
use crate::data::ROOT_DESCRIPTIONS;
use crate::error::TalkError;
use crate::runtime::{
    ContextManage, ConversationHistory, DataNodeKind, DataSnapshot, DataStore, FramesManage,
    IdentityService, SchedulesManage, TasksManage,
};

/// Root directories visible to the model. Host paths outside these roots are
/// denied by the bash tool.
pub const VFS_ROOTS: &[&str] = &[
    "user",
    "assistant",
    "genome",
    "conversation",
    "personality",
    "behavior",
    "relationship",
    "goals",
    "knowledge",
    "projects",
    "scripts",
    "requests",
    "process",
    "scheduler",
    "sessions",
    "runtime",
];

/// Roots shown in the dynamic prompt overlay, in stable order.
pub const PROMPT_VFS_ROOTS: &[&str] = &[
    "/genome",
    "/conversation",
    "/relationship",
    "/goals",
    "/knowledge",
    "/projects",
    "/scripts",
    "/requests",
    "/process",
    "/scheduler",
    "/runtime",
];

/// Paths that exist as semantic views even when no data node backs them.
const STATIC_DIRS: &[&str] = &[
    "/",
    "/user",
    "/assistant",
    "/genome",
    "/conversation",
    "/conversation/frames",
    "/conversation/frames/active",
    "/conversation/frames/suspended",
    "/conversation/frames/completed",
    "/conversation/history",
    "/conversation/history/folds",
    "/personality",
    "/behavior",
    "/relationship",
    "/goals",
    "/knowledge",
    "/projects",
    "/scripts",
    "/requests",
    "/process",
    "/process/active",
    "/process/completed",
    "/process/failed",
    "/process/stats",
    "/scheduler",
    "/scheduler/entries",
    "/scheduler/history",
    "/scheduler/status",
    "/sessions",
    "/runtime",
    "/runtime/capabilities",
    "/runtime/policies",
    "/runtime/diagnostics",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VfsNodeKind {
    Directory,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsSource {
    Root,
    /// Backed by one dotted data path.
    Data(String),
    /// Legacy `/user/name.txt` alias.
    NameAlias,
    /// Generated `/user/profile.ttl` projection.
    ProfileProjection,
    /// Generated `/sessions/{id}/transcript.ttl` projection.
    Transcript(String),
    /// Read-only recall view of one folded conversation original.
    Fold(String),
    /// Read-only view of one conversation frame.
    Frame(String),
    /// Read-only task process view.
    Process(String),
    /// Read-only scheduler view.
    Scheduler(String),
    /// Runtime view without backing data content.
    View,
}

#[derive(Debug, Clone)]
pub struct VfsNode {
    pub path: String,
    pub name: String,
    pub kind: VfsNodeKind,
    pub writable: bool,
    pub description: Option<String>,
    pub media_type: String,
    pub source: VfsSource,
}

impl VfsNode {
    #[must_use]
    pub fn is_dir(&self) -> bool {
        self.kind == VfsNodeKind::Directory
    }

    #[must_use]
    pub fn is_file(&self) -> bool {
        self.kind == VfsNodeKind::File
    }
}

/// Complete read-only tree of semantic VFS nodes keyed by absolute path.
#[derive(Debug, Clone, Default)]
pub struct VfsTree {
    nodes: BTreeMap<String, VfsNode>,
}

impl VfsTree {
    #[must_use]
    pub fn new() -> Self {
        let mut tree = Self::default();
        tree.ensure_dir("/", None);
        tree
    }

    #[must_use]
    pub fn get(&self, path: &str) -> Option<&VfsNode> {
        self.nodes.get(path)
    }

    #[must_use]
    pub fn nodes(&self) -> &BTreeMap<String, VfsNode> {
        &self.nodes
    }

    pub fn ensure_dir(&mut self, path: &str, description: Option<String>) {
        let path = path.to_string();
        if path == "/" {
            self.nodes.insert(
                "/".into(),
                VfsNode {
                    path: "/".into(),
                    name: "/".into(),
                    kind: VfsNodeKind::Directory,
                    writable: false,
                    description,
                    media_type: "inode/directory".into(),
                    source: VfsSource::Root,
                },
            );
            return;
        }
        self.ensure_parent_dir(&path);
        match self.nodes.get_mut(&path) {
            Some(node) if node.is_dir() => {
                if node.description.is_none() && description.is_some() {
                    node.description = description;
                }
            }
            Some(_) => {
                // A directory view replaces a conflicting file node.
                let name = path.rsplit('/').next().unwrap_or("").to_string();
                self.nodes.insert(
                    path.clone(),
                    VfsNode {
                        path: path.clone(),
                        name,
                        kind: VfsNodeKind::Directory,
                        writable: false,
                        description,
                        media_type: "inode/directory".into(),
                        source: VfsSource::View,
                    },
                );
            }
            None => {
                let name = path.rsplit('/').next().unwrap_or("").to_string();
                self.nodes.insert(
                    path.clone(),
                    VfsNode {
                        path: path.clone(),
                        name,
                        kind: VfsNodeKind::Directory,
                        writable: false,
                        description,
                        media_type: "inode/directory".into(),
                        source: VfsSource::View,
                    },
                );
            }
        }
    }

    pub fn insert_file(
        &mut self,
        path: &str,
        description: Option<String>,
        source: VfsSource,
        media_type: &str,
    ) {
        self.ensure_parent_dir(path);
        let name = path.rsplit('/').next().unwrap_or("").to_string();
        self.nodes.insert(
            path.to_string(),
            VfsNode {
                path: path.to_string(),
                name,
                kind: VfsNodeKind::File,
                writable: false,
                description,
                media_type: media_type.to_string(),
                source,
            },
        );
    }

    fn ensure_parent_dir(&mut self, path: &str) {
        let mut current = String::new();
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if parts.len() <= 1 {
            return;
        }
        for part in &parts[..parts.len() - 1] {
            current.push('/');
            current.push_str(part);
            if !self.nodes.contains_key(&current) {
                let name = part.to_string();
                let node = VfsNode {
                    path: current.clone(),
                    name,
                    kind: VfsNodeKind::Directory,
                    writable: false,
                    description: builtin_description(&current).map(str::to_string),
                    media_type: "inode/directory".into(),
                    source: VfsSource::View,
                };
                self.nodes.insert(current.clone(), node);
            }
        }
    }

    /// Direct children names, sorted by name.
    #[must_use]
    pub fn children(&self, path: &str) -> Vec<&VfsNode> {
        let prefix = if path == "/" {
            "/".to_string()
        } else {
            format!("{path}/")
        };
        let mut children: Vec<&VfsNode> = self
            .nodes
            .values()
            .filter(|node| node.path != path && node.path.starts_with(&prefix))
            .filter(|node| {
                // Only direct children: the remainder has no slash.
                !node.path[prefix.len()..].contains('/')
            })
            .collect();
        children.sort_by(|left, right| left.name.cmp(&right.name));
        children
    }
}

/// Validate and normalize one absolute VFS path. Traversal segments are
/// rejected; repeated slashes are rejected.
pub fn normalize_path(raw: &str) -> Result<String, VfsError> {
    if raw.is_empty() {
        return Err(VfsError::BadInput("path must not be empty".into()));
    }
    if !raw.starts_with('/') {
        return Err(VfsError::BadInput(format!(
            "path must be absolute: {raw}"
        )));
    }
    if raw.contains('\\') || raw.contains('\0') {
        return Err(VfsError::Denied(format!("invalid path: {raw}")));
    }
    if raw.contains("//") {
        return Err(VfsError::BadInput(format!("invalid path: {raw}")));
    }
    let mut parts = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty() {
            continue;
        }
        if segment == "." || segment == ".." {
            return Err(VfsError::Denied(format!(
                "path traversal is not allowed: {raw}"
            )));
        }
        if segment.chars().any(char::is_control) {
            return Err(VfsError::BadInput(format!("invalid path: {raw}")));
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return Ok("/".into());
    }
    Ok(format!("/{}", parts.join("/")))
}

/// True when a normalized path starts at a known semantic VFS root.
#[must_use]
pub fn is_known_vfs_path(path: &str) -> bool {
    if path == "/" {
        return true;
    }
    path.split('/')
        .nth(1)
        .is_some_and(|root| VFS_ROOTS.contains(&root))
}

/// Convert a dotted data path into the slash-based model path.
#[must_use]
pub fn data_path_to_vfs(path: &str) -> String {
    if path.is_empty() {
        return "/".into();
    }
    format!("/{}", path.replace('.', "/"))
}

/// Dotted data path for a slash-based model path, when it maps to a data root.
#[must_use]
pub fn vfs_path_to_data(path: &str) -> Option<String> {
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let root = trimmed.split('/').next()?;
    if !KNOWN_DATA_ROOTS.contains(&root) && !PROTECTED_DATA_ROOTS.contains(&root) {
        return None;
    }
    Some(trimmed.replace('/', "."))
}

/// Build the complete VFS tree from data, history, identity, and runtime views.
pub fn build_tree(
    identity: &dyn IdentityService,
    history: &dyn ConversationHistory,
    data: Option<&dyn DataStore>,
    context: Option<&dyn ContextManage>,
    frames: Option<&dyn FramesManage>,
    tasks: Option<&dyn TasksManage>,
    schedules: Option<&dyn SchedulesManage>,
) -> Result<VfsTree, VfsError> {
    let mut tree = VfsTree::new();

    for path in STATIC_DIRS {
        tree.ensure_dir(path, builtin_description(path).map(str::to_string));
    }

    for root in KNOWN_DATA_ROOTS {
        tree.ensure_dir(
            &format!("/{root}"),
            Some(root_description(root).to_string()),
        );
    }

    let snapshot = match data {
        Some(store) => Some(store.snapshot().map_err(map_talk_error)?),
        None => None,
    };

    if let Some(snapshot) = &snapshot {
        insert_data_nodes(&mut tree, snapshot);
        insert_script_aliases(&mut tree, snapshot);
    }

    for (path, view) in [
        ("/process/active", "active"),
        ("/process/completed", "completed"),
        ("/process/failed", "failed"),
        ("/process/stats", "stats"),
    ] {
        tree.insert_file(
            path,
            builtin_description(path).map(str::to_string),
            VfsSource::Process(view.into()),
            "text/plain",
        );
    }
    for (path, view) in [
        ("/scheduler/entries", "entries"),
        ("/scheduler/history", "history"),
        ("/scheduler/status", "status"),
    ] {
        tree.insert_file(
            path,
            builtin_description(path).map(str::to_string),
            VfsSource::Scheduler(view.into()),
            "text/plain",
        );
    }
    let _ = (tasks, schedules);

    // Compatibility aliases and generated projections.
    tree.ensure_dir(
        "/user",
        Some(root_description("user").to_string()),
    );
    tree.insert_file(
        "/user/name.txt",
        Some(
            "Legacy alias that shows the user's stored name. Read it instead of guessing."
                .into(),
        ),
        VfsSource::NameAlias,
        "text/plain",
    );
    tree.insert_file(
        "/user/profile.ttl",
        Some("Generated read-only Turtle projection of the user profile.".into()),
        VfsSource::ProfileProjection,
        "text/turtle",
    );

    let _ = identity;

    if let Some(context) = context {
        let fold_ids = context.fold_ids().map_err(map_talk_error)?;
        for fold_id in fold_ids {
            let summary = context
                .fold_summary(&fold_id)
                .map_err(map_talk_error)?
                .unwrap_or_else(|| "Folded conversation content.".into());
            tree.insert_file(
                &format!("/conversation/history/folds/{fold_id}"),
                Some(format!("Read-only recall of folded content ({summary})")),
                VfsSource::Fold(fold_id),
                "text/plain",
            );
        }
    }

    if let Some(frames) = frames {
        crate::vfs::frame_view::insert_frame_views(&mut tree, frames)?;
    }

    let sessions = history.list_sessions().map_err(map_talk_error)?;
    for session_id in sessions {
        let dir = format!("/sessions/{session_id}");
        tree.ensure_dir(&dir, None);
        tree.insert_file(
            &format!("{dir}/transcript.ttl"),
            Some("Read-only Turtle transcript of this session.".into()),
            VfsSource::Transcript(session_id),
            "text/turtle",
        );
    }

    // `/genome` is a read-only merged view over personality and behavior.
    let alias_nodes: Vec<VfsNode> = tree
        .nodes()
        .values()
        .filter(|node| {
            node.path.starts_with("/behavior/") || node.path.starts_with("/personality/")
        })
        .cloned()
        .collect();
    for node in alias_nodes {
        let rest = node
            .path
            .strip_prefix("/behavior/")
            .or_else(|| node.path.strip_prefix("/personality/"))
            .unwrap_or("");
        let target = format!("/genome/{rest}");
        if node.is_dir() {
            tree.ensure_dir(&target, node.description.clone());
        } else {
            tree.insert_file(
                &target,
                node.description.clone(),
                node.source.clone(),
                &node.media_type,
            );
        }
    }

    // Fill missing catalog descriptions last so data descriptions win.
    for node in tree.nodes.values_mut() {
        if node.description.is_none() {
            node.description = builtin_description(&node.path).map(str::to_string);
        }
    }

    Ok(tree)
}

fn insert_script_aliases(tree: &mut VfsTree, snapshot: &DataSnapshot) {
    for value in &snapshot.values {
        let path = value.path.as_str();
        if let Some(rest) = path.strip_prefix("scripts.") {
            if rest.contains('.') {
                continue;
            }
            let vfs = data_path_to_vfs(path);
            let alias = format!("{vfs}.sh");
            if tree.get(&alias).is_none() {
                let description = tree
                    .get(&vfs)
                    .and_then(|node| node.description.clone())
                    .or_else(|| Some("Saved read-only shell script file.".into()));
                tree.insert_file(
                    &alias,
                    description,
                    VfsSource::Data(path.to_string()),
                    "text/plain",
                );
            }
        } else if let Some(rest) = path.strip_prefix("requests.") {
            if rest.contains('.') {
                continue;
            }
            let vfs = data_path_to_vfs(path);
            let alias = format!("{vfs}.txt");
            if tree.get(&alias).is_none() {
                let description = tree
                    .get(&vfs)
                    .and_then(|node| node.description.clone())
                    .or_else(|| Some("Saved read-only request file.".into()));
                tree.insert_file(
                    &alias,
                    description,
                    VfsSource::Data(path.to_string()),
                    "text/plain",
                );
            }
        }
    }
}

fn insert_data_nodes(tree: &mut VfsTree, snapshot: &DataSnapshot) {
    for node in &snapshot.nodes {
        let vfs_path = data_path_to_vfs(node.path.as_str());
        match node.kind {
            DataNodeKind::Directory => {
                tree.ensure_dir(&vfs_path, node.description.clone());
            }
            DataNodeKind::Value => {
                tree.insert_file(
                    &vfs_path,
                    node.description.clone(),
                    VfsSource::Data(node.path.as_str().to_string()),
                    "text/plain",
                );
            }
        }
    }
}

fn map_talk_error(error: TalkError) -> VfsError {
    match error {
        TalkError::NotFound(message) => VfsError::NotFound(message),
        TalkError::Data(message) | TalkError::InvalidName(message) => VfsError::BadInput(message),
        other => VfsError::BackendDown(other.to_string()),
    }
}

fn root_description(root: &str) -> &'static str {
    ROOT_DESCRIPTIONS
        .iter()
        .find(|(name, _)| *name == root)
        .map(|(_, description)| *description)
        .unwrap_or("Semantic filesystem area.")
}

/// Fixed built-in catalog of short discovery descriptions.
#[must_use]
pub fn builtin_description(path: &str) -> Option<&'static str> {
    Some(match path {
        "/" => "Root of the Talk semantic filesystem. Use lsinfo to discover available areas.",
        "/user" => "User identity and personal profile values. Inspect before answering about the user.",
        "/user/name.txt" => "Legacy alias that shows the user's stored name. Read it instead of guessing.",
        "/user/profile.ttl" => "Generated read-only Turtle projection of the user profile.",
        "/assistant" => "Assistant identity and profile values. Read only when identity details are needed.",
        "/genome" => "Read-only view that exposes personality and behavior values under one root.",
        "/conversation" => "Current conversation context, topic, activity, summary, frames, and history.",
        "/conversation/context" => "Current context label for this conversation. Read it for situational awareness.",
        "/conversation/topic" => "Current conversation topic label. Use it to keep answers relevant.",
        "/conversation/activity" => "Current activity label for this conversation. Read it when planning the reply.",
        "/conversation/summary" => "Short continuity summary of the conversation so far.",
        "/conversation/frames" => "Read-only conversation frame views managed by the runtime.",
        "/conversation/frames/active" => "The currently active conversation frame, when one exists.",
        "/conversation/frames/suspended" => "Suspended conversation frames that can be resumed later.",
        "/conversation/frames/completed" => "Archived completed and cancelled conversation frames.",
        "/conversation/history" => "History views for folded conversation content.",
        "/conversation/history/folds" => "Read-only recall views of compacted conversation folds.",
        "/personality" => "Personality kernel and communication style values.",
        "/behavior" => "Behavioral policies and interaction rules.",
        "/relationship" => "User relationship and collaboration context values.",
        "/goals" => "Active and long-term goals. Inspect before planning work.",
        "/knowledge" => "Persistent knowledge and learned facts.",
        "/projects" => "Project details, decisions, and requirements.",
        "/scripts" => "Saved read-only shell script files.",
        "/requests" => "Saved read-only request definition files.",
        "/process" => "Read-only task process views for active, completed, and failed work.",
        "/process/active" => "Currently active task instances and their status.",
        "/process/completed" => "Recently completed task records.",
        "/process/failed" => "Recently failed task records.",
        "/process/stats" => "Counts and status summary for task records.",
        "/scheduler" => "Read-only schedule views and execution history.",
        "/scheduler/entries" => "Registered schedule definitions.",
        "/scheduler/history" => "Recent schedule execution records.",
        "/scheduler/status" => "Scheduler status and next run summary.",
        "/sessions" => "Read-only session transcript views.",
        "/runtime" => "Runtime capabilities, policies, and diagnostics. Read-only.",
        "/runtime/capabilities" => "Runtime capability information.",
        "/runtime/policies" => "Active runtime policy information.",
        "/runtime/diagnostics" => "Compact runtime diagnostics without secrets.",
        _ => return None,
    })
}
