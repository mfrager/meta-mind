//! `agent` module: session lifecycle validation over the coordinator.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`. The module validates lifecycle shapes;
//! the runtime owns session records (see `mm-substrate::sessions`) and the
//! coordinator owns execution.
//!
//! Capabilities: `agent.create`, `agent.submit`, `agent.inspect`,
//! `agent.steer`, `agent.interrupt`.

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
        "agent.create" => {
            let purpose = input
                .get("purpose")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if purpose.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            let engine = input
                .get("engine")
                .and_then(|value| value.as_str())
                .unwrap_or("bashkit");
            if !matches!(engine, "bashkit" | "container") {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "requested": true,
                "purpose": purpose.trim(),
                "engine": engine,
            }))
        }
        "agent.submit" | "agent.inspect" | "agent.steer" | "agent.interrupt" => {
            let session = input
                .get("session")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if session.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            if capability == "agent.steer" {
                let directive = input
                    .get("input")
                    .and_then(|value| value.get("directive"))
                    .and_then(|value| value.as_str())
                    .or_else(|| input.get("directive").and_then(|value| value.as_str()))
                    .unwrap_or("");
                if directive.trim().is_empty() {
                    return Err(status::BAD_ARG);
                }
            }
            Ok(serde_json::json!({
                "accepted": true,
                "capability": capability,
                "session": session.trim(),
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
            ("agent.create", "Request an agent session"),
            ("agent.submit", "Submit to an agent session"),
            ("agent.inspect", "Inspect an agent session"),
            ("agent.steer", "Steer an agent session"),
            ("agent.interrupt", "Interrupt an agent session"),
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
    fn create_validates_purpose_and_engine() {
        let value = handle(
            "agent.create",
            &serde_json::json!({"purpose": "Analyze", "engine": "bashkit"}),
        )
        .unwrap();
        assert_eq!(value["requested"], true);
        assert_eq!(
            handle("agent.create", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
        assert_eq!(
            handle(
                "agent.create",
                &serde_json::json!({"purpose": "x", "engine": "vm"})
            )
            .unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn lifecycle_ops_require_a_session() {
        for capability in ["agent.submit", "agent.inspect", "agent.interrupt"] {
            let value = handle(capability, &serde_json::json!({"session": "sess-1"})).unwrap();
            assert_eq!(value["accepted"], true);
            assert_eq!(
                handle(capability, &serde_json::json!({})).unwrap_err(),
                status::BAD_ARG
            );
        }
        assert_eq!(
            handle("agent.steer", &serde_json::json!({"session": "sess-1"})).unwrap_err(),
            status::BAD_ARG,
            "steer without a directive is refused"
        );
    }
}
