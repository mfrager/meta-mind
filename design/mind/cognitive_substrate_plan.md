# Cognitive Substrate — 8-Phase Implementation Plan

**Companion to:** `design/mind/cognitive_substrate1.md` (the design)
**Scope:** build the Being substrate on the current Metamind core, using `~/Build/cubecast` as the RDF backend, with independently-buildable native plugin modules plus a live plugin-management API and CLI.
**Non-goals for this plan:** no planner/cognitive-compiler/reasoner framework up front (they arrive later as modules); no changes to the frozen `archive/legacy/` tree; no remote (non-loopback) bind.

---

## 0. Where Metamind stands today (code review)

### 0.1 Workspace (11 crates, `Cargo.toml` workspace root)

| Crate | Current responsibility | Relevance to substrate |
|---|---|---|
| `mm-core` | `Config` (data_dir/bind/port/model/agent/runtime_environment/agentstream), IDs (lowercase ULID), hashing, time, errors | Owns config extension point; will gain `[graph]`, `[plugins]`, `[being]` sections |
| `mm-prompt` | Prompt-tree rendering + hashes | Will render identity/topic/capability headers for the control loop |
| `mm-llm` | Provider client, request/response types, `MockClient` | `topic.refresh` secondary structured-output call goes through here with tools disabled |
| `mm-agentstream` | Versioned JSONL event envelope, store, live bus, projections, `LlmGateway` (every model call journaled) | Every substrate tool call (`context`/`invoke`/`graph`/`topic.refresh`/`agent`/`system`) must journal `llm.*` + `internal.action` + `run.tool_call`/`run.tool_result` here; no bypass |
| `mm-agent` | Agent-loop + service contracts (`AgentLoop`, `AgentModelStream`, `PolicyGate`, `ContextService`, `ArtifactStore`) | `PolicyGate` enforces tool permissions; `ContextService` is the seam for RDF context injection |
| `mm-runtime-environment` | `RuntimeEnvironment` contract | Unchanged; plugin `.so` code runs in-process (trusted), not in bashkit/container |
| `mm-agent-yoagent` | The one loop backend | The six substrate tools surface as the loop's tool schemas |
| `mm-runtime-bashkit` / `mm-runtime-container` | Virtual-shell / OCI backends, frozen `bash` tool `v1:bash:1` | Untouched by substrate except that `agent.create` sessions select backend per config |
| `mm-agent-runtime` | `RunCoordinator` (loops × environments), `EnvironmentRegistry` | Dispatches `agent.*` operations; owns session lifecycle the `agent` tool drives |
| `mm-serve` | Axum server: `POST /api/turns` → 202 → coordinator runs yoagent loop; `DELETE /api/turns/{id}` cancel; sessions/agentstream/health routes; `AppState::boot` (real `OpenAiClient`) / `for_test` (scripted mock); single-writer `server.lock`; loopback-only bind | Hosts all new HTTP surface (`/api/graph/*`, `/api/plugins/*`, `/api/context/*` or unified `/api/commands`-style); owns `Cubecast` engine handle + plugin registry in `AppState` |

Key invariants to preserve (enforced by `scripts/check-core-only.sh`, clippy `-D warnings`, `cargo fmt --check`, `unsafe_code = "forbid"` at workspace level):

- One execution path (coordinator); one durable log (`data/core/agentstream/<session>.jsonl`).
- Provider credentials from `OPENAI_BASE_URL` / `OPENAI_API_KEY`, never from `config/llm.toml`.
- Everything new must extend the 11-crate list deliberately and update the guard script.
- `unsafe_code = "forbid"` means `libloading`'s unavoidable `unsafe` must live in exactly one small crate (`mm-sharedlib`) with a workspace-level lint exception scoped to that crate only — never a global relax.

### 0.2 What the design adds (delta)

The design (`cognitive_substrate1.md`) introduces five runtime parts that do not exist yet:

| Design part | Maps to new crate | Backend |
|---|---|---|
| `mm-core` (extended) | existing, extended | IDs, types, shared contracts, config sections |
| `mm-graph` | **new** | `cubecast` crate (Oxigraph adapter, SPARQL, transactions, RDF/XML) |
| `mm-sharedlib` | **new** | `libloading`-based native module loader (sole `unsafe` owner) |
| `mm-runtime` (substrate runtime, not to confuse with `mm-runtime-*` envs) | **new** — proposed name `mm-substrate` or `mm-being-runtime`; this plan uses `mm-substrate` | Tool dispatch (`context`/`invoke`/`graph`/`topic.refresh`/`agent`/`system`), permissions, sessions |
| `mm-context` | **new** | Operation-scoped RDF/XML assembly, per-module context providers |

Plus eight loadable modules (`identity`, `user`, `conversation` incl. `topic.refresh`, `memory`, `goals`, `cognition`, `agent`, `capabilities`), ontology files, and `config/being.json` + `config/modules.json` (or TOML equivalents under `config/`).

### 0.3 Why `cubecast` is the RDF backend (and how to use it)

`~/Build/cubecast` is a complete, already-tested RDF/OWL/SKOS engine, not a bare triple store. Relevant facts verified from its workspace:

