//! The fixed `request` tool schema and re-exported executor.

use mm_llm::ToolSchema;

pub use crate::tasks::request::RequestTool;

/// The public schema for the bounded delegation tool.
#[must_use]
pub fn request_tool_schema() -> ToolSchema {
    ToolSchema {
        name: "request".into(),
        description: "Delegate one bounded task to a configured model profile. \
             Supply a task, optional context, desired output shape, and optional model profile. \
             Use it for complex reasoning, research, or specialized analysis."
            .into(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "task": {"type": "string"},
                "context": {"type": "string"},
                "output": {"type": "string"},
                "model": {"type": "string"}
            },
            "required": ["task"],
            "additionalProperties": false
        }),
    }
}
