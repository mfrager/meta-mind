//! `goals` module: create, complete, prioritize, progress.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`. Durable graph writes go through the
//! runtime's `graph` tool path under permission checks.
//!
//! Capabilities: `goals.create`, `goals.complete`, `goals.prioritize`,
//! `goals.progress`.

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
        "goals.create" => {
            let title = input
                .get("title")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if title.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "created": true,
                "goal": title.trim(),
                "graph": "urn:mm:graph:goals",
            }))
        }
        "goals.complete" => {
            let goal = input
                .get("goal")
                .and_then(|value| value.as_str())
                .or_else(|| input.get("id").and_then(|value| value.as_str()))
                .unwrap_or("");
            if goal.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "completed": true,
                "goal": goal.trim(),
            }))
        }
        "goals.prioritize" => {
            let order = input.get("order").and_then(serde_json::Value::as_array);
            Ok(serde_json::json!({
                "prioritized": true,
                "count": order.map(|items| items.len()).unwrap_or(0),
            }))
        }
        "goals.progress" => {
            let goal = input
                .get("goal")
                .and_then(|value| value.as_str())
                .or_else(|| input.get("id").and_then(|value| value.as_str()))
                .unwrap_or("");
            if goal.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            if let Some(progress) = input.get("progress") {
                let valid = progress.as_u64().is_some_and(|value| value <= 100)
                    || progress.as_str().is_some();
                if !valid {
                    return Err(status::BAD_ARG);
                }
            }
            Ok(serde_json::json!({
                "recorded": true,
                "goal": goal.trim(),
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
            ("goals.create", "Create a goal"),
            ("goals.complete", "Complete a goal"),
            ("goals.prioritize", "Prioritize goals"),
            ("goals.progress", "Record goal progress"),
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
    fn create_and_complete_round_trip() {
        let created =
            handle("goals.create", &serde_json::json!({"title": "Ship Phase 5"})).unwrap();
        assert_eq!(created["created"], true);
        let done =
            handle("goals.complete", &serde_json::json!({"goal": "Ship Phase 5"})).unwrap();
        assert_eq!(done["completed"], true);
        assert_eq!(
            handle("goals.create", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
        assert_eq!(
            handle("goals.complete", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn progress_validates_bounds() {
        assert!(
            handle(
                "goals.progress",
                &serde_json::json!({"goal": "g", "progress": 50})
            )
            .unwrap()["recorded"]
                == true
        );
        assert_eq!(
            handle(
                "goals.progress",
                &serde_json::json!({"goal": "g", "progress": 500})
            )
            .unwrap_err(),
            status::BAD_ARG
        );
    }
}
