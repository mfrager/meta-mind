# Talk Server Implementation Plan — 8 Phases

Source: `design/talk2/talk_server_design.md`.

Goal: build the combined Talk server in eight ordered phases. Each phase
delivers a working vertical slice, adds its build-time tests, and ends with a
green gate. Every phase preserves the current HTTP profiles and client
behavior.

Rules for the whole plan:

- Follow the work in phase order. Do not start a later phase while an earlier
  exit criterion is open.
- Keep the current `GraphEngine` RDF backend, `TurnState`, SSE adapters,
  replay buffer, idempotency, and cancellation by request ID.
- Add one behavior at its lowest test layer first. Add one black-box flow when
  the behavior reaches the server.
- Every contract test uses a scripted model, temporary storage, and no public
  network.
- The full build gate is required in Phase 8. Earlier phases use the same
  commands with `--through-phase N`:

```text
cargo test --workspace --all-targets
python3 talk/test_contracts.py --through-phase N
```

The final gate adds:

```text
cargo build -p talkd -p talk-cli
python3 talk/test_contracts.py
python3 talk/test_protocol.py
```

Work is split into the following phases:

| Phase | Name | Main result | Contract IDs |
|---|---|---|---|
| 1 | Foundations, config, and testkit | Validated config, plugin face types, test harness, and contract manifest | Setup for all |
| 2 | Semantic data store and `data` tool | Atomic RDF tree, protected paths, bootstrap, migration, and `data` | C01, C02 |
| 3 | Prompt compiler and semantic VFS | Two-layer prompt, stable cache prefix, read-only VFS, and `bash` | C01, C03, C05 |
| 4 | Ogham context and persistent CCR | Session context, compaction, recall, hydration, and legacy fallback | C02, C04, C09 |
| 5 | Conversational Frame Engine | Frame model, transitions, hidden planning control, persistence, and views | C06 |
| 6 | Tasks, request delegation, and scheduler | Task registry, `ps`/`kill`, scripts, bounded `request`, and schedules | C02, C06, C07, C08 |
| 7 | Turn orchestration and server integration | One integrated turn loop, plugin order, lifecycle, protocol, and restart | C01, C02, C04, C06, C07, C09 |
| 8 | Hardening, complete gate, and release readiness | Full security, failure, restart, and contract proof | C10 and full gate |

---

## Phase 1 — Foundations, Config, and Testkit

**Outcome:** The repository has the new configuration schema, shared face
types, plugin registration points, deterministic test kit, contract manifest,
and test scripts. Existing behavior still runs on the old path. No new feature
is enabled for users yet.

**Design references:** Sections 3, 4.2, 14, 15, 16, 18, and 19.

**Depends on:** Current Talk Phase 3 code and passing existing tests.

### 1.1 Work packages

| Package | Files | Work |
|---|---|---|
| Dependency check | `Cargo.toml`, `Cargo.lock`, `talk/crates/*/Cargo.toml` | Add `tokio-util` usage, select a supported `ogham` version and persistent CCR backend, add `periodically` with Tokio and cron features, and add a timezone crate such as `chrono-tz`. Record exact crate versions in `Cargo.lock`. Verify each selected API compiles with a small probe. If a required backend feature is missing, fail in the probe, not at runtime. |
| New workspace test crate | `talk/crates/talk-testkit/Cargo.toml`, `src/lib.rs` | Add the test-only library crate. It has no production dependencies on `talkd`. Add it to the workspace members. |
| Testkit server fixture | `talk-testkit/src/server.rs`, `src/http.rs`, `src/events.rs` | Start and stop a real `talkd` on an ephemeral loopback port with a temporary store. Add raw HTTP helpers for canonical, native, OpenAI, and VCHP profiles. Parse SSE into ordered events and assert exactly one terminal event. |
| Testkit model fixture | `talk-testkit/src/fake_llm.rs` | Add an in-process or loopback scripted model. Scripts hold ordered replies with text chunks, tool calls, the hidden `frame` control, delays, errors, early stream close, and no reply. Record each request. The request record holds messages, tool names and order, cache mode, model name, and limits. |
| Testkit store, clock, faults, snapshots | `src/store.rs`, `src/clock.rs`, `src/faults.rs`, `src/snapshot.rs` | Add temporary RDF and CCR paths, reopen helpers, a controllable clock, injected RDF/CCR/model/timeout failures, and normalized golden-file comparison. Normalize IDs, time, temp paths, and revisions. |
| Config schema | `talk/crates/talk-pack/src/config.rs` | Add `[context]`, `[frames]`, `[data]`, `[request]`, `[tasks]`, and `[scheduler]`, named `[models.<name>]` profiles, and `[agent].max_tool_result_chars`. Keep all existing keys. Reject unknown keys. Implement every validation rule from Section 15. Add clear error messages naming the section and key. |
| Config defaults and example | `config/talk.toml`, `talk/README.md` | Add documented example sections and defaults. Keep the current bind and model settings. Show that legacy history limits apply only when `[context] enabled = false`. |
| Face and type definitions | `talk/crates/talk-pack/src/runtime.rs`, `src/lib.rs` | Add trait boundaries for `DataStore`, `ContextManage`, `FramesManage`, `TasksManage`, and `SchedulesManage`. Add basic value types only: data paths, batch items, task IDs, and error codes. Do not add service logic yet. |
| Plugin registration points | `talk-pack/src/plugins.rs` | Extend `CORE_BINDINGS` with `data.store`, `context.manage`, `frames.manage`, `tasks.manage`, and `schedules.manage`. Keep boot on the old plugin set until each provider exists. Add feature flags or not-yet-provided markers so Phase 4 through 6 can add providers in dependency order without breaking boot. |
| Contract manifest | `talk/test-contracts.toml`, `talk/test_contracts.py` | Create the manifest for C01 through C10. Each listed test has a `phase` field. The script runs `cargo test --workspace --all-targets -- --list --format terse`, checks test existence and non-ignored status, and supports `--through-phase N`. With no flag it checks all contracts. |
| Testkit self-tests | `talk/crates/talk-testkit/tests/*.rs`, `talk/test_contracts_selftest.py` optional | Prove server start/stop, fake model scripts, SSE parsing, temp store isolation, clock control, fault injection, and snapshot normalization. Prove the manifest script fails on a missing test and on an ignored test. |

### 1.2 Rules to enforce in this phase

- Every new config section has a successful parse test and at least one
  invalid-value test for each validation rule in Section 15.
- A named model profile does not reuse `[llm.openai]` implicitly. It must
  provide its own model, host, token limit, and temperature.
- `ccr_path` is required when `reversible = true`. A missing backend must fail
  boot later; do not add a memory fallback.
- Testkit tests never use a fixed port, real time, the project `data/`
  directory, or the public network.
- The manifest has all contract IDs from the start, but an intermediate phase
  passes only for tests whose `phase` is at or below the requested phase.
