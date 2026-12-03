# Graph backend and plugin directories (Cognitive Substrate Phases 1–5)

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

`<None>` is a controller-level display value for "no topic established". It is
never persisted as a topic resource or literal, and it never appears in
RDF/XML: with no topic the `mm:Topic` block is a bare element with no
`mm:label` triple.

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
# Required: there are no default names. Boot fails loudly when either name
# is blank, so a placeholder literal never stands in for a missing value.
being_name = "Metamind"
user_name = "operator"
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

## Phase 3: selective module builds (`scripts/mm-plugin.sh`)

Modules live in `modules/<id>/` (independent crates with their own
`[workspace]` table, excluded from the host workspace via
`exclude = ["modules/**"]`). Each crate pins `rust-version = "1.96"`, sets
`[lib] crate-type = ["cdylib"]`, and depends only on `mm-plugin-abi` +
`serde_json` — new dependencies require a review comment in its `README.md`.

One script serves developers, CI, and (in Phase 6) the server's
`reload --rebuild` path:

```bash
./scripts/mm-plugin.sh list                    # 8 modules: identity user conversation memory goals cognition agent capabilities
./scripts/mm-plugin.sh build <id> [--release] # cargo build --manifest-path modules/<id>/Cargo.toml --target-dir target/mm-modules/<id>
./scripts/mm-plugin.sh build-all [--release]
./scripts/mm-plugin.sh rebuild <id> [--release] # cargo clean -p mm-module-<id> (scoped) + build; siblings untouched
./scripts/mm-plugin.sh check <id> [--release]  # manifest↔lib↔ABI validation without loading (incl. nm mm_plugin_entry check)
./scripts/mm-plugin.sh clean [<id>|--all]
```

Rules (normative, see `design/mind/cognitive_substrate_plan.md` §3):

- Per-module `--target-dir` fingerprints stay independent; never run bare
  `cargo build` inside `modules/<id>/` (it would pollute the workspace target
  dir). Verified: `touch modules/memory/src/lib.rs && rebuild memory`
  leaves `target/mm-modules/identity/debug/libidentity.so` mtime unchanged.
- The loader resolves the artifact from `manifest.json:library`
  (`lib<id>.so` / `.dylib` / `.dll`), never a hardcoded extension.
- Every build copies `manifest.json` to `target/mm-modules/<id>/` and stamps
  `.build-info.json` (`id, version, abi_version, rustc, profile, git_rev,
  built_at`) for the Phase 6 `status` API.
- `rebuild` never runs workspace-wide `cargo clean`; `cargo metadata --no-deps`
  still lists only the 14 host crates (`check-core-only.sh`).
- `conversation.topic_refresh` is the module capability behind the LLM-facing
  `topic.refresh` tool (capability names must be `<id>.<verb>`, so the bare
  `topic.*` namespace cannot belong to the `conversation` module). All seven
  new stubs return typed `INTERNAL` "not implemented until Phase 5" payloads.

Phase 6/7 add the live-server HTTP API and the `mm` CLI on top of this
process.

## Phase 4: narrow context + `topic.refresh` (`mm-context`, `mm-graph/topic`, `mm-prompt/substrate`)

- New crate `mm-context` (15th workspace member): `ContextAssembler`
  (area/operation → permitted-scope static v1 table → Being+user+topic
  triples + operation block → byte-cap check → RDF/XML) and the
  `topic.refresh` cycle (tail → secondary LLM call → validate → store).
- Topic label storage (`crates/mm-graph/src/topic.rs`, `urn:mm:label` on
  `urn:mm:topic:current`): `GraphEngine::{topic_label, set_topic_label}`.
  Replace is delete-then-insert (single label, never two); `None` clears;
  blank and `<None>` writes are rejected so the sentinel is never persisted.
- Tail: last N session texts (default 12, `TAIL_CHAR_CAP = 6000` chars ≈
  token cap), trailing entries kept. Secondary call uses `Purpose::Extract`,
  the strict `topic.refresh.v1` schema (`{"topic": string|null}`), and
  **no tools** (asserted + tested). Word bounds 3–12 enforced in
  `validate_topic_label`; null clears to `<None>` with the previous label
  returned for continuity.
- Provider hook: `ContextProvider` trait (module `context.provide` override
  wins; `None` falls back to the static default). Unknown operations get the
  minimal identity/topic fragment + XML warning comment, never the full graph.
- Prompt wiring (`crates/mm-prompt/src/substrate.rs`): `TOPIC_REFRESH_RULE`
  is the design §4 controller instruction verbatim (drift breaks the test),
  plus `topic_line` (`<None>` renders literally) and `substrate_variables`
  (`being_name`, `user_name`, `current_topic`, `capability_list`,
  `topic_refresh_rule`).
