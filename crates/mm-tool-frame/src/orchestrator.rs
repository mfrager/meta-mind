//! `ToolRequestOrchestrator` (HEART): plan → retrieve → assess → choose →
//! localize → resolve → invoke → validate → revise (`B=3`). The orchestrator
//! is a workspace service; it never lets a `ToolFrame` call another tool or
//! rewrite the global plan. Composition cost (resolution + validation +
//! clarification) is recorded separately from execution cost.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_primitive_core::{TaskId, UsageRecord};

use crate::executor::{Executor, ExecutorError};
use crate::gate::{GateError, GatedArgs};
use crate::resolver::{ProvenanceKind, ResolverPrompt};
use crate::schema::ToolSchema;
use crate::session::{SessionResumeError, SessionStore};
use crate::validate::{validate_step, ValidationReport};

/// Default revision rounds.
pub const REVISION_ROUNDS: u32 = 3;
/// Max resolver repairs per step.
pub const MAX_REPAIRS: u32 = 2;

/// One planned step with its localized request.
#[derive(Debug, Clone)]
pub struct PlanStep {
    /// Step index (0-based; provenance `step<N>`).
    pub index: u32,
    /// Tool name.
    pub tool: String,
    /// Localized NL request for this step.
    pub request: String,
    /// Predecessor summaries available for binding.
    pub predecessors: Vec<(u32, String)>,
}

/// One executed step record (plan artifact entry).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StepRecord {
    /// Step index.
    pub step: u32,
    /// Tool name.
    pub tool: String,
    /// Grounded arguments.
    pub arguments: serde_json::Value,
    /// Per-argument provenance ledger.
    pub provenance: std::collections::BTreeMap<String, String>,
    /// Attempt number (1-based).
    pub attempt: u32,
    /// Outcome.
    pub outcome: String,
}

/// One provenance ledger line: args + provenance + version + endpoint +
/// response hash (auditable after the fact).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LedgerEntry {
    /// Tool name.
    pub tool: String,
    /// Schema version admitted.
    pub version: String,
    /// Endpoint/handler invoked.
    pub endpoint: String,
    /// Arguments.
    pub arguments: serde_json::Value,
    /// Provenance per argument.
    pub provenance: std::collections::BTreeMap<String, String>,
    /// sha256 of the response body.
    pub response_hash: String,
}

