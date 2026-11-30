//! `user` module: the primary user as a distinct person.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`; never touches RocksDB, the graph, or the
//! server directly. Graph writes go through the runtime's `graph` tool path.
//!
//! Capabilities: `user.inspect`, `user.update`, `user.preferences`.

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
        "user.inspect" => Ok(serde_json::json!({
            "person": "urn:mm:person:user",
            "role": "primary-user",
            "graph": "urn:mm:graph:user",
        })),
        "user.update" => {
            let name = input
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if name.trim().is_empty() {
                return Err(status::BAD_ARG);
            }
            Ok(serde_json::json!({
                "staged": true,
                "person": "urn:mm:person:user",
                "name": name.trim(),
            }))
        }
        "user.preferences" => Ok(serde_json::json!({
            "person": "urn:mm:person:user",
            "preferences": {},
        })),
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
        let code = register(&table, "user.inspect", "Inspect the user identity fragment");
        if code != status::OK {
            return code;
        }
        let code = register(&table, "user.update", "Stage a user identity update");
        if code != status::OK {
            return code;
        }
        let code = register(&table, "user.preferences", "Read user preferences");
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
    fn inspect_returns_the_person_fragment() {
        let value = handle("user.inspect", &serde_json::json!({})).unwrap();
        assert_eq!(value["person"], "urn:mm:person:user");
        assert_eq!(value["graph"], "urn:mm:graph:user");
    }

    #[test]
    fn update_stages_a_nonblank_name() {
        let value = handle("user.update", &serde_json::json!({"name": "Ada"})).unwrap();
        assert_eq!(value["staged"], true);
        assert_eq!(value["name"], "Ada");
        assert_eq!(
            handle("user.update", &serde_json::json!({"name": "  "})).unwrap_err(),
            status::BAD_ARG
        );
        assert_eq!(
            handle("user.update", &serde_json::json!({})).unwrap_err(),
            status::BAD_ARG
        );
    }

    #[test]
    fn unknown_capabilities_are_not_found() {
        assert_eq!(
            handle("user.nope", &serde_json::json!({})).unwrap_err(),
            status::NOT_FOUND
        );
    }
}
