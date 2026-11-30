# Module authoring guide (Being substrate)

A module is an independent crate that the host loads as a native library.
Read `infodocs/graph-and-plugins.md` (Phases 2–3) first; this file is the
zero-to-running path the Phase 8 exit criteria require.

## 1. Scaffold

```bash
ID=mymod
mkdir -p modules/$ID/src
```

`modules/$ID/Cargo.toml` (all fields normative):

```toml
[package]
name = "mm-module-mymod"
version = "0.1.0"
edition = "2021"
rust-version = "1.96"

[lib]
crate-type = ["cdylib"]

[workspace]

[dependencies]
mm-plugin-abi = { path = "../../crates/mm-plugin-abi" }
serde = { version = "1", features = ["derive"] }
serde_json = { version = "1" }
```

New dependencies beyond `mm-plugin-abi` + `serde` + `serde_json` need a
review comment in your module `README.md`. RocksDB is **never** needed:
modules talk to the graph only via host callbacks.

## 2. Implement

```rust
use mm_plugin_abi::{
    catch_unwind_status, parse_invoke, status, write_response,
    MmHostApi, MmPluginApi, MmRequest, MmResponse,
};

extern "C" fn plugin_initialize(host: *const MmHostApi) -> i32 {
    catch_unwind_status(|| {
        if host.is_null() { return status::BAD_ARG; }
        // SAFETY: valid non-null host table for the call; copy once.
        let table = unsafe { *host };
        (table.register_capability)(
            "mymod.ping".as_ptr(), "mymod.ping".len(),
            "Ping".as_ptr(), "Ping".len(),
        )
    })
}

extern "C" fn plugin_invoke(req: *const MmRequest, resp: *mut MmResponse) -> i32 {
    catch_unwind_status(|| {
        let parsed = match parse_invoke(req) { Ok(p) => p, Err(code) => return code };
        let bytes = serde_json::to_vec(&serde_json::json!({"pong": true, "input": parsed.input}))
            .unwrap_or_else(|_| b"{}".to_vec());
        write_response(resp, &bytes)
    })
}

extern "C" fn plugin_shutdown() {}
extern "C" fn plugin_release(ptr: *mut u8, len: usize) { mm_plugin_abi::free_buffer(ptr, len); }

static API: MmPluginApi = MmPluginApi {
    abi_version: mm_plugin_abi::ABI_VERSION,
    initialize: plugin_initialize,
    invoke: plugin_invoke,
    shutdown: plugin_shutdown,
    release: plugin_release,
};

mm_plugin_abi::export_entry!(API);
```

Conventions (follow `modules/memory/src/lib.rs` as the worked example):

- Capability names are `<id>.<verb>` — the loader rejects anything else.
- Every fallible FFI entry point is `extern "C" + catch_unwind`; use the
  `mm-plugin-abi` export macro so a panicking capability reports
  `INTERNAL` instead of crossing FFI.
- `graph_write` does not exist on the host API by design: persist through
  the runtime `graph` tool path (permission-checked), never from the module.
- JSON is the v1 wire representation; validate inputs and return typed
  `{error}` payloads instead of panicking.

## 3. Manifest

`modules/$ID/manifest.json`:

```json
{"id": "mymod", "version": "0.1.0", "abi_version": 1,
 "library": "libmymod.so",
 "capabilities": ["mymod.ping"],
 "graphs": ["urn:mm:graph:memory"]}
```

`id` must equal the directory name; `abi_version` must equal
`mm-plugin-abi::ABI_VERSION` (currently 1); `library` resolves per-OS
(`.so` / `.dylib` / `.dll`) — never hardcode the extension in code.

## 4. Build, check, test

```bash
./scripts/mm-plugin.sh build mymod      # → target/mm-modules/mymod/debug/
./scripts/mm-plugin.sh check mymod      # manifest↔lib↔ABI without loading
cargo test --manifest-path modules/mymod/Cargo.toml \
  --target-dir target/mm-modules/mymod  # always pass --target-dir
```

Never run bare `cargo build` inside `modules/$ID/` (it pollutes the host
`target/`). `rebuild mymod` touches only that module's artifacts (CI
asserts sibling mtimes are unchanged).

## 5. Run live (no restart)

```bash
mm plugin install --path modules/mymod          # stage + enable
mm plugin status mymod --output table
mm plugin reload mymod                          # hot-swap, graph untouched
mm plugin disable mymod && mm plugin enable mymod
mm plugin uninstall mymod --yes                 # staged files only; source retained
```

Every mutation returns the module plus the registry snapshot and emits
`internal.action` (session `operator`). Busy modules answer 409 +
`Retry-After`; quiesce callers, then retry. Rebuilds via the API stay
refused unless `[plugins] allow_rebuild_via_api = true`.

## 6. Versioning

- Bump `version` + `manifest.json` together; stamp `.build-info.json` via
  the build script (the `status` API reports it).
- `abi_version` bumps only with the Phase 2 gate review (repr/layout or
  manifest-schema change); mismatched `rustc` vs. the host warns, mismatched
  `abi_version` fails the load.
- Record ontology changes in `ontology/CHANGELOG.md` with immutable
  `urn:mm:ontology:<name>:<ver>` IRIs.