- **Storage:** Oxigraph fork (`github.com/mfrager/oxigraph`, branch `basenote`), system RocksDB via `pkg-config` (`rocksdb-pkg-config`), `spargebra` from the same revision. Both persistent (`Cubecast::open(path)`) and in-memory (`Cubecast::in_memory()`) stores; full-config bootstrap via `Cubecast::from_config(&Config)`. Build requires RocksDB dev files, libclang (bindgen), C++20 compiler.
- **Facade:** `cubecast` crate with feature flags (`storage`, `graph`, `owl`, `skos`, `classify`, `embedding`, `inference`, `import`, `registry`, `project`, `document`, `mineru`, `application`, `http`, `mcp`). Lean embed: `cubecast = { path/version, default-features = false, features = ["storage"] }`. Metamind needs at minimum `storage` (+ `application` for the `Command`/`CommandResult` dispatch unification, + `graph` for multi-graph routing if Being graphs are named graphs).
- **Command unification:** `cubecast::core::command::{Command, RdfCommand}` + `Cubecast::execute(cmd).await` is the single code path shared by its HTTP API, CLI, and MCP server. Metamind's `mm-graph` should follow the same pattern: define a small `SubstrateCommand` (or reuse `Command::Rdf`) so the Axum handlers, the CLI, and the in-process runtime call one function.
- **HTTP precedent (`ontology-api`):** Axum `Router`, `AppState { service: Arc<ApplicationService>, api_key, started_at, metrics, rate_limit }`, Bearer auth middleware, global fixed-window rate limiter (429 + `Retry-After`), `GET /api/v1/system/{status,metrics}`, `GET /api/v1/openapi.json`, `POST /api/v1/commands` generic envelope (critical for identifiers containing `/`, which Being IRIs do), plus resource routes and background `POST /api/v1/jobs`. Copy these mechanics for `/api/plugins/*` and `/api/graph/*`.
- **CLI precedent (`ontology-cli`, binary `onto`):** Clap `Cli { server, api_key, profile, output, dry_run, yes, command }`, env vars (`ONTO_SERVER`, `ONTO_API_KEY`, `ONTO_PROFILE`), named profiles in `~/.config/onto/cli.toml` (`ONTO_CLI_CONFIG` override), `Connection::send(&Command) -> Value` posting to `/api/v1/commands`, `Invocation { command, output }`, `--output json|yaml|table`, `--dry-run` (print without sending), `confirm()` gate for destructive ops, `onto shell` REPL, 300s timeout. The `mm` plugin CLI below mirrors this 1:1.
- **MCP precedent:** exactly six tools, read-only by default, explicit destructive/external gates, `confirm` + `dry_run`, JSONL audit log. Mirrors the design's "six LLM tools, narrow scope, no raw SPARQL/filesystem/loader controls for the model."

**Integration rule:** `mm-graph` depends on `cubecast` (path dependency during development, versioned dependency at release), opens one engine per server process (`Cubecast::open(<data_dir>/graph/`)), seeds the Being schema on boot, and exposes `Arc<RdfStore>` / `Arc<ApplicationService>` to `mm-substrate` and `mm-context`. The LLM never gets raw SPARQL: SPARQL is an internal capability used by context providers and the `graph` tool implementation under permission checks.

---

## 1. Target architecture (what "done" looks like)

```
┌─────────────────────────────────────────────────────────────┐
│ mm-serve (Axum, loopback, Bearer?, server.lock)             │
│  /api/turns  /api/sessions  /api/agentstream/*  /api/health │
│  /api/graph/*  /api/plugins/*  /api/context/*  (Phase 6-7)  │
│  AppState { cfg, store, coordinator, graph, plugins, ... }  │
└──────────┬──────────────────────────────┬───────────────────┘
           │                              │
┌──────────▼──────────┐        ┌────────────▼────────────┐
│ mm-substrate        │        │ mm-sharedlib            │
│ six-tool dispatch   │◄──────►│ plugin registry         │
│ permissions, quotas │  C ABI │ .so/.dylib/.dll loader  │
└──────────┬──────────┘        └────────────┬────────────┘
           │                                │  modules/*.so + manifest.json
┌──────────▼──────────┐        ┌────────────▼────────────┐
│ mm-context          │        │ modules/ (indep. crates)│
│ narrow RDF/XML      │        │ identity user conversa- │
│ per-op providers    │        │ tion memory goals cog-  │
└──────────┬──────────┘        │ nition agent capabilit. │
           │                   └─────────────────────────┘
┌──────────▼──────────┐
│ mm-graph            │
│ cubecast::Cubecast  │── RocksDB dir <data>/graph/
│ quads/SPARQL/txn    │── named graphs urn:mm:graph:*
└─────────────────────┘
```

- **Config:** `config/server.toml` gains `[graph]`, `[plugins]`, `[being]`; `config/being.json` (Being/user names) and `config/modules.json` (module enablement) as in the design, or TOML equivalents. Exact keys defined in Phase 1.
- **Modules:** each `modules/<id>/` is an independent crate (own `Cargo.toml`, own lockfile semantics), excluded from the workspace, producing `target/mm-modules/<id>/<profile>/lib<id>.so|dylib|dll` + `manifest.json`. Only `mm-sharedlib`'s C-ABI header crate (`mm-plugin-abi`, pure types, no deps beyond `serde_json`) is shared.
- **Plugin lifecycle:** `DISCOVER → LOAD → VALIDATE ABI+MANIFEST → INITIALIZE → REGISTER CAPABILITIES → ACTIVE → (DEACTIVATE → UNLOAD)`, with quiesce-before-unload and hot `reload` = deactivate→unload→load→init→register without dropping the graph.
- **Management surfaces:** HTTP (`/api/plugins/*`, Bearer-gated when configured) for live servers; `mm` CLI (`mm plugin …`, `mm graph …`, `mm context …`) mirroring `onto`'s connection/profile/output/dry-run mechanics; LLM gets only the six tools (no loader controls).

---

## 2. The 8 phases

> Each phase lists **goal → prerequisites → work items (with file paths) → tests → acceptance criteria → risks**. Phases are sequential; Phase N's acceptance gates Phase N+1. Estimated sizes assume one engineer with both repos checked out.

### Phase 1 — Foundation: `mm-graph` on `cubecast`, config, ontology skeleton

**Goal:** the server opens a real RDF store at boot; Being/user/conversation IRIs exist; nothing else changes behavior.

**Prerequisites:** RocksDB dev files (`pkg-config --modversion rocksdb` succeeds), libclang, C++20 compiler on every dev/CI machine; read access to `~/Build/cubecast`.

**Work items:**

1. **Vendor `cubecast`.** Add to workspace deps (pin to a path during development, then to a version):
   ```toml
   # Cargo.toml [workspace.dependencies]
   cubecast = { path = "../../cubecast/crates/cubecast", default-features = false,
                features = ["storage", "graph", "application"] }
   ```
   Record the exact upstream rev in `infodocs/` (cubecast has no version tag yet; use path + rev comment). Add system-deps documentation to `README.md` (RocksDB/libclang/C++20) copied from cubecast's README.