- The old server path stays live. Phase 1 must not change current responses or
  prompts except where a config field is explicitly enabled.

### 1.3 Tests

| Test area | Layer | Required checks |
|---|---|---|
| Config parsing | Unit | Defaults parse; every section parses; unknown keys fail; all numeric, enum, root, profile, and cross-field rules fail clearly. |
| Testkit fixtures | Unit/component | Ephemeral server binds; scripted model returns text, tool calls, and errors; event parser detects extra terminal events and early close; reopen helper keeps temp storage. |
| Manifest gate | Script self-test | Missing test fails; ignored test fails; wrong phase fails until its phase is included; complete list passes. |
| Regression | Full existing suite | All existing Talk tests pass with old behavior. |

### 1.4 Exit criteria

- `cargo test --workspace --all-targets` passes.
- `python3 talk/test_contracts.py --through-phase 1` passes.
- All dependency probes compile, and the chosen versions are locked.
- Config validation and testkit fixtures are ready for Phase 2.

### 1.5 Risks and controls

- **Ogham or scheduler API mismatch:** resolve in the dependency probe before
  any service code depends on it. Record the exact features in the crate list.
- **Testkit hides real failures:** black-box tests use the real `talkd` binary
  and real HTTP. The scripted model is the only fake external service.
- **Config work breaks old startup:** keep legacy defaults and run all current
  startup and turn tests after the config edit.

---

## Phase 2 — Semantic Data Store and `data` Tool

**Outcome:** The server has one hierarchical data tree backed by RDF. The model
can read and change it through the `data` tool. Bad batches change nothing.
Protected paths are denied. Existing data migrates once. Values and revisions
survive a store reopen.

**Design references:** Sections 4, 5, 14.1, 16.1, and 18 (C01, C02).

**Depends on:** Phase 1.

### 2.1 Work packages

| Package | Files | Work |
|---|---|---|
| Path rules | `talk-pack/src/data/paths.rs` | Parse and validate dot paths with `[a-z0-9][a-z0-9_-]*` segments. Limit to 1 through 8 segments and 256 bytes. Reject uppercase and empty segments. Add path normalization only for safe internal lookup; never rewrite model input. Add protected-root and read-only-path checks. |
| Data tree index | `talk-pack/src/data/tree.rs` | Add directory and value nodes. Enforce "directory or value, never both". Implement working-copy validation for ordered `set` and `delete` items: create parents, replace values, reject value parents, reject non-empty directory delete, reject unknown delete. Add root seeding and fixed root descriptions. |
| RDF mapping | `talk-pack/src/data/rdf.rs` | Map paths to `urn:talk:data:<encoded>` resources in `urn:talk:graph:data`. Store kind, name, parent, path, value, datatype, description, order, revision, and protection marker. Keep one root resource. Add a generic `apply_quads_transactional` helper under the existing `RdfStore::write_lock`. Read old affected quads before writing; restore them if a write fails; keep the old revision. |
| Data service | `talk-pack/src/data/mod.rs`, `src/data/store.rs` (if needed) | Implement read tree, node lookup, snapshot, revision, and atomic batch apply. Keep an in-memory index and rebuild it when the RDF revision does not match. Reject unknown fields, too many items, value size over limit, batch size over limit, and disallowed roots. |
| Bootstrap and migration | `talk-pack/src/data/bootstrap.rs` | On first boot seed allowed root directories and descriptions. Seed `assistant.name` from the system prompt or config default. Do not invent `user.name`. Migrate `/user/name.txt` once to `user.name`. Leave sessions and messages in the session graph. Add schema/bootstrap version metadata. |
| `data` tool | `talk-pack/src/tools/data.rs`, `src/tools/mod.rs` | Implement the exact design5 schema with `items[]` of `set` and `delete`. Use only `key` and `value` fields as defined by Section 5. Return `ok`, `results`, `revision`; on failure return `ok: false`, `error`, `failed_index`, and `path` where known. Add compact tool events and value redaction rules from Section 5.5. |
| Plugin and runtime wiring | `talk-pack/src/plugins.rs`, `src/runtime.rs`, `src/boot.rs`, `src/lib.rs` | Add `talk-rdf` data storage contract and `data.store` binding. Set it as the source for the VFS later. Register the `data` tool in the dispatcher while keeping the old loop behavior until Phase 7. |
| Legacy compatibility | `talk-pack/src/vfs.rs` or replacement hook | Keep current `/user/name.txt` readable via the data tree projection. Do not remove existing session transcript routes in this phase. |

### 2.2 Behavior rules

- Each `data` call is one atomic batch. Validate all items against a working
  copy, then commit once under the write lock, then increment the revision
  once.
- A failed RDF commit restores old quads and leaves the old revision. Never
  return success after a failed commit.
- Protected roots and read-only paths are checked before changes. `runtime`,
  `process`, `scheduler`, `conversation.history`, and `conversation.frames`
  are read-only through `data`.
- `user.name` and `assistant.name` must be non-empty, at most 80 characters,
  and must have no control characters. Context, topic, and activity values are
  labels, not RDF URIs.
- The model never sees node IRIs through `data` or tool output.
- The data tool description includes the allowed roots and the rule that
  paths use dots, not slashes.

### 2.3 Tests and contracts

| Test file | Scenario | Layer | Contract |
|---|---|---|---|
| `talk-pack/tests/data_paths.rs` | Path syntax, segment count, byte limit, uppercase rejection, protected-root check | Unit/component | C01 |
| `talk-pack/tests/data_store.rs` | `data_set_creates_paths`, `data_directory_rules`, `data_value_limits`, `data_batch_is_atomic`, `data_protected_path_denied` | Component | C01 |
| `talk-pack/tests/data_rdf.rs` | RDF mapping, revision increment, index rebuild after mismatch, injected commit rollback keeps old values and revision | Component | C01, C10 |
| `talk-pack/tests/data_restart.rs` | `data_survives_restart`: reopen the same temporary graph and check paths, values, descriptions, and revision | Component | C02 |
| `talk-pack/tests/data_bootstrap.rs` | First-boot roots and descriptions, assistant name seed, no invented user name, one-time `/user/name.txt` migration | Component | C01, C02 |
| `talk-pack/tests/data_tool.rs` | Tool schema shape, response shape, item results, failure fields, unknown fields rejected, compact event fields | Component | C01 |

### 2.4 Exit criteria

- All Phase 2 tests pass.
- Atomic failure and rollback tests pass with an injected RDF failure.
- Reopening a temporary graph gives the same paths and revision.
- The old server still boots and existing tests pass.
- `python3 talk/test_contracts.py --through-phase 2` passes for all C01 and C02
  tests assigned to this phase.

### 2.5 Risks and controls

- **Partial commits:** every write goes through the transactional helper. A
  direct `GraphEngine` write for data fails review and a lock test.
