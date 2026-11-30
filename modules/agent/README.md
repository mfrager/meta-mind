# `agent` stub module (Phase 3 scaffold)

Independent crate, excluded from the workspace (`exclude = ["modules/**"]`).
Links only `mm-plugin-abi` + `serde_json`; never RocksDB/graph/server.

Capabilities (all return typed `INTERNAL` "not implemented until Phase 5"):

- `agent.create`
- `agent.submit`
- `agent.inspect`
- `agent.steer`
- `agent.interrupt`

Graph: `urn:mm:graph:agent`

Build:

```bash
./scripts/mm-plugin.sh build agent
```

New dependencies beyond `mm-plugin-abi` + `serde`/`serde_json` require a review comment here.
