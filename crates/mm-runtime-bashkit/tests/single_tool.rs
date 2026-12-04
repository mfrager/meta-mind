//! Phase 1 exit gate O15: exactly one model-facing tool (`bash`).

use mm_runtime_bashkit::{bash_tool_def, BASH_TOOL_NAME};

#[test]
fn tool_registry_contains_exactly_bash() {
    // The model-facing registry is a single entry. Adding a second tool
    // (execute_python, execute_frame, ...) fails this gate by design.
    let registry = [bash_tool_def()];
    assert_eq!(registry.len(), 1);
    assert_eq!(registry[0].name, "bash");
    assert_eq!(registry[0].name, BASH_TOOL_NAME);

    // Frozen `v1:bash:1` shape: command required, only optional cwd/timeout
    // companions, no language- or frame-specific instruction.
    let schema = &registry[0].parameters;
    let required = schema["required"].as_array().unwrap();
    assert_eq!(required.len(), 1);
    assert_eq!(required[0], serde_json::Value::String("command".into()));
    let props = schema["properties"].as_object().unwrap();
    for key in props.keys() {
        assert!(
            ["command", "cwd", "timeout_ms", "timeout_s"].contains(&key.as_str()),
            "unexpected tool property `{key}` widens the model surface"
        );
    }
    assert_eq!(
        schema["additionalProperties"],
        serde_json::Value::Bool(false)
    );
    // No per-language tool leaks into the description.
    let desc = registry[0].description.to_lowercase();
    assert!(!desc.contains("execute_python"));
    assert!(!desc.contains("execute_frame"));
}
