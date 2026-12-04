//! Shared P6 fixtures: a small Rust repo with a cross-file `UserId`
//! ripple, a scripted resident model, and harness helpers.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mm_dev_frame::{
    DevMessage, DevMessageKind, DevModel, EditProposal, EditorError, LocalContext, RepositoryIndex,
};

/// Repo files: types → model/api/auth; held-out grading test hidden.
pub const TYPES_RS: &str = "pub type UserId = u64;\n";
pub const MODEL_RS: &str =
    "use crate::types::UserId;\n\npub struct User {\n    pub id: UserId,\n    pub name: String,\n}\n\npub fn new(id: UserId, name: &str) -> User {\n    User { id, name: name.to_string() }\n}\n";
pub const API_BROKEN: &str =
    "use crate::types::UserId;\nuse crate::model::User;\n\npub fn get_user(id: i64) -> User {\n    crate::model::new(id, \"anon\")\n}\n\npub fn format_id(id: UserId) -> String {\n    format!(\"user:{id}\")\n}\n";
pub const API_FIXED: &str =
    "use crate::types::UserId;\nuse crate::model::User;\n\npub fn get_user(id: UserId) -> User {\n    crate::model::new(id, \"anon\")\n}\n\npub fn format_id(id: UserId) -> String {\n    format!(\"user:{id}\")\n}\n";
pub const AUTH_BROKEN: &str =
    "use crate::types::UserId;\n\npub const ANON: UserId = 0;\n\npub fn is_anon(id: i64) -> bool {\n    id == ANON\n}\n";
pub const AUTH_FIXED: &str =
    "use crate::types::UserId;\n\npub const ANON: UserId = 0;\n\npub fn is_anon(id: UserId) -> bool {\n    id == ANON\n}\n";
pub const HELDOUT: &str =
    "use fixture_repo::{auth, model, types};\n\n#[test]\nfn user_id_is_unsigned() {\n    let user = model::new(u64::MAX, \"edge\");\n    assert_eq!(user.id, u64::MAX);\n    assert!(auth::is_anon(auth::ANON));\n    assert!(!auth::is_anon(7));\n    let _: types::UserId = 42;\n}\n";

/// Write the broken fixture repo (types already `u64`, dependents stale).
/// Returns the repo root.
pub fn write_fixture_repo(dir: &Path) -> PathBuf {
    let root = dir.join("repo");
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::create_dir_all(root.join("tests")).expect("tests");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"fixture_repo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("manifest");
    std::fs::write(root.join("src").join("types.rs"), TYPES_RS).expect("types");
    std::fs::write(root.join("src").join("model.rs"), MODEL_RS).expect("model");
    std::fs::write(root.join("src").join("api.rs"), API_BROKEN).expect("api");
    std::fs::write(root.join("src").join("auth.rs"), AUTH_BROKEN).expect("auth");
    std::fs::write(
        root.join("src").join("lib.rs"),
        "pub mod api;\npub mod auth;\npub mod model;\npub mod types;\n",
    )
    .expect("lib");
    std::fs::write(root.join("tests").join("heldout.rs"), HELDOUT).expect("heldout");
    root
}

/// Scripted resident model: path → replacement content, plus an
/// invocation counter (O6: inactive components cost zero model calls).
#[derive(Debug, Default)]
pub struct ScriptedModel {
    edits: Mutex<HashMap<String, String>>,
    calls: Mutex<Vec<String>>,
    /// When set, the model reports a conflict instead of editing.
    pub conflict: Mutex<Option<String>>,
}

impl ScriptedModel {
    /// New scripted model.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Script the replacement for `path`.
    pub fn script(self: &Arc<Self>, path: &str, content: &str) -> Arc<Self> {
        self.edits
            .lock()
            .expect("lock")
            .insert(path.into(), content.into());
        Arc::clone(self)
    }

    /// Paths the model was asked about, in order.
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("lock").clone()
    }
}

#[async_trait::async_trait]
impl DevModel for ScriptedModel {
    async fn propose_edit(&self, ctx: &LocalContext) -> Result<EditProposal, EditorError> {
        self.calls.lock().expect("lock").push(ctx.path.clone());
        if let Some(conflict) = self.conflict.lock().expect("lock").clone() {
            return Ok(EditProposal {
                path: ctx.path.clone(),
                content: None,
                messages: vec![],
                validation: format!("conflict: {conflict}"),
            });
        }
        let edits = self.edits.lock().expect("lock");
        match edits.get(&ctx.path) {
            Some(content) => Ok(EditProposal {
                path: ctx.path.clone(),
                content: Some(content.clone()),
                messages: vec![],
                validation: format!("updated {}", ctx.path),
            }),
            None => Ok(EditProposal {
                path: ctx.path.clone(),
                content: None,
                messages: vec![],
                validation: format!("confirmed {} unaffected", ctx.path),
            }),
        }
    }
}

/// Requirement message from `types.rs` to one consumer.
pub fn ripple_message(subject: &str) -> DevMessage {
    DevMessage {
        kind: DevMessageKind::RepresentationChange,
        subject: subject.into(),
        detail: "UserId is now u64; update signatures and literals".into(),
    }
}

/// Copy a repo tree (fixture → snapshot/work).
pub fn copy_tree(from: &Path, to: &Path) {
    let mut stack = vec![from.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(from).expect("prefix");
            let dest = to.join(rel);
            if path.is_dir() {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                if name == "target" || name == ".git" {
                    continue;
                }
                stack.push(path);
            } else {
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent).expect("mkdir");
                }
                std::fs::copy(&path, &dest).expect("copy");
            }
        }
    }
}

/// Cargo binary for command execution (the cleared spawn environment has
/// no `PATH`; `CARGO` points at the real binary under `cargo test`).
#[must_use]
pub fn cargo_bin() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
}

/// Toolchain variables the build child needs (allowlisted names only).
pub const TOOLCHAIN_ENV: &[&str] = &["PATH", "HOME", "CARGO_HOME", "RUSTUP_HOME"];

/// `cargo build --offline --target-dir <dir>`.
#[must_use]
pub fn cargo_build(target: &Path) -> Vec<String> {
    vec![
        cargo_bin(),
        "build".into(),
        "--offline".into(),
        "--target-dir".into(),
        target.to_string_lossy().into_owned(),
    ]
}

/// `cargo test --offline --target-dir <dir> --test heldout`.
#[must_use]
pub fn cargo_heldout(target: &Path) -> Vec<String> {
    vec![
        cargo_bin(),
        "test".into(),
        "--offline".into(),
        "--target-dir".into(),
        target.to_string_lossy().into_owned(),
        "--test".into(),
        "heldout".into(),
    ]
}

/// Index the repo at `root`.
pub fn index_repo(root: &Path) -> RepositoryIndex {
    RepositoryIndex::build(root).expect("index builds")
}
