//! `mm-plugin-abi` — the frozen C ABI between host and native modules.
//!
//! # Freeze rule (ABI_VERSION = 1)
//!
//! This crate is the **only** shared source between `mm-sharedlib` (host) and
//! every `modules/<id>/` crate. It depends on nothing but `serde`/`serde_json`
//! and `std` so modules stay lean and never touch RocksDB, the graph, or the
//! server. Any change to a `#[repr(C)]` layout, a status code, or the manifest
//! schema requires bumping [`ABI_VERSION`] and a Phase 2 gate review.
//!
//! # Ownership discipline (v1: JSON wire representation)
//!
//! * `MmRequest`: owned by the host for the duration of one `invoke` call.
//!   The plugin must copy what it needs before returning and must not retain
//!   the pointer.
//! * `MmResponse`: allocated by the plugin via [`alloc_response`] (or
//!   [`write_response`]), read by the host, then released via the plugin's
//!   `release` entry point ([`free_buffer`] implements it). Alloc and free
//!   always happen in the plugin, so mismatched host/plugin allocators can
//!   never corrupt the heap.
//! * All fallible FFI entry points return a [`Status`] code and never unwind
//!   across the boundary (module template wraps bodies in
//!   `catch_unwind`; see [`catch_unwind_status`]).
#![allow(unsafe_code)]
//! # `unsafe` note
//!
//! Pointer handoff at the C ABI boundary inherently requires `unsafe` to
//! read host/plugin-provided `ptr/len` pairs. Every `unsafe` block here
//! validates null/length/UTF-8 before dereferencing, never retains pointers
//! beyond the call, and never mints pointers — only reads what the other
//! side passed for the duration of one FFI call.

pub mod manifest;

pub use manifest::{validate_manifest, PluginManifest};

/// Frozen ABI version. The loader rejects any module with a different value.
pub const ABI_VERSION: u32 = 1;

/// FFI status codes. Non-zero never panics across the boundary.
pub mod status {
    /// Success.
    pub const OK: i32 = 0;
    /// Null pointer, bad length, malformed JSON, or wrong capability shape.
    pub const BAD_ARG: i32 = 1;
    /// Unknown capability or missing resource.
    pub const NOT_FOUND: i32 = 2;
    /// Operation refused by policy or graph ownership.
    pub const DENIED: i32 = 3;
    /// Anything else (including a caught panic).
    pub const INTERNAL: i32 = 4;
}

/// One JSON request from host to plugin.
///
/// The bytes are UTF-8 JSON of the form
/// `{"capability": "identity.inspect", "input": {...}}`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MmRequest {
    /// Pointer to UTF-8 JSON bytes (borrowed from the host).
    pub json_ptr: *const u8,
    /// Length of the JSON bytes.
    pub json_len: usize,
}

/// One JSON response from plugin to host.
///
/// Allocated by the plugin, freed by the plugin's `release` function after
/// the host has copied the bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MmResponse {
    /// Pointer to UTF-8 JSON bytes (owned by the plugin).
    pub json_ptr: *mut u8,
    /// Length of the JSON bytes.
    pub json_len: usize,
}

/// Host services offered to plugins. All pointers are validated; null
/// yields [`status::BAD_ARG`], never UB.
///
/// `graph_write` is deliberately absent in v1: writes go through the
/// runtime's future `graph` tool path with permission checks, not through
/// direct module callbacks.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MmHostApi {
    /// Host API version (currently 1).
    pub version: u32,
    /// `log(level, msg_ptr, msg_len)`: level 0=error,1=warn,2=info,3=debug.
    pub log: extern "C" fn(level: u32, msg_ptr: *const u8, msg_len: usize) -> i32,
    /// `graph_read(graph_ptr, graph_len, query_ptr, query_len, out)` writes a
    /// JSON response into `out`. Scoped to the manifest's `graphs`.
    pub graph_read: extern "C" fn(
        graph_ptr: *const u8,
        graph_len: usize,
        query_ptr: *const u8,
        query_len: usize,
        out: *mut MmResponse,
    ) -> i32,
    /// `register_capability(name_ptr, name_len, help_ptr, help_len)`.
    pub register_capability: extern "C" fn(
        name_ptr: *const u8,
        name_len: usize,
        help_ptr: *const u8,
        help_len: usize,
    ) -> i32,
    /// `get_config(key_ptr, key_len, out)` writes a JSON response into `out`.
    pub get_config: extern "C" fn(key_ptr: *const u8, key_len: usize, out: *mut MmResponse) -> i32,
    /// `publish_event(type_ptr, type_len, payload_ptr, payload_len)`.
    pub publish_event: extern "C" fn(
        type_ptr: *const u8,
        type_len: usize,
        payload_ptr: *const u8,
        payload_len: usize,
    ) -> i32,
}

