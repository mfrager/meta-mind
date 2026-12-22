//! The `data` tool: flat `items[]` batch of `set` and `delete` operations.

use std::sync::Arc;
use std::time::Instant;

use mm_llm::ToolSchema;
use serde_json::{json, Map, Value};

use crate::config::KNOWN_DATA_ROOTS;
use crate::runtime::{
    DataBatchItem, DataStore, ToolResult, ToolsExecute,
};

/// The exact design5 schema for the `data` tool.
#[must_use]
pub fn data_tool_schema() -> ToolSchema {
    let roots = KNOWN_DATA_ROOTS.join(", ");
    ToolSchema {
        name: "data".into(),
        description: format!(
            "Create, update, or delete persistent hierarchical information. \
             Paths use dots, not slashes (for example conversation.topic). \
             Allowed roots: {roots}."
        ),
        parameters: json!({
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "op": {"type": "string", "enum": ["set", "delete"]},
                            "path": {"type": "string"},
                            "value": {"type": "string"}
                        },
                        "required": ["op", "path"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["items"],
            "additionalProperties": false
        }),
    }
}

/// Data tool executor over the `DataStore` face.
pub struct DataTools {
    store: Arc<dyn DataStore>,
}

impl DataTools {
    #[must_use]
    pub fn new(store: Arc<dyn DataStore>) -> Self {
        Self { store }
    }

    fn run(&self, arguments: &str, deadline: Option<Instant>) -> ToolResult {
        if let Some(limit) = deadline {
            if Instant::now() >= limit {
                return ToolResult::failure("timeout: command deadline passed");
            }
        }
        let parsed = match serde_json::from_str::<Value>(arguments) {
            Ok(value) => value,
            Err(error) => {
                return ToolResult::failure(failure_json(
                    &format!("arguments are not JSON: {error}"),
                    None,
                    None,
                ));
            }
        };
        let items = match parse_items(&parsed) {
            Ok(items) => items,
            Err((error, path)) => {
                return ToolResult::failure(failure_json(&error, None, path.as_deref()));
            }
        };
        match self.store.apply(&items) {
            Ok(result) if result.ok => {
                let results: Vec<Value> = items
                    .iter()
                    .map(|item| match item {
                        DataBatchItem::Set { key, .. } => {
                            json!({"op": "set", "path": key, "ok": true})
                        }
                        DataBatchItem::Delete { key } => {
                            json!({"op": "delete", "path": key, "ok": true})
                        }
                    })
                    .collect();
                ToolResult::success(
                    json!({
                        "ok": true,
                        "results": results,
                        "revision": result.revision,
                    })
                    .to_string(),
                )
            }
            Ok(result) => {
                let error = result
                    .error
                    .unwrap_or_else(|| "data batch failed".to_string());
                ToolResult::failure(failure_json(
                    &error,
                    result.failed_index,
                    result.path.as_deref(),
                ))
            }
            Err(error) => ToolResult::failure(failure_json(&error.to_string(), None, None)),
        }
    }
}

impl ToolsExecute for DataTools {
    fn execute(&self, name: &str, arguments: &str, deadline: Option<Instant>) -> ToolResult {
        if name != "data" {
            return ToolResult::failure(format!("unknown tool `{name}`"));
        }
        self.run(arguments, deadline)
    }
}

fn failure_json(error: &str, failed_index: Option<usize>, path: Option<&str>) -> String {
    let mut map = Map::new();
    map.insert("ok".into(), json!(false));
    map.insert("error".into(), json!(error));
    if let Some(index) = failed_index {
        map.insert("failed_index".into(), json!(index));
    }
    if let Some(path) = path {
        map.insert("path".into(), json!(path));
    }
    Value::Object(map).to_string()
}

fn parse_items(value: &Value) -> Result<Vec<DataBatchItem>, (String, Option<String>)> {
    let Some(object) = value.as_object() else {
        return Err(("arguments must be a JSON object".into(), None));
    };
    for key in object.keys() {
        if key != "items" {
            return Err((format!("unknown field `{key}`"), None));
        }
    }
    let items = object
        .get("items")
        .ok_or_else(|| ("missing field `items`".to_string(), None))?;
    let items = items
        .as_array()
        .ok_or_else(|| ("`items` must be an array".to_string(), None))?;
    let mut parsed = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(item_object) = item.as_object() else {
            return Err((
                format!("item {index} must be an object"),
                None,
            ));
        };
        for key in item_object.keys() {
            if !matches!(key.as_str(), "op" | "path" | "value") {
                return Err((format!("unknown field `{key}` in item {index}"), None));
            }
        }
        let path = item_object
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| (format!("item {index} needs a string field `path`"), None))?
            .to_string();
        let op = item_object
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                (
                    format!("item {index} needs a string field `op`"),
                    Some(path.clone()),
                )
            })?;
        let value_field = item_object.get("value");
        if let Some(value_field) = value_field {
            if !value_field.is_string() {
                return Err((
                    format!("item {index} field `value` must be a string"),
                    Some(path),
                ));
            }
        }
        match op {
            "set" => {
                let value = value_field
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        (
                            format!("item {index} needs `value` for set"),
                            Some(path.clone()),
                        )
                    })?;
                parsed.push(DataBatchItem::Set {
                    key: path,
                    value: value.to_string(),
                });
            }
            "delete" => parsed.push(DataBatchItem::Delete { key: path }),
            other => {
                return Err((
                    format!("item {index} has unknown op `{other}`"),
                    Some(path),
                ));
            }
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_matches_design5_shape() {
        let schema = data_tool_schema();
        assert_eq!(schema.name, "data");
        assert_eq!(schema.parameters["additionalProperties"], false);
        assert_eq!(schema.parameters["required"], json!(["items"]));
        assert_eq!(
            schema.parameters["properties"]["items"]["items"]["additionalProperties"],
            false
        );
        assert!(schema.description.contains("dots"));
    }

    #[test]
    fn unknown_fields_are_rejected_by_parser() {
        let error = parse_items(&json!({"items": [], "extra": 1})).unwrap_err();
        assert!(error.0.contains("unknown field"));
        let error = parse_items(&json!({
            "items": [{"op": "set", "path": "user.name", "value": "Ada", "extra": 1}]
        }))
        .unwrap_err();
        assert!(error.0.contains("unknown field"));
    }
}
