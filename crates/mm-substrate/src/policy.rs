//! Substrate permissions: default-deny on the sensitive axes.
//!
//! [`SubstratePolicy`] implements [`mm_agent::PolicyGate`] for every tool the
//! loop can see. Reads and pure derivations are allowed; graph writes,
//! agent creation, and system lifecycle require an explicit `confirm: true`
//! (operator intent), and unknown tools are denied. Every denial carries a
//! structured reason the model can adapt to; the router journals it as
//! `internal.action{denied}`.

/// Permission policy for the substrate tools plus the `bash` env tool.
#[derive(Debug, Clone, Default)]
pub struct SubstratePolicy;

impl SubstratePolicy {
    /// Decide synchronously (shared by the async gate and unit tests).
    pub fn check(tool: &str, args: &serde_json::Value) -> Result<(), String> {
        let confirm = args
            .get("confirm")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        match tool {
            // Environment tool: the sandbox boundary (deny-by-default
            // network, virtual FS) is the control, not per-call approvals.
            "bash" => Ok(()),
            "context" | "invoke" | "topic.refresh" => Ok(()),
            "graph" => {
                let operation = args.get("operation").and_then(serde_json::Value::as_str);
                match operation {
                    Some("read") | None => Ok(()),
                    Some("write") if confirm => Ok(()),
                    Some("write") => {
                        Err("graph write denied: destructive writes require confirm:true".into())
                    }
                    Some(other) => Err(format!("graph: unknown operation `{other}`")),
                }
            }
            "agent" => {
                let operation = args.get("operation").and_then(serde_json::Value::as_str);
                match operation {
                    Some("inspect") | Some("submit") | Some("steer") | Some("interrupt") | None => {
                        Ok(())
                    }
                    Some("create") if confirm => Ok(()),
                    Some("create") => {
                        Err("agent create denied: new sessions require confirm:true".into())
                    }
                    Some(other) => Err(format!("agent: unknown operation `{other}`")),
                }
            }
            "playbook" => {
                let operation = args.get("operation").and_then(serde_json::Value::as_str);
                // Lookup is free; publishing to the shared library is a
                // confirmed write, like graph writes and agent creation.
                match operation {
                    Some("consult") | Some("inspect") => Ok(()),
                    Some("propose") if confirm => Ok(()),
                    Some("propose") => {
                        Err("playbook propose denied: publishing requires confirm:true".into())
                    }
                    Some(other) => Err(format!("playbook: unknown operation `{other}`")),
                    None => Err("playbook: `operation` is required".into()),
                }
            }
            "system" => {
                let operation = args.get("operation").and_then(serde_json::Value::as_str);
                match operation {
                    Some("capabilities") | Some("module-status") | None => Ok(()),
                    Some("lifecycle") => {
                        Err("system lifecycle denied for the llm role: use the operator API".into())
                    }
                    Some(other) => Err(format!("system: unknown operation `{other}`")),
                }
            }
            _ => Err(format!("unknown tool `{tool}`")),
        }
    }
}

#[async_trait::async_trait]
impl mm_agent::PolicyGate for SubstratePolicy {
    async fn decide(
        &self,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<mm_agent::PolicyDecision, mm_agent::AgentLoopError> {
        match Self::check(tool, args) {
            Ok(()) => Ok(mm_agent::PolicyDecision::Allow),
            Err(reason) => Ok(mm_agent::PolicyDecision::Deny { reason }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_derivations_are_allowed() {
        for (tool, args) in [
            ("bash", serde_json::json!({})),
            (
                "context",
                serde_json::json!({"area": "memory", "operation": "store"}),
            ),
            ("invoke", serde_json::json!({"capability": "memory.store"})),
            ("topic.refresh", serde_json::json!({})),
            ("graph", serde_json::json!({"operation": "read"})),
            ("agent", serde_json::json!({"operation": "inspect"})),
            ("system", serde_json::json!({"operation": "capabilities"})),
            ("system", serde_json::json!({"operation": "module-status"})),
            ("playbook", serde_json::json!({"operation": "consult"})),
            ("playbook", serde_json::json!({"operation": "inspect"})),
        ] {
            assert!(SubstratePolicy::check(tool, &args).is_ok(), "{tool}");
        }
    }

    #[test]
    fn sensitive_axes_require_confirm() {
        assert!(
            SubstratePolicy::check("graph", &serde_json::json!({"operation": "write"})).is_err()
        );
        assert!(SubstratePolicy::check(
            "graph",
            &serde_json::json!({"operation": "write", "confirm": true})
        )
        .is_ok());
        assert!(
            SubstratePolicy::check("agent", &serde_json::json!({"operation": "create"})).is_err()
        );
        assert!(SubstratePolicy::check(
            "agent",
            &serde_json::json!({"operation": "create", "confirm": true})
        )
        .is_ok());
        assert!(
            SubstratePolicy::check("system", &serde_json::json!({"operation": "lifecycle"}))
                .is_err()
        );
        assert!(
            SubstratePolicy::check("playbook", &serde_json::json!({"operation": "propose"}))
                .is_err()
        );
        assert!(SubstratePolicy::check(
            "playbook",
            &serde_json::json!({"operation": "propose", "confirm": true})
        )
        .is_ok());
        assert!(SubstratePolicy::check("nope", &serde_json::json!({})).is_err());
    }
}