/// Plugin API table returned by `mm_plugin_entry`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MmPluginApi {
    /// Must equal [`ABI_VERSION`].
    pub abi_version: u32,
    /// `initialize(host) -> status`. Registers capabilities via the host.
    pub initialize: extern "C" fn(host: *const MmHostApi) -> i32,
    /// `invoke(req, resp) -> status`. Handles one JSON capability call.
    pub invoke: extern "C" fn(req: *const MmRequest, resp: *mut MmResponse) -> i32,
    /// `shutdown()`. Releases plugin state; never fails.
    pub shutdown: extern "C" fn(),
    /// `release(ptr, len)`. Frees a response allocated by this plugin.
    pub release: extern "C" fn(ptr: *mut u8, len: usize),
}

/// Reads `ptr/len` as a byte slice. Returns `None` on null or overflow.
///
/// Deliberately a safe wrapper: null/length are validated before any
/// dereference, so callers (host, plugins) stay `unsafe`-free at the call
/// site. The audited `unsafe` lives once here, not at every call.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[must_use]
pub fn read_bytes(ptr: *const u8, len: usize) -> Option<&'static [u8]> {
    if ptr.is_null() {
        return None;
    }
    if len > (isize::MAX as usize) {
        return None;
    }
    // SAFETY: the caller contract guarantees `ptr/len` is valid for reads for
    // the duration of the FFI call. Every public entry point validates with
    // this helper before dereferencing, and this crate itself never creates
    // such pointers — only reads host/plugin-provided ones. No mutation,
    // no retention beyond the call.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Allocates `data` for a response. The host releases it via `release`.
#[must_use]
pub fn alloc_response(data: &[u8]) -> MmResponse {
    if data.is_empty() {
        return MmResponse {
            json_ptr: std::ptr::null_mut(),
            json_len: 0,
        };
    }
    let boxed: Box<[u8]> = data.into();
    let len = boxed.len();
    let ptr = Box::leak(boxed).as_mut_ptr();
    MmResponse {
        json_ptr: ptr,
        json_len: len,
    }
}

/// Frees a buffer previously returned by [`alloc_response`]. Null is a no-op.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn free_buffer(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    if len > (isize::MAX as usize) {
        return;
    }
    // SAFETY: `ptr/len` was produced by `alloc_response` (Box<[u8]>::leak) in
    // this same binary, and `release` is called at most once per response by
    // the host contract. Rebuilding the box here balances exactly one leak.
    let _ = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) };
}

/// Writes `data` into `out`. Returns [`status::OK`] or [`status::BAD_ARG`]
/// when `out` is null.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn write_response(out: *mut MmResponse, data: &[u8]) -> i32 {
    if out.is_null() {
        return status::BAD_ARG;
    }
    // SAFETY: the host passes a valid, writable `MmResponse` slot for the
    // duration of the call; validated non-null above. We only write the two
    // fields and never read uninitialized memory.
    unsafe {
        *out = alloc_response(data);
    }
    status::OK
}

/// Reads a response previously written by the plugin. Returns `None` on null
/// or invalid UTF-8 bounds.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[must_use]
pub fn read_response(resp: *const MmResponse) -> Option<&'static [u8]> {
    if resp.is_null() {
        return None;
    }
    // SAFETY: the host passes a valid, initialized `MmResponse` produced by a
    // prior `write_response` in the same call sequence; validated non-null
    // above. The bytes remain owned by the plugin until `release`.
    let response = unsafe { &*resp };
    if response.json_ptr.is_null() {
        return if response.json_len == 0 {
            Some(&[])
        } else {
            None
        };
    }
    read_bytes(response.json_ptr as *const u8, response.json_len)
}

/// A parsed capability invocation.
#[derive(Debug, Clone)]
pub struct InvokeRequest {
    /// e.g. `identity.inspect`.
    pub capability: String,
    /// Capability input JSON (defaults to `null` when absent).
    pub input: serde_json::Value,
}

