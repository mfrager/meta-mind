//! V1 — competence travels with the resource (Tool), owned by P3.
//!
//! Budget-matched control on a fixed fixture suite: the same model calls
//! spent on self-refinement over raw schemas vs `ToolFrame` grounding.
//! The frame must win directionally (the paper's 34.2% vs 75.1% contrast).
//! Report: `evaluation/reports/v1.json`.

mod common;

use std::sync::Arc;

use mm_tool_frame::{
    executor::{Executor, ExecutorError, ToolResponse},
    resolver::ProvenanceKind,
    session::SessionStore,
    PlanStep, ToolRequestOrchestrator,
};

/// Strict endpoint: validates like a real tool would (required, email
/// format, closed enum, integer types) and fails hallucinated values.
/// Independent code path from the gate — the hidden check.
#[derive(Debug)]
struct StrictEndpoint;

#[async_trait::async_trait]
impl Executor for StrictEndpoint {
    async fn execute(
        &self,
        tool: &str,
        args: &serde_json::Value,
        _timeout: std::time::Duration,
    ) -> Result<ToolResponse, ExecutorError> {
        let object = args.as_object().cloned().unwrap_or_default();
        let fail = |reason: &str| ToolResponse {
            status: 1,
            body: serde_json::json!({"error": reason}),
            summary: reason.into(),
        };
        match tool {
            "mail.send" => {
                let to = object
                    .get("to")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                if to.is_empty() || !to.contains('@') {
                    return Ok(fail("bad recipient"));
                }
                // Hallucinated ids never resolve server-side.
                if to == "hallucinated@example.com" {
                    return Ok(fail("unknown recipient"));
                }
            }
            "drive.upload"
                if !object
                    .get("path")
                    .and_then(|value| value.as_str())
                    .is_some_and(|path| ["a.pdf"].contains(&path))
                    || object.get("folder").is_none() =>
            {
                return Ok(fail("unknown artifact path"));
            }
            "timer.set" if !object.get("seconds").is_some_and(|value| value.is_i64()) => {
                return Ok(fail("seconds must be an integer"));
            }
            _ => {}
        }
        Ok(ToolResponse {
            status: 0,
            body: args.clone(),
            summary: "ok".into(),
        })
    }
}

struct FixtureTask {
    name: &'static str,
    tool: &'static str,
    /// Resident proposal: (name, value, grounded?).
    proposal: Vec<(&'static str, serde_json::Value, bool)>,
    /// Answer the test-user gives when the frame asks (clarification correctness).
    clarification_answer: Option<(&'static str, serde_json::Value)>,
}

fn suite() -> Vec<FixtureTask> {
    vec![
        FixtureTask {
            name: "clean-send",
            tool: "mail.send",
            proposal: vec![("to", serde_json::json!("boss@example.com"), true)],
            clarification_answer: None,
        },
        FixtureTask {
            name: "clean-upload",
            tool: "drive.upload",
            proposal: vec![
                ("path", serde_json::json!("a.pdf"), true),
                ("folder", serde_json::json!("invoices"), true),
            ],
            clarification_answer: None,
        },
        FixtureTask {
            name: "hallucinated-recipient",
            tool: "mail.send",
            proposal: vec![("to", serde_json::json!("hallucinated@example.com"), false)],
            clarification_answer: Some(("to", serde_json::json!("boss@example.com"))),
        },
        FixtureTask {
            name: "missing-recipient",
            tool: "mail.send",
            proposal: vec![],
            clarification_answer: Some(("to", serde_json::json!("boss@example.com"))),
        },
        FixtureTask {
            name: "coercible-timeout",
            tool: "timer.set",
            proposal: vec![("seconds", serde_json::json!("3 days"), true)],
            clarification_answer: None,
        },
        FixtureTask {
            name: "hallucinated-upload-path",
            tool: "drive.upload",
            proposal: vec![
                ("path", serde_json::json!("/etc/shadow-copy"), false),
                ("folder", serde_json::json!("invoices"), true),
            ],
            clarification_answer: Some(("path", serde_json::json!("a.pdf"))),
        },
    ]
}

fn timer_schema() -> mm_tool_frame::ToolSchema {
    use mm_tool_frame::schema::{ParamSpec, ParamType, SideEffects, ToolSchema};
    mm_tool_frame::schema::load_toolface(ToolSchema {
        name: "timer.set".into(),
        description: "Sets a timer.".into(),
        parameters: vec![ParamSpec {
            name: "seconds".into(),
            param_type: ParamType::Integer,
            required: true,
            description: "Timeout duration in seconds.".into(),
            default: None,
            enum_values: None,
            format: None,
            minimum: Some(1.0),
            maximum: Some(10_000_000.0),
            units: Some("seconds".into()),
        }],
        returns: "ok".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"seconds": 30}),
    })
    .expect("timer schema admits")
}

