//! The tool bridge: Meta-Mind tools as yoagent tools, Meta-Mind policy as
//! yoagent middleware.
//!
//! [`MetaTool`] exposes one [`mm_agent::ResolvedTool`] through yoagent's
//! [`AgentTool`] trait. Execution always routes
//! back into [`mm_agent::ToolExecutor`] — the selected runtime environment,
//! authorization, logging, and budgets stay on the Meta-Mind side, so a
//! future container or VM backend offers the same `bash` tool without any
//! loop change.
//!
//! [`MetaMiddleware`] enforces [`mm_agent::PolicyGate`] before every call.
//! Denials become error tool results the model can adapt to; the loop itself
//! continues. `RequireApproval` degrades to a denial in v1 because the loop
//! cannot wait out-of-band; the outcome channel records it as denied with
//! the approval reason preserved.

use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

use mm_agent::{
    AgentLoopError, PolicyDecision, PolicyGate, ResolvedTool, RunId, ToolCall, ToolExecutor,
};
use yoagent::types::{
    AgentTool, ToolCallRequest, ToolContext, ToolDecision, ToolError, ToolMiddleware,
    ToolResult as YToolResult,
};

/// Marker separating the model-visible result text from the internal tool log
/// in the failure path (`ToolError::Failed` carries only a string). The drain
/// splits on this marker into `detail.output` and `detail.log` so the log
/// renders as its own UI box instead of trailing the output.
pub const TOOL_LOG_MARKER: &str = "\n[tool-log]\n";

/// The policy verdict for one tool call, forwarded to the event drain.
#[derive(Debug, Clone)]
pub struct PolicyOutcome {
    /// Provider-assigned tool-call id.
    pub tool_call_id: String,
    /// Tool name.
    pub tool_name: String,
    /// Whether the call may proceed.
    pub allowed: bool,
    /// Denial or approval reason, when not allowed.
    pub reason: Option<String>,
}

/// One Meta-Mind tool callable by the yoagent loop.
#[derive(Debug)]
pub struct MetaTool {
    name: String,
    description: String,
    parameters: serde_json::Value,
    run_id: RunId,
    executor: Arc<dyn ToolExecutor>,
}

impl MetaTool {
    /// Wrap `tool` so the loop can call it. Execution dispatches through
    /// `executor` with this run's idempotency scope.
    pub fn new(tool: &ResolvedTool, run_id: RunId, executor: Arc<dyn ToolExecutor>) -> Self {
        Self {
            name: tool.name.clone(),
            description: tool.description.clone(),
            parameters: tool.parameters.clone(),
            run_id,
            executor,
        }
    }
}

#[async_trait::async_trait]
impl AgentTool for MetaTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn label(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> serde_json::Value {
        self.parameters.clone()
    }

    async fn execute(
        &self,
        params: serde_json::Value,
        ctx: ToolContext,
    ) -> Result<YToolResult, ToolError> {
        let call = ToolCall::new(
            &self.run_id,
            ctx.tool_call_id.clone(),
            self.name.clone(),
            params,
        );
        match self.executor.execute(call, ctx.cancel.clone()).await {
            Ok(result) if result.ok => Ok(YToolResult {
                content: vec![yoagent::types::Content::Text {
                    text: serde_json::to_string_pretty(&result.payload)
                        .unwrap_or_else(|_| result.payload.to_string()),
                }],
                details: serde_json::json!({
                    "tool_call_id": result.tool_call_id,
                    "ok": true,
                    "log": result.log,
                }),
            }),
            // A business-logic failure (ok: false) is an execution failure:
            // the loop feeds it back as an error tool result so the model
            // adapts, the drain reports Failed, and the run continues.
            // Nothing is lost: the payload travels in the message.
            Ok(result) => {
                let mut text = serde_json::to_string_pretty(&result.payload)
                    .unwrap_or_else(|_| result.payload.to_string());
                if let Some(error) = &result.error {
                    text.push_str(&format!("\nerror: {error}"));
                }
                if let Some(log) = &result.log {
                    if !log.trim().is_empty() {
                        text.push_str(TOOL_LOG_MARKER);
                        text.push_str(log);
                    }
                }
                Err(ToolError::Failed(text))
            }
            Err(AgentLoopError::Cancelled) => Err(ToolError::Cancelled),
            Err(error) => Err(ToolError::Failed(error.to_string())),
        }
    }
}

/// Meta-Mind authorization as yoagent tool middleware.
#[derive(Debug)]
pub struct MetaMiddleware {
    policy: Arc<dyn PolicyGate>,
    outcomes: UnboundedSender<PolicyOutcome>,
}

impl MetaMiddleware {
    /// Enforce `policy` before every tool call, reporting verdicts on
    /// `outcomes` for the event drain.
    pub fn new(policy: Arc<dyn PolicyGate>, outcomes: UnboundedSender<PolicyOutcome>) -> Self {
        Self { policy, outcomes }
    }

    fn report(&self, outcome: PolicyOutcome) {
        let _ = self.outcomes.send(outcome);
    }
}