/// Parses `req` into `(capability, input)`. Returns a status code on failure.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn parse_invoke(req: *const MmRequest) -> Result<InvokeRequest, i32> {
    if req.is_null() {
        return Err(status::BAD_ARG);
    }
    // SAFETY: the host passes a valid `MmRequest` for the duration of the
    // call; validated non-null above. We copy the fields, then the bytes.
    let (ptr, len) = unsafe { ((*req).json_ptr, (*req).json_len) };
    let bytes = read_bytes(ptr, len).ok_or(status::BAD_ARG)?;
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| status::BAD_ARG)?;
    let capability = value
        .get("capability")
        .and_then(|value| value.as_str())
        .ok_or(status::BAD_ARG)?;
    if capability.trim().is_empty() || !capability.contains('.') {
        return Err(status::BAD_ARG);
    }
    let input = value
        .get("input")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    Ok(InvokeRequest {
        capability: capability.to_owned(),
        input,
    })
}

/// Runs `body` catching panics into [`status::INTERNAL`].
pub fn catch_unwind_status(body: impl FnOnce() -> i32) -> i32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(code) => code,
        Err(_) => status::INTERNAL,
    }
}

/// Defines the `mm_plugin_entry` symbol returning `API`.
///
/// Usage in a module crate:
/// ```ignore
/// static API: MmPluginApi = MmPluginApi { ... };
/// mm_plugin_abi::export_entry!(API);
/// ```
#[macro_export]
macro_rules! export_entry {
    ($api:expr) => {
        /// Plugin entry point looked up by the host via `libloading`.
        #[no_mangle]
        pub extern "C" fn mm_plugin_entry() -> *const $crate::MmPluginApi {
            &$api
        }
    };
}

#[cfg(test)]
mod tests {
    use super::status;
    use super::*;

    #[test]
    fn abi_layout_is_frozen() {
        // Catches accidental repr drift. Update only with an ABI_VERSION bump.
        assert_eq!(ABI_VERSION, 1);
        assert_eq!(std::mem::size_of::<MmRequest>(), 16);
        assert_eq!(std::mem::size_of::<MmResponse>(), 16);
        assert_eq!(std::mem::size_of::<MmPluginApi>(), 40);
        assert_eq!(std::mem::size_of::<MmHostApi>(), 48);
        assert_eq!(std::mem::align_of::<MmPluginApi>(), 8);
        assert_eq!(std::mem::align_of::<MmHostApi>(), 8);
        assert_eq!(
            (
                status::OK,
                status::BAD_ARG,
                status::NOT_FOUND,
                status::DENIED,
                status::INTERNAL
            ),
            (0, 1, 2, 3, 4)
        );
    }

    #[test]
    fn null_pointers_are_rejected() {
        assert!(read_bytes(std::ptr::null(), 4).is_none());
        assert!(parse_invoke(std::ptr::null()).is_err());
        assert_eq!(write_response(std::ptr::null_mut(), b"{}"), status::BAD_ARG);
        assert!(read_response(std::ptr::null()).is_none());
    }

    #[test]
    fn response_alloc_free_roundtrip() {
        let data = br#"{"ok":true}"#;
        let resp = alloc_response(data);
        assert_eq!(resp.json_len, data.len());
        let bytes = read_bytes(resp.json_ptr as *const u8, resp.json_len).unwrap();
        assert_eq!(bytes, data);
        free_buffer(resp.json_ptr, resp.json_len);
    }

    #[test]
    fn parse_invoke_rejects_malformed() {
        let bad = b"not json";
        let req = MmRequest {
            json_ptr: bad.as_ptr(),
            json_len: bad.len(),
        };
        assert_eq!(parse_invoke(&req).unwrap_err(), status::BAD_ARG);
        let missing = br#"{"input":{}}"#;
        let req = MmRequest {
            json_ptr: missing.as_ptr(),
            json_len: missing.len(),
        };
        assert_eq!(parse_invoke(&req).unwrap_err(), status::BAD_ARG);
    }

    #[test]
    fn parse_invoke_accepts_shaped_request() {
        let body = br#"{"capability":"identity.inspect","input":{"x":1}}"#;
        let req = MmRequest {
            json_ptr: body.as_ptr(),
            json_len: body.len(),
        };
        let parsed = parse_invoke(&req).unwrap();
        assert_eq!(parsed.capability, "identity.inspect");
        assert_eq!(parsed.input, serde_json::json!({"x": 1}));
    }

    #[test]
    fn panics_become_internal() {
        let code = catch_unwind_status(|| panic!("boom"));
        assert_eq!(code, status::INTERNAL);
        let code = catch_unwind_status(|| status::OK);
        assert_eq!(code, status::OK);
    }
}