- Read-only guarantee: `mm-context` holds no graph-mutation path; the only
  writer is `set_topic_label` inside `refresh_topic` (validated label only —
  no path from LLM free text to the topic write except the schema validator).
- `cargo metadata --no-deps` now lists 15 host crates (`check-core-only.sh`).

## Phase 5: six-tool dispatch + module implementations (`mm-substrate`)

- New crate `mm-substrate` (16th workspace member): frozen tool schemas
  (`tools.rs`: `context`/`invoke`/`graph`/`topic.refresh`/`agent`/`system`),
  `SubstratePolicy` (default-deny on graph writes, agent creation, system
  lifecycle; confirm-gated; unknown tools denied), `SessionStore`
  (agent lifecycle with agent-graph persistence), `ToolRouter`
  (permission-checked dispatch, `internal.action` journaling per call),
  and the loop prompt header (`prompt.rs`).
- Schemas assert the negative: no SPARQL, filesystem, loader, socket, or
  pointer surface is offered to the model (test-enforced).
- `invoke` runs native modules on the blocking pool with a 30 s deadline
  (`with_invoke_timeout` in tests); overruns fail typed. Runaway modules
  are ultimately bounded by the coordinator wall-clock budget.
- Permissions are enforced twice: yoagent middleware (`MetaMiddleware`) and
  the coordinator executor, so direct executor callers get the same axes.
- Loop integration: `CoordinatorToolExecutor` dispatches substrate tools to
  the attached router (session/turn/run ids carried for journaling);
  `RunCoordinator::with_substrate` attaches it; `mm-serve` boots a live
  router (best-effort `load_all` over `plugins`/`build_dir`, empty when
  nothing is built) and switches the run policy to `SubstratePolicy`.
  `build_spec` takes the six `extra_tools` plus the substrate header
  (identity/user/topic/capability summary + topic-refresh rule).
- All eight modules implement their capabilities with validated JSON
  in/out (unit tests per capability in each module crate): identity
  inspect/update; user inspect/update/preferences; conversation
  append/tail/topic_refresh (empty-input contract, host derives the topic);
  memory store/recall/consolidate/associate; goals
  create/complete/prioritize/progress; cognition evaluate/principles; agent
  create/submit/inspect/steer/interrupt (shape validation; runtime owns
  records); capabilities list/resolve/describe (static design table).
- `cargo metadata --no-deps` now lists 16 host crates (`check-core-only.sh`).

## Phase 6: live plugin API (`PluginManager` + management routes)

- New `mm-substrate::manager`: `PluginManager` owns the operator lifecycle
  (enable/disable/reload/install/uninstall/rebuild) over the same
  `Arc<Mutex<Registry>>` the loop's `RegistryBackend` dispatches through, so
  a lifecycle change is visible to the next `invoke` with no restart and no
  graph contact. Every mutation emits `internal.action` (session
  `operator`, component `mm-plugin-manager`) and returns the affected module
  plus the new registry snapshot.
- Artifact resolution (`resolve_module_files`, shared with the fixed
  `load_all_dirs` boot path): operator installs (`<data_dir>/plugins/<id>/`,
  manifest + side-by-side library), then script build outputs
  (`target/mm-modules/<id>/` with the library under `debug/` or `release/`,
  newest wins), then the source tree. Boot previously looked for the library
  next to the build manifest and always missed; the fixed resolver loads
  built modules at boot.
- Quiesce-before-unload: disable/reload/uninstall refuse with busy (HTTP
  `409 + Retry-After: 1`) while a module has in-flight calls; artifacts are
  never force-unloaded. Core modules (`capabilities`, `conversation`) need
  `confirm: true` for disable. Uninstall needs `confirm: true`, removes only
  staged install files, and never deletes the source tree.
- Install is stage-then-activate: files land under `<data_dir>/plugins/<id>/`
  (directory packages, or a lone `.so` with inline manifest JSON), the
  manifest is validated, then the module loads live; a failed load removes
  the staged files again.
- Rebuilds shell out to `scripts/mm-plugin.sh build <id>` (allowlisted id,
  hard timeout) and stay refused (`403`) unless
  `[plugins] allow_rebuild_via_api = true` (default `false`).
