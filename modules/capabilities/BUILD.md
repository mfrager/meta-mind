# Building `capabilities`

```bash
./scripts/mm-plugin.sh build capabilities            # debug
./scripts/mm-plugin.sh build capabilities --release  # release
./scripts/mm-plugin.sh check capabilities            # validate manifest/lib/ABI without loading
```

No system dependencies: modules talk to the graph only via host callbacks,
so RocksDB/libclang are never needed here (host-only). Toolchain is pinned by
`rust-toolchain.toml` (1.96.1); a `rustc` skew vs. the host emits a warning
in `status`, but only an `abi_version` mismatch fails loading. Bump
`version` in `Cargo.toml` + `manifest.json` together; bump `abi_version`
only with a Phase 2 gate review.