- **Migration runs twice:** store a bootstrap version and test two opens.
- **Slow rebuilds:** only rebuild when the RDF revision differs from the
  index. Test the mismatch path directly.

---

## Phase 3 — Prompt Compiler and Semantic VFS

**Outcome:** One compiler builds the stable prompt prefix and the dynamic
overlay. The model sees learning policy and live data. `bash` exposes a
read-only semantic VFS with discovery descriptions, projections, and strict
write denial. A topic change changes only the dynamic overlay.

**Design references:** Sections 6, 8, 9, 14.1, 15.8, 16.1, and 18 (C01, C03,
C05).

**Depends on:** Phase 2.

### 3.1 Work packages

| Package | Files | Work |
|---|---|---|
| Prompt template validation | `talk-pack/src/prompt/mod.rs`, `src/prompt/template.rs` | Keep `prompt.path` as the stable instruction source. On boot fail if the file is missing, empty, or lacks the named sections `identity`, `conversational planning`, `persistent data`, `discovery`, `delegation`, and `tools`. Fill identity placeholders from prompt data or config. Add no timestamps, request IDs, or revisions to the stable template. |
| Policy blocks | `talk-pack/src/prompt/policy.rs` | Add stable policy text for persistent learning, discovery, tool order, read-only VFS, delegation, and frame planning. The learning block contains the save/no-save decision procedure and path examples from Section 9. |
| Two-layer compiler | `talk-pack/src/prompt/compiler.rs` | Compile a stable prefix from the template, identity, and stable data. Compile a dynamic overlay from conversation topic/context/activity, active frame summary, current time when required, and live dynamic data. Keep section order fixed. Return both parts plus a stable hash. |
| Prompt cache behavior | `talk-pack/src/prompt/cache.rs` | Keep the stable prefix bytes unchanged across turns with no stable-data change. Put only dynamic values in the overlay. Add a test helper that reports which compiled section changed. |
| VFS tree and metadata | `talk-pack/src/vfs/mod.rs`, `src/vfs/tree.rs` | Build a read-only tree from data, history, context, frames, tasks, and scheduler views. Attach name, type, read permission, description, and source. Keep the model path convention: dot paths map to slash paths. Add `/genome` as a read-only view of `personality` and `behavior`. |
| Discovery and read commands | `talk-pack/src/vfs/lsinfo.rs`, `src/vfs/read.rs`, `src/vfs/rdf_view.rs`, `src/vfs/projections.rs` | Implement `lsinfo` with output caps and a truncation marker. Implement `cat` for data values, name aliases, generated profile and transcript projections, and explicit read-only RDF views that hide internal metadata. Deny missing paths, protected metadata, and path traversal. |
| Bash tool | `talk-pack/src/tools/bash.rs`, `src/bash.rs` compatibility layer | Keep the existing `bash` tool name. Restrict it to the semantic VFS read commands and safe discovery commands from Section 8. Deny redirection, write commands, host paths, absolute host paths, and shell escape syntax. Return clear errors. Do not start a host shell. |
| Tool registry | `talk-pack/src/tools/mod.rs` | Register `bash` and `data` in that fixed order. Reserve the next slot for `request` and the hidden `frame` control in later phases. Keep tool descriptions stable for cache use. |
| Prompt integration | `talk-pack/src/agent.rs`, `src/runtime.rs`, `src/plugins.rs` | Connect the compiler to the turn input path without yet adding context management or frames. Keep old public faces used by `talkd`. Add a no-op dynamic section for features not built yet. |

### 3.2 Behavior rules

- Stable prompt output must be byte-identical when stable data is unchanged.
  Topic, time, active task list, and active frame text belong in the dynamic
  overlay.
- `lsinfo` lists names, types, and descriptions. It never prints raw RDF
  internals. Its output uses the configured cap and marks truncation.
- `cat` can read data values and projections. It cannot read protected graphs,
  secrets, or internal frame/context metadata.
- Bash is read-only for persistent data. It rejects writes and host access
  before any action runs.
- VFS results reflect data changes immediately on the next read.
- Tool descriptions and order stay fixed across turns.

### 3.3 Tests and contracts

| Test file | Scenario | Layer | Contract |
|---|---|---|---|
| `talk-pack/tests/prompt_compiler.rs` | `C03 stable_prefix_unchanged`, `C03 dynamic_overlay_has_live_values`, `C03 prompt_has_no_unstable_values` | Component | C03 |
| `talk-pack/tests/prompt_template.rs` | Missing, empty, and missing-section prompt files fail boot; valid template fills placeholders; stable policy blocks appear once | Component | C03 |
| `talk-pack/tests/prompt_learning.rs` | `learning_prompt_guides_save`: scripted model saves a decision through `data` and reads it back on a later turn | Component | C01 |
| `talk-pack/tests/vfs_tree.rs` | `vfs_lsinfo_descriptions_and_caps`, `vfs_cat_and_projection`, `vfs_writes_are_denied`, `vfs_data_changes_are_visible` | Component | C05 |
| `talk-pack/tests/bash_security.rs` | Read commands work; write redirection, write command, host path, and injection syntax are denied before execution | Component | C05, C10 |
| `talk-protocol` / existing tests | Existing OpenAI and canonical shapes still parse with the updated prompt path | Existing | C09 |

### 3.4 Exit criteria

- Prompt snapshot test normalizes no stable values and passes across repeated
  turns. A topic change modifies only the dynamic overlay.
- Every VFS read and denial test passes. No host shell is started in any test.
- Tool order is `bash`, `data` in this phase, with reserved slots tested as
  absent or hidden.
- Existing turn and protocol tests pass.
- `python3 talk/test_contracts.py --through-phase 3` passes.

### 3.5 Risks and controls

- **Prompt cache churn:** test byte equality directly. Do not add time or IDs
  to stable sections for convenience.
- **Bash becomes a host shell:** implement commands as parsers over the VFS,
  not by spawning `sh`. Add a lock test that the bash path has no process
  spawn.
- **Leaky RDF view:** filter protected metadata in one serializer and test
  that no protected IRI or secret can appear.

---

## Phase 4 — Ogham Context and Persistent CCR

**Outcome:** Ogham manages the conversation window. It accumulates user,
assistant, and tool messages, compacts at configured thresholds, keeps recent
turns and the latest request, and preserves tool-call pairs and errors.
Folded originals are recallable through persistent CCR and the VFS. Sessions
hydrate after restart. Legacy trimming still works when context is disabled.

**Design references:** Sections 6.4, 12, 13.3, 14.2, 15.2, 16, and 18 (C02,
C04, C09).

**Depends on:** Phase 3.

### 4.1 Work packages

