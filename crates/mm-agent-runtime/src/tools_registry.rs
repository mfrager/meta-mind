//! Run-scoped tool sets: only this run's tools are visible to the loop.
//!
//! [`build_tool_set`] combines the environment-provided tools with the
//! run's extra tools. In v1 the environment contributes exactly one tool,
//! `bash`, when its shell capability is `Available`:
//! the definition is the frozen Phase-1 contract
//! ([`bash_tool_def`]), converted to the loop-facing [`ResolvedTool`] shape.
//! Project-tool plumbing beyond `extra_tools` arrives with Phase 5.
//!
//! The registry revision (`"bash:1"` plus extra tool names) is recorded in
//! the run record so a trace names the exact tool set the model saw.

use mm_agent::{ResolvedTool, ResolvedToolSet};
use mm_runtime_environment::{bash_tool_def, EnvironmentCapabilities, TriState};

/// Build the run-scoped tool set and its revision string.
pub fn build_tool_set(
    caps: &EnvironmentCapabilities,
    extra_tools: &[ResolvedTool],
) -> (ResolvedToolSet, String) {
    let mut tools = Vec::new();
    let mut revision_parts = Vec::new();
    if caps.shell == TriState::Available {
        let def = bash_tool_def();
        revision_parts.push(format!("{}:1", def.name));
        tools.push(ResolvedTool {
            name: def.name,
            description: def.description,
            parameters: def.parameters,
        });
    }
    for tool in extra_tools {
        revision_parts.push(tool.name.clone());
        tools.push(tool.clone());
    }
    let revision = if revision_parts.is_empty() {
        "v1:empty".to_owned()
    } else {
        format!("v1:{}", revision_parts.join("+"))
    };
    (ResolvedToolSet { tools }, revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_capability_gates_the_bash_tool() {
        let (set, revision) = build_tool_set(&EnvironmentCapabilities::shell_only(), &[]);
        assert_eq!(set.names(), vec!["bash"]);
        assert_eq!(revision, "v1:bash:1");

        let mut caps = EnvironmentCapabilities::none();
        caps.shell = TriState::Denied;
        let (set, revision) = build_tool_set(&caps, &[]);
        assert!(set.names().is_empty());
        assert_eq!(revision, "v1:empty");
    }

    #[test]
    fn extra_tools_append_in_order() {
        let extra = ResolvedTool {
            name: "read".into(),
            description: "Read a file.".into(),
            parameters: serde_json::json!({"type": "object"}),
        };
        let (set, revision) = build_tool_set(&EnvironmentCapabilities::shell_only(), &[extra]);
        assert_eq!(set.names(), vec!["bash", "read"]);
        assert_eq!(revision, "v1:bash:1+read");
    }
}