- New `mm-serve` management routes (all behind the API switch + bearer gate
  and a 600/minute fixed window): `GET/POST /api/plugins`,
  `GET/DELETE /api/plugins/{id}`, `POST .../enable|disable|reload`,
  `GET /api/plugins/openapi.json` (checked-in snapshot, test-enforced),
  `POST /api/graph/query` (scoped read only — no SPARQL over HTTP),
  `POST /api/context/assemble`, `GET /api/topic`,
  `GET /api/system/status|capabilities`. Errors render
  `{error, code}` with `401/403/404/409/429/500` mapping.
- Auth: `MM_API_KEY` wins when set, otherwise `[server] api_key`; unset means
  open (loopback-only server, same posture as the turn routes).
- HTTP shape notes: `POST /api/plugins/install` is an alias of `POST /api/plugins`
  (plan §2/§4 canonical path). `disable`/`reload`/`uninstall` accept an empty
  body (`confirm`/`rebuild` default to false, so a missing confirm → `403`).
  `install` takes `{path?, url?, manifest?, enable?}` (exactly one of
  `path`/`url`); `url` is reserved for the Phase 7 CLI flow and rejected with
  a typed `400` in this build — loopback operators stage local paths.
- Still 16 host crates (no new workspace members, so `check-core-only.sh`
  is unchanged; `mm-context`/`mm-plugin-abi` join `mm-serve` deps). No new
  `unsafe`: the manager only locks the registry `Mutex`.


## Phase 7: `mm` CLI remote administration (`mm-cli`)

- New crate `mm-cli` (17th workspace member, binary `mm` + library for tests):
  Clap tree in `src/cli.rs`, connection/profile/output layer in `src/client.rs`.
- Verbs map 1:1 to Phase 6 routes: `plugin list|status|enable|disable|reload|install|uninstall`,
  `graph query --graph G [--limit N]`, `context assemble`, `topic show`,
  `system status|capabilities`, `server health|sessions`, `shell` (REPL).
- `onto` mechanics ported: `MM_SERVER`/`MM_API_KEY`/`MM_PROFILE`/`MM_CLI_CONFIG`,
  `~/.config/mm/cli.toml` profiles, 300 s timeout, `--dry-run` (print request,
  send nothing), `--output json|yaml|table`, `confirm()` with `--yes` /
  non-TTY auto-allow, `--manifest` / `--manifest-file` / `--input @file`.
- `install --url U` downloads client-side (temp dir) then installs by path;
  the server still rejects raw URLs. `topic refresh` is a typed usage error
  (no HTTP endpoint in v1); `graph` stays query-only (no SPARQL/update over HTTP).
- Tests: `tests/dry_run.rs` goldens (method/path/body per subcommand, no server),
  OpenAPI drift test (every CLI path exists in `plugins_openapi.json`),
  `tests/live.rs` against an ephemeral temp server (enable→status→capabilities→
  query→assemble→disable; reload preserves graph quads).


## Phase 8: hardening, ontology completion, cutover

- Ontology: `user.rdf`, `goals.rdf`, `cognition.rdf`, `agent.rdf`,
  `capabilities.rdf` complete the eight named graphs; `CHANGELOG.md`
  versions each document (`urn:mm:ontology:<name>:<ver>`). Validation is
  module-level in v1 (no SHACL layer wired); `tests/ontology.rs` gates
  file↔`names.rs`↔manifest↔CHANGELOG agreement.
- Security: permission matrix, Bearer/confirm coverage, `unsafe` re-audit,
  and ABI fuzz results live in `infodocs/security-audit.md`
  (default-deny on graph writes, agent creation, system lifecycle;
  `unsafe` confined to `mm-plugin-abi`/`mm-sharedlib` per the guard).
- Reliability: concurrent dispatch stress (`mm-substrate/tests/stress.rs`,
  200 dispatches, one journal row each), persistent reopen
  (`mm-graph/tests/persistence.rs`), lock release
  (`mm-serve/tests/lock.rs`); backup/restore procedure in
  `infodocs/operator-guide.md` §14.
- Performance (`cargo bench -p mm-graph`, in-memory, 2026-11-30):

  | Bench | Median |
  |---|---|
  | seed | ~555 µs |
  | scoped_read_identity | ~1.59 µs |
  | fragment_assemble | ~503 ns |
  | topic_label_read | ~1.56 µs |

  Fragment cost is sub-microsecond at the 64 KiB cap; scoped reads are
  store probes, not scans. Plugin dispatch overhead (JSON bridge vs.
  byte buffer) is recorded as a non-decision: the bridge stays for v1,
  and the 30 s per-capability deadline plus coordinator wall-clock
  budget bound runaway modules.
- Cutover: 17 workspace crates (guard updated; `mm-cli` reuses its
  historical name like `mm-agent` before it). Frontend untouched: no
  event-shape changes, so the agentstream wire needs no regeneration.
