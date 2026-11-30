# `identity` demo module

Proves the native C ABI boundary (`mm-plugin-abi` v1) end to end.

- Independent crate, excluded from the workspace (`exclude = ["modules/**"]`).
- Links only `mm-plugin-abi` + `serde_json`; never RocksDB/graph/server.
- Produces `libidentity.so` (`.dylib`/`.dll` per platform; see `manifest.json:library`).

Capabilities:

- `identity.inspect` — returns the Being identity fragment (static demo data).
- `identity.update` — validates `{"name": "..."}` (non-blank) and returns a staged update (writes go through the runtime in later phases).

Build (Phase 3 script arrives next; direct cargo until then):

```bash
cargo build --manifest-path modules/identity/Cargo.toml --target-dir target/mm-modules/identity
```

New dependencies beyond `mm-plugin-abi` + `serde`/`serde_json` require a review comment here.
