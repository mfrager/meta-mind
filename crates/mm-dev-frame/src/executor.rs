//! Scheduler binding: a graph node executes as one local component
//! modification. The planner creates the nodes; this executor runs them —
//! reading only the owned artifact, applying only its own change, and
//! emitting typed requirements the bus delivers verbatim (O5, O6).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mm_primitive_core::{NodeId, PrimitiveId, PrimitiveOutput, ResultEnvelope, UsageRecord};

/// Node → component binding.
#[derive(Debug, Clone)]
struct Binding {
    path: String,
    primitive: PrimitiveId,
}

/// Graph-node executor over one snapshot.
pub struct DevNodeExecutor {
    snapshot_root: std::path::PathBuf,
    holdout: crate::harness::HoldoutSet,
    model: Arc<dyn crate::editor::DevModel>,
    editor: crate::editor::ComponentEditor,
    bindings: Mutex<HashMap<String, Binding>>,
    /// Component path → primitive (message addressing).
    primitives: Mutex<HashMap<String, PrimitiveId>>,
    telemetry: Mutex<crate::telemetry::Telemetry>,
}

impl DevNodeExecutor {
    /// Executor over `snapshot_root` with `model` and hidden `holdout`.
    #[must_use]
    pub fn new(
        snapshot_root: &std::path::Path,
        holdout: crate::harness::HoldoutSet,
        model: Arc<dyn crate::editor::DevModel>,
    ) -> Self {
        Self {
            snapshot_root: snapshot_root.to_path_buf(),
            holdout,
            model,
            editor: crate::editor::ComponentEditor::new(),
            bindings: Mutex::new(HashMap::new()),
            primitives: Mutex::new(HashMap::new()),
            telemetry: Mutex::new(crate::telemetry::Telemetry::new()),
        }
    }

    /// Bind a graph node to its component path and primitive identity.
    pub fn bind(&self, node: NodeId, path: &str, primitive: PrimitiveId) {
        self.bindings.lock().expect("bind lock").insert(
            node.0.to_string(),
            Binding {
                path: path.into(),
                primitive,
            },
        );
        self.primitives
            .lock()
            .expect("primitive lock")
            .insert(path.into(), primitive);
    }

    /// Telemetry snapshot.
    #[must_use]
    pub fn telemetry(&self) -> crate::telemetry::Telemetry {
        self.telemetry.lock().expect("telemetry lock").clone()
    }

    fn fail(&self, primitive: PrimitiveId, summary: &str) -> PrimitiveOutput {
        PrimitiveOutput {
            result: ResultEnvelope::Failed,
            summary: Some(summary.into()),
            messages: vec![],
            artifacts: vec![],
            evidence: vec![],
            usage: UsageRecord::default(),
            session: None,
            producer: primitive,
            evidence_records: vec![],
            requested_timeout_ms: None,
        }
    }
}

#[async_trait::async_trait]
impl mm_primitive_runtime::NodeExecutor for DevNodeExecutor {
    async fn execute(
        &self,
        activation: &mm_primitive_core::Activation,
        ctx: mm_primitive_runtime::NodeContext,
    ) -> PrimitiveOutput {
        let binding = self
            .bindings
            .lock()
            .expect("bind lock")
            .get(&activation.node.0.to_string())
            .cloned();
        let Some(binding) = binding else {
            return self.fail(activation.primitive, "no component bound to node");
        };
        let harness =
            crate::harness::ExecutionHarness::new(&self.snapshot_root, self.holdout.clone());
        let content = match harness.read_file(&binding.path) {
            Ok(content) => content,
            Err(error) => return self.fail(binding.primitive, &error.to_string()),
        };
        let diagnostics = predecessor_diagnostics(&ctx);
        let local = crate::editor::LocalContext {
            path: binding.path.clone(),
            content,
            objective: activation.request.clone(),
            messages: ctx.inbound,
            diagnostics,
            interface_delta: None,
        };
        let proposal = match self.editor.edit(&*self.model, local).await {
            Ok(proposal) => proposal,
            Err(error) => return self.fail(binding.primitive, &error.to_string()),
        };
        let kind = if proposal.content.is_some() {
            "modify"
        } else {
            "confirm"
        };
        if let Some(content) = &proposal.content {
            if let Err(error) = harness.stage_edit(&proposal.path, content) {
                return self.fail(binding.primitive, &error.to_string());
            }
        }
        self.telemetry
            .lock()
            .expect("telemetry lock")
            .record(crate::telemetry::DevEvent::Edit {
                path: binding.path.clone(),
                kind: kind.into(),
            });
        // Outgoing typed messages become verbatim bus messages.
        let primitives = self.primitives.lock().expect("primitive lock");
        let mut messages = Vec::new();
        for dev_message in &proposal.messages {
            // Address by subject path when the subject names a component,
            // else broadcast to notified consumers is the caller's job —
            // here: resolve subject as a path when known.
            if let Some(to) = primitives.get(&dev_message.subject) {
                messages.push(crate::collaborator::wrap_message(
                    ctx.task,
                    ctx.round,
                    binding.primitive,
                    *to,
                    dev_message,
                    Some(activation.node),
                ));
                self.telemetry.lock().expect("telemetry lock").record(
                    crate::telemetry::DevEvent::Message {
                        from: binding.path.clone(),
                        to: dev_message.subject.clone(),
                        kind: dev_message.kind.name().into(),
                    },
                );
            }
        }
        PrimitiveOutput {
            result: ResultEnvelope::Success,
            summary: Some(proposal.validation.clone()),
            messages,
            artifacts: vec![],
            evidence: vec![],
            usage: UsageRecord {
                model_calls: 1,
                ..UsageRecord::default()
            },
            session: None,
            producer: binding.primitive,
            evidence_records: vec![],
            requested_timeout_ms: None,
        }
    }
}

/// Diagnostics from failed data-predecessors (their summaries).
fn predecessor_diagnostics(ctx: &mm_primitive_runtime::NodeContext) -> Vec<String> {
    let mut diagnostics: Vec<String> = ctx
        .predecessors
        .values()
        .filter(|output| matches!(output.result, ResultEnvelope::Failed))
        .filter_map(|output| output.summary.clone())
        .collect();
    diagnostics.sort();
    diagnostics
}