| Package | Files | Work |
|---|---|---|
| Context adapter | `talk-pack/src/context/mod.rs`, `src/context/ogham.rs` | Implement `ContextManage`: load session context, push message, compact, assemble messages, recall fold, and reset/remove session state. Map a Talk session ID to one stable Ogham session key. Keep message roles and tool call/result IDs. |
| Budget rules | `talk-pack/src/context/budget.rs` | Convert token percentages into budgets from the smaller of configured `window_tokens` and the model's known window. Apply `output_reserve` and `safety_margin`. Trigger compaction at `compact_at` and target `compact_target`. Fail with `context_too_large` at `hard_limit` after compaction cannot fit. |
| Persistent CCR | `talk-pack/src/context/ccr.rs` | Use the selected Ogham persistent backend at `context.ccr_path`. Save the required fold originals with stable IDs. Open must fail boot if persistence is configured and the backend cannot open. Do not silently use memory. Implement recall by fold ID and clear missing-fold errors. |
| Hydration | `talk-pack/src/context/hydrate.rs` | Rebuild Ogham state from the RDF session transcript plus persisted CCR/fold state after restart. Do not duplicate messages on repeated hydration. Preserve latest user message and tool errors. |
| Compaction rules | `talk-pack/src/context/compaction.rs` | Ensure compaction keeps recent turns, the latest user request, and tool errors. Never orphan a tool result from its matching call. Put folded originals into CCR. Update the context summary or dynamic overlay hook. |
| Client-history handling | `talk-pack/src/context/client_history.rs` | When a request supplies history, use it for that turn's model messages but do not push those supplied old messages into the stored transcript. Keep the current client-history protocol meaning. |
| VFS recall projection | `talk-pack/src/vfs/projections.rs`, `src/vfs/tree.rs` | Expose `/conversation/history/folds/<id>` as a read-only view. List fold IDs in the history view. Hide messages that are not readable by the VFS. |
| Config wiring and fallback | `talk-pack/src/boot.rs`, `src/runtime.rs`, `src/agent.rs`, `src/plugins.rs` | Add `talk-context` before `talk-frames` and `talk-prompt`. When `[context] enabled = false`, keep old flat trimming with `max_history_messages` and `max_history_chars`. When enabled, Ogham budgets govern. Add `context.manage` to the provider set. |
| Protocol error | `talk-protocol/src/error.rs`, `talkd/src/canonical.rs`, `talkd/src/vchp.rs`, `talk-pack/src/error.rs` | Add non-retryable `context_too_large` normalization and status mapping. Keep existing aliases and client validation unchanged. |

### 4.2 Behavior rules

- Context participates only for real conversation turns. Client-supplied old
  history stays per request.
- Compaction runs at `compact_at`, aims at `compact_target`, and never goes
  over `hard_limit`. A prompt that cannot fit fails closed before the model
  call.
- Folded originals remain readable through VFS and CCR. A missing CCR entry is
  a clear error, not an empty success.
- Tool calls and results stay paired after compaction.
- Hydration uses RDF transcript plus persisted fold state and is idempotent.
- No context code calls the model. Compaction uses the configured local
  compression mode only.

### 4.3 Tests and contracts

| Test file | Scenario | Layer | Contract |
|---|---|---|---|
| `talk-pack/tests/context_budget.rs` | Threshold validation, effective window, reserve and margin math, `context_hard_limit_fails_closed` | Component | C04 |
| `talk-pack/tests/context_compaction.rs` | `context_compaction_at_threshold`, `context_tool_pair_integrity`, latest user message and tool errors survive | Component | C04 |
| `talk-pack/tests/context_ccr.rs` | `context_recall_fold`, `missing_ccr_entry_is_clear_error`, CCR open failure fails boot | Component | C04, C02 |
| `talk-pack/tests/context_hydrate.rs` | `ogham_hydrates_from_transcript`, repeated hydration adds no duplicate messages, folds still recall | Component | C02, C04 |
| `talk-pack/tests/context_client_history.rs` | `client_history_not_rewritten`: supplied history affects the request but not stored transcript | Component | C09 |
| `talk-pack/tests/context_vfs.rs` | `/conversation/history` lists folds; `cat` reads a fold; protected internals are hidden | Component | C04, C05 |
| `talk-pack/tests/context_legacy.rs` | Disabled context uses old history limits; enabled context ignores legacy trimming for budgets | Component | C04 |

### 4.4 Exit criteria

- Compaction, hard-limit failure, recall, tool-pair integrity, hydration, and
  client-history tests pass.
- Boot fails clearly when a configured persistent CCR cannot open.
- The legacy fallback passes existing history tests.
- Protocol error normalization passes canonical and native tests.
- `python3 talk/test_contracts.py --through-phase 4` passes.

### 4.5 Risks and controls

- **Approximate token counts:** keep one budget function and test at exact
  boundaries. Add safety margin before the model call.
- **Lost tool pairs:** compact in units that include the call and matching
  results. Test odd and interrupted tool sequences.
- **Double hydration:** hydration checks transcript state and message IDs.
  Run it twice in a test and compare counts.

---

## Phase 5 — Conversational Frame Engine

**Outcome:** The runtime tracks one active conversation frame and a suspended
stack. The model sends a compact hidden `frame` control update. The runtime
validates transitions, updates the dynamic overlay, persists frames, and
shows suspended frames through read-only VFS views. Invalid updates never
corrupt state. The hidden control emits no public tool event or normal tool
message.

**Design references:** Sections 6.4, 7, 14.1, 15.3, 16.1, 16.2, and 18 (C06).

**Depends on:** Phase 4.

### 5.1 Work packages