2. **New crate `crates/mm-graph/`.** Minimal wrapper, `forbid(unsafe_code)`:
   - `src/lib.rs` — re-export `GraphEngine { inner: cubecast::Cubecast }`, constructors `in_memory()`, `open(path)`, `from_mm_config(&Config)`.
   - `src/names.rs` — constants: `BEING_SELF = "urn:mm:being:self"`, `PERSON_USER = "urn:mm:person:user"`, `CONV_CURRENT = "urn:mm:conversation:current"`, `TOPIC_CURRENT = "urn:mm:topic:current"`, `GRAPH_* = "urn:mm:graph:{identity,user,conversation,memory,goals,cognition,agent,capabilities}"`, `MM_NS = "urn:mm:"` / `http://meta.mind/mm#` (decide one; default to `urn:mm:` per design).
   - `src/seed.rs` — idempotent bootstrap: Being/Person/Conversation/Topic nodes from config (names, never guessed), `<None>` sentinel handled at controller layer, never persisted as a topic resource.
   - `src/store.rs` — scoped quad access (`read_graph(graph)`, `apply_update(graph, ops)` with ownership check), SPARQL passthrough **for internal callers only** (never exposed to the LLM), transaction wrapper mapping cubecast errors to `MmError`.
   - `src/rdf_xml.rs` — RDF/XML serialize/parse for the fragments `mm-context` will request (round-trip tests). Keep serializer strict: reject oversized fragments (config cap, default e.g. 64 KiB).
3. **Config (`crates/mm-core/src/config.rs`).**
   ```toml
   [graph]
   backend = "cubecast"          # only value in v1
   path = "data/core/graph"      # relative to repo root; default <data_dir>/graph
   in_memory = false             # true for tests
   max_fragment_bytes = 65536
   tail_messages = 12            # topic tail default (consumed in Phase 4)

   [being]
   being_name = "Configured Being Name"
   user_name = "Configured User Name"
   user_role = "primary-user"

   [plugins]
   dir = "modules"
   build_dir = "target/mm-modules"
   auto_load = true
   ```
   `deny_unknown_fields` stays on; add unit tests mirroring existing config tests (defaults, partial doc, unknown-key refusal).
4. **Ontology skeleton (`ontology/`).** `core.rdf`, `identity.rdf`, `conversation.rdf`, `memory.rdf` (Turtle or RDF/XML — pick Turtle for editing, serialize to RDF/XML at the boundary), each declaring its named graph + classes/properties used in Phase 1 seeds. Loaded by `seed.rs`; mismatch between ontology files and `names.rs` constants is a boot error.
5. **Wire into `mm-serve`.** `AppState` gains `graph: Arc<mm_graph::GraphEngine>`; `AppState::build` opens it (`in_memory` when `cfg` says so, else `open`), runs `seed()`, fails loudly on error (same style as `guard_retired_config`). No new routes yet.
6. **Docs:** `infodocs/graph-and-plugins.md` (or extend `components-and-status.md`): backend choice, store path layout, IRI table, sentinel rule.

**Tests:** `mm-graph`: in-memory open/seed/idempotence (seed twice → same quads), RDF/XML round-trip, unknown-graph rejection, oversized-fragment rejection; `mm-core`: new config sections; `mm-serve`: boot creates `<data>/graph/` and seeds Being/Person nodes (tempdir test).

**Acceptance:** `cargo test -p mm-graph -p mm-core -p mm-serve` green; server boots with `[graph]` defaults and logs store path + seeded IRIs; `./scripts/check-core-only.sh` updated for 12 crates and still passes.

