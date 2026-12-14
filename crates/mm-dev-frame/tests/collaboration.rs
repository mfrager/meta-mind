//! Collaboration tests: template round-trips, verbatim delivery,
//! same-round application, conflict flagging.

mod common;

use std::sync::Arc;

use mm_primitive_core::{NodeId, PrimitiveId, TaskId};
use mm_primitive_messaging::MessageBus;
use mm_primitive_runtime::NodeExecutor;

use mm_dev_frame::{parse_message, render_message, wrap_message, DevMessage, DevMessageKind};

use common::ScriptedModel;

#[test]
fn template_round_trips() {
    for kind in [
        DevMessageKind::InterfaceChange,
        DevMessageKind::DependencyChange,
        DevMessageKind::FieldAdded,
        DevMessageKind::FieldRemoved,
        DevMessageKind::RepresentationChange,
        DevMessageKind::BehaviorRequirement,
        DevMessageKind::TestRequirement,
    ] {
        let message = DevMessage {
            kind,
            subject: "src/api.rs".into(),
            detail: "UserId is now u64".into(),
        };
        let parsed = parse_message(&render_message(&message)).expect("round trip");
        assert_eq!(parsed, message);
    }
    assert!(parse_message("bogus|a|b").is_none());
    assert!(parse_message("interface_change|only-two").is_none());
    assert!(DevMessageKind::parse("telepathy").is_none());
}

#[test]
fn verbatim_through_bus() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    bus.activate(&to);
    let dev = DevMessage {
        kind: DevMessageKind::RepresentationChange,
        subject: "src/api.rs".into(),
        detail: "UserId i64 → u64: update signatures <>&\"".into(),
    };
    let wrapped = wrap_message(TaskId::new(), 1, from, to, &dev, Some(NodeId::new()));
    let text = match &wrapped.payload {
        mm_primitive_core::MessagePayload::Text(text) => text.clone(),
        other => panic!("text payload, got {other:?}"),
    };
    bus.send(wrapped).expect("send");
    let got = bus.drain_for(&to);
    assert_eq!(got.len(), 1);
    let back = match &got[0].payload {
        mm_primitive_core::MessagePayload::Text(text) => text.clone(),
        other => panic!("text payload, got {other:?}"),
    };
    assert_eq!(back, text, "verbatim delivery");
    assert_eq!(parse_message(&back).expect("parse"), dev);
}

#[tokio::test]
async fn requirement_applied_same_round_through_executor() {
    // types.rs emits a representation-change requirement to api.rs; the
    // executor delivers it verbatim and the recipient applies it in the
    // same round (its validation names the applied requirement).
    let dir = tempfile::tempdir().expect("tempdir");
    let root = common::write_fixture_repo(dir.path());
    let work = dir.path().join("work");
    common::copy_tree(&root, &work);

    let task = TaskId::new();
    let types_id = PrimitiveId::new();
    let api_id = PrimitiveId::new();
    let model = ScriptedModel::new().script("src/api.rs", common::API_FIXED);
    let executor = Arc::new(mm_dev_frame::DevNodeExecutor::new(
        &work,
        mm_dev_frame::HoldoutSet::new(vec![]),
        model,
    ));
    // Manually stage: types node already migrated; api node gets the
    // requirement through ctx.inbound.
    let api_node = NodeId::new();
    executor.bind(api_node, "src/api.rs", api_id);
    let requirement = wrap_message(
        task,
        0,
        types_id,
        api_id,
        &common::ripple_message("src/api.rs"),
        None,
    );
    let activation = mm_primitive_core::Activation {
        node: api_node,
        primitive: api_id,
        request: "follow the interface change".into(),
        state: mm_primitive_core::ActivationState::Proposed,
        need_id: "need:follow".into(),
        routing_index: 0,
        rationale: "api consumes types".into(),
        attempt: 0,
        requested_timeout_ms: None,
    };
    // Capturing model: proves the executor hands inbound messages to the
    // component verbatim (O5 recipient-owns-application).
    struct Capturing {
        seen: std::sync::Mutex<Vec<String>>,
    }
    #[async_trait::async_trait]
    impl mm_dev_frame::DevModel for Capturing {
        async fn propose_edit(
            &self,
            ctx: &mm_dev_frame::LocalContext,
        ) -> Result<mm_dev_frame::EditProposal, mm_dev_frame::EditorError> {
            let mut seen = self.seen.lock().expect("lock");
            for message in &ctx.messages {
                if let mm_primitive_core::MessagePayload::Text(text) = &message.payload {
                    seen.push(text.clone());
                }
            }
            Ok(mm_dev_frame::EditProposal {
                path: ctx.path.clone(),
                content: None,
                messages: vec![],
                validation: "confirmed".into(),
            })
        }
    }
    let capturing = std::sync::Arc::new(Capturing {
        seen: std::sync::Mutex::new(vec![]),
    });
    let capture_executor = std::sync::Arc::new(mm_dev_frame::DevNodeExecutor::new(
        &work,
        mm_dev_frame::HoldoutSet::new(vec![]),
        capturing.clone(),
    ));
    capture_executor.bind(api_node, "src/api.rs", api_id);
    capture_executor
        .execute(
            &activation,
            mm_primitive_runtime::NodeContext {
                task,
                round: 0,
                predecessors: Default::default(),
                inbound: vec![requirement.clone()],
                budget: Default::default(),
                session: "collab-capture".into(),
                cancellation: tokio_util::sync::CancellationToken::new(),
            },
        )
        .await;
    let seen = capturing.seen.lock().expect("lock").clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].contains("UserId is now u64"), "{}", seen[0]);
    let output = executor
        .execute(
            &activation,
            mm_primitive_runtime::NodeContext {
                task,
                round: 0,
                predecessors: Default::default(),
                inbound: vec![requirement],
                budget: Default::default(),
                session: "collab".into(),
                cancellation: tokio_util::sync::CancellationToken::new(),
            },
        )
        .await;
    assert_eq!(output.result, mm_primitive_core::ResultEnvelope::Success);
    // The staged edit is the scripted fix.
    let staged = std::fs::read_to_string(work.join("src/api.rs")).expect("staged?");
    assert!(staged.contains("get_user(id: UserId)"), "{staged}");
    let _ = types_id;
}

#[tokio::test]
async fn contradictory_message_flagged_as_conflict() {
    // A message that contradicts the issue is flagged by the recipient;
    // diagnosis resolves it (the flag is advisory, evidence decides).
    let model = ScriptedModel::new();
    model
        .conflict
        .lock()
        .expect("lock")
        .replace("remove UserId entirely, contradicting the migration objective".into());
    let editor = mm_dev_frame::ComponentEditor::new();
    let proposal = editor
        .edit(
            &*model,
            mm_dev_frame::LocalContext {
                path: "src/api.rs".into(),
                content: "old".into(),
                objective: "migrate UserId i64 → u64".into(),
                messages: vec![],
                diagnostics: vec![],
                interface_delta: None,
            },
        )
        .await
        .expect("proposal");
    assert_eq!(proposal.content, None, "conflicted work is not staged");
    assert!(
        proposal.validation.contains("conflict"),
        "{}",
        proposal.validation
    );
}