| Package | Files | Work |
|---|---|---|
| Frame model | `talk-pack/src/conversation/frame.rs` | Add frame ID, session ID, goal, status, known facts, missing items, next action, plan, task links, archive state, and timestamps. Add limits from `[frames]`: goal chars, known/missing/plan counts, update bytes, suspended stack size. |
| Parser and planner | `talk-pack/src/conversation/planner.rs` | Parse compact and expanded `next` and `known` forms. Resolve `ask:item` and `ask:"question"` forms. Accept modes `new_frame`, `continue_frame`, and `interrupt_frame`. Reject malformed, oversized, or empty updates. Accept at most the last valid update in one model step and allow no update on tool-only steps. |
| Transition rules | `talk-pack/src/conversation/transitions.rs` | Enforce the Section 7.3 state table. Allow suspend, resume, complete, and cancel only by the stated rules. Terminal states cannot return. Validate stack changes without mutating stored state before full validation. Keep old state on any failure. |
| Frame manager | `talk-pack/src/conversation/manager.rs` | Maintain the active frame and bounded suspended stack. Apply new, continue, and interrupt modes. Suspend a valuable current frame on a new unrelated goal. Restore a suspended frame on resume and push the current frame if needed. Fail clearly when the stack is full. Leave a task-link field for the Phase 6 request task hook. |
| Question and action helpers | `talk-pack/src/conversation/questions.rs` | Resolve missing items and next action. Prevent repeated questions when the answer is already in known facts, data, or recent history. Keep one high-value question preferred. Do not generate user wording from a fixed script. |
| RDF frame storage | `talk-pack/src/conversation/store.rs` | Store frames in the dedicated frame graph: status, facts, missing items, next action, plan, task links, session links, archive data, and retention time. Load active and suspended state before first inference. Archive completed and cancelled records under the configured retention. Fail boot on malformed persisted frames. |
| Persistence policy | `talk-pack/src/conversation/mod.rs`, `src/boot.rs` | Persist durable frames and, when configured, suspended frames. Handle `persist_suspended`, `archive_completed`, and `completed_retention_seconds`. On a write failure keep old state; fail the turn only when `strict = true`. In non-strict mode record a compact diagnostic and continue. |
| Hidden control and integration | `talk-pack/src/tools/mod.rs`, `src/agent.rs`, `src/plugins.rs`, `src/prompt/compiler.rs` | Register the hidden `frame` control output. It does not count toward `max_tool_calls`, creates no public tool event, and is not stored as an ordinary tool message. Add `talk-frames` after `talk-context` and before VFS/tools/prompt. Add the active frame summary to the dynamic overlay and invalidate it after frame changes. |
| Frame VFS views | `talk-pack/src/vfs/mod.rs`, `src/vfs/frame_view.rs` | Add read-only `/conversation/frames` with active and suspended views. Expose safe fields only. Deny writes. |

### 5.2 Behavior rules

- A new goal creates or updates one active frame. A trivial one-turn request
  normally creates no frame.
- A user answer updates known, missing, plan, status, and next action. The
  runtime never asks a known fact again.
- A topic change suspends a valuable frame. It does not cancel it. An explicit
  cancel or complete is terminal.
- Resume restores known facts and plan. The current frame moves to the stack
  when needed.
- Invalid transitions, malformed JSON, oversized updates, and stack overflow
  leave state unchanged. They do not fail a normal turn by default.
- The active frame appears in the dynamic overlay. Suspended frames appear
  read-only under `/conversation/frames`. Frames load before the first model
  call after restart.
- The `frame` control produces no public tool event and no ordinary tool
  message in the transcript.
- Frame persistence in strict mode fails the turn with `persistence` on write
  failure. Non-strict mode records a diagnostic and keeps the last good state.

### 5.3 Tests and contracts

| Test file | Scenario | Layer | Contract |
|---|---|---|---|
| `talk-pack/tests/frame_model.rs` | Field limits, empty frame rejected, update size limit, compact and expanded plan parsing | Unit/component | C06 |
| `talk-pack/tests/frame_transitions.rs` | Full allowed/denied state table, terminal states, invalid update leaves prior state, stack full fails safely | Unit/component | C06 |
| `talk-pack/tests/frame_flow.rs` | `frame_new_goal_sets_active`, `frame_answer_advances`, `frame_topic_change_suspends`, `frame_resume_restores`, `frame_complete_and_cancel_terminal` | Component | C06 |
| `talk-pack/tests/frame_store.rs` | `frame_survives_restart`, archive retention, malformed persisted frame fails boot, strict persistence failure, non-strict diagnostic | Component | C06, C02 |
| `talk-pack/tests/frame_hidden_control.rs` | `frame_control_is_hidden`: no public tool event, no normal tool message, no tool-call budget count | Component | C06 |
| `talk-pack/tests/frame_overlay.rs` | Active frame appears in dynamic overlay; stable prefix unchanged; state change updates overlay next turn | Component | C06, C03 |
| `talk-pack/tests/frame_vfs.rs` | Suspended frames list and read through `/conversation/frames`; writes denied; internal fields hidden | Component | C06, C05 |

### 5.4 Exit criteria

- All frame flow, transition, hidden-control, persistence, overlay, and VFS
  tests pass.
- Restart restores active and suspended frames before inference.
- A full stack and malformed update leave previous state intact.
- `python3 talk/test_contracts.py --through-phase 5` passes for frame tests
  not dependent on tasks.

### 5.5 Risks and controls

- **Model exposes plan as a script:** keep plan internal; test that tool
  control data never appears in assistant text events and prompt text does not
  instruct a fixed questionnaire.
- **State loss on bad update:** always parse and validate against a copy, then
  swap state once on success.
- **Hidden control leaks:** filter it in the event layer and transcript
  writer, and test both.

---

## Phase 6 — Tasks, Request Delegation, and Scheduler

**Outcome:** Tasks have one common registry and lifecycle. `ps` and `kill`
work with parent cancellation. Shell and request files run with limits. The
`request` tool delegates to a named model profile with bounded depth and
output. Schedules persist, reload, compute next runs with a controlled clock,
and apply overlap and missed-run policy. Frame links record task IDs.

**Design references:** Sections 7.8, 9.5, 10, 11, 15.5 through 15.7, 16.1,
16.2, and 18 (C02, C06, C07, C08).

**Depends on:** Phase 5.

### 6.1 Work packages

