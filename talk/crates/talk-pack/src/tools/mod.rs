//! Tool registry: `bash`, `data`, and `request` in fixed order.

pub mod bash;
pub mod data;
pub mod process;
pub mod request;
pub mod shell;

use std::sync::Arc;
use std::time::Instant;

use mm_llm::ToolSchema;
use serde_json::Value;

use crate::bash::BashTools;
use crate::runtime::{ToolResult, ToolsExecute};

pub use bash::{bash_tool_schema, BashTools as BashTool};
pub use data::{data_tool_schema, DataTools};
pub use process::{execute_kill, execute_ps};
pub use request::{request_tool_schema, RequestTool};
pub use shell::ShellRunner;

/// Fixed order of public action tools for this phase. Later phases append
/// `request` after these entries; the hidden `frame` control is never public.
pub const PUBLIC_TOOL_ORDER: &[&str] = &["bash", "data", "request"];

/// The public tool schemas in fixed order.
#[must_use]
pub fn tool_schemas() -> Vec<ToolSchema> {
    vec![bash_tool_schema(), data_tool_schema(), request_tool_schema()]
}

/// The hidden `frame` control schema. It is internal to the runtime and is
/// never shown as a public action tool.
#[must_use]
pub fn frame_control_schema() -> ToolSchema {
    ToolSchema {
        name: "frame".into(),
        description: "Internal conversational frame control. Update the current \
             working goal, known facts, missing items, next action, and plan."
            .into(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "mode": {
                    "type": "string",
                    "enum": ["new_frame", "continue_frame", "interrupt_frame"]
                },
                "frame_id": {"type": "string"},
                "goal": {"type": "string"},
                "status": {
                    "type": "string",
                    "enum": [
                        "active", "waiting", "ready", "executing",
                        "suspended", "completed", "cancelled"
                    ]
                },
                "known": {"type": "array"},
                "missing": {"type": "array", "items": {"type": "string"}},
                "next": {},
                "plan": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["mode"],
            "additionalProperties": false
        }),
    }
}

/// Dispatches the model-facing tools in fixed order: `bash`, then `data`.
pub struct ToolsDispatcher {
    bash: Arc<BashTools>,
    data: Arc<DataTools>,
    request: Option<Arc<RequestTool>>,
}

impl ToolsDispatcher {
    #[must_use]
    pub fn new(bash: Arc<BashTools>, data: Arc<DataTools>) -> Self {
        Self {
            bash,
            data,
            request: None,
        }
    }

    /// Attach the request tool in fixed order after `bash` and `data`.
    #[must_use]
    pub fn with_request(mut self, request: Arc<RequestTool>) -> Self {
        self.request = Some(request);
        self
    }
}

impl ToolsExecute for ToolsDispatcher {
    fn execute(&self, name: &str, arguments: &str, deadline: Option<Instant>) -> ToolResult {
        match name {
            "bash" => ToolsExecute::execute(self.bash.as_ref(), "bash", arguments, deadline),
            "data" => ToolsExecute::execute(self.data.as_ref(), "data", arguments, deadline),
            "request" => match &self.request {
                Some(request) => request.execute_request(arguments, deadline),
                None => ToolResult::failure("request tool is not available"),
            },
            _ => ToolResult::failure(format!("unknown tool `{name}`")),
        }
    }
}

/// Short, value-free tool summary for public tool events.
#[must_use]
pub fn tool_command_summary(name: &str, arguments: &str) -> String {
    if name == "request" {
        if let Ok(value) = serde_json::from_str::<Value>(arguments) {
            if let Some(task) = value.get("task").and_then(Value::as_str) {
                return task.chars().take(200).collect();
            }
        }
        return "request".into();
    }
    if name == "data" {
        if let Ok(value) = serde_json::from_str::<Value>(arguments) {
            if let Some(items) = value.get("items").and_then(Value::as_array) {
                return format!("data: {} items", items.len());
            }
        }
        return "data".into();
    }
    serde_json::from_str::<Value>(arguments)
        .ok()
        .and_then(|value| {
            value
                .get("command")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| arguments.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_tool_order_is_bash_data_request() {
        let names: Vec<String> = tool_schemas().into_iter().map(|schema| schema.name).collect();
        assert_eq!(
            names,
            vec!["bash".to_string(), "data".to_string(), "request".to_string()]
        );
        assert_eq!(PUBLIC_TOOL_ORDER, &["bash", "data", "request"]);
        assert!(!names.iter().any(|name| name == "frame"));
    }
}
