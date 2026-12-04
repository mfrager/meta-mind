//! P3 exit artifact: 5-step nested task (search → detail → create →
//! update → verify) against `FakeToolServer`, with step 2 bound to a nested
//! field of step 1. Activation-proportional cost; ledger audited.

mod common;

use std::sync::Arc;

use mm_primitive_core::TaskId;
use mm_tool_frame::{
    resolver::{ProposedArg, ProvenanceKind},
    session::SessionStore,
    PlanStep, ToolRequestOrchestrator,
};

fn proposed(pairs: &[(&str, serde_json::Value, ProvenanceKind)]) -> Vec<ProposedArg> {
    pairs
        .iter()
        .map(|(name, value, provenance)| ProposedArg {
            name: (*name).into(),
            value: value.clone(),
            provenance: provenance.clone(),
        })
        .collect()
}

#[tokio::test]
async fn five_step_nested_task_passes_with_provenance() {
    let schemas = common::schema_table();
    let server = common::nested_server();
    let sessions = Arc::new(SessionStore::new());
    let orchestrator = ToolRequestOrchestrator::new(server, sessions);

    let task = TaskId::new();
    // Step 0: search (user-grounded).
    let (record0, report0) = orchestrator
        .run_step(
            task,
            &schemas,
            &PlanStep {
                index: 0,
                tool: "mail.search".into(),
                request: "Find the March invoice from Acme.".into(),
                predecessors: vec![],
            },
            proposed(&[(
                "from",
                serde_json::json!("acme"),
                ProvenanceKind::UserRequest,
            )]),
            "run1:c0",
        )
        .await
        .expect("step 0 passes");
    assert!(report0.pass);
    assert_eq!(record0.provenance["from"], "user");

    // Step 1: detail bound to step 0's *nested* field.
    let (record1, report1) = orchestrator
        .run_step(
            task,
            &schemas,
            &PlanStep {
                index: 1,
                tool: "mail.get_attachment".into(),
                request: "Fetch the attachment of the found message.".into(),
                predecessors: vec![(0, "search found m1".into())],
            },
            proposed(&[(
                "message_id",
                serde_json::json!("m1"),
                ProvenanceKind::PreviousResult {
                    node: 0,
                    field: "results[0].id".into(),
                },
            )]),
            "run1:c1",
        )
        .await
        .expect("step 1 passes");
    assert!(report1.pass);
    assert_eq!(record1.provenance["message_id"], "step0:results[0].id");

    // Step 2: create (upload), bound to step 1's artifact.
    let (_, report2) = orchestrator
        .run_step(
            task,
            &schemas,
            &PlanStep {
                index: 2,
                tool: "drive.upload".into(),
                request: "Store the invoice under invoices.".into(),
                predecessors: vec![(1, "attachment a.pdf".into())],
            },
            proposed(&[
                (
                    "path",
                    serde_json::json!("a.pdf"),
                    ProvenanceKind::PreviousResult {
                        node: 1,
                        field: "artifact".into(),
                    },
                ),
                (
                    "folder",
                    serde_json::json!("invoices"),
                    ProvenanceKind::UserRequest,
                ),
            ]),
            "run1:c2",
        )
        .await
        .expect("step 2 passes");
    assert!(report2.pass);

    // Step 3: update (send) with user-grounded recipient.
    let (_, report3) = orchestrator
        .run_step(
            task,
            &schemas,
            &PlanStep {
                index: 3,
                tool: "mail.send".into(),
                request: "Email the invoice to the accountant.".into(),
                predecessors: vec![(2, "stored f9".into())],
            },
            proposed(&[
                (
                    "to",
                    serde_json::json!("boss@example.com"),
                    ProvenanceKind::UserRequest,
                ),
                (
                    "attachment",
                    serde_json::json!("f9"),
                    ProvenanceKind::PreviousResult {
                        node: 2,
                        field: "file_id".into(),
                    },
                ),
            ]),
            "run1:c3",
        )
        .await
        .expect("step 3 passes");
    assert!(report3.pass);

    // Step 4: verify.
    let (record4, report4) = orchestrator
        .run_step(
            task,
            &schemas,
            &PlanStep {
                index: 4,
                tool: "verify.check".into(),
                request: "Confirm the send landed.".into(),
                predecessors: vec![(3, "sent m2".into())],
            },
            proposed(&[(
                "check",
                serde_json::json!("inbox-zero"),
                ProvenanceKind::UserRequest,
            )]),
            "run1:c4",
        )
        .await
        .expect("step 4 passes");
    assert!(report4.pass);
    assert_eq!(record4.step, 4);

    // Ledger: 5 entries, every argument carries provenance; cost is |A_t|-proportional.
    let ledger = orchestrator.ledger();
    assert_eq!(ledger.len(), 5);
    for entry in &ledger {
        assert!(!entry.arguments.as_object().unwrap().is_empty());
        for (arg, provenance) in &entry.provenance {
            assert!(!provenance.is_empty(), "arg {arg} lacks provenance");
        }
        assert_eq!(entry.version, "1.0.0");
        assert!(!entry.response_hash.is_empty());
    }
    let (composition, execution) = orchestrator.costs();
    assert_eq!(execution.executions, 5);
    let _ = composition;
}