| Package | Files | Work |
|---|---|---|
| Task model and registry | `talk-pack/src/tasks/mod.rs`, `src/tasks/task.rs`, `src/tasks/registry.rs` | Define common task ID, kind (`Turn`, `Request`, `Schedule`, `Shell`), status (`Queued`, `Running`, `Completed`, `Failed`, `Cancelled`, `Interrupted`), session/parent links, timestamps, result, error code, and protection flag. Enforce `max_active_tasks`, bounded history, retention, and `ps_scope`. Support create, update, query, cancel, and parent-to-child cancellation. |
| Process commands | `talk-pack/src/tools/process.rs`, `src/tasks/commands.rs` | Implement `ps` with active and recent completed entries, scoped by config. Implement `kill` for task IDs and protected tasks. Protected tasks reject kill. Expose task state to the VFS read-only view. |
| Shell tasks and scripts | `talk-pack/src/tasks/shell.rs`, `src/tools/shell.rs` | Run allowed `.sh` and `.txt` script targets with snapshot content, timeout, cancellation, and output capture capped by `agent.tool_output_bytes`. `.sh` uses the same safe command language as the bash tool, not a host shell. `.txt` is not a shell script. Record a task with stdout and error. Reject writes to persistent data. |
| Request profiles and task | `talk-pack/src/tasks/request.rs`, `src/request/profiles.rs` | Resolve the default or named model profile from `[models.<name>]`. Require model, host, token limit, and temperature for named profiles. Apply request timeout, max context bytes, output limit, and `allow_tools`. A delegated request never receives `data` and cannot call `request` past `max_depth`. |
| `request` tool | `talk-pack/src/tools/request.rs`, `src/tools/mod.rs` | Add the third public action tool in fixed order after `bash` and `data`. Return clipped output only to the outer model. Record a `Request` task. Report clear success or failure and no partial success. Its output is not a persistent data write. |
| Frame task link | `talk-pack/src/conversation/manager.rs`, `src/tools/mod.rs` | When a frame uses `delegate`, create a `Request` task and store its task ID on the frame. Update the frame result when the task completes or fails. |
| Schedule parser and commands | `talk-pack/src/scheduler/mod.rs`, `src/scheduler/schedule.rs`, `src/scheduler/commands.rs` | Parse `cron`, `at`, and `in` schedule commands. Validate timezone names and enum policies. Implement `sched add`, `list`, `show`, `cancel`, and enable/disable as specified. When scheduler is disabled, return a clear disabled error and load no schedules. |
| Scheduler engine | `talk-pack/src/scheduler/engine.rs` | Adapt `periodically` with Tokio and cron support. Use one injectable clock. Trigger a fresh task per occurrence. Store target path, not permanent content. Implement overlap policies `skip`, `queue`, `allow`, and `replace`, default `skip`. |
| Schedule persistence and recovery | `talk-pack/src/scheduler/persistence.rs`, `src/scheduler/recovery.rs` | Store schedule definition, enabled state, kind, target, model profile, policies, timezone, next and last run, and bounded history in the task history graph. On boot load enabled schedules, validate targets, recalculate next runs, register them, mark old running tasks `Interrupted`, and apply missed policy (`skip` default, optional `once`; reject `all` by default). A malformed persisted schedule fails boot with its ID. |
| Request files | `talk-pack/src/tasks/request_file.rs` | Read `.txt` request files. Parse front matter only when the first line is `---`. Support `model`, `output`, and `timeout`; reject unknown keys. Plain text is valid without front matter. Snapshot content per run and record result in history only. |
| Plugin order | `talk-pack/src/plugins.rs`, `src/runtime.rs` | Add `talk-tasks`, `talk-scheduler`, and `talk-request` in the Section 16.2 order. Add `tasks.manage` and `schedules.manage`. Verify each provider exists before its consumer. |
| Shutdown hooks | `talk-pack/src/runtime.rs`, `talkd/src/lib.rs` preparation | Add cancellation tokens for task children and a scheduler stop handle. Phase 7 wires them to server shutdown. |

### 6.2 Behavior rules

- One task registry owns task IDs and status for turns, requests, schedules,
  and shell work.
- Parent cancellation reaches all children and discards late output.
- Protected tasks cannot be killed. Kill of an unknown or finished task gives
  a clear result and changes nothing.
- Request output is bounded, goes only to the outer model, and never becomes
  persistent data unless an outer action saves it.
- Depth limit stops nested delegation. Delegated models do not receive `data`.
- Schedules use persisted definitions and a fresh target snapshot per run.
  Overlap and missed policy match config.
- On restart, running task records become `Interrupted`. Enabled schedules
  reload and compute new next runs. Malformed records fail boot.
- A `.txt` schedule or script front matter applies only at file start. Unknown
  keys fail the run.

### 6.3 Tests and contracts

| Test file | Scenario | Layer | Contract |
|---|---|---|---|
| `talk-pack/tests/tasks_registry.rs` | Create/update/query/cancel, active limit, history trim, `ps_scope`, protected kill rejection | Component | C08 |
| `talk-pack/tests/scripts.rs` | `script_interpreter_rules`; `.sh` allowed commands, write denial, timeout, output cap; `.txt` request front matter and unknown-key failure | Component | C07, C08 |
| `talk-pack/tests/request_tool.rs` | `request_delegates_bounded`, profile selection, depth limit, no `data` to delegate, clipped result, failure code, tool order includes `request` | Component | C07, C06 |
| `talk-pack/tests/frame_task_link.rs` | `frame_links_task`: delegate action creates a `Request` task and stores its ID and result | Component | C06, C08 |
| `talk-pack/tests/scheduler_clock.rs` | `schedule_runs_on_controlled_clock`, overlap policies, missed policy, target snapshot, disabled scheduler error | Component | C08 |
| `talk-pack/tests/scheduler_store.rs` | `schedule_survives_restart`, malformed schedule fails boot with ID, history bound, task interrupted on restart | Component | C08, C02 |
| `talk-pack/tests/task_cancel.rs` | Cancellation of a parent turn, request, and shell child; late output discarded | Component | C08 |
| Testkit clock and fault tests | Controlled clock advances without real sleep; timeout injects clear failure | Component | C08 |

### 6.4 Exit criteria

- All task, request, script, scheduler, cancel, and frame-link tests pass.
- Scheduler tests need no real-time wait. The controlled clock covers triggers,
  overlap, missed runs, and restart.
- Request depth and data-access limits hold.
- `python3 talk/test_contracts.py --through-phase 6` passes.

### 6.5 Risks and controls

- **Background task leaks:** every spawned task uses a child cancellation
  token. Shutdown tests verify no child runs after cancel.
- **Scheduler burst after restart:** default `skip`; reject `all` unless an
  explicit safe configuration exists. Test the default restart path.
- **Large output in memory:** stop reading at the byte cap, keep a clear
  truncation marker, and store bounded history only.

---

## Phase 7 — Turn Orchestration, Server Integration, and Protocol

**Outcome:** One integrated turn path uses the prompt compiler, Ogham context,
frame planning, asynchronous tool dispatch, tasks, request, and scheduler.
The server exposes the new runtime through the unchanged HTTP profiles. Boot
checks all required faces. Shutdown cancels turns and tasks and stops the
scheduler without deleting schedules. Black-box and restart flows pass through
the real `talkd` binary.

**Design references:** Sections 3, 13, 14.3, 14.4, 16.2 through 16.4, 18
(C01, C02, C04, C06, C07, C09).

**Depends on:** Phase 6.

### 7.1 Work packages

