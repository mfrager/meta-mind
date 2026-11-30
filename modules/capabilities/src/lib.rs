//! `capabilities` module: list, resolve, describe.
//!
//! Independent crate (excluded from the workspace). Links only
//! `mm-plugin-abi` + `serde_json`. The registry of record lives in the host
//! (`mm-sharedlib::Registry`, surfaced via the `system` tool); this module
//! carries the static design-§2 capability table so the graph is complete
//! even before any registry query.
//!
//! Capabilities: `capabilities.list`, `capabilities.resolve`,
//! `capabilities.describe`.

use std::sync::OnceLock;

use mm_plugin_abi::{
    catch_unwind_status, parse_invoke, status, write_response, MmHostApi, MmPluginApi, MmRequest,
    MmResponse,
};

static HOST: OnceLock<MmHostApi> = OnceLock::new();

fn register(host: &MmHostApi, name: &str, help: &str) -> i32 {
    (host.register_capability)(name.as_ptr(), name.len(), help.as_ptr(), help.len())
}

/// Static design-§2 capability table: `(capability, owner, help)`.
const TABLE: &[(&str, &str, &str)] = &[
    ("identity.inspect", "identity", "Inspect the Being identity fragment"),
    ("identity.update", "identity", "Stage a Being identity update"),
    ("user.inspect", "user", "Inspect the user identity fragment"),
    ("user.update", "user", "Stage a user identity update"),
    ("user.preferences", "user", "Read user preferences"),
    ("conversation.append", "conversation", "Append a conversation message"),
    ("conversation.tail", "conversation", "Read the conversation tail"),
    (
        "conversation.topic_refresh",
        "conversation",
        "Derive the current topic",
    ),
    ("memory.store", "memory", "Store a memory"),
    ("memory.recall", "memory", "Recall memories"),
    ("memory.consolidate", "memory", "Consolidate memories"),
    ("memory.associate", "memory", "Associate memories"),
    ("goals.create", "goals", "Create a goal"),
    ("goals.complete", "goals", "Complete a goal"),
    ("goals.prioritize", "goals", "Prioritize goals"),
    ("goals.progress", "goals", "Record goal progress"),
    ("cognition.evaluate", "cognition", "Evaluate a question"),
    ("cognition.principles", "cognition", "List reasoning principles"),
    ("agent.create", "agent", "Request an agent session"),
    ("agent.submit", "agent", "Submit to an agent session"),
    ("agent.inspect", "agent", "Inspect an agent session"),
    ("agent.steer", "agent", "Steer an agent session"),
    ("agent.interrupt", "agent", "Interrupt an agent session"),
    ("capabilities.list", "capabilities", "List all capabilities"),
    ("capabilities.resolve", "capabilities", "Resolve a capability owner"),
    ("capabilities.describe", "capabilities", "Describe a capability"),
];

/// Pure capability logic (unit-tested without FFI).
fn handle(capability: &str, input: &serde_json::Value) -> Result<serde_json::Value, i32> {
    match capability {
        "capabilities.list" => Ok(serde_json::json!({
            "capabilities": TABLE.iter().map(|(name, owner, help)| {
                serde_json::json!({"capability": name, "owner": owner, "help": help})
            }).collect::<Vec<_>>(),
        })),
        "capabilities.resolve" => {
            let name = input
                .get("capability")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            match TABLE.iter().find(|(entry, _, _)| *entry == name) {
                Some((_, owner, _)) => Ok(serde_json::json!({
                    "capability": name,
                    "owner": owner,
                })),
                None => Err(status::NOT_FOUND),
            }
        }
        "capabilities.describe" => {
            let name = input
                .get("capability")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            match TABLE.iter().find(|(entry, _, _)| *entry == name) {
                Some((_, owner, help)) => Ok(serde_json::json!({
                    "capability": name,
                    "owner": owner,
                    "help": help,
                })),
                None => Err(status::NOT_FOUND),
            }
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
        let code = register(&table, "capabilities.list", "List all capabilities");
        if code != status::OK {
            return code;
        }
        let code = register(&table, "capabilities.resolve", "Resolve a capability owner");
        if code != status::OK {
            return code;
        }
        let code = register(&table, "capabilities.describe", "Describe a capability");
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
    fn list_covers_every_design_capability() {
        let value = handle("capabilities.list", &serde_json::json!({})).unwrap();
        // 2 identity + 3 user + 3 conversation + 4 memory + 4 goals +
        // 2 cognition + 5 agent + 3 self = 26.
        assert_eq!(value["capabilities"].as_array().unwrap().len(), 26);
    }

    #[test]
    fn resolve_and_describe_round_trip() {
        let resolved = handle(
            "capabilities.resolve",
            &serde_json::json!({"capability": "memory.store"}),
        )
        .unwrap();
        assert_eq!(resolved["owner"], "memory");
        let described = handle(
            "capabilities.describe",
            &serde_json::json!({"capability": "topic.refresh"}),
        )
        .unwrap_err();
        // `topic.refresh` is the LLM tool, not a module capability.
        assert_eq!(described, status::NOT_FOUND);
        assert_eq!(
            handle(
                "capabilities.resolve",
                &serde_json::json!({"capability": "bogus.cap"})
            )
            .unwrap_err(),
            status::NOT_FOUND
        );
    }
}
