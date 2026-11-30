# `conversation` stub module (Phase 3 scaffold)

Independent crate, excluded from the workspace (`exclude = ["modules/**"]`).
Links only `mm-plugin-abi` + `serde_json`; never RocksDB/graph/server.

Capabilities (all return typed `INTERNAL` "not implemented until Phase 5"):

- `conversation.append`
- `conversation.tail`
- `conversation.topic_refresh`

Graph: `urn:mm:graph:conversation`

Build:

```bash
./scripts/mm-plugin.sh build conversation
```

New dependencies beyond `mm-plugin-abi` + `serde`/`serde_json` require a review comment here.