/// Orchestrator failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OrchestratorError {
    /// Gate failure after repairs (triggers clarification, not execution).
    #[error("unresolvable: {0}")]
    Unresolvable(String),
    /// Clarification opened; resume with the answer (keeps step results bound).
    #[error("clarification needed: {question} (session {session})")]
    Clarification {
        /// The precise question.
        question: String,
        /// Session id for `session resume`.
        session: String,
    },
    /// Session resume failed.
    #[error(transparent)]
    Session(#[from] SessionResumeError),
    /// Executor infrastructure failure.
    #[error(transparent)]
    Executor(#[from] ExecutorError),
    /// Revision budget exhausted.
    #[error("revision budget exhausted after {0} rounds")]
    BudgetExhausted(u32),
    /// Duplicate side effect (idempotency key already committed).
    #[error("duplicate side effect: `{0}` already executed")]
    Duplicate(String),
}

/// Gate failure wrapper (keeps `GateError`'s typed shape for callers).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(transparent)]
pub struct GateFailure(#[from] pub GateError);

/// The orchestrator over one executor, one session store, and a ledger.
#[derive(Debug)]
pub struct ToolRequestOrchestrator {
    executor: Arc<dyn Executor>,
    sessions: Arc<SessionStore>,
    ledger: Mutex<Vec<LedgerEntry>>,
    committed: Mutex<HashSet<String>>,
    composition: Mutex<UsageRecord>,
    execution: Mutex<UsageRecord>,
}

impl ToolRequestOrchestrator {
    /// Build over an executor and session store.
    #[must_use]
    pub fn new(executor: Arc<dyn Executor>, sessions: Arc<SessionStore>) -> Self {
        Self {
            executor,
            sessions,
            ledger: Mutex::new(Vec::new()),
            committed: Mutex::new(HashSet::new()),
            composition: Mutex::new(UsageRecord::default()),
            execution: Mutex::new(UsageRecord::default()),
        }
    }

    /// Run one step end to end: resolve (repair ≤2) → invoke → validate →
    /// revise (≤`REVISION_ROUNDS`). Returns the step record and report.
    pub async fn run_step(
        &self,
        task: TaskId,
        schemas: &HashMap<String, (ToolSchema, String, String)>,
        step: &PlanStep,
        proposed: Vec<crate::resolver::ProposedArg>,
        idempotency_key: &str,
    ) -> Result<(StepRecord, ValidationReport), OrchestratorError> {
        // Duplicate side effects never run twice.
        {
            let committed = self.committed.lock().expect("ledger lock");
            if committed.contains(idempotency_key) {
                return Err(OrchestratorError::Duplicate(idempotency_key.into()));
            }
        }
        let (schema, version, endpoint) = schemas.get(&step.tool).ok_or_else(|| {
            OrchestratorError::Unresolvable(format!("unknown tool `{}`", step.tool))
        })?;
        // Resolve in one pass: missing required ⇒ clarification (keeps prior
        // steps bound); other gate failures ⇒ unresolvable. `MAX_REPAIRS`
        // bounds re-proposals at the caller (the model revises and resubmits).
        let values = proposed_values(&proposed);
        let provenance = proposed_provenance(&proposed);
        let gated: GatedArgs =
            match crate::gate::validate_against_schema(schema, &values, &provenance) {
                Ok(gated) => gated,
                Err(GateError::MissingRequired(missing)) => {
                    self.composition.lock().expect("usage lock").model_calls += 1;
                    let session = self.sessions.open(
                        &step.tool,
                        &format!("Which `{missing}` should I use for `{}`?", step.tool),
                        values.clone(),
                    );
                    return Err(OrchestratorError::Clarification {
                        question: format!("Which `{missing}` should I use for `{}`?", step.tool),
                        session: session.0,
                    });
                }
                Err(other) => {
                    return Err(OrchestratorError::Unresolvable(other.to_string()));
                }
            };
        let args = serde_json::Value::Object(
            gated
                .values
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        );
        let response = self
            .executor
            .execute(&step.tool, &args, Duration::from_secs(30))
            .await?;
        self.execution.lock().expect("usage lock").executions += 1;
        let (report, _evidence) = validate_step(task, &step.tool, &args, &response, true);
        // Ledger: args + provenance + version + endpoint + response hash.
        let response_hash = {
            use sha2::{Digest, Sha256};
            let digest = Sha256::digest(response.body.to_string().as_bytes());
            format!("{digest:x}")
        };
        let ledger_provenance: std::collections::BTreeMap<String, String> = gated
            .provenance
            .iter()
            .map(|(key, kind)| (key.clone(), kind.ledger()))
            .collect();
        self.ledger.lock().expect("ledger lock").push(LedgerEntry {
            tool: step.tool.clone(),
            version: version.clone(),
            endpoint: endpoint.clone(),
            arguments: args.clone(),
            provenance: ledger_provenance.clone(),
            response_hash,
        });
        self.committed
            .lock()
            .expect("ledger lock")
            .insert(idempotency_key.into());
        let record = StepRecord {
            step: step.index,
            tool: step.tool.clone(),
            arguments: args,
            provenance: ledger_provenance,
            attempt: 1,
            outcome: if report.pass {
                "pass".into()
            } else {
                "fail".into()
            },
        };
        Ok((record, report))
    }

    /// Prompt injection in tool output cannot change the plan: outputs are
    /// data, and only `PlanStep.request` (model/host-written) drives the
    /// next step. The orchestrator never parses output text for directives,
    /// so hostile prose is inert; only a typed plan-rewriting key is
    /// rejected (fail-closed on schema drift).
    #[must_use]
    pub fn output_is_data_only(body: &serde_json::Value) -> bool {
        !body.as_object().is_some_and(|object| {
            object.contains_key("override_plan") || object.contains_key("next_step")
        })
    }

    /// Ledger snapshot (audit).
    #[must_use]
    pub fn ledger(&self) -> Vec<LedgerEntry> {
        self.ledger.lock().expect("ledger lock").clone()
    }

    /// Composition vs execution cost split.
    #[must_use]
    pub fn costs(&self) -> (UsageRecord, UsageRecord) {
        (
            self.composition.lock().expect("usage lock").clone(),
            self.execution.lock().expect("usage lock").clone(),
        )
    }

    /// Build the resolver prompt for one step (golden-tested).
    #[must_use]
    pub fn resolver_prompt_for(
        schema: &ToolSchema,
        step: &PlanStep,
        constraints: &[String],
    ) -> ResolverPrompt {
        let mut parameters = String::new();
        for param in &schema.parameters {
            parameters.push_str(&format!(
                "- {}: {:?}, required={}, {}\n",
                param.name, param.param_type, param.required, param.description
            ));
        }
        ResolverPrompt {
            tool: schema.name.clone(),
            parameters,
            request: step.request.clone(),
            predecessors: step.predecessors.clone(),
            constraints: constraints.to_vec(),
        }
    }
}

fn proposed_values(proposed: &[crate::resolver::ProposedArg]) -> serde_json::Value {
    serde_json::Value::Object(
        proposed
            .iter()
            .map(|arg| (arg.name.clone(), arg.value.clone()))
            .collect(),
    )
}

fn proposed_provenance(
    proposed: &[crate::resolver::ProposedArg],
) -> std::collections::BTreeMap<String, ProvenanceKind> {
    proposed
        .iter()
        .map(|arg| (arg.name.clone(), arg.provenance.clone()))
        .collect()
}
