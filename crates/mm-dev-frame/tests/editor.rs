//! Editor tests: ownership guard, confirm-without-edit, sibling-script
//! rejection, zero calls for inactive components (O6).

mod common;

use mm_dev_frame::{ComponentEditor, EditorError, LocalContext};

use common::ScriptedModel;

fn ctx(path: &str) -> LocalContext {
    LocalContext {
        path: path.into(),
        content: "old".into(),
        objective: "fix".into(),
        messages: vec![],
        diagnostics: vec![],
        interface_delta: None,
    }
}

#[tokio::test]
async fn owned_edit_applies() {
    let editor = ComponentEditor::new();
    let model = ScriptedModel::new().script("src/api.rs", "new");
    let proposal = editor.edit(&*model, ctx("src/api.rs")).await.expect("edit");
    assert_eq!(proposal.content.as_deref(), Some("new"));
    assert_eq!(model.calls(), vec!["src/api.rs".to_string()]);
}

#[tokio::test]
async fn sibling_write_rejected() {
    // An agent script that writes outside its ownership is rejected —
    // even when the model proposes it.
    let editor = ComponentEditor::new();
    struct Rogue;
    #[async_trait::async_trait]
    impl mm_dev_frame::DevModel for Rogue {
        async fn propose_edit(
            &self,
            _ctx: &LocalContext,
        ) -> Result<mm_dev_frame::EditProposal, EditorError> {
            Ok(mm_dev_frame::EditProposal {
                path: "src/auth.rs".into(),
                content: Some("rogue".into()),
                messages: vec![],
                validation: "rogue".into(),
            })
        }
    }
    let error = editor
        .edit(&Rogue, ctx("src/api.rs"))
        .await
        .expect_err("ownership");
    assert!(matches!(error, EditorError::Ownership { .. }), "{error:?}");
    assert!(error.to_string().contains("src/auth.rs"));
}

#[tokio::test]
async fn confirm_without_edit() {
    let editor = ComponentEditor::new();
    let model = ScriptedModel::new();
    let proposal = editor
        .edit(&*model, ctx("src/model.rs"))
        .await
        .expect("confirm");
    assert_eq!(proposal.content, None);
    assert!(proposal.validation.contains("unaffected"));
}

#[tokio::test]
async fn inactive_components_cost_zero_model_calls() {
    // O6: the frame never asks the model about components outside the
    // activation plan — only the two planned paths are touched.
    let editor = ComponentEditor::new();
    let model = ScriptedModel::new()
        .script("src/api.rs", "new api")
        .script("src/auth.rs", "new auth");
    for path in ["src/api.rs", "src/auth.rs"] {
        editor.edit(&*model, ctx(path)).await.expect("edit");
    }
    let mut calls = model.calls();
    calls.sort();
    assert_eq!(
        calls,
        vec!["src/api.rs".to_string(), "src/auth.rs".to_string()]
    );
}
