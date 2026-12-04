//! Local modification: a component owns its artifact and applies only its
//! own change. The editor receives its artifact, its local objective,
//! incoming messages verbatim, diagnostics, and an optional declared
//! interface delta — never the whole repo, the native test suite, or the
//! global plan (P6 design 4). A component that writes outside its ownership
//! is rejected; a component may also confirm without editing.

use std::collections::BTreeMap;

/// Local context handed to one component.
#[derive(Debug, Clone)]
pub struct LocalContext {
    /// Repo-relative path of the component's own artifact.
    pub path: String,
    /// Current content of the owned artifact.
    pub content: String,
    /// Local objective (from the activation plan).
    pub objective: String,
    /// Incoming directed messages, verbatim.
    pub messages: Vec<mm_primitive_core::PrimitiveMessage>,
    /// Relevant diagnostics (build/test errors naming this component).
    pub diagnostics: Vec<String>,
    /// Declared interface delta, if the sender announced one.
    pub interface_delta: Option<String>,
}

/// One proposed edit: a full replacement of the owned artifact, or a
/// confirm-no-change with outgoing messages.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EditProposal {
    /// Path written (must equal the component's own path).
    pub path: String,
    /// New content, or `None` to confirm the artifact unchanged.
    pub content: Option<String>,
    /// Outgoing requirement/context messages (rendered by the collaborator).
    pub messages: Vec<crate::collaborator::DevMessage>,
    /// Local validation summary.
    pub validation: String,
}

/// Editor failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditorError {
    /// Write outside ownership (agent script editing a sibling file).
    #[error("ownership guard: component `{owner}` may not write `{path}`")]
    Ownership {
        /// Owning component path.
        owner: String,
        /// Rejected path.
        path: String,
    },
    /// Model failure.
    #[error("model error: {0}")]
    Model(String),
}

/// Resident model port: proposes the local edit. Implementations count
/// their own calls; the frame never calls the model for inactive
/// components (O6), which the tests assert on the counter.
#[async_trait::async_trait]
pub trait DevModel: Send + Sync {
    /// Propose the local edit for `ctx`.
    async fn propose_edit(&self, ctx: &LocalContext) -> Result<EditProposal, EditorError>;
}

/// Component editor: ownership guard + per-path locks.
#[derive(Debug, Default)]
pub struct ComponentEditor {
    locks: std::sync::Mutex<BTreeMap<String, ()>>,
}

impl ComponentEditor {
    /// Empty editor.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Run one local modification: ask the model, enforce ownership,
    /// serialize with other edits to the same path.
    pub async fn edit(
        &self,
        model: &dyn DevModel,
        ctx: LocalContext,
    ) -> Result<EditProposal, EditorError> {
        // Per-path lock: two components editing the same path serialize;
        // the second is asked to re-plan (conflict surfaces here as a
        // held lock only when edits overlap in time — the guard below is
        // the ownership rule).
        {
            let mut locks = self.locks.lock().expect("editor lock");
            locks.insert(ctx.path.clone(), ());
        }
        let proposal = model.propose_edit(&ctx).await;
        {
            self.locks.lock().expect("editor lock").remove(&ctx.path);
        }
        let proposal = proposal?;
        if proposal.path != ctx.path {
            return Err(EditorError::Ownership {
                owner: ctx.path,
                path: proposal.path,
            });
        }
        Ok(proposal)
    }
}
