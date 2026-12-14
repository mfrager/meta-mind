//! The seven substrate tools (Phase 5 tool-schema freeze, extended by the
//! playbook growth tool).
//!
//! These schemas are the single source for the yoagent loop tool definitions,
//! the OpenAPI/CLI docs (Phase 6/7), and the `system{capabilities}` surface.
//! The model never sees raw SPARQL, filesystem paths, or loader controls:
//! those words must not appear in any schema (enforced by test).

use mm_agent::ResolvedTool;

/// `context {area, operation, input} → RDF/XML`.
pub const CONTEXT_TOOL: &str = "context";
/// `invoke {capability, input} → result`.
pub const INVOKE_TOOL: &str = "invoke";
/// `graph {operation, graph, data} → read/write result`.
pub const GRAPH_TOOL: &str = "graph";
/// `topic.refresh {} → new topic`.
pub const TOPIC_REFRESH_TOOL: &str = "topic.refresh";
/// `agent {operation, ...} → session lifecycle result`.
pub const AGENT_TOOL: &str = "agent";
/// `playbook {operation, ...} → reusable-procedure lookup or growth proposal`.
pub const PLAYBOOK_TOOL: &str = "playbook";

/// `system {operation} → status result`.
pub const SYSTEM_TOOL: &str = "system";

/// Every substrate tool name, in definition order.
pub const TOOL_NAMES: [&str; 7] = [
    CONTEXT_TOOL,
    INVOKE_TOOL,
    GRAPH_TOOL,
    TOPIC_REFRESH_TOOL,
    AGENT_TOOL,
    SYSTEM_TOOL,
    PLAYBOOK_TOOL,
];

/// Returns true for the substrate tools (and only those).
#[must_use]
pub fn is_substrate_tool(name: &str) -> bool {
    TOOL_NAMES.contains(&name)
}

fn schema(tool: &str, description: &str, parameters: serde_json::Value) -> mm_llm::ToolSchema {
    mm_llm::ToolSchema {
        name: tool.to_owned(),
        description: description.to_owned(),
        parameters,
    }
}

/// The substrate tool schemas (LLM-facing provider shape).
#[must_use]
pub fn tool_schemas() -> Vec<mm_llm::ToolSchema> {
    vec![
        schema(
            CONTEXT_TOOL,
            "Assemble narrow RDF/XML context for one subsystem operation. Read-only.",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["area", "operation"],
                "properties": {
                    "area": {"type": "string", "description": "Subsystem area: memory, goals, cognition, agent, conversation, identity, user, capabilities"},
                    "operation": {"type": "string", "description": "Operation within the area, e.g. store, recall, create"},
                    "input": {"type": "object", "description": "Operation fields: purpose, memory_type, related, goal"}
                }
            }),
        ),
        schema(
            INVOKE_TOOL,
            "Invoke one module capability with JSON input. Returns the capability result.",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["capability"],
                "properties": {
                    "capability": {"type": "string", "description": "Capability id, e.g. memory.store"},
                    "input": {"type": "object", "description": "Capability input JSON"}
                }
            }),
        ),
        schema(
            GRAPH_TOOL,
            "Scoped graph read, or a confirmed write. Reads return quads; writes require confirm:true.",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["operation", "graph"],
                "properties": {
                    "operation": {"type": "string", "description": "read or write"},
                    "graph": {"type": "string", "description": "Named graph IRI, e.g. urn:mm:graph:memory"},
                    "data": {"type": "object", "description": "Write payload: triples and confirm:true for destructive writes"}
                }
            }),
        ),
        schema(
            TOPIC_REFRESH_TOOL,
            "Derive the current conversation topic from the recent log. No arguments; the tool derives it.",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": [],
                "properties": {}
            }),
        ),
        schema(
            AGENT_TOOL,
            "Create, submit to, inspect, steer, or interrupt an agent session.",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["operation"],
                "properties": {
                    "operation": {"type": "string", "description": "create, submit, inspect, steer, or interrupt"},
                    "session": {"type": "string", "description": "Session id for submit/inspect/steer/interrupt"},
                    "purpose": {"type": "string", "description": "Purpose for create"},
                    "engine": {"type": "string", "description": "Engine for create"},
                    "input": {"type": "object", "description": "Submit payload or steer directive"}
                }
            }),
        ),
        schema(
            SYSTEM_TOOL,
            "Read-only substrate status: capabilities or module-status. Lifecycle needs the operator role.",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["operation"],
                "properties": {
                    "operation": {"type": "string", "description": "capabilities, module-status, or lifecycle"},
                    "module": {"type": "string", "description": "Module id for lifecycle operations"}
                }
            }),
        ),
        schema(
            PLAYBOOK_TOOL,
            "Look up reusable procedures, or propose a new one. consult takes a task description and returns the closest entries; inspect takes a name and returns one entry in full; propose takes a description of completed work and returns a validation report (publishes only on a full pass, requires confirm:true).",
            serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["operation"],
                "properties": {
                    "operation": {"type": "string", "description": "consult, inspect, or propose"},
                    "request": {"type": "string", "description": "consult: short description of the task"},
                    "name": {"type": "string", "description": "inspect: entry name"},
                    "artifacts": {"type": "string", "description": "propose: description of the completed work worth reusing"},
                    "limit": {"type": "integer", "description": "consult: max entries returned, default 5"},
                    "confirm": {"type": "boolean", "description": "propose: must be true to publish to the shared library"}
                }
            }),
        ),
    ]
}

/// The tools in loop-facing [`ResolvedTool`] shape.
#[must_use]
pub fn resolved_tools() -> Vec<ResolvedTool> {
    tool_schemas()
        .into_iter()
        .map(|schema| ResolvedTool {
            name: schema.name,
            description: schema.description,
            parameters: schema.parameters,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_tools_are_frozen() {
        let schemas = tool_schemas();
        assert_eq!(schemas.len(), 7);
        let names: Vec<&str> = schemas.iter().map(|schema| schema.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "context",
                "invoke",
                "graph",
                "topic.refresh",
                "agent",
                "system",
                "playbook"
            ]
        );
        for schema in &schemas {
            assert!(!schema.description.is_empty(), "{}", schema.name);
        }
        assert_eq!(resolved_tools().len(), 7);
        assert!(is_substrate_tool(PLAYBOOK_TOOL));
    }

    #[test]
    fn no_schema_exposes_raw_capabilities() {
        // The model must never see SPARQL, filesystem/loader controls, or
        // raw pointers — only the narrow tools.
        let forbidden = [
            "sparql",
            "filesystem",
            "loader",
            "dlopen",
            "load_library",
            "socket",
            "exec",
            "pointer",
        ];
        let encoded = serde_json::to_string(&tool_schemas())
            .unwrap()
            .to_lowercase();
        for word in forbidden {
            assert!(
                !encoded.contains(word),
                "tool schemas must not expose `{word}`"
            );
        }
    }

    #[test]
    fn topic_refresh_takes_no_arguments() {
        let schemas = tool_schemas();
        let topic = schemas
            .iter()
            .find(|schema| schema.name == TOPIC_REFRESH_TOOL)
            .unwrap();
        assert_eq!(
            topic.parameters["required"],
            serde_json::json!([]),
            "the LLM never supplies the topic string"
        );
    }
}