#[async_trait::async_trait]
impl ToolMiddleware for MetaMiddleware {
    async fn before_tool(&self, call: &ToolCallRequest<'_>) -> ToolDecision {
        let base = PolicyOutcome {
            tool_call_id: call.tool_call_id.to_owned(),
            tool_name: call.tool_name.to_owned(),
            allowed: false,
            reason: None,
        };
        match self.policy.decide(call.tool_name, call.args).await {
            Ok(PolicyDecision::Allow) => {
                self.report(PolicyOutcome {
                    allowed: true,
                    ..base
                });
                ToolDecision::Allow
            }
            Ok(PolicyDecision::Deny { reason }) => {
                self.report(PolicyOutcome {
                    reason: Some(reason.clone()),
                    ..base
                });
                ToolDecision::Deny(reason)
            }
            Ok(PolicyDecision::RequireApproval { reason }) => {
                let reason = format!("{reason} (approval unavailable in v1; denied)");
                self.report(PolicyOutcome {
                    reason: Some(reason.clone()),
                    ..base
                });
                ToolDecision::Deny(reason)
            }
            Err(error) => {
                // Fail closed: a broken policy service denies the call
                // instead of crashing the run or allowing it blindly.
                let reason = format!("policy service failed: {error}");
                self.report(PolicyOutcome {
                    reason: Some(reason.clone()),
                    ..base
                });
                ToolDecision::Deny(reason)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_agent::{mock_services, MockPolicy};

    #[test]
    fn tool_descriptor_mirrors_the_resolved_tool() {
        let services = mock_services(vec![]);
        let tool = MetaTool::new(
            &ResolvedTool {
                name: "bash".into(),
                description: "run shell".into(),
                parameters: serde_json::json!({"type": "object"}),
            },
            RunId::new("r1"),
            services.tools,
        );
        assert_eq!(tool.name(), "bash");
        assert_eq!(tool.label(), "bash");
        assert_eq!(tool.description(), "run shell");
        assert_eq!(
            tool.parameters_schema(),
            serde_json::json!({"type": "object"})
        );
    }

    #[tokio::test]
    async fn middleware_allows_and_denies_with_outcomes() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let middleware = MetaMiddleware::new(Arc::new(MockPolicy::deny(vec!["bash".into()])), tx);
        let args = serde_json::json!({});
        let allowed = ToolCallRequest::new("c1", "read", &args);
        assert!(matches!(
            middleware.before_tool(&allowed).await,
            ToolDecision::Allow
        ));
        let denied = ToolCallRequest::new("c2", "bash", &args);
        assert!(matches!(
            middleware.before_tool(&denied).await,
            ToolDecision::Deny(_)
        ));
        let first = rx.recv().await.unwrap();
        assert!(first.allowed);
        assert_eq!(first.tool_call_id, "c1");
        let second = rx.recv().await.unwrap();
        assert!(!second.allowed);
        assert!(second.reason.unwrap().contains("bash"));
    }

    #[tokio::test]
    async fn approval_and_policy_errors_degrade_to_denial() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        #[derive(Debug)]
        struct Approval;
        #[async_trait::async_trait]
        impl PolicyGate for Approval {
            async fn decide(
                &self,
                _tool: &str,
                _args: &serde_json::Value,
            ) -> Result<PolicyDecision, AgentLoopError> {
                Ok(PolicyDecision::RequireApproval {
                    reason: "needs a human".into(),
                })
            }
        }
        let middleware = MetaMiddleware::new(Arc::new(Approval), tx);
        let args = serde_json::json!({});
        let call = ToolCallRequest::new("c1", "bash", &args);
        match middleware.before_tool(&call).await {
            ToolDecision::Deny(reason) => assert!(reason.contains("needs a human")),
            _ => panic!("expected deny"),
        }
        assert!(!rx.recv().await.unwrap().allowed);

        #[derive(Debug)]
        struct Broken;
        #[async_trait::async_trait]
        impl PolicyGate for Broken {
            async fn decide(
                &self,
                _tool: &str,
                _args: &serde_json::Value,
            ) -> Result<PolicyDecision, AgentLoopError> {
                Err(AgentLoopError::Internal("down".into()))
            }
        }
        let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
        let middleware = MetaMiddleware::new(Arc::new(Broken), tx2);
        let call = ToolCallRequest::new("c2", "bash", &args);
        assert!(matches!(
            middleware.before_tool(&call).await,
            ToolDecision::Deny(_)
        ));
        assert!(!rx2.recv().await.unwrap().allowed);
    }

    #[tokio::test]
    async fn tool_execution_routes_through_the_executor() {
        use mm_agent::{MockToolExecutor, ToolResult as MmToolResult};
        #[derive(Debug)]
        struct Failing;
        #[async_trait::async_trait]
        impl mm_agent::ToolExecutor for Failing {
            async fn execute(
                &self,
                _call: ToolCall,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> Result<MmToolResult, AgentLoopError> {
                Err(AgentLoopError::Tool("boom".into()))
            }
        }
        let tool = MetaTool::new(
            &ResolvedTool {
                name: "bash".into(),
                description: String::new(),
                parameters: serde_json::json!({}),
            },
            RunId::new("r1"),
            Arc::new(Failing),
        );
        let ctx = ToolContext::new("c1", "bash");
        assert!(matches!(
            tool.execute(serde_json::json!({}), ctx).await,
            Err(ToolError::Failed(_))
        ));

        let executor = MockToolExecutor::ok();
        let tool = MetaTool::new(
            &ResolvedTool {
                name: "bash".into(),
                description: String::new(),
                parameters: serde_json::json!({}),
            },
            RunId::new("r1"),
            Arc::new(executor),
        );
        let ctx = ToolContext::new("c1", "bash");
        let result = tool
            .execute(serde_json::json!({"command": "ls"}), ctx)
            .await
            .unwrap();
        assert_eq!(result.content.len(), 1);
        assert!(result.details["ok"].as_bool().unwrap_or(false));
    }
}
