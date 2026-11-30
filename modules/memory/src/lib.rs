//! `memory` module: store, recall, consolidate, associate.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`. This crate validates shapes and stages
//! results; durable graph writes go through the runtime's `graph` tool path
//! under permission checks.
//!
//! Capabilities: `memory.store`, `memory.recall`, `memory.consolidate`,
//! `memory.associate`.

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
        "memory.store" => {
            let content = input
                .get("content")
                .and_then(|value| value.as_str())
                .or_else(|| input.get("text").and_then(|value| value.as_str()))
                .unwrap_or("");
            if content.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            let memory_type = input
                .get("memory_type")
                .and_then(|value| value.as_str())
                .unwrap_or("episodic");
            Ok(serde_json::json!({
                "stored": true,
                "graph": "urn:mm:graph:memory",
                "memory_type": memory_type,
                "chars": content.chars().count(),
            }))
        }
        "memory.recall" => {
            let query = input
                .get("query")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if query.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "query": query.trim(),
                "results": [],
                "note": "recall ranking is computed by the host context provider",
            }))
        }
        "memory.consolidate" => Ok(serde_json::json!({
            "consolidated": true,
            "graph": "urn:mm:graph:memory",
        })),
        "memory.associate" => {
            let id = input
                .get("id")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if id.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "associated": true,
                "id": id.trim(),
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
        for (name, help) in [
            ("memory.store", "Store a memory"),
            ("memory.recall", "Recall memories"),
            ("memory.consolidate", "Consolidate memories"),
            ("memory.associate", "Associate memories"),
        ] {
            let code = register(&table, name, help);
            if code != status::OK {
                return code;
            }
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
    fn store_requires_content() {
        let value = handle(
            "memory.store",
            &serde_json::json!({"content": "a decision", "memory_type": "episodic"}),
        )
        .unwrap();
        assert_eq!(value["stored"], true);
        assert_eq!(value["graph"], "urn:mm:graph:memory");
        assert_eq!(
            handle("memory.store", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn recall_requires_a_query() {
        let value = handle("memory.recall", &serde_json::json!({"query": "decisions"})).unwrap();
        assert_eq!(value["query"], "decisions");
        assert_eq!(
            handle("memory.recall", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn associate_requires_an_id() {
        assert!(
            handle("memory.associate", &serde_json::json!({"id": "m1"}))
                .unwrap()["associated"]
                == true
        );
        assert_eq!(
            handle("memory.associate", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
    }
}
