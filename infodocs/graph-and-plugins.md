# Graph backend and plugin directories (Cognitive Substrate Phases 1–2)

## Backend choice

- RDF storage is the `cubecast` engine (`~/Build/cubecast`), Oxigraph over
  system RocksDB via `pkg-config`, `spargebra` from the same fork revision.
- Metamind depends on `cubecast` with `default-features = false,
  features = ["graph"]` (storage + multi-graph backend). The `application`
  command layer and schema/inference layers arrive in later phases.
- Pinned cubecast rev: `6660668` (Taxonomy design). Record the rev here when
  bumping the path dependency.
- Build requirements (same as cubecast): RocksDB dev files
  (`pkg-config --modversion rocksdb`), libclang for `bindgen`, C++20 compiler.
  `GraphEngine::in_memory()` works without RocksDB at runtime but still links
  the engine.

## Store layout

- One engine per server process, owned by `mm-serve::AppState::graph`
  (`Arc<mm_graph::GraphEngine>`).
- Persistent path: `[graph] path`, default `<data_dir>/graph`
  (e.g. `data/core/graph/`). `graph.in_memory = true` forces a volatile store
  (route tests, CI without RocksDB).
- Cubecast seeds its internal OWL schema on open; `GraphEngine::seed`
  idempotently inserts the Being/user/conversation quads on top.

## IRIs and named graphs

| Constant | Value |
|---|---|
| Being | `urn:mm:being:self` |
| User | `urn:mm:person:user` |
| Conversation | `urn:mm:conversation:current` |
| Topic | `urn:mm:topic:current` |
| Identity graph | `urn:mm:graph:identity` |
| User graph | `urn:mm:graph:user` |
| Conversation graph | `urn:mm:graph:conversation` |
| Memory graph | `urn:mm:graph:memory` |
| Goals graph | `urn:mm:graph:goals` |
| Cognition graph | `urn:mm:graph:cognition` |
| Agent graph | `urn:mm:graph:agent` |
| Capabilities graph | `urn:mm:graph:capabilities` |

`<None>` is a controller-level sentinel for "no topic established". It is
never persisted as a topic resource or literal (inside RDF/XML it appears
XML-escaped as `&lt;None&gt;`; the decoded label is `<None>`).

## Ontology files

`ontology/` holds the Phase 1 skeleton (`core.rdf`, `identity.rdf`,
`conversation.rdf`, `memory.rdf`, all Turtle). `GraphEngine::seed` must stay
consistent with these files; a mismatch is a boot error (fail loudly, never
silent fallback). Full OWL/SKOS detail (`goals`, `cognition`, `agent`,
`capabilities`, validation rules, versioned releases) arrives in Phase 8.

## Config

```toml
[graph]
backend = "cubecast"      # only v1 value
# path = "data/core/graph" # default: <data_dir>/graph
in_memory = false         # true for tests
max_fragment_bytes = 65536
tail_messages = 12        # topic protocol tail (consumed in Phase 4)

[being]
being_name = "Configured Being Name"
user_name = "Configured User Name"
user_role = "primary-user"

[plugins]
dir = "modules"
build_dir = "target/mm-modules"
auto_load = true          # loading itself arrives in Phase 2
```

## Phase 2: frozen ABI + loader (`mm-plugin-abi`, `mm-sharedlib`)

- `ABI_VERSION = 1` is frozen in `crates/mm-plugin-abi`. Any `repr(C)` layout,
  status code, or manifest schema change requires an ABI bump + Phase 2 gate
  review.
- Wire representation is JSON in v1 (`{"capability": ..., "input": ...}`);
  a compact byte buffer is reserved for v2. The plugin allocates responses
  (`alloc_response`) and frees them via its own `release` entry point, so
  mismatched host/plugin allocators can never corrupt the heap.
- `MmHostApi` v1 exposes `log`, `graph_read` (stub returning an empty scoped
  result), `register_capability`, `get_config` (stub), `publish_event`.
  `graph_write` is deliberately absent: writes go through the runtime's future
  `graph` tool path with permission checks.
- `mm-sharedlib::Registry` implements
  `DISCOVER → LOAD → VALIDATE ABI+MANIFEST → INITIALIZE → REGISTER → ACTIVE →
  DEACTIVATE → UNLOAD`, with duplicate-capability rejection, manifest↔library
  validation, and a quiesce-before-unload barrier (`ModuleBusy`, never
  `dlclose` under live calls). Modules are trusted code with process
  privileges.
- `unsafe` confinement: the workspace `forbid(unsafe_code)` stays on for all
  other crates. Only `mm-plugin-abi` (validated ptr/len handoff helpers) and
  `mm-sharedlib` (libloading + lifecycle) opt out with per-crate
  `allow(unsafe_code)` + justification; `check-core-only.sh` enforces it.
  `modules/identity` carries one audited dereference (copy the host table).
- Demo module `modules/identity/` (independent crate, `exclude`d from the
  workspace, own `[workspace]` table, per-module `--target-dir`) implements
  `identity.inspect` / `identity.update` and round-trips through
  `crates/mm-sharedlib/tests/plugin_roundtrip.rs` (load → invoke → unload,
  plus unload-while-busy refusal).

## Plugin build process (forward pointer)

Modules live in `modules/<id>/` (independent crates, excluded from the
workspace). Phase 3 introduces `scripts/mm-plugin.sh build|rebuild|check
<id>` so rebuilding one module never rebuilds the host or other modules.
Phase 6/7 add the live-server HTTP API and the `mm` CLI. See
`design/mind/cognitive_substrate_plan.md` §3–§4 for the normative process.