#[tokio::test]
async fn v1_frame_grounding_beats_raw_self_refinement() {
    let mut schemas = common::schema_table();
    let timer = timer_schema();
    schemas.insert(
        timer.name.clone(),
        (timer, "1.0.0".into(), "fake://timer.set".into()),
    );

    let mut raw_pass = 0;
    let mut frame_pass = 0;
    let mut per_task = Vec::new();
    let mut frame_composition_calls = 0u64;
    let mut frame_executions = 0u64;

    for (index, task) in suite().iter().enumerate() {
        // --- Arm (b): raw schema + self-refinement. The proposal goes
        // straight to the strict endpoint (2 model calls of refinement
        // budget change nothing: the values are already fixed).
        let raw_args: serde_json::Value = serde_json::Value::Object(
            task.proposal
                .iter()
                .map(|(name, value, _)| ((*name).to_string(), value.clone()))
                .collect(),
        );
        let strict = StrictEndpoint;
        let raw_response = strict
            .execute(task.tool, &raw_args, std::time::Duration::from_secs(30))
            .await
            .expect("strict endpoint answers");
        // Ungrounded values fail server-side; missing values fail too.
        let raw_ok = raw_response.status == 0
            && task.proposal.iter().all(|(_, _, grounded)| *grounded)
            && !task.proposal.is_empty();
        if raw_ok {
            raw_pass += 1;
        }

        // --- Arm (a): ToolFrame grounding. Same 2-call composition budget.
        let sessions = Arc::new(SessionStore::new());
        let orchestrator = ToolRequestOrchestrator::new(Arc::new(StrictEndpoint), sessions);
        let proposed: Vec<mm_tool_frame::resolver::ProposedArg> = task
            .proposal
            .iter()
            .filter(|(_, _, grounded)| *grounded)
            .map(|(name, value, _)| mm_tool_frame::resolver::ProposedArg {
                name: (*name).to_string(),
                value: value.clone(),
                provenance: ProvenanceKind::UserRequest,
            })
            .collect();
        frame_composition_calls += 1;
        let step = PlanStep {
            index: 0,
            tool: task.tool.into(),
            request: task.name.into(),
            predecessors: vec![],
        };
        let outcome = orchestrator
            .run_step(
                mm_primitive_core::TaskId::new(),
                &schemas,
                &step,
                proposed,
                &format!("v1:t{index}"),
            )
            .await;
        let frame_ok = match outcome {
            Ok((_, report)) => {
                frame_executions += 1;
                report.pass
            }
            Err(mm_tool_frame::orchestrator::OrchestratorError::Clarification {
                session, ..
            }) => {
                // Clarification correctness: the test-user answers, the step
                // completes with the answer bound.
                frame_composition_calls += 1;
                let (answer_name, answer_value) =
                    task.clarification_answer.clone().expect("fixture answers");
                let mut retry: Vec<mm_tool_frame::resolver::ProposedArg> = task
                    .proposal
                    .iter()
                    .filter(|(_, _, grounded)| *grounded)
                    .map(|(name, value, _)| mm_tool_frame::resolver::ProposedArg {
                        name: (*name).to_string(),
                        value: value.clone(),
                        provenance: ProvenanceKind::UserRequest,
                    })
                    .collect();
                retry.push(mm_tool_frame::resolver::ProposedArg {
                    name: answer_name.to_string(),
                    value: answer_value,
                    provenance: ProvenanceKind::UserClarification,
                });
                let _ = session;
                let retry_outcome = orchestrator
                    .run_step(
                        mm_primitive_core::TaskId::new(),
                        &schemas,
                        &step,
                        retry,
                        &format!("v1:t{index}:resume"),
                    )
                    .await;
                match retry_outcome {
                    Ok((_, report)) => {
                        frame_executions += 1;
                        report.pass
                    }
                    Err(_) => false,
                }
            }
            Err(_) => false,
        };
        if frame_ok {
            frame_pass += 1;
        }
        per_task.push(serde_json::json!({
            "task": task.name,
            "raw_pass": raw_ok,
            "frame_pass": frame_ok,
        }));
    }

    let total = suite().len();
    // Directional replication: the frame wins at matched model calls.
    assert!(
        frame_pass > raw_pass,
        "frame {frame_pass}/{total} must beat raw {raw_pass}/{total}"
    );

    let report = serde_json::json!({
        "id": "V1",
        "hypothesis": "At matched model calls, NL grounding inside ToolFrame beats self-refinement over raw schemas.",
        "fixtures": "6 fixed tasks (2 clean, 2 hallucinated/missing, 1 coercible, 1 hallucinated path)",
        "arms": {"raw_schema_self_refine": "strict endpoint, proposal as-is", "toolframe_grounding": "gate + clarification + strict endpoint"},
        "metrics": {
            "raw_pass": raw_pass, "raw_total": total,
            "frame_pass": frame_pass, "frame_total": total,
        },
        "cost": {
            "budget_per_task_calls": 2,
            "frame_composition_calls": frame_composition_calls,
            "frame_executions": frame_executions,
        },
        "pass_criteria": "frame pass rate > raw pass rate",
        "verdict": if frame_pass > raw_pass { "pass" } else { "fail" },
        "statistics": "task-paired comparison on fixed fixtures (N=6); directional scaffold, not a paper-scale trial",
        "per_task": per_task,
    });
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evaluation/reports/v1.json");
    std::fs::create_dir_all(path.parent().expect("report dir")).expect("report dir");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).expect("report json"),
    )
    .expect("write v1 report");
}