**Risks:** RocksDB linkage (version skew between cubecast's fork and local `librocksdb`); path-dependency fragility → pin rev + CI check that `~/Build/cubecast` rev matches the recorded one. Mitigation: document exact `pkg-config`/`clang++` versions; keep `in_memory` mode for environments without RocksDB.

---

### Phase 2 — `mm-sharedlib`: the native plugin ABI, loader, and registry

**Goal:** independently compiled `.so` modules load, validate, initialize, register capabilities, and unload safely — with a demo `identity` module proving the boundary.

**Prerequisites:** Phase 1 green. Decide `ABI_VERSION = 1` and freeze its semantics in this phase.

**Work items:**

1. **New crates:**
   - `crates/mm-plugin-abi/` — **no dependencies except `serde`/`serde_json`** (and `std` only). `#[repr(C)]` types exactly per design §5, plus ownership discipline:
     ```rust
     #[repr(C)] pub struct MmStr { ptr: *const u8, len: usize }        // UTF-8, host- or plugin-owned per call contract
     #[repr(C)] pub struct MmRequest  { json_ptr: *const u8, json_len: usize }
     #[repr(C)] pub struct MmResponse { json_ptr: *mut u8, json_len: usize } // plugin allocates, host frees via mm_free
     #[repr(C)] pub struct MmPluginApi { abi_version: u32,
        initialize: extern "C" fn(host: *const MmHostApi) -> i32,
        invoke: extern "C" fn(req: *const MmRequest, resp: *mut MmResponse) -> i32,
        shutdown: extern "C" fn() }
     // + MmHostApi table (log, scoped graph read via JSON bridge, register_capability, get_config, publish_event)
     // + #[no_mangle] extern "C" fn mm_plugin_entry() -> *const MmPluginApi
     // + status codes: 0 ok, 1 bad-arg, 2 not-found, 3 denied, 4 internal; non-zero never panics across FFI
     ```
     JSON is the wire representation in v1 (compact byte buffer reserved for v2). Every fallible FFI entry point is `extern "C"` + `catch_unwind` on the plugin side template (provide a macro in the ABI crate so module authors get it free).
   - `crates/mm-sharedlib/` — the **only crate allowed `unsafe`** (crate-level `allow(unsafe_code)` with justification comment; workspace `forbid` otherwise intact). Wraps `libloading`: `Library::new`, `get(mm_plugin_entry)`, keeps `Library` alive while any `MmPluginApi` pointer is in use (reference-counted handle; `Arc<LoadedModule>`), validates `abi_version == 1` + `manifest.json` (`id`, `version`, `abi_version`, `library`, `capabilities`, `graphs`), calls `initialize(host)`, collects capability registrations, tracks state machine (`Discovered/Loaded/Active/Quiesced/Unloaded`), refuses unload while in-flight calls > 0 (in-flight counter + `quiesce()` barrier with timeout → error, never deadlock).
2. **Manifest contract** (`modules/<id>/manifest.json`, copied next to the built lib):
   ```json
   {"id":"identity","version":"0.1.0","abi_version":1,"library":"libidentity.so",
    "capabilities":["identity.inspect","identity.update"],
    "graphs":["urn:mm:graph:identity"]}
   ```
   Loader rejects: abi mismatch, capability outside declared `graphs`, duplicate capability across two active modules (second load fails loudly), missing `library` file.
3. **Host API (`MmHostApi`) — minimal, scoped:** `log(level, msg)`, `graph_read(graph, sparql_or_pattern) -> JSON` (scoped to manifest `graphs`), `graph_write` (**not** exposed in v1 — writes go through the runtime's `graph` tool path with permission checks; document this), `register_capability(name, help)`, `get_config(key) -> JSON`, `publish_event(type, payload)`. All pointers validated; null → `BAD_ARG`, never UB.
4. **Demo module `modules/identity/`** (independent crate, **excluded** from workspace — see Phase 3 for the build process): implements `identity.inspect` (return Being RDF fragment) and `identity.update` (validate + stage update via host callback), links only `mm-plugin-abi` (by path) + `serde_json`. Ships `manifest.json` + `README.md`.
5. **Registry:** `mm-sharedlib::Registry { modules: HashMap<Id, LoadedModule>, capabilities: HashMap<String, Id> }` with `discover(dir)`, `load(id)`, `unload(id)`, `resolve(capability) -> handle`, all errors as typed `MmError` variants (`AbiMismatch`, `CapabilityConflict`, `ModuleBusy`, …).

**Tests:** ABI layout asserts (`size_of`/`align_of` snapshot — catches accidental repr drift); loader tests with two fixture `.so`s built by the test itself (or prebuilt test fixtures with `#[ignore]` on missing toolchain); manifest validation matrix (bad abi, dup capability, missing lib); unload-while-busy returns `ModuleBusy` and never unloads; `catch_unwind` template test (panicking capability → `INTERNAL`, host survives).

**Acceptance:** `cargo test -p mm-plugin-abi -p mm-sharedlib` green; demo `identity.so` loads/registers/invokes/unloads in a test harness; `check-core-only.sh` updated (14 crates) and green; `rg unsafe crates/` shows hits only under `crates/mm-sharedlib/`.

**Risks:** Rust ABI instability across compiler versions (module built with rustc X, host with rustc Y) — mitigated by C-ABI-only boundary + `rust-toolchain.toml` pin (already `1.96` in repo) recorded in manifest at build time and warned on at load time; `dlclose` hazards — mitigated by quiesce barrier + never unloading a library with live callbacks.

---

### Phase 3 — Selective module build process (build/rebuild only what changed)

**Goal:** `modules/<id>/` crates build independently; rebuilding one module never rebuilds the server or other modules; CI and developers share one script.

**Prerequisites:** Phases 1–2. Toolchains: same `rust-toolchain.toml` (`1.96`) for host and modules.

**Work items:**

1. **Layout + workspace exclusion.** Root `Cargo.toml`: `exclude = ["archive/**", "modules/**", "target/mm-modules/**"]`. Each module has its own `Cargo.toml` (`[package] name = "mm-module-<id>"`, `[lib] crate-type = ["cdylib"]`, pinned `rust-version`, deps limited to `mm-plugin-abi` (path), `serde`, `serde_json` — new deps require review comment in the module README).
2. **Build script `scripts/mm-plugin.sh`** (single entry point; also invoked by CI and the server's `reload --rebuild` path in Phase 6):
   ```bash
   ./scripts/mm-plugin.sh list                       # discover modules/<id>/ (manifest id == dir name?)
   ./scripts/mm-plugin.sh build <id> [--release]     # cargo build -p mm-module-<id> --target-dir target/mm-modules
   ./scripts/mm-plugin.sh build-all [--release]
   ./scripts/mm-plugin.sh rebuild <id> [--release]   # touch + build, or cargo clean -p + build
   ./scripts/mm-plugin.sh check <id>                 # manifest↔lib↔abi validation without loading
   ./scripts/mm-plugin.sh clean [<id>|--all]
   ```
   Implementation notes: script resolves repo root (`git rev-parse --show-toplevel`), passes `--manifest-path modules/<id>/Cargo.toml --target-dir "$ROOT/target/mm-modules/<id>"` so per-module fingerprints stay independent; copies/validates `manifest.json` next to the artifact; stamps `target/mm-modules/<id>/.build-info.json` (`{id, version, abi_version, rustc, profile, git_rev, built_at}`) consumed by the `status` API; `rebuild` = `cargo build` after `cargo clean -p mm-module-<id>` scoped to that module's target dir (never workspace-wide `cargo clean`).
3. **Per-module Makefile-equivalent (optional thin wrapper):** `modules/<id>/BUILD.md` — one-paragraph: how to build, required env (RocksDB **not** needed for modules; they talk to the graph only via host callbacks), how to bump `version`/`abi_version`.
4. **Scaffold the remaining seven modules** as independent crates with stub capabilities (each returns `unimplemented`-style `INTERNAL` + "Phase 5" message until implemented): `user`, `conversation`, `memory`, `goals`, `cognition`, `agent`, `capabilities`. Each gets `Cargo.toml`, `src/lib.rs` (ABI template via `mm-plugin-abi::export!` macro), `manifest.json` (capabilities + graphs per design §2), `README.md`.
5. **CI:** `.github/workflows/` job `plugins` — matrix over `modules/*`: `mm-plugin.sh build <id>` + `check <id>` + per-module `cargo test` (unit tests inside the module crate). Host workspace CI unchanged (still `cargo test --workspace` on the 14 crates only — modules excluded, so a broken module can't redact host CI, and vice versa).

**Tests:** script tests (`tests/` shell test or `bats`-style): `list` finds 8 modules; `build identity` produces `libidentity.so` + valid manifest + build-info; `rebuild memory` does not touch `identity` artifact mtime; `check` rejects hand-corrupted manifest; module stub loads in `mm-sharedlib` harness and reports its declared capabilities.

**Acceptance:** cold `build-all` then `touch modules/memory/src/lib.rs && rebuild memory` rebuilds only memory (demonstrate via mtimes/hashes in review); `cargo metadata --no-deps` still lists only host crates; CI passes.

**Risks:** developers running bare `cargo build` inside `modules/<id>/` polluting the workspace target dir → mitigated by always forcing `--target-dir`; macOS/Windows artifact names (`lib<id>.dylib`/`<id>.dll`) → script + loader both consult `manifest.json:library`, never hardcode `.so`.

---

### Phase 4 — `mm-context`: narrow RDF/XML assembly + `topic.refresh`

**Goal:** the LLM gets small, operation-scoped RDF/XML — never the whole graph — and the conversation topic stays current via the derived (not LLM-supplied) protocol.

**Prerequisites:** Phases 1–3 (store + seed + module stubs). An LLM credential for live topic tests; mock path for CI.

**Work items:**

1. **New crate `crates/mm-context/`.**
   - `ContextAssembler { graph: Arc<mm_graph::GraphEngine>, registry: Arc<RegistrySnapshot> }`.
   - `assemble(area, operation, input) -> RdfXmlFragment`: resolve subsystem+operation → permitted graph scope (static policy table, §7 of design) → read scoped quads → **always** add Being + user + current-topic triples → provider hook: if the owning module is loaded and exports `context_provider`, call it (via `invoke` with a reserved `context.provide` capability) and merge; else fall back to the static default per operation → validate size (`max_fragment_bytes`) → serialize RDF/XML.
   - Static default table (v1, code as config): `memory.store → {self,user,topic,memoryType,related}`, `memory.recall → {query,related,relevance}`, `goals.create → {self,user,goals,priorities}`, `goals.complete → {goal,criteria,dependents}`, `cognition.evaluate → {principles,evidence,assumptions}`, `agent.create → {purpose,handles,budget,capabilities}`. Unknown operation → minimal `{self,user,topic}` + warning event, never the full graph.
   - Read-only guarantee: returned fragment carries no write affordance; document + enforce (no `graph` mutation paths in this crate; mutation only via `mm-substrate`'s `graph`/`invoke` tools).
2. **`topic.refresh` (lives in `conversation` module + `mm-substrate`, assembled by `mm-context`):**
   - Input `{}`. Steps: read last N messages (default 12, token-capped) from agentstream/conversation graph → include previous topic → secondary LLM structured-output call **with tools disabled** (`mm-llm`, schema `{topic: string|null}`) → validate 3–12 words or null → write `conversation:current mm:currentTopic topic:current; topic:current mm:label "..."` (or `<None>` sentinel at controller layer on null; retain previous topic + timestamp for continuity) → return new topic.
   - Controller instruction string (exact quote from design §4) added to the system prompt in `mm-prompt` (new prompt variable `current_topic`, rendered every turn).
3. **Prompt wiring (`mm-prompt`):** `current_topic`, `being_name`, `user_name`, `capability_list` variables; unit tests that the topic line renders and `<None>` renders literally.

**Tests:** assembler tests per operation (fragment contains self/user/topic, excludes unrelated graphs, byte-capped); provider-hook test (loaded module's fragment wins over static default); `topic.refresh` tests: mock LLM returning `{topic:"…"}` updates graph; `null` → `<None>`; overlong topic rejected; secondary call asserts tools-disabled + structured-output schema; conversation-tail test (last-12 truncation).

**Acceptance:** for `memory.store`, the assembled prompt context matches the design §7 example shape (Being+Person+Topic+MemoryContext, nothing else); topic changes only via `topic.refresh`, never via LLM-supplied strings (grep: no path from LLM text into topic write except the structured-output validator).

**Risks:** context too narrow (missing edges) vs. too wide (prompt bloat) — mitigated by per-operation byte budgets + agentstream-logged fragment hashes (`prompt.rendered` already records hashes; extend to context fragments) so regressions are visible.

---

### Phase 5 — `mm-substrate`: six-tool dispatch, permissions, sessions, module implementations

**Goal:** the LLM controls the Being through exactly six tools; every call is permission-checked, journaled, and dispatched to the right module.

**Prerequisites:** Phases 1–4.

**Work items:**

1. **New crate `crates/mm-substrate/`.**
   - `ToolRouter { graph, assembler, registry, coordinator, policy }`. Six tools, schemas frozen in `src/tools.rs` and exported for `mm-prompt`/yoagent tool definitions + OpenAPI/CLI docs from one source:
     - `context {area, operation, input} → RDF/XML`
     - `invoke {capability, input} → result` (resolve via registry; capability-not-found / module-disabled → typed error; per-capability timeout + token budget)
     - `graph {operation, graph, data}` (read/write; validates manifest graph ownership, permission, constraints; all writes are transactions; destructive ops require `confirm`-style explicit flag + journal)
     - `topic.refresh {}` (Phase 4 logic)
     - `agent {operation: create|submit|inspect|steer|interrupt, engine, purpose, …}` (delegates to `mm-agent-runtime` coordinator; session handles recorded in agent graph)
     - `system {operation: capabilities|module-status|lifecycle}` (read-only status + *approved* lifecycle ops; raw load/unload pointers never exposed — lifecycle mutations require operator role, see Phase 6 auth)
   - **Permissions (`src/policy.rs`, implementing `mm-agent::PolicyGate`):** per-tool × per-capability × per-graph allowlist from config; default-deny for `graph` writes, `agent` creation, and `system` lifecycle; execution limits (max tool calls/turn inherited from `[agent]`, plus per-capability timeouts); every denial emits `internal.action{denied}` + is visible in agentstream.
   - **Sessions:** agent-session records (`urn:mm:graph:agent`) with purpose, handles, budget, state; `steer`/`interrupt` map to coordinator cancel/steer paths.
   - **Journaling:** every dispatch emits `run.tool_call`/`run.tool_result` + `internal.action` (load/stage/commit/discard) through the existing `EventStore`/`LlmGateway` path — no second log.
2. **Implement the eight modules** (replace Phase-3 stubs, one PR per module, each independently rebuildable):
   - `identity`: `inspect`/`update`; `user`: `inspect`/`update`/`preferences`; `conversation`: `append`/`tail`/`topic.refresh-impl`; `memory`: `store`/`recall`/`consolidate`/`associate`; `goals`: `create`/`complete`/`prioritize`/`progress`; `cognition`: `evaluate`/`principles`; `agent`: `create`/`submit`/`inspect`/`steer`/`interrupt` (thin over coordinator); `capabilities`: `list`/`resolve`/`describe`.
   - Each module: JSON in/out schemas in `manifest.json` (or adjacent `capabilities/*.json`), graph-ownership respected, unit tests inside the module crate.
3. **Loop integration:** register the six tools with yoagent (`mm-agent-yoagent` tool schemas generated from `mm-substrate::tools`), system prompt updated (identity, user, topic, capability summary, topic-refresh rule).

**Tests:** router tests (all six tools happy-path over in-memory graph + mock modules); permission matrix (deny覆盖 each axis); unknown-capability error; timeout path; agent create→inspect→interrupt lifecycle; module unit tests per capability; loop-level test: scripted mock LLM performs `context → invoke memory.store → respond` and the reply + journal match.

**Acceptance:** scripted end-to-end turn exercises `context`+`invoke` without touching raw SPARQL/filesystem/loader from the model side (assert by offering only the six schemas to the mock); `system{capabilities}` reflects actually-loaded modules; destructive `graph` write without confirm flag is denied and journaled.

**Risks:** capability-name squatting / conflicts — loader already rejects duplicates; version skew between tool schemas and module code — `manifest version` + `abi_version` surfaced in `system{module-status}`; trusted-code assumption — document loudly (untrusted modules need process isolation, out of scope; server stays loopback-only).

---

### Phase 6 — Live plugin management API (server side)

**Goal:** operators manage modules on a running server without restart: list, status, install, enable, disable, reload (hot), uninstall — with safety rails.

**Prerequisites:** Phases 1–5 (registry + router live in `AppState`).

**Work items:**

1. **`AppState` additions:** `plugins: Arc<RwLock<PluginManager>>` (`PluginManager` wraps `mm-sharedlib::Registry` + build-info + config), sharing the same `Arc<ApplicationService>`/`Cubecast` handle pattern as cubecast's `ontology-api::AppState`. `PluginManager` methods: `list()`, `status(id)`, `install(pkg)`, `enable(id)`, `disable(id)`, `reload(id, rebuild: bool)`, `uninstall(id)`.
2. **Routes (Axum, in `crates/mm-serve/src/routes/plugins.rs`, registered in `routes/mod.rs`):**
   ```
   GET    /api/plugins                      → list (id, version, abi, state, capabilities, graphs, build-info)
   GET    /api/plugins/{id}                 → status (state, in-flight calls, last error, build-info)
   POST   /api/plugins/{id}/enable          → load→validate→init→register→ACTIVE
   POST   /api/plugins/{id}/disable          → deactivate→quiesce→unload (refuse while busy w/ 409 + Retry-After)
   POST   /api/plugins/{id}/reload           → hot reload; body {rebuild: bool} (rebuild shells to scripts/mm-plugin.sh build <id>)
   POST   /api/plugins/install              → body {path|url, manifest} → stage to modules/<id>/, validate, optionally enable
   DELETE /api/plugins/{id}                 → disable + remove artifact (requires confirm:true, mirrors onto destructive gate)
   GET    /api/plugins/openapi.json         → plugin-surface schema (or fold into main openapi if one exists)
   ```
   Plus graph/context read surfaces used by the CLI (or reuse generic envelope):
   ```
   POST   /api/graph/query                   → scoped read (internal/operator; never offered to LLM)
   GET    /api/system/status  (extend)       → include graph path, plugin counts, abi_version
   ```
   Semantics copied from `ontology-api`: handlers translate transport input → internal command → `CommandResult` JSON; Bearer auth middleware when `MM_API_KEY`/`[server] api_key` set (add config in this phase); global rate limit (429 + `Retry-After`); `metrics` counters extended (plugin ops count).
3. **Safety rules (document + enforce):** quiesce-with-timeout before unload/reload (409 if busy); `install` validates manifest + abi before touching the live registry (stage-then-activate, rollback on init failure); `uninstall`/`disable` of `capabilities` or `conversation` (core modules) requires `confirm:true` + operator role and logs a warning event; every mutation emits agentstream `internal.action` + returns the new registry snapshot.
4. **Config:** `[server] api_key` (env `MM_API_KEY` wins), `[plugins] allow_rebuild_via_api = false` default (local-only rebuild unless explicitly enabled — rebuilding shells out, so gate it), `plugin_api_enabled = true`.
5. **OpenAPI:** hand-write or derive `openapi.json` for the plugin surface (follow `ontology-api/src/openapi.rs` pattern) so the CLI can be generated/validated against it.

**Tests (`crates/mm-serve/tests/routes.rs` style):** list empty → install fixture → enable → status ACTIVE → disable → 409-while-busy (hold an in-flight call) → reload preserves graph data → uninstall removes; auth tests (no key → 401 when configured); rate-limit test; OpenAPI snapshot test.

**Acceptance:** against a live `mm-serve`, `curl` enables/disables/reloads `memory` without restart and a subsequent turn still uses `memory.recall`; busy-module disable returns 409, not a crash; install of a bad-abi fixture is rejected with a typed error and the prior registry is untouched.

**Risks:** `reload --rebuild` shelling out from the server (command injection, long builds blocking the event loop) — mitigated by `allow_rebuild_via_api=false` default, `shlex`-style arg allowlisting (only `<id>` matching `^[a-z0-9_]+$`), `tokio::process::Command` + timeout + streaming build log as a background job (cubecast `POST /api/v1/jobs` pattern) rather than a blocking call.

---

### Phase 7 — `mm` CLI: remote administration for graph + plugins (`onto` pattern)

**Goal:** `mm` CLI manages live servers exactly like `onto` manages cubecast: same connection/profile/output/dry-run/confirm mechanics, new `plugin`/`graph`/`context` verbs.

**Prerequisites:** Phase 6 API frozen (OpenAPI snapshot).

**Work items:**

1. **New crate `crates/mm-cli/`** (binary `mm`; **not** in the default workspace members for server builds? — decide: include as workspace member like `mm-serve`, it only adds `clap`+`reqwest` which are already deps).
   - `src/cli.rs` (Clap, mirroring `onto`):
     ```
     mm [--server URL] [--api-key KEY] [--profile NAME] [--output json|yaml|table] [--dry-run] [--yes] <command>
       plugin list | status <id> | enable <id> | disable <id> | reload <id> [--rebuild] |
              install --path P|--url U [--enable] | uninstall <id> [--confirm]
       graph query --sparql S --graph G | update … | import --file F --format ttl | export --output O
       context assemble --area A --operation O --input I
       topic refresh | show
       system status | capabilities
       server ... (pass-through: health, sessions) — convenience only
       shell                                   # interactive REPL like `onto shell`
     ```
   - `src/client.rs` (`Connection { server, api_key, output, dry_run, assume_yes }`, `Invocation`, `send()`, `print()`, `confirm()`, 300s timeout, profiles in `~/.config/mm/cli.toml` with `MM_CLI_CONFIG` override, env `MM_SERVER`/`MM_API_KEY`/`MM_PROFILE`) — port from `ontology-cli`, do not reinvent.
   - Destructive gates: `uninstall`, `graph update`, `disable` on core modules → `confirm()` unless `--yes` or non-TTY (auto-allow in non-TTY matches `onto`; document it).
   - `--dry-run` prints the exact HTTP request (method/URL/body) without sending; `--output table` renders `items` arrays like `onto`.
2. **Profiles + docs:** `~/.config/mm/cli.toml` example, `infodocs/operator-guide.md` section (local vs. remote server, Bearer setup, profile switching), shell completion (`clap_complete`, optional).
3. **Parity tests:** CLI `--dry-run` golden tests per subcommand (assert URL+body without a server); live tests against a temp `mm-serve` (enable/disable/reload round-trip); `confirm` behavior tests (yes flag, piped stdin).

**Acceptance:** `mm --server http://127.0.0.1:8899 plugin list --output table` works; `mm plugin reload memory --rebuild` triggers a server-side rebuild job and reports completion; `mm graph query …` and `mm context assemble …` return the same bytes as direct `curl`; `mm --dry-run plugin uninstall memory` prints without touching the server.

**Risks:** CLI/server schema drift — mitigated by testing the CLI against the checked-in `openapi.json` snapshot (fail CI on drift, same as the existing `export_agentstream_bindings` pattern: `cargo test -p mm-serve` rewrites/fails if the CLI help or OpenAPI differs).

---

### Phase 8 — Hardening, ontology completion, docs, and cutover

**Goal:** production-grade substrate: complete ontology, permissions audit, benchmarks, operator docs, and a clean cutover checklist.

**Prerequisites:** Phases 1–7 functionally complete.

**Work items:**

1. **Ontology completion (`ontology/`):** finish `goals.rdf`, `cognition.rdf`, `agent.rdf`, `capabilities.rdf`, `user.rdf`; SHACL-style validation rules (via cubecast `owl`/`validate` or module-level checks — pick one, document); versioned releases (`ontology/CHANGELOG.md`, immutable version IRIs `urn:mm:ontology:<name>:<ver>` mirroring cubecast registry releases).
2. **Security/permissions audit:** default-deny matrix review (tool × capability × graph × role: `llm` vs `operator` vs `module`); Bearer-auth coverage on all mutating routes; destructive-confirm coverage; `unsafe` re-audit (`rg unsafe` → only `mm-sharedlib`); fuzz the ABI boundary (malformed JSON, null pointers, oversized payloads) with `cargo fuzz` or `proptest` (already a workspace dep).
3. **Reliability:** quiesce/unload stress tests (concurrent invokes during reload, N=1000); RocksDB backup/restore docs + `graph export` round-trip test (copy cubecast `docs/operations.md` structure: deployment, health, rate limiting, backup, recovery); server crash-recovery test (kill -9 during turn → `server.lock` released? graph consistent? agentstream replays?).
4. **Performance:** `cargo bench -p mm-graph` (seed, scoped read, fragment assemble, SPARQL tail read) with baseline numbers recorded in `infodocs/`; fragment byte-budget tuning from real prompt sizes; plugin dispatch overhead measurement (JSON bridge vs. future byte-buffer — record decision, don't optimize prematurely).
5. **Docs:** `infodocs/components-and-status.md` (new crates + routes), `infodocs/operator-guide.md` (install/enable/reload workflows, Bearer, profiles, backup), `design/mind/` retrospective (what diverged from `cognitive_substrate1.md` and why), module authoring guide (`modules/BUILD.md` + ABI + manifest reference + worked `memory` example).
6. **Cutover checklist:** `check-core-only.sh` final crate list; workspace `exclude` audit; `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check` green; frontend: transcript/dock show tool calls for the six tools (extend `frontend/src/lib/wire/agentstream.ts` via the existing `export_agentstream_bindings` flow if event shapes changed); e2e: boot → seed → enable all → scripted turn (`context→invoke→graph→respond`) → reload one module mid-run → turn still succeeds.

**Tests:** full matrix green + benches recorded + fuzz clean for a defined corpus/time; backup/restore e2e; kill-recovery manual sign-off.

**Acceptance (program exit criteria):**
- Server boots from clean `data/` with only config + `mm-plugin.sh build-all`; all eight modules ACTIVE; `system{capabilities}` lists every design-§2 capability.
- A scripted user turn stores and recalls a memory, creates and completes a goal, and shows correct Being/user/topic separation in every fragment.
- Operator can `mm plugin disable memory`, observe `invoke memory.recall` failing typed (not crashing), then `mm plugin enable memory` and observe recovery — all without restart.
- No LLM-offered schema includes SPARQL, filesystem, or loader controls (assert from exported tool schemas).
- Docs let a new engineer go from zero to running substrate + custom module in under an hour (test by handoff).

**Risks:** scope creep (planner/reasoner/framework requests mid-program) — park in `design/mind/future.md`, do not expand the six tools; RocksDB-in-CI flakiness — keep `in_memory` as the CI default, persistent-mode tests nightly-gated.

---

## 3. Build/rebuild process (normative)

This is the process Phases 3/6/7 implement; it is stated once here so script, server, and CLI agree.

```bash
# One-time: build everything (host + all modules)
cargo build -p mm-serve -p mm-cli          # host workspace only; modules excluded
./scripts/mm-plugin.sh build-all --release # each modules/<id>/ → target/mm-modules/<id>/release/

# Daily: rebuild exactly one module after editing it
./scripts/mm-plugin.sh rebuild memory --release

# Validate without loading
./scripts/mm-plugin.sh check memory

# Live server (no restart):
mm plugin reload memory                    # hot-swap .so, graph untouched
mm plugin reload memory --rebuild          # server runs build-all-equivalent for that id, then hot-swaps
mm plugin disable memory && mm plugin enable memory   # quiesced unload + fresh load
```

**Rules:**

1. Modules are never workspace members (`exclude = ["modules/**"]`); the host never rebuilds when a module changes and vice versa.
2. The loader resolves the artifact path from `manifest.json:library` (handling `.so`/`.dylib`/`.dll`), never a hardcoded extension.
3. Every build stamps `.build-info.json` (`rustc`, `abi_version`, `git_rev`, `profile`, `built_at`); `plugin status` and `system{module-status}` report it; mismatched `rustc` vs. host emits a warning event (hard error only on `abi_version` mismatch).
4. Server-side rebuild via API is disabled by default (`allow_rebuild_via_api = false`); when enabled it runs as a tracked background job with arg-allowlisted `^[a-z0-9_]+$` ids, timeout, and streamed logs — never a blocking shell in the request handler.
5. `rebuild` must not change other modules' artifacts (CI asserts mtimes/hashes).

## 4. API ↔ CLI map (normative)

| Operator intent | HTTP (Phase 6) | CLI (Phase 7) |
|---|---|---|
| List modules | `GET /api/plugins` | `mm plugin list [--output table]` |
| Module status | `GET /api/plugins/{id}` | `mm plugin status <id>` |
| Enable | `POST /api/plugins/{id}/enable` | `mm plugin enable <id>` |
| Disable (quiesced) | `POST /api/plugins/{id}/disable` | `mm plugin disable <id>` |
| Hot reload | `POST /api/plugins/{id}/reload {rebuild?}` | `mm plugin reload <id> [--rebuild]` |
| Install | `POST /api/plugins/install {path\|url, manifest, enable?}` | `mm plugin install --path P\|--url U [--enable]` |
| Uninstall (confirm) | `DELETE /api/plugins/{id} {confirm:true}` | `mm plugin uninstall <id> [--yes]` |
| Scoped graph read | `POST /api/graph/query` | `mm graph query --sparql S --graph G` |
| Controlled write | `POST /api/graph/update` (confirm for destructive) | `mm graph update … [--yes]` |
| Context preview | `POST /api/context/assemble` | `mm context assemble …` |
| Topic ops | (via `topic.refresh` tool; `GET /api/topic` read-only) | `mm topic show \| refresh` |
| Server health | `GET /api/health` (extended) | `mm system status` |
| Capability list | `GET /api/system/capabilities` (or `system{capabilities}`) | `mm system capabilities` |

Auth: `Authorization: Bearer <key>` when configured (`MM_API_KEY` / `[server] api_key` / `~/.config/mm/cli.toml` profiles), exactly like `onto`. Errors: typed JSON (`{code, message, retryable}`), `409 + Retry-After` when a module is busy, `401` unauthenticated, `403` forbidden (LLM role attempting operator lifecycle).

## 5. Risks and mitigations (cross-phase)

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| RocksDB/toolchain skew (host vs. cubecast fork vs. modules' rustc) | Med | High | Pin `rust-toolchain.toml` everywhere; record cubecast rev; `in_memory` fallback; CI checks versions |
| `unsafe` creep beyond `mm-sharedlib` | Low | High | Workspace `forbid(unsafe_code)` + crate-level allow only in `mm-sharedlib`; `rg unsafe` in CI |
| Capability/graph permission bypass | Med | High | Default-deny policy; ownership checks in `graph` tool (not in modules); audit in Phase 8; every denial journaled |
| Unload-while-executing (use-after-free) | Med | Critical | In-flight counter + quiesce barrier + timeout→409; `Library` lifetime tied to handle `Arc`; fuzz the boundary |
| API/CLI/OpenAPI drift | Med | Med | Snapshot tests (`openapi.json`, `--dry-run` goldens, bindings export pattern) |
| Prompt bloat from over-wide context | Med | Med | Byte budgets + fragment-hash logging + per-operation tuning in Phase 8 benches |
| Scope creep (planner/reasoner too early) | High | Med | Explicit non-goals; `future.md` parking lot; six tools frozen until Phase 8 exit |

## 6. Work sequencing and review gates

```
Phase 1 (graph+config+seed) ─┐
Phase 2 (ABI+loader+identity) ┼─► Phase 3 (build process + stubs) ─► Phase 4 (context+topic)
   └─ both gate Phase 3 ─────┘                                         │
Phase 5 (six tools + 8 modules) ◄──────────────────────────────────────┘
   │ Phase 6 (plugin API) ─► Phase 7 (mm CLI) ─► Phase 8 (harden + docs + cutover)
```

- Gate reviews after Phases 2 (ABI freeze), 5 (tool-schema freeze), and 6 (API freeze) — each freeze is recorded as a versioned snapshot (`abi_version`, tool-schema version, `openapi.json`).
- Per-phase PR discipline: one module per PR in Phase 5; script+CI in Phase 3 before any module depends on it.
- Definition of done for every phase: tests + acceptance criteria above green, `clippy -D warnings`, `fmt --check`, guard script updated and passing, docs section written — no phase is "code complete" without its docs.
