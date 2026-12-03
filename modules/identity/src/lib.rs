//! `identity` demo module: proves the native C ABI boundary.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`; never touches RocksDB, the graph, or the
//! server directly. All graph access arrives via host callbacks (v1: stubs).
//!
//! Capabilities: `identity.inspect`, `identity.update`.

use std::sync::OnceLock;

use mm_plugin_abi::{
    catch_unwind_status, parse_invoke, status, write_response, MmHostApi, MmPluginApi, MmRequest,
    MmResponse,
};

static HOST: OnceLock<MmHostApi> = OnceLock::new();

fn register(host: &MmHostApi, name: &str, help: &str) -> i32 {
    (host.register_capability)(name.as_ptr(), name.len(), help.as_ptr(), help.len())
}

extern "C" fn plugin_initialize(host: *const MmHostApi) -> i32 {
    catch_unwind_status(|| {
        if host.is_null() {
            return status::BAD_ARG;
        }
        // SAFETY: the host passes a valid, non-null `MmHostApi` for the
        // duration of the call (null checked above). We copy the table
        // (`MmHostApi` is `Copy`) and never retain the raw pointer. This is
        // the single audited `unsafe` block in the module.
        let table = unsafe { *host };
        let _ = HOST.set(table);
        let code = register(
            &table,
            "identity.inspect",
            "Inspect the Being identity fragment",
        );
        if code != status::OK {
            return code;
        }
        register(&table, "identity.update", "Stage a Being identity update")
    })
}

extern "C" fn plugin_invoke(req: *const MmRequest, resp: *mut MmResponse) -> i32 {
    catch_unwind_status(|| {
        let parsed = match parse_invoke(req) {
            Ok(parsed) => parsed,
            Err(code) => return code,
        };
        let value = match parsed.capability.as_str() {
            // Stub response: this demo module cannot see server configuration,
            // so it must not present a placeholder as a configured name.
            "identity.inspect" => serde_json::json!({
                "being": "urn:mm:being:self",
                "name": null,
                "identityStatus": "active",
                "graph": "urn:mm:graph:identity",
            }),
            "identity.update" => {
                let name = parsed
                    .input
                    .get("name")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                if name.trim().is_empty() {
                    return status::BAD_ARG;
                }
                serde_json::json!({
                    "staged": true,
                    "being": "urn:mm:being:self",
                    "name": name,
                })
            }
            _ => return status::NOT_FOUND,
        };
        let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
        write_response(resp, &bytes)
    })
}

extern "C" fn plugin_shutdown() {
    // No state to release in the demo; the host drops the library handle.
}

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

/// Returns the host table (for unit tests inside the module crate).
#[cfg(test)]
fn test_host() -> Option<&'static MmHostApi> {
    HOST.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_freeze_matches_host() {
        assert_eq!(API.abi_version, 1);
        assert!(test_host().is_none());
    }
}
