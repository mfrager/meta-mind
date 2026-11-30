# `cognition` stub module (Phase 3 scaffold)

Independent crate, excluded from the workspace (`exclude = ["modules/**"]`).
Links only `mm-plugin-abi` + `serde_json`; never RocksDB/graph/server.

Capabilities (all return typed `INTERNAL` "not implemented until Phase 5"):

- `cognition.evaluate`
- `cognition.principles`

Graph: `urn:mm:graph:cognition`

Build:

```bash
./scripts/mm-plugin.sh build cognition
```

New dependencies beyond `mm-plugin-abi` + `serde`/`serde_json` require a review comment here.
