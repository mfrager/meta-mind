//! `conversation` module: history, tail, and the topic-refresh hook.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`. The real topic derivation lives in the
//! host (`mm-context::refresh_topic`, called via the `topic.refresh` tool);
//! `conversation.topic_refresh` here only validates the empty-input contract
//! and reports the delegation so the capability graph is complete.
//!
//! Capabilities: `conversation.append`, `conversation.tail`,
//! `conversation.topic_refresh`.

use std::sync::OnceLock;

use mm_plugin_abi::{
    catch_unwind_status, parse_invoke, status, write_response, MmHostApi, MmPluginApi, MmRequest,
    MmResponse,
};

static HOST: OnceLock<MmHostApi> = OnceLock::new();

fn register(host: &MmHostApi, name: &str, help: &str) -> i32 {
    (host.register_capability)(name.as_ptr(), name.len(), help.as_ptr(), help.len())
}

/// Pure capability logic (unit-tested without FFI).
fn handle(capability: &str, input: &serde_json::Value) -> Result<serde_json::Value, i32> {
    match capability {
        "conversation.append" => {
            let role = input
                .get("role")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let text = input
                .get("text")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if !matches!(role, "user" | "assistant") {
                return Err(status::BAD_ARG);
            }
            if text.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "appended": true,
                "role": role,
                "chars": text.chars().count(),
            }))
        }
        "conversation.tail" => {
            let limit = input
                .get("limit")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(12);
            if limit == 0 || limit > 100 {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "limit": limit,
                "note": "tail is read from agentstream by the host",
            }))
        }
        "conversation.topic_refresh" => {
            // The host owns derivation (secondary LLM call with tools
            // disabled). The module only affirms the empty-input contract.
            if !input.is_null() && input != &serde_json::json!({}) {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "delegated": "topic.refresh",
                "note": "the host derives the topic from the conversation tail",
            }))
        }
        _ => Err(status::NOT_FOUND),
    }
}

extern "C" fn plugin_initialize(host: *const MmHostApi) -> i32 {
    catch_unwind_status(|| {
        if host.is_null() {
            return status::BAD_ARG;
        }
        // SAFETY: the host passes a valid, non-null `MmHostApi` for the
        // duration of the call (null checked above). Copy once, never retain
        // the raw pointer. Single audited `unsafe` block in the module.
        let table = unsafe { *host };
        let _ = HOST.set(table);
        let code = register(&table, "conversation.append", "Append a conversation message");
        if code != status::OK {
            return code;
        }
        let code = register(&table, "conversation.tail", "Read the conversation tail");
        if code != status::OK {
            return code;
        }
        let code = register(
            &table,
            "conversation.topic_refresh",
            "Derive the current topic (LLM tool topic.refresh dispatches here in Phase 5)",
        );
        if code != status::OK {
            return code;
        }
        status::OK
    })
}

extern "C" fn plugin_invoke(req: *const MmRequest, resp: *mut MmResponse) -> i32 {
    catch_unwind_status(|| {
        let parsed = match parse_invoke(req) {
            Ok(parsed) => parsed,
            Err(code) => return code,
        };
        let value = match handle(&parsed.capability, &parsed.input) {
            Ok(value) => value,
            Err(code) => return code,
        };
        let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
        write_response(resp, &bytes)
    })
}

extern "C" fn plugin_shutdown() {}

extern "C" fn plugin_release(ptr: *mut u8, len: usize) {
    mm_plugin_abi::free_buffer(ptr, len);
}

static API: MmPluginApi = MmPluginApi {
    abi_version: mm_plugin_abi::ABI_VERSION,
    initialize: plugin_initialize,
    invoke: plugin_invoke,
    shutdown: plugin_shutdown,
    release: plugin_release,
};

mm_plugin_abi::export_entry!(API);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_freeze_matches_host() {
        assert_eq!(API.abi_version, mm_plugin_abi::ABI_VERSION);
    }

    #[test]
    fn append_validates_role_and_text() {
        let value = handle(
            "conversation.append",
            &serde_json::json!({"role": "user", "text": "hello"}),
        )
        .unwrap();
        assert_eq!(value["appended"], true);
        assert_eq!(
            handle(
                "conversation.append",
                &serde_json::json!({"role": "system", "text": "hi"})
            )
            .unwrap_err(),
            status::BAD_ARG
        );
        assert_eq!(
            handle(
                "conversation.append",
                &serde_json::json!({"role": "user", "text": "  "})
            )
            .unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn tail_bounds_the_limit() {
        let value = handle("conversation.tail", &serde_json::json!({})).unwrap();
        assert_eq!(value["limit"], 12);
        assert_eq!(
            handle("conversation.tail", &serde_json::json!({"limit": 0})).unwrap_err(),
            status::BAD_ARG
        );
        assert_eq!(
            handle("conversation.tail", &serde_json::json!({"limit": 500})).unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn topic_refresh_affirms_the_empty_input_contract() {
        let value = handle("conversation.topic_refresh", &serde_json::json!({})).unwrap();
        assert_eq!(value["delegated"], "topic.refresh");
        assert_eq!(
            handle(
                "conversation.topic_refresh",
                &serde_json::json!({"topic": "supplied"})
            )
            .unwrap_err(),
            status::BAD_ARG,
            "the LLM must never supply the topic string"
        );
    }
}
