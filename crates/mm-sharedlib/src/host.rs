//! Minimal scoped host API table passed to `initialize`.
//!
//! v1 exposes: `log`, `graph_read` (stub returning an empty result scoped to
//! the manifest graphs), `register_capability`, `get_config` (stub), and
//! `publish_event` (log-only). `graph_write` is deliberately absent: writes
//! go through the runtime's future `graph` tool path with permission checks.

use std::cell::RefCell;

use mm_plugin_abi::{read_bytes, status, write_response, MmHostApi, MmResponse};

thread_local! {
    /// Capabilities registered during the current `initialize` call.
    static PENDING_CAPABILITIES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// Module id currently being initialized (for scoped validation).
    static CURRENT_MODULE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Begins an `initialize` session for `module_id`, clearing pending state.
pub fn begin_initialize(module_id: &str) {
    PENDING_CAPABILITIES.with(|pending| pending.borrow_mut().clear());
    CURRENT_MODULE.with(|current| *current.borrow_mut() = Some(module_id.to_owned()));
}

/// Drains capabilities registered during `initialize`.
pub fn drain_pending() -> Vec<(String, String)> {
    PENDING_CAPABILITIES.with(|pending| std::mem::take(&mut *pending.borrow_mut()))
}

/// Ends the `initialize` session.
pub fn end_initialize() {
    CURRENT_MODULE.with(|current| *current.borrow_mut() = None);
    PENDING_CAPABILITIES.with(|pending| pending.borrow_mut().clear());
}

fn read_str(ptr: *const u8, len: usize) -> Option<String> {
    read_bytes(ptr, len)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .map(str::to_owned)
}

extern "C" fn host_log(level: u32, msg_ptr: *const u8, msg_len: usize) -> i32 {
    let Some(msg) = read_str(msg_ptr, msg_len) else {
        return status::BAD_ARG;
    };
    match level {
        0 => tracing::error!(target: "mm_plugin", "{msg}"),
        1 => tracing::warn!(target: "mm_plugin", "{msg}"),
        2 => tracing::info!(target: "mm_plugin", "{msg}"),
        _ => tracing::debug!(target: "mm_plugin", "{msg}"),
    }
    status::OK
}

extern "C" fn host_graph_read(
    graph_ptr: *const u8,
    graph_len: usize,
    query_ptr: *const u8,
    query_len: usize,
    out: *mut MmResponse,
) -> i32 {
    let (Some(_graph), Some(_query)) = (
        read_str(graph_ptr, graph_len),
        read_str(query_ptr, query_len),
    ) else {
        return status::BAD_ARG;
    };
    // v1 stub: scoped reads are served by the runtime's context assembler in
    // Phase 4. Modules must not depend on live graph data yet.
    let body = serde_json::json!({"items": [], "scoped": true}).to_string();
    write_response(out, body.as_bytes())
}

extern "C" fn host_register_capability(
    name_ptr: *const u8,
    name_len: usize,
    help_ptr: *const u8,
    help_len: usize,
) -> i32 {
    let (Some(name), Some(help)) = (read_str(name_ptr, name_len), read_str(help_ptr, help_len))
    else {
        return status::BAD_ARG;
    };
    if name.trim().is_empty() || !name.contains('.') {
        return status::BAD_ARG;
    }
    PENDING_CAPABILITIES.with(|pending| pending.borrow_mut().push((name, help)));
    status::OK
}

extern "C" fn host_get_config(key_ptr: *const u8, key_len: usize, out: *mut MmResponse) -> i32 {
    let Some(_key) = read_str(key_ptr, key_len) else {
        return status::BAD_ARG;
    };
    let body = serde_json::json!({"value": null}).to_string();
    write_response(out, body.as_bytes())
}

extern "C" fn host_publish_event(
    type_ptr: *const u8,
    type_len: usize,
    payload_ptr: *const u8,
    payload_len: usize,
) -> i32 {
    let (Some(event_type), Some(_payload)) = (
        read_str(type_ptr, type_len),
        read_str(payload_ptr, payload_len),
    ) else {
        return status::BAD_ARG;
    };
    if event_type.trim().is_empty() {
        return status::BAD_ARG;
    }
    status::OK
}

/// Returns the static host API table passed to every module's `initialize`.
#[must_use]
pub fn host_api_table() -> MmHostApi {
    MmHostApi {
        version: 1,
        log: host_log,
        graph_read: host_graph_read,
        register_capability: host_register_capability,
        get_config: host_get_config,
        publish_event: host_publish_event,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_collects_pending() {
        begin_initialize("identity");
        let name = b"identity.inspect";
        let help = b"Inspect identity";
        let code = host_register_capability(name.as_ptr(), name.len(), help.as_ptr(), help.len());
        assert_eq!(code, status::OK);
        let pending = drain_pending();
        assert_eq!(
            pending,
            vec![("identity.inspect".to_owned(), "Inspect identity".to_owned())]
        );
        end_initialize();
    }

    #[test]
    fn null_host_args_are_rejected() {
        assert_eq!(
            host_register_capability(std::ptr::null(), 4, b"h".as_ptr(), 1),
            status::BAD_ARG
        );
        assert_eq!(host_log(2, std::ptr::null(), 10), status::BAD_ARG);
    }
}
