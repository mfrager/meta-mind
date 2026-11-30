# `user` stub module (Phase 3 scaffold)

Independent crate, excluded from the workspace (`exclude = ["modules/**"]`).
Links only `mm-plugin-abi` + `serde_json`; never RocksDB/graph/server.

Capabilities (all return typed `INTERNAL` "not implemented until Phase 5"):

- `user.inspect`
- `user.update`
- `user.preferences`

Graph: `urn:mm:graph:user`

Build:

```bash
./scripts/mm-plugin.sh build user
```

New dependencies beyond `mm-plugin-abi` + `serde`/`serde_json` require a review comment here.