| Package | Files | Work |
|---|---|---|
| Integrated agent loop | `talk-pack/src/agent.rs` (replaced by `src/loop_/` or new `src/turn/` module), `src/lib.rs` | Replace the old history-only agent loop with the integrated flow: classify turn, load context, compile stable and dynamic prompt, call model with fixed tool list plus hidden `frame` control, validate frame updates, run tools asynchronously, push messages into Ogham, compact, persist frames and data, emit events, and finish with one terminal event. |
| Async tool dispatcher | `talk-pack/src/tools/mod.rs`, `src/metrics` or event bridge | Run tools without blocking SSE text or cancellation. Track active tool tasks by turn and tool call ID. Cancel children on turn cancel or client disconnect. Keep tool output clipped before it enters Ogham. |
| Turn orchestration | `talk-pack/src/agent.rs`, `src/context/mod.rs`, `src/conversation/manager.rs`, `src/prompt/compiler.rs` | Ensure stable prefix stays fixed for the turn unless stable data changes. Include active frame in dynamic overlay. Apply frame update once per model step. The hidden control counts as no public tool call. Tool failures stay as tool results unless a limit, storage, or loop rule makes the turn fail. |
| Model and tool schema wiring | `talk-pack/src/llm.rs`, `src/tools/mod.rs` | Send tools in fixed order `bash`, `data`, `request`, plus internal `frame`. Apply `max_steps`, `max_tool_calls`, `turn_timeout_seconds`, and `max_tool_result_chars`. Keep tool output in Ogham bounded. |
| Event mapping | `talk-pack/src/runtime.rs`, `talkd/src/canonical.rs`, `talkd/src/vchp.rs`, `talkd/src/facade.rs` | Keep TurnEvent names. Suppress tool events where the OpenAI and VCHP profiles require it. Keep hidden frame control events absent from all public streams. Map new errors: `context_too_large`, `tool_failed`, `data_failed`, `schedule_failed`, `request_failed`, and persistence errors. Map HTTP status correctly without changing existing schemas. |
| Plugin pack final order | `talk-pack/src/plugins.rs`, `src/boot.rs` | Register all 11 plugins in Section 16.2 order: RDF, context, frames, VFS, tools, tasks, scheduler, request, prompt, LLM, loop. All new contracts live in `CORE_BINDINGS`. Boot fails on any missing required face. Verify plugin ordering by boot test. |
| Server state and lifecycle | `talkd/src/lib.rs`, `src/state.rs` (if present), `src/main.rs` | Hold runtime, task registry, and scheduler handle in `AppState`. On shutdown and `Drop`, cancel active turns, cancel active tool tasks, stop scheduler adapter, and keep persisted schedules. Do not drop persisted schedules on stop. Health response keeps all existing fields and may add `data_revision` and `context_enabled`. |
| Startup and restart checks | `talk-pack/src/boot.rs`, `talkd/src/main.rs`, `talk-pack/src/data/bootstrap.rs`, `conversation/store.rs`, `context/ccr.rs`, `scheduler/recovery.rs` | Enforce Section 14.3 startup checks. No LLM call at boot. Load data tree, frames, context hydration input, tasks, and schedules before accepting turns. Return clear startup errors naming the failed component or schedule ID. |
| Session and idempotency preservation | `talkd/src/turns.rs`, `src/canonical.rs`, `src/facade.rs` | Keep `TurnState`, replay buffer, SSE replay, idempotency, and cancel by request ID. Store the new transcript entries so replay still works for every profile. |
| Retire old paths | `talk-pack/src/prompt.rs`, `src/vfs.rs`, `src/bash.rs`, `src/agent.rs` | Replace old logic with the new modules. Keep only public faces used by `talkd` and tests as thin adapters. Delete duplicate old algorithms. Add a lock test that the turn path does not call the old sliding-history or host bash helpers. |

### 7.2 Behavior rules

- All model-facing behavior is one path. No old direct agent path runs in
  production.
- Tools run asynchronously and obey cancellation. A turn disconnecting or
  cancelling cancels all its tools, request children, and shell children.
- The server stops cleanly without corrupting stored data. Schedules remain in
  RDF for next boot.
- A failed frame persistence follows strict config. A failed data commit
  returns a failed tool result and never a false success.
- The OpenAI and VCHP streams suppress tool events. Canonical streams keep
  valid event order and one terminal event.
- Existing fields in health and protocol stay unchanged. New fields are
  additive.
- Boot makes no model request. A malformed persisted schedule or frame fails
  boot clearly.

### 7.3 Tests and contracts

| Test file | Scenario | Layer | Contract |
|---|---|---|---|
| `talkd/tests/turn_integration.rs` | Full turn with scripted model: prompt sections, tool order, frame update, data change, context compact, final text and one terminal event | Black box | C01, C03, C04, C06, C07 |
| `talkd/tests/tool_event_profiles.rs` | `data_tool_event_shape`, `tool_list_is_fixed`, hidden frame control in canonical, OpenAI, and VCHP streams | Black box | C01, C06, C07, C09 |
| `talkd/tests/restart.rs` | `full_restart_preserves_state`, `data_survives_restart` through real server, frames load before first inference, schedules reload, running task becomes `Interrupted` | Black box | C02, C06, C08 |
| `talkd/tests/client_history.rs` | `client_history_not_rewritten` through HTTP canonical request | Black box | C09 |
| `talkd/tests/protocol_new_features.rs` | `canonical_stream_contract`, `native_replay_and_cancel`, `openai_vchp_suppress_tools`, `idempotency_replays_once`, `healthz_fields` | Black box | C09 |
| `talkd/tests/lifecycle.rs` | Shutdown cancels active turn and tools, stops scheduler, keeps schedule; restart resumes normal operation | Black box | C08, C02 |
| `talk-cli/tests/adapter.rs` | `talk_cli_adapter_roundtrip` with real server and scripted model; disconnect cancels active work | Integration | C09 |
| `talk/crates/talk-testkit/tests/blackbox_helpers.rs` | Helpers handle real SSE, restarts, profiles, and scripted errors reliably | Testkit | Setup |
| `talk/test_protocol.py`, `talk/crates/talkd/tests/*` | Existing raw HTTP and compatibility tests with new behavior | Black box | C09 |
| Lock test in `talk-pack/tests/turn_path_locks.rs` | Turn path has no old sliding-history call, host shell spawn, or direct protected graph write | Component | C10 |

### 7.4 Exit criteria

- All existing and new tests pass through the real server.
- Full restart preserves data, sessions, transcripts, frames, schedules, and
  bounded task history.
- Shutdown leaves no live task or scheduler work in tests.
- The four HTTP profiles pass the protocol smoke check.
- `python3 talk/test_contracts.py --through-phase 7` passes.
- `python3 talk/test_protocol.py` passes.

### 7.5 Risks and controls

- **Integration order bugs:** test boot with every provider present and with
  each required provider removed. Add one ordering assertion per consumer.
- **Cancellation gaps:** use one cancellation tree from turn to tool to child
  task. Test disconnect, explicit kill, timeout, and server shutdown.
- **Replay drift:** run every existing replay and idempotency test after the
  transcript format change. Do not change replay semantics.
- **Huge integration phase:** implement the agent loop and event mapping
  before lifecycle and cutover. Keep each sub-step compiling and green.

---

## Phase 8 — Hardening, Complete Contract Gate, and Release Readiness

**Outcome:** All contracts C01 through C10 have passing build-time proof.
Security limits hold under injected faults. There are no ignored required
tests. Docs and configuration describe the final server. The full gate is the
release check.

**Design references:** Sections 17, 18, and 19, plus every earlier section for
final cross-checks.

**Depends on:** Phase 7.

### 8.1 Work packages

| Package | Files | Work |
|---|---|---|
| Security tests and fixes | task, tool, and VFS modules, `talkd/tests/security.rs`, `talk-pack/tests/security.rs` | Prove commands cannot reach the host shell, host files, or arbitrary network. Reject path traversal, symlink tricks, shell injection, unknown commands, protected path writes, and protected graph reads. Ensure delegated requests cannot access `data` or escalate depth. |
| Secret and diagnostic filtering | `talk-pack/src/error.rs`, `src/llm.rs`, `src/prompt/policy.rs`, `talkd` health and logs, `talk-testkit/src/snapshot.rs` | Ensure API keys and secret config values never appear in prompts, events, health, task records, diagnostics, test failures, or snapshots. Keep protected metadata out of model tools and health. Add tests with a recognizable fake secret. |
| Fault behavior completion | `talk-pack` services, `talkd` turn worker, `talk-testkit/src/faults.rs` | Complete injected failures for RDF commit, frame write, CCR open/missing fold, model error, early stream close, tool timeout, task timeout, schedule load failure, and shutdown. Each returns one clear result and leaves valid state. Tool failures stay inside the turn; terminal failures map to the correct non-retryable code unless upstream is retryable. |
| Limits verification | Config and services, `talk-pack/tests/limits.rs` | Test every hard limit in Section 17.2: data items/value/batch bytes, path depth/length, prompt/context budgets, tool result chars, frame fields/update bytes/suspended stack, request time and depth, active tasks, schedule count, script size, task history, and tool output bytes. Test fail-closed behavior at the first over-limit input. |
| Restart and recovery matrix | `talkd/tests/restart_matrix.rs` | Run restart after clean stop, active turn, active request, active shell task, schedule mid-run, data write failure, and context with folds. Check exact status transitions and persisted schedules. |
| Contract manifest completion | `talk/test-contracts.toml`, every test file, `talk/test_contracts.py` | Remove intermediate phase markers or set all to final phase. Ensure every C01 through C10 has at least one required scenario from Section 19.5, no required test is ignored, and the default script checks all phases and contract IDs. |
| Snapshot and determinism sweep | `talk-testkit/tests`, golden files | Run the suite in parallel repeatedly. Confirm no fixed ports, shared temp dirs, real sleeps, real model calls, unstable timestamps, or leaked secrets. Normalize only allowed placeholders. |
| Docs and examples | `talk/README.md`, `config/talk.toml`, prompt example file, `design/talk2/talk_server_implementation_plan.md` status note if kept | Document new config sections, prompt file requirements, tools and VFS paths, scheduling, request profiles, tasks, restart behavior, storage paths, and test commands. Update examples to match validation. Keep README brief and accurate. |
| Cleanup and cutover proof | `talk-pack/src`, `talkd/src`, Cargo files | Remove dead old prompt, VFS, bash, and history code that is no longer used. Keep only compatibility faces and protocol behavior. Remove unused dependencies added by the probe. Add banned-import or lock tests for protected paths and old direct paths. |
| Full gate run | Repository root | Run the complete build gate from Section 19.2, inspect exit codes, and record results. Do not weaken tests to pass. |

### 8.2 Required final contract checks

Use the named scenarios in Section 19.5 without dropping any row:

- **C01:** atomic batch, directory rules, limits, protected paths, tool event
  shape, learning save/read.
- **C02:** data, frames, sessions, schedules, task history, and CCR recall
  survive restart; malformed persisted state fails clearly.
- **C03:** stable prefix byte equality, dynamic overlay updates, no unstable
  values in stable prompt.
- **C04:** compaction thresholds, hard-limit failure, fold recall, tool-pair
  integrity, client-history behavior.
- **C05:** `lsinfo` descriptions and caps, `cat` values and projections, write
  denial, data changes visible in VFS.
- **C06:** new/continue/interrupt modes, suspend/resume, terminal states,
  invalid transition safety, hidden control, overlay, persistence, task link.
- **C07:** fixed tool order, bounded request, depth limit, no `data` to
  delegate, script rules, hidden frame control.
- **C08:** `ps` and `kill`, parent cancellation, protected task rejection,
  schedule clock, overlap, missed policy, restart recovery, `.sh`/`.txt`
  targets.
- **C09:** canonical stream, native replay/cancel, OpenAI/VCHP tool
  suppression, idempotency, loopback adapter, health fields, existing smoke.
- **C10:** no host access, no secret exposure, no protected data exposure,
  injected commit rollback, strict frame persistence failure, model error and
  timeout behavior, no command injection.

### 8.3 Final tests and gate

New or completed files:

| File | Purpose |
|---|---|
| `talk-pack/tests/security.rs` | Host isolation, protected paths, injection, secret filtering |
| `talk-pack/tests/limits.rs` | Every configured hard limit and fail-closed result |
| `talkd/tests/security.rs` | Black-box secret, protected data, and host isolation checks |
| `talkd/tests/faults.rs` | Injected failures through real HTTP and scripted model |
| `talkd/tests/restart_matrix.rs` | Restart at every live state |
| `talk/test-contracts.toml` | Final complete contract-to-test map |
| `talk/README.md` | Final user and operator documentation |

Final gate commands:

```text
cargo test --workspace --all-targets
cargo build -p talkd -p talk-cli
python3 talk/test_contracts.py
python3 talk/test_protocol.py
```

### 8.4 Exit criteria

- The full gate passes from a clean start. All required tests exist and none
  are ignored.
- `test_contracts.py` reports coverage for C01 through C10.
- Security, failure, limits, and restart-matrix tests pass with injected
  faults.
- Existing four-profile protocol smoke passes.
- Docs and `config/talk.toml` match the final validation rules.
- Old duplicate paths are removed or are thin compatibility faces with lock
  tests.
- Known gaps outside the gate are listed clearly. The optional TUI interaction
  and real provider cache behavior are not claimed as tested by the gate.

### 8.5 Risks and controls

- **Late cross-cutting failures:** fix security and limits inside the phase
  that introduces the feature, then repeat the full matrix here. Do not wait
  for Phase 8 to add only tests.
- **Test-only fixes:** every failure fix changes production code or config
  validation. Never hide a failure with a looser assertion or ignore marker.
- **Docs drift:** verify every config key and command example against the
  validator and test fixtures.
- **Release gap:** do not call the work complete when the full script exits
  non-zero or any required contract row lacks a named passing test.

---

## Cross-Phase Dependency Summary

```text
Phase 1: config + testkit + faces + manifest
    |
Phase 2: RDF data tree + data tool + persistence
    |
Phase 3: prompt compiler + VFS + read-only bash
    |
Phase 4: Ogham context + CCR + hydration + legacy fallback
    |
Phase 5: frames + hidden planning + frame store + VFS frame view
    |
Phase 6: tasks + scripts + request + scheduler + frame links
    |
Phase 7: integrated turn loop + plugins + server lifecycle + protocol
    |
Phase 8: security + faults + limits + complete contract gate + docs
```

Each phase leaves the repository buildable and the existing Talk server
usable. The final phase proves the complete user-visible behavior defined in
`design/talk2/talk_server_design.md`.
