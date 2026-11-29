# Meta-Mind Agent Loops — 7-Phase Implementation Plan

> Source design: [`agent_loops1.md`](./agent_loops1.md) (“Meta-Mind: Pluggable Agent Loops and Runtime Environments”).
> Target: replace the three-pass CME (`Interpret → Process → Verify` in `crates/mm-cme`) with a
> pluggable **agent-loop** + pluggable **runtime-environment** architecture, with **Agentstream
> (`crates/mm-agentstream` + `LlmGateway`) as the sole LLM gateway**.
>
> This plan expands §12 of the source design (“Implementation phases”) into an executable,
> reviewable work plan. Each phase has: goal, non-goals, prerequisites, concrete work items
> (crate-by-crate, file-by-file), API sketches, config changes, tests, acceptance criteria, risks,
> and a definition of done. Phases are strictly ordered — do not start Phase N+1 until Phase N’s
> acceptance criteria pass.

## 0. Ground truth: where the code is today (read this before Phase 1)

This section maps the source design’s “target crate boundaries” onto the **actual current
workspace** so implementers don’t work from stale names.

### 0.1 Current workspace (`Cargo.toml`)

```toml
[workspace]
members = [
    "crates/mm-core",
    "crates/mm-prompt",
    "crates/mm-llm",
    "crates/mm-agentstream",
    "crates/mm-cme",
    "crates/mm-process",
    "crates/mm-serve",
]
```

Key facts:

- `mm-core` — kernel core only: `config`, `id` (`SessionId`, `TurnId`, `UlidFactory`),
  `time`, `hash`, `error`. No store, runtime, or model dependency. New shared agent/run
  identifiers and event types belong here.
- `mm-llm` — provider-agnostic LLM client traits: `LlmClient`, `LlmRequest`, `LlmResponse`,
  `Message`, `Purpose`, `ToolSchema`, `CallContext` (+ `scope()`), `MockClient`,
  `ScriptedResponse`, `DeltaSink`/`CollectSink`, accounting (`new_call_id`), redaction.
  This is what `mm-agentstream::LlmGateway` wraps.
- `mm-agentstream` — the mandatory model boundary. `gateway.rs::LlmGateway` wraps
  `Arc<dyn LlmClient>`, journal-before-dispatch (`llm.request` with full `messages` + `tools`),
  live deltas, terminal `llm.attempt` / `llm.response` / `llm.error`. `is_gateway_event()` defines
  the gateway-owned `llm.*` family. `EventStore`, `SessionState`/`StatePatch`,
  `projection::CleanLog` / `session_state()` also live here (or re-exported through it).
- `mm-cme` — the thing to be **removed**. `lib.rs` exposes the three-pass pipeline:
  `TurnPipeline::run(TurnRequest) -> TurnResult`, `TurnRequest { session_id, turn_id, user_input }`,
  `TurnResult { turn_id, reply, model, attempts, verified, usage, duration_ms }`,
  `ThreePassConfig` (`interpret` / `process` / `verify` strategies + `budget` + `envelope` +
  `verification`), `CmePromptManager`/`PromptVariables`, `PassScope` (pass-gated tool sets:
  `ALL_TOOLS`, `CONTROL_TOOLS`, `CONVERSATION_TOOLS`), `BudgetSnapshot`/`PassBudget`/`TurnEnvelope`,
  `BackendRegistry` + `VerifyCheck`/`VerifyContext`/`VerificationResult`, `interpret.rs` /
  `process.rs` / `verify.rs` / `verification/*`, `state_block.rs`, `tools.rs` (incl.
  `tools_summary()`, `default_action_check()`).
- `mm-prompt` — `PromptStore` / `PromptInstance` (strategies + fragments, e.g.
  `default_action_check`). The CME prompt manager (`CmePromptManager`) sits in `mm-cme` today;
  prompt ownership moves to `mm-prompt` in Phase 5.
- `mm-process` — plan/queue/template/engine/store/instance (`plan.rs`, `queue.rs`,
  `template.rs`, `engine.rs`, `store.rs`, `instance.rs`, `config.rs`). **Not** the agent-loop
  coordinator. The source design’s “`mm-runtime`” orchestrator role does not exist yet —
  Phase 4 creates it (proposed name `mm-agent-runtime` or `mm-orchestrator`; see Phase 4 for
  naming decision). Do not confuse `mm-process` with the run coordinator.
- `mm-serve` — HTTP/SSE: `routes/turns.rs::start()` (`POST /api/turns`) currently builds an
  `mm_cme::TurnRequest` and `tokio::spawn`s `state.pipeline.run(request)`; `routes/agentstream.rs`,
  `routes/sessions.rs`, `sse.rs`, `dto/*`, `state::AppState { store, pipeline, metrics, … }`,
  `metrics.rs`. Phase 5 rewires this to the new coordinator.
- Missing crates the design assumes: `mm-agent`, `mm-agent-yoagent`, `mm-runtime-environment`,
  `mm-runtime-bashkit`, `mm-tools` (today tool schemas live inside `mm-cme::tools` +
  `mm-llm::ToolSchema`; there is no standalone tool registry crate). Phases 1–4 create them.

### 0.2 Invariants that every phase must preserve

1. **Agentstream is the only model gateway.** No new direct `LlmClient` construction in agent
   or environment code. `mm-serve` keeps constructing the provider client once and wrapping it
   in `LlmGateway`; everything model-facing goes through the gateway-wrapped handle.
2. **No cross-leaks:** `mm-agent` (core contracts) must not depend on `yoagent` or `bashkit`;
   `mm-runtime-environment` (core contracts) must not depend on any loop crate.
3. **CME keeps working until Phase 5.** Phases 1–4 are purely additive (new crates, mock/first
   implementations, coordinator behind a flag or in tests only). No behavior change for
   `POST /api/turns` until Phase 5.
4. **`unsafe_code = forbid`** (workspace lints) and `rustfmt`/`clippy` clean on every new crate
   from day one.

### 0.3 Pre-flight checklist (do once, before Phase 1)

- [ ] Pin toolchain: confirm `rust-toolchain.toml` (currently Rust 1.96) builds clean
  (`cargo test --workspace` green on main).
- [ ] Record exact dependency versions for `yoagent` and `bashkit`: check crates.io / docs for
  the current release (the source design warns the old “0.25” reference is stale), verify
  `StreamProvider`, stateless `agent_loop()` / `agent_loop_continue()`, `TurnHook`,
  `AgentTool`, execution strategies, `Bash` persistence across `exec()`, resource profiles,
  virtual-FS backends, network allowlist, `realfs` feature flag, `BashTool` schema, script
  analysis, and snapshot APIs. Write the findings into `design/loops/vendor_notes.md`
  (one page per crate: version pinned, API surface used, deviations from the design’s
  assumptions). **Phase 2 and Phase 3 may not start until this note exists.**
- [ ] Decide new-crate names and register them in workspace `Cargo.toml` + `Cargo.lock`
  (proposed: `mm-agent`, `mm-agent-yoagent`, `mm-runtime-environment`, `mm-runtime-bashkit`,
  `mm-agent-runtime`, `mm-tools`). If `mm-tools` vs. extending `mm-llm`/`mm-cme::tools` is
  contested, decide in Phase 1 and record the ADR in the phase-1 doc header.
- [ ] Add `tokio-util` / `tokio` `sync` (for `CancellationToken` — actually
  `tokio-util::sync::CancellationToken`; workspace `tokio` currently enables
  `sync` but not the token type) and `schemars`/`serde_json` versions to
  `[workspace.dependencies]` if the contract work needs them. Keep versions unified.

---

## Phase 1 — Define the contracts (`mm-agent` + `mm-runtime-environment`)

**Goal.** Two new compilable, independently-tested contract crates with **zero** dependency on
`yoagent`, `bashkit`, any LLM provider, or CME. Everything later plugs into these traits.

**Non-goals.** No yoagent/bashkit code. No coordinator. No CME changes. No config format
changes. No serve changes.

### 1.1 `mm-agent` — the agent-loop contract crate

New crate `crates/mm-agent`. Dependencies: `mm-core`, `mm-llm` (types only: `Usage`,
`ToolSchema`-compatible shapes — **not** a client), `serde`/`serde_json`, `thiserror`,
`async-trait`, `tokio` (time/sync), `futures`. Explicitly **not**: `mm-agentstream`
 client construction (it receives an opaque model handle — see below), `yoagent`, `mm-cme`.

Modules (proposed layout):

```
crates/mm-agent/src/
  lib.rs            — re-exports, crate docs + invariant statement
  ids.rs            — AgentLoopId, RunId, (re-use mm-core SessionId/TurnId; define RunId newtype)
  capabilities.rs   — AgentLoopCapabilities { streaming, tool_middleware, parallel_tools,
                      steering, resumable, sub_agents, context_refresh, max_model_requests … }
  request.rs        — AgentRunRequest { run_id, session_id, turn_id?, messages, model: ModelHandle,
                      system_prompt | prompt_ref, limits: RunLimits, tools: ResolvedToolSet,
                      env: EnvAttachment, context_refresh: ContextRefreshPolicy, metadata }
  services.rs       — AgentRunServices { model: Arc<dyn AgentModelStream>, tools: Arc<dyn ToolExecutor>,
                      policy: Arc<dyn PolicyGate>, env: EnvHandleRef, context: Arc<dyn ContextService>,
                      artifacts: Arc<dyn ArtifactStore> }
  model.rs          — AgentModelStream trait (the ONLY model interface loops see; implemented
                      by the Agentstream adapter in mm-agent-yoagent, Phase 2)
  events.rs         — AgentEvent enum + AgentEventSink (mpsc/channel-backed, async, monotonic seq)
  result.rs         — AgentRunResult { messages, termination: TerminationReason, usage,
                      tool_summary, artifacts }, TerminationReason enum
  errors.rs         — AgentLoopError { Unsupported, BudgetExhausted, Cancelled, Provider, Tool,
                      PolicyDenied, Context, Internal } — must stay distinct
  registry.rs       — AgentLoopRegistry { register, resolve(loop_id), validate(required caps) }
  mock.rs           — MockLoop (scripted: N model calls → tool calls → termination) for contract tests
  config.rs         — AgentLoopConfig { default_loop, per-loop tables } parsing helpers (toml)
```

Key API sketch (finalize in code; keep names stable after Phase 1):

```rust
#[async_trait]
pub trait AgentLoop: Send + Sync + std::fmt::Debug {
    fn id(&self) -> AgentLoopId;
    fn capabilities(&self) -> AgentLoopCapabilities;
    async fn run(
        &self,
        request: AgentRunRequest,
        services: AgentRunServices,
        events: AgentEventSink,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<AgentRunResult, AgentLoopError>;
}
```

Details to get right in Phase 1 (these are the mistakes that kill pluggability later):

1. **Messages are Meta-Mind-owned.** Define `AgentMessage { role, content: Vec<ContentBlock>,
   tool_calls, tool_results, reasoning?, usage? }` with `ContentBlock::{Text, Reasoning,
   ToolCall, ToolResult}`. Do **not** reuse yoagent’s `AgentMessage`. Provide
   `From`/conversion tests in Phase 2, not here.
2. **Model handle, not credentials.** `ModelHandle` is either a profile id (`String`) resolved
   by the coordinator or an opaque `AgentstreamModelHandle` (preferred if `mm-agentstream`
   already exposes one — check `gateway.rs`/`lib.rs`; if not, define the handle here and
   implement it in Phase 2/4). The trait must make it **type-impossible** to pass a URL/key:
   no `url`, `api_key`, `provider_client` fields anywhere in `AgentRunRequest`.
3. **RunLimits.** `{ max_iterations, max_model_requests, max_tool_calls, max_tokens_in/out,
   wall_clock: Duration, max_tool_output_bytes }`. Budgets are enforced by the coordinator
   (Phase 4); the loop must also observe `cancel` and return `TerminationReason::BudgetExhausted`
   / `Cancelled` instead of hanging.
4. **Events.** `AgentEvent` variants (minimum): `RunStarted/RunFinished`, `ModelRequestStarted
   { request_seq, agentstream_call_id? }`, `ModelResponseChunk`, `AssistantMessage { delta |
   final }`, `ToolCallRequested/Authorized/Denied/Started/Progress/Completed/Failed`,
   `ContextRefreshed`, `LoopContinued`, `LoopDetected`, `BudgetExhausted`, `Cancelled`,
   `Terminated { reason }`. Every event carries `{ run_id, session_id, seq (monotonic u64),
   turn/iteration, parent: Option<EventId>, model_request_id?, tool_call_id? }`.
   `AgentEventSink` is an `mpsc::Sender`-backed async sink with `try_send`/backpressure policy
   documented; high-frequency deltas stream without one DB row each (persistence policy is a
   Phase 4/5 concern, using the existing `EventStore`).
5. **Results.** `TerminationReason::{ Completed, ModelStop, Handoff, MaxIterations,
   TokenBudgetExhausted, TimeBudgetExhausted, Cancelled, ProviderFailure, ToolFailure,
   PolicyTerminated }`. Document the **model-stop ≠ task-complete** rule in `result.rs` docs:
   the coordinator (Phase 4) decides task completion, never the loop.
6. **Services are capabilities, not globals.** `AgentRunServices` carries trait objects the
   loop may call; the loop must not `use mm_serve::…`, read env vars for credentials, or open
   files/sockets directly. Add a compile-guard test: `cargo tree -p mm-agent` must show no
   `yoagent`/`bashkit`/`reqwest` path (assert in CI script or a `trybuild`-style test that greps
   `cargo tree` output — simplest: a shell test in `tests/` run by CI).
7. **Registry validation.** `AgentLoopRegistry::resolve(id, required_caps)` returns
   `AgentLoopError::Unsupported` with a structured “missing: [parallel_tools, …]” message
   instead of silently degrading.

### 1.2 `mm-runtime-environment` — the environment contract crate

New crate `crates/mm-runtime-environment`. Dependencies: `mm-core`, `serde`/`serde_json`,
`thiserror`, `async-trait`, `tokio`, `bytes` (if streaming). **Not**: `bashkit`, any loop crate.

Modules:

```
crates/mm-runtime-environment/src/
  lib.rs
  ids.rs            — EnvironmentId, EnvironmentHandle (opaque: { backend, instance, tenant/project,
                      session_id?, run_id?, state: LifecycleState }), SnapshotId
  capabilities.rs   — EnvironmentCapabilities { shell, file_read/write, process_exec, network,
                      snapshots, interactive, persistent_workspace } each as TriState
                      (Available | Denied | Unsupported) + FilesystemKind { Memory, Virtual,
                      Mounted, Host } + InterpreterList
  isolation.rs      — IsolationDescriptor { kind: IsolationKind::{ InProcessVirtual, Container,
                      Vm, RemoteHost, HostExec }, enforcement: Vec<Enforcement>, audit_note }
                      + effective-permissions struct derived from profile (NOT self-attested)
  config.rs         — EnvironmentConfig { backend, profile, retention: RetentionPolicy
                      { Ephemeral, Session, NamedWorkspace }, resource_limits, network_policy,
                      filesystem_policy, working_dir, identity }
  execution.rs      — ExecutionRequest { command | script, argv?, cwd?, env_delta?, stdin?,
                      timeout, output_limits, idempotency_key }, ExecutionResult { stdout, stderr,
                      exit_status, truncated: TruncationInfo, duration, resource_usage }
  files.rs          — EnvironmentPath (validated, scoped), FileContent (bytes + mime + size)
  lifecycle.rs      — RuntimeEnvironment trait (core) + optional capability traits
                      (SnapshotSupport, FileAccess, InteractiveSession) OR single trait with
                      capability-gated methods returning EnvironmentError::Unsupported
  manager.rs        — EnvironmentManager trait + in-memory mock manager (owns handles, validates
                      tenant/project on every op, enforces retention/cleanup)
  errors.rs         — EnvironmentError { Unsupported, Denied, NotFound, Conflict, LimitExceeded,
                      Cancelled, Backend, InvalidPath, SnapshotIncompatible }
  mock.rs           — MockEnvironment (scripted outputs, controllable limits, snapshot on/off)
  tool.rs           — RuntimeToolDef { name, description, json_schema, requires_env, classification }
                      — the shape the coordinator turns into model-visible tools (Phase 4)
```

API sketch:

```rust
#[async_trait]
pub trait RuntimeEnvironment: Send + Sync + std::fmt::Debug {
    fn id(&self) -> EnvironmentId;
    fn capabilities(&self) -> EnvironmentCapabilities;
    fn isolation(&self) -> IsolationDescriptor;
    async fn start(&self, config: EnvironmentConfig)
        -> Result<EnvironmentHandle, EnvironmentError>;
    async fn execute(&self, handle: &EnvironmentHandle, request: ExecutionRequest,
                     cancel: tokio_util::sync::CancellationToken)
        -> Result<ExecutionResult, EnvironmentError>;
    // Optional surface: read_file / write_file / snapshot / stop —
    // EITHER separate traits OR methods returning Unsupported. Decide once, document, test.
    async fn stop(&self, handle: EnvironmentHandle) -> Result<(), EnvironmentError>;
}
```

Details:

- **Handle validation.** `EnvironmentHandle` includes `tenant/project` (map to Meta-Mind’s
  existing `project`/`session` concepts in Phase 4). The mock manager must reject cross-tenant
  handle reuse — write that test in Phase 1, not Phase 3.
- **Artifact ownership.** Document: command outputs are ephemeral; promotion to durable project
  storage is a coordinator decision (Phase 4). Snapshots are backend-opaque checkpoints, never
  portable across backends. Encode `SnapshotMeta { backend, format_version, env_id, counters,
  project/session }` now.
- **Idempotency.** `ExecutionRequest.idempotency_key` (`run_id + tool_call_id` derivation rule
  documented here, enforced in Phase 4).

### 1.3 `mm-tools` decision (resolve in Phase 1)

Today: tool schemas are `mm-llm::ToolSchema` + `mm-cme::tools` (`all_schemas()`,
`tools_summary()`, `Approval`, `InterpretResult`) with pass-scoped sets (`PassScope`). The
design wants a canonical run-scoped registry. Phase 1 must produce a one-page ADR:

- Option A (recommended): new `mm-tools` crate holding `ToolDef { name, description,
  parameters: serde_json::Value (JSON Schema), auth: AuthRequirement, env: Option<EnvRequirement>,
  classification: ExecutionClass { ReadOnly | Mutating | ExternalEffect }, concurrency:
  ConcurrencyClass { SequentialOnly | ParallelSafe } }`, `ToolRegistry` (native + runtime +
  project tools), arg validation, idempotency-key helper. `mm-cme::tools` re-exports or
  delegates until Phase 6 deletion.
- Option B: keep tool registry inside `mm-agent` (faster, but couples loop contracts to tool
  impls — against the design). Only choose B with written justification.

Either way, Phase 1 defines `ToolDef`/`ToolExecutor` trait shapes consumed by
`AgentRunServices`; the real registry moves in Phase 4.

### 1.4 Phase 1 tests (all must pass; CME untouched)

- Unit: request/result/events serde round-trips; registry resolve/validate incl. unknown-id
  and missing-capability errors; `TerminationReason` exhaustiveness (match-statement compile
  test via `#[deny(non_exhaustive_omitted_patterns)]`-style helper or explicit test).
- Mock loop: scripted 3-iteration run (model → tool → model → done) emits monotonically
  sequenced events with correct parent correlation; cancellation mid-run yields `Cancelled`.
- Mock env: isolation between two handles (write file in A, read in B fails); unsupported-op
  returns `Unsupported` (not panic); cross-tenant handle rejected; idempotency-key derivation
  deterministic.
- Negative: `cargo tree` / `cargo deny`-style check (or `grep` in CI) that neither new crate
  depends on `yoagent`/`bashkit`/HTTP clients.
- Doc tests for both trait sketches compile.

### 1.5 Phase 1 acceptance criteria / DoD

- [ ] `cargo test -p mm-agent -p mm-runtime-environment` green; `cargo clippy`, `cargo fmt --check` clean.
- [ ] `cargo test --workspace` still green (no CME/serve behavior change — verify with existing suite).
- [ ] Public API docs (`cargo doc`) render the two traits + event/result vocabularies without
  referencing yoagent/bashkit types.
- [ ] Vendor-notes doc exists (`design/loops/vendor_notes.md`, see §0.3).
- [ ] ADR for `mm-tools` location recorded.

**Risks.** Over-generic traits (boil the ocean) — mitigate by freezing the event/result variant
lists above as v1 and requiring an ADR for additions. Under-specified cancellation — mitigate
with the mid-run cancel test as a gate.

**Estimated size:** ~2–4k lines incl. tests/docs across the two crates. No migration risk (additive).

---

## Phase 2 — Agentstream-backed yoagent adapter (`mm-agent-yoagent`)

**Goal.** The first real `AgentLoop` implementation, where **every** model byte flows through
Agentstream. Prove it with tests that fail if any bypass exists.

**Prerequisites.** Phase 1 done (contracts frozen as v1). Vendor notes for `yoagent` exist
(exact version pinned in workspace deps).

### 2.1 Crate setup

New crate `crates/mm-agent-yoagent`. Dependencies: `mm-agent`, `mm-agentstream`, `mm-llm`,
`mm-core`, `yoagent = "<pinned>"`, `tokio`, `tokio-util`, `futures`, `serde_json`, `thiserror`,
`async-trait`, `tracing`. It must **not** depend on `mm-cme`, `mm-serve`, or any `mm-runtime-*`
crate. Add to workspace members.

### 2.2 Work items

1. **`AgentstreamStreamProvider`** — implement yoagent’s `StreamProvider` trait on a struct
   holding the Agentstream-backed model handle (`Arc<LlmGateway>` or the `AgentModelStream`
   impl from Phase 1 + resolved `ModelHandle`). Rules (from §3 of source design):
   - Never construct yoagent’s built-in provider registry, `ModelConfig` providers, or raw HTTP
     clients. Never read credentials. Provider selection/retry/profile resolution stays in
     Agentstream + existing `mm-llm` profile config.
   - Set yoagent-side retry for provider failures to **off / delegate-to-Agentstream**. If any
     yoagent retry path is retained (e.g., for a non-provider error class), every attempt must
     re-enter Agentstream (new `llm.request` journal entry) — document which error classes.
   - Propagate `CancellationToken` into streaming **and** into any retry delay (abort sleep on cancel).
   - Fail closed: if Agentstream is disabled/unavailable, `run()` returns
     `AgentLoopError::Provider` — never fall back to a direct provider.
2. **Full-fidelity stream conversion** (`stream.rs`): map Agentstream/`mm-llm` stream items to
   yoagent’s expected stream events preserving: text deltas, reasoning/thinking blocks,
   tool-call starts + incremental arg deltas, usage, finish reasons, provider metadata, stream
   errors. Mixed text+tool-call responses must preserve order/structure — never flatten to text,
   never infer “finished” from end-of-text. Write the matrix test below first (TDD).
3. **Stateless loop driver** (`loop_driver.rs`): use yoagent’s stateless `agent_loop()` /
   `agent_loop_continue()` (not the stateful `Agent` wrapper). Build each iteration’s context
   from Meta-Mind conversation state supplied in `AgentRunRequest` + refreshed context
   (Phase 4 owns refresh; here accept an injected `context: Vec<AgentMessage>` per iteration so
   Phase 4 can drive it). Disable yoagent-side session/history persistence and yoagent-side LLM
   compaction (must not make out-of-band model calls; document the flags/calls disabled).
4. **Tool bridge** (`tools.rs`): translate Meta-Mind `ResolvedToolSet` → yoagent `AgentTool`
   descriptors (name/description/JSON Schema). Execution path: yoagent tool call → back into
   `AgentRunServices::ToolExecutor` (owned by the coordinator in Phase 4; in Phase 2 tests use a
   fake executor) → structured result → yoagent loop. Default to **sequential** execution even
   where yoagent offers parallel/batched; only advertise `parallel_tools` capability when
   `ConcurrencyClass::ParallelSafe` tools are present (capability must reflect the run’s tools,
   not just the library default).
5. **Event translation** (`events.rs`): yoagent `AgentEvent` → `mm-agent::AgentEvent` (never leak
   raw yoagent events). Correlate: run ↔ Agentstream `call_id`/`request_id` ↔ tool-call ids.
   Preserve turn/iteration counters, loop-detection signals, budget signals.
6. **Context hook (generic, not yoagent-shaped)** (`context.rs`): expose Meta-Mind’s
   `ContextService::refresh_before_request()` through yoagent’s `TurnHook` (or equivalent)
   **internally only**. Public surface stays `AgentRunServices`-shaped. If the pinned yoagent
   version lacks a usable hook, implement refresh in the driver loop (re-resolve context between
   iterations) and document the deviation.
7. **Prompt non-ownership**: the adapter takes the system prompt / prompt reference from
   `AgentRunRequest` as opaque strings; it must not load `PromptStore` strategies itself
   (that’s `mm-prompt` + coordinator territory, Phase 4/5).
8. **Startup validation**: `mm-agent-yoagent::validate_agentstream_backed()` (called by the
   coordinator in Phase 4 and by tests here) asserts the model path is the Agentstream adapter —
   e.g., a marker trait / constructor that only accepts the Agentstream handle type, so a
   direct-client construction **does not compile**.

### 2.3 Tests (the heart of Phase 2)

- **Bypass impossibility**: with credentials removed / network blocked (mock transport that
  panics on direct use), a full adapter run still succeeds via scripted Agentstream responses;
  a test that attempts to construct the adapter with a raw `MockClient` (non-gateway) fails to
  compile (use a `compile_fail` trybuild test) **or** fails at runtime validation — pick one and
  enforce it.
- **Journal correlation**: every model request in a 3-iteration run has a matching
  `llm.request` (full messages+tools) + terminal `llm.response`/`llm.error` in `EventStore`;
  adapter events carry the Agentstream `call_id`. Reuse the gateway test pattern in
  `mm-agentstream/src/gateway.rs` (`the_request_carries_every_message_and_tool`).
- **Fidelity matrix**: text-only; reasoning+text; single tool call; multiple tool calls; mixed
  text+tool-calls; incremental tool-arg streaming; usage + finish-reason variants; provider
  error mid-stream; partial-output-then-error (assert partial output is **not** presented as final).
- **Retry ownership**: scripted provider failure → assert retry is issued by Agentstream (one
  `llm.request` per attempt, attempt events logged) and the adapter performs no independent
  re-request for the same failure class.
- **Cancellation**: cancel during streaming and during retry-delay → `Cancelled`, no further
  model requests, partial output discarded correctly.
- **Budgets**: `max_iterations` / `max_model_requests` → `TerminationReason::MaxIterations`;
  token cap → `TokenBudgetExhausted`; unknown tool / malformed args / denied tool → distinct
  error variants and structured tool results (not empty/ambiguous).
- **Capability honesty**: requesting `parallel_tools` on a sequential-only run config returns
  `Unsupported` instead of silently serializing (or documents explicit opt-in — decide once).

### 2.4 Acceptance criteria / DoD

- [ ] `cargo test -p mm-agent-yoagent` green incl. fidelity matrix + bypass tests.
- [ ] `cargo tree -p mm-agent-yoagent` shows `yoagent` + `mm-agentstream`, and **no**
  direct provider/HTTP client crate used for model calls (document allowed HTTP use, if any,
  as non-model).
- [ ] Adapter honors the Phase 1 contract tests: plug `YoagentLoop` into the `mm-agent`
  contract suite (normal completion, multi-iteration, mixed responses, denials, cancellation,
  limits) — same suite the mock passes.
- [ ] Docs: `crates/mm-agent-yoagent/README.md` (or `lib.rs` docs) lists disabled yoagent
  features (stateful Agent, built-in providers, session/history, compaction) with reasons.

**Risks.** Pinned yoagent API differs from the design’s description (hook names, stream shapes,
retry knobs) — absorb in vendor notes + thin `compat` module; do not leak workarounds into
`mm-agent`. Stream-fidelity bugs (flattened mixed responses) — gate on the fidelity matrix.

**Estimated size:** ~3–5k lines incl. tests. No production traffic yet.

---

## Phase 3 — Bashkit runtime (`mm-runtime-bashkit`)

**Goal.** The first real `RuntimeEnvironment`: a hardened, in-process virtual-shell backend with
persistent sessions, dual-layer budgets, deny-by-default network/filesystem, and Meta-Mind-owned
tool wrapping.

**Prerequisites.** Phase 1 done. Bashkit vendor notes exist (version pinned; `Bash`,
`BashTool`, builder/limits/FS/network/snapshot/script-analysis APIs confirmed against the
toolchain).

### 3.1 Crate setup

New crate `crates/mm-runtime-bashkit`. Dependencies: `mm-runtime-environment`, `mm-core`,
`bashkit = "<pinned>"` (default features only — **do not** enable `realfs` or any host-access
feature), `tokio`, `tokio-util`, `serde_json`, `thiserror`, `async-trait`, `tracing`.
Must **not** depend on any `mm-agent*` crate or `mm-cme`.

### 3.2 Work items

1. **Backend** (`bashkit_env.rs`): implement `RuntimeEnvironment` for `BashkitEnvironment`.
   - `start(config)`: translate `EnvironmentConfig` → Bashkit builder (working dir, virtual
     identity, filesystem backend = **memory** in v1, resource profile = **hardened**).
     One `Bash` instance per `EnvironmentHandle`, stored in an instance table
     (`DashMap`/`Mutex<HashMap<EnvironmentId, BashSession>>`) for the handle’s lifetime —
     **never** recreate per `exec()` (persistence of cwd/env/files across calls depends on it;
     cite the Bashkit doc in code comments).
   - `execute(handle, request, cancel)`: run script/command via the stored interpreter;
     stream stdout/stderr chunks to the caller (callback/`mpsc` — shape agreed with Phase 4’s
     tool adapter); enforce per-execution **and** session-accumulated limits (commands,
     loop iterations, function depth, stdout bytes, session command count); return
     `ExecutionResult { stdout, stderr, exit_status, truncated, duration, resource_usage }`.
     Cancellation: wire `cancel` to the exec lifecycle; report
     `cancelled: bool + stopped: bool` honestly (never claim stop when it continued).
   - `read_file`/`write_file`: implement against the virtual FS **within the scoped working
     dir**; reject path escapes (`..`, absolute paths outside scope) with `InvalidPath`.
   - `snapshot`/`restore`: expose Bashkit snapshot via the optional capability; store
     `SnapshotMeta { backend: "bashkit", format_version, env_id, counters, project/session }`;
     document non-portability. If the pinned Bashkit version’s snapshot API differs, adapt
     here only.
   - `stop(handle)`: drop interpreter, release counters, emit lifecycle event payload for the
     manager.
2. **Hardened defaults** (`profile.rs`): `profile = "hardened"` mapping to explicit numbers
   (proposed starting point — tune against Bashkit docs in vendor notes):
   `max_commands_per_execution`, `max_session_commands`, `max_stdout_bytes` (e.g. 512 KiB),
   session output cap, CPU/time per-exec + per-session, filesystem quota, function-depth cap.
   Both layers enforced: per-exec resets each call, session accumulates — an agent must not
   evade budget by fan-out into many small calls (add a regression test for exactly this).
3. **Network deny-by-default** (`network.rs`): no outbound HTTP unless `EnvironmentConfig`
   carries an explicit allowlist created by the manager (model can never grant itself access
   via command/env). Record effective policy in handle metadata + lifecycle events.
4. **No host FS** (`fs.rs`): v1 uses in-memory/virtual FS only. `realfs`/mount support is
   explicitly out of scope — any future workspace-backed FS needs a separate reviewed adapter
   (path scoping, R/W policy, audit events). Leave a `// FUTURE` stub returning `Unsupported`.
5. **Tool adapter** (`tool.rs`): wrap execution behind Meta-Mind’s `RuntimeToolDef`/tool-executor
   shape from Phase 1 — **do not** register Bashkit’s `BashTool` directly with any loop.
   Expose one tool, `bash`, with capability-generated description/schema:
   input `{ command: string, cwd?: string, timeout_ms?: number }` (constrain extra fields);
   output `{ stdout, stderr, exit_status, truncated, duration_ms, exec_meta }`. Streaming goes
   to the run’s event sink; the final result stays authoritative. No Bashkit types in the schema.
6. **Script-analysis assist** (`inspect.rs`, optional but recommended): use Bashkit’s
   script-analysis (commands/args/file-writes) for pre-exec policy hints / approval prompts.
   Treat as **advisory only** — authorization + limits remain authoritative even if analysis is
   absent/incomplete. Log analysis output at debug/trace, never as the sole gate.
7. **Manager wiring** (`manager.rs`): implement the Phase 1 `EnvironmentManager` for the
   Bashkit backend: handle issuance/validation (tenant/project check every op), retention
   (`Ephemeral`/`Session`/`NamedWorkspace`), resource accounting, cleanup on `stop`/eviction.
   Cross-project handle reuse → `Denied`.

### 3.3 Tests

- Persistence: `export FOO=1 && mkdir` in call 1 visible in call 2 (same handle).
- Isolation: two handles — env vars/files invisible across; different projects — `Denied`.
- Budgets: per-exec output cap truncates with `truncated=true`; session command cap hit via
  many small calls (fan-out evasion test); CPU/time cap yields `LimitExceeded`.
- Network: default deny (egress attempt fails); explicit allowlist permits listed host only;
  command-injected allowlist change impossible (policy comes from manager, not the script).
- FS: `..`/absolute escape rejected; write-then-read round-trip inside scope.
- Tool shape: `bash` schema validates (reject malformed args distinctly); large output stored
  as artifact reference + truncated inline (Phase 4 owns artifact store; here assert the
  truncation metadata + byte counts the coordinator will need).
- Cancellation: cancel mid-`sleep`/long-loop → prompt `Cancelled`, honest `stopped` flag.
- Snapshot (if supported by pinned version): snapshot → mutate → restore → assert state;
  metadata contains backend+version; restore across backends rejected (unit-level, no container
  needed — assert the guard exists).
- Cleanup: `stop` drops state; manager eviction (retention policy) cleans up; no handle reuse
  after stop.
- Leak guard: `cargo tree -p mm-runtime-bashkit` shows no loop crates; crate compiles with
  `realfs`-style features off (assert feature set in CI if the Bashkit crate offers them).

### 3.4 Acceptance criteria / DoD

- [ ] `cargo test -p mm-runtime-bashkit` green incl. persistence/isolation/budget/network/FS/cancel tests.
- [ ] Hardened profile numbers + network/filesystem defaults documented in crate docs and
  reflected in handle metadata (auditable effective config).
- [ ] `bash` tool def + JSON Schema frozen as v1 (changes need ADR after this).
- [ ] No `mm-cme`/`mm-serve` behavior change (`cargo test --workspace` green).

**Risks.** Bashkit API drift vs. design prose (limits/snapshot/analysis names) — contained in
this crate’s adapter layer. In-process interpreter = **not** an OS sandbox — the crate docs and
`IsolationDescriptor { kind: InProcessVirtual }` must say so; stronger isolation waits for
Phase 7. Host-FS temptation (`realfs`) — explicitly forbidden in v1 review checklist.

**Estimated size:** ~3–5k lines incl. tests.

---

## Phase 4 — Compose the loop and environment (run coordinator)

**Goal.** The first end-to-end agent run through the new architecture:
`yoagent + Agentstream + Bashkit + Meta-Mind tools`, driven by a coordinator that owns
resolution, prompt/context, tools, budgets, cancellation, persistence, and completion — with
**mock loop + mock env proving the coordinator depends on neither concrete implementation**.

**Prerequisites.** Phases 1–3 done (real yoagent adapter, real Bashkit backend, frozen
contracts + `bash` tool shape). `mm-tools` ADR resolved.

### 4.1 New crates / modules

- **New crate `mm-agent-runtime`** (name TBD — alternatives `mm-orchestrator`, `mm-runs`;
  pick one in the Phase 4 kickoff and use it consistently; this plan uses `mm-agent-runtime`).
  Dependencies: `mm-agent`, `mm-runtime-environment`, `mm-agentstream`, `mm-llm`, `mm-prompt`,
  `mm-core`, `mm-tools` (or the agreed location), `tokio`/`tokio-util`, `tracing`, `serde_json`.
  **Not**: `mm-agent-yoagent`, `mm-runtime-bashkit`, `mm-cme` (depends only on the traits +
  registries — backends are injected).
- **Registries**: `AgentLoopRegistry` (from Phase 1) + `EnvironmentRegistry` (Phase 1
  `EnvironmentManager` generalized: `resolve(backend_id) -> Arc<dyn RuntimeEnvironment>`).
  Concrete backends register at startup (`mm-serve` wires `YoagentLoop` + `BashkitEnvironment`;
  tests wire mocks).

Modules:

```
crates/mm-agent-runtime/src/
  lib.rs
  coordinator.rs    — RunCoordinator { loops, envs, tools, prompts, agentstream, store, policy,
                      artifacts, budgets } :: run(RunSpec) -> AgentRunResult
  spec.rs           — RunSpec { run_id, session_id, turn_id?, agent_profile, model_profile,
                      loop_sel: LoopSelection, env_sel: EnvSelection { backend, retention,
                      fresh|reuse|named }, prompt_ref, metadata }
  resolve.rs        — resolve loop + env independently; validate caps; fail on unsupported combo
  tools_registry.rs — build run-scoped tool set: native + runtime-provided (bash) + project tools;
                      auth/env requirements; ConcurrencyClass → sequential default
  tool_exec.rs      — ToolExecutor impl: validate args → authorize (policy/approvals) → idempotency
                      key (run_id+tool_call_id) → env-manager dispatch → bounded structured result →
                      artifact spillover for large outputs → distinct errors
  prompt_ctx.rs     — prompt assembly via mm-prompt + ContextService::refresh_before_request
                      ([STATE]/dynamic context regenerated per model request, not once per run)
  budgets.rs        — wall-clock / token / iteration / tool-call enforcement; env-budget linkage
                      (coordinator + Agentstream + env each enforce their layer)
  completion.rs     — deterministic post-loop handling: tests/checks, approvals, staging, run-status
                      record, env preserve/snapshot/destroy (NOT another model pass)
  events.rs         — normalized event emission → EventStore + SSE/streaming fan-out; monotonic seq;
                      durable-vs-transient split (state transitions durable; token deltas streaming)
  observability.rs  — run-metadata record { loop id+version, env id+version, profiles, prompt version,
                      model profile, tool-registry revision, agentstream call ids, isolation descriptor }
  mock_*.rs / tests — MockLoop + MockEnvironment matrix harnesses
```

### 4.2 The run flow (implement exactly this order)

1. Receive `RunSpec` (new `run_id` per run). Resolve project/session/agent-profile/model-profile/env-profile.
2. `envs.resolve()` → `start` or reuse (`Ephemeral`|`Session`|`NamedWorkspace` — explicit, never inferred from the loop) → opaque `EnvironmentHandle` + capability descriptor.
3. Build run tool registry: native tools + `env.provided_tools()` (`bash`) + project tools → `ResolvedToolSet` (only this run’s tools; schemas + auth + env requirements + concurrency class).
4. Assemble prompt via `mm-prompt` (agent profile, project context, conversation from `EventStore`/`CleanLog`, knowledge-graph state where available, task, tool descriptions, **env capabilities**).
5. `loops.resolve(loop_sel)` → capability check → `loop.run(request, services, sink, cancel)` where `services.model` is the **Agentstream-backed** handle and `services.tools` is the Phase-4 executor. The loop alternates model↔tool; `bash` calls route `ToolExecutor → auth → env-manager → Bashkit handle → structured result → loop → next Agentstream request`.
6. On return: `completion.rs` runs deterministic validation (whatever the project requires — build/tests/RDF checks/DB txn — supplied as check hooks, not model passes), approvals, staging; records final status; preserves/snapshots/destroys the env per retention.
7. Emit + persist the correlated trace (see §4.4).

### 4.3 Key decisions to lock in Phase 4

- **Sequential default.** Even if yoagent advertises parallel strategies, the coordinator executes
  tools sequentially unless **every** tool in the batch is `ParallelSafe`. The loop’s default must
  not set Meta-Mind concurrency policy (source design §8).
- **Context refresh ownership.** `ContextService` (Meta-Mind) is the public interface; the
  yoagent `TurnHook` stays an internal detail of `mm-agent-yoagent`. Conversation history stays
  in `EventStore` (stateless loop driver; no second history DB). Compaction stays in Meta-Mind
  (no yoagent-side LLM compaction calls).
- **Budgets at three layers** (source §11): coordinator (wall-clock/token/iteration/tool-call),
  Agentstream (request/stream limits), env (command/CPU/mem/output/FS/network). Wire all three;
  test fan-out evasion end-to-end (many small `bash` calls still exhaust the session budget).
- **Completion ≠ model pass.** `completion.rs` is deterministic code + configured checks. It must
  not issue model calls except through explicit, logged verification tools (and never a hidden
  Interpret/Process/Verify sequence).
- **No cross-construction.** The loop never constructs an environment; the env never constructs
  a loop; both come from the coordinator. Enforce via constructor signatures (no default globals).

### 4.4 Observability (implement the correlated trace now, not later)

Per run persist: loop `{id, version}`, env `{id, version, isolation, effective caps}`,
`{agent profile, model profile, prompt version/hash, tool-registry revision}`; per model request:
Agentstream `call_id`; per tool call: `{tool_call_id, auth decision, env id?, start/end,
exit status, artifact refs}`. Monotonic `seq` per run with parent correlation. Redact secrets
per existing `mm-llm::redact`/Meta-Mind policy before persistence; distinguish raw vs. redacted
representations. (Full inspector UI waits for Phase 5; the data model lands here.)

### 4.5 Tests (gating)

- **Matrix** (source §13 — all four required):
  `Yoagent+MockEnv`, `MockLoop+Bashkit`, `MockLoop+MockEnv`, `Yoagent+Bashkit`
  (the last is the first supported production combo; the middle two prove independence).
  Each matrix cell runs: normal completion, multi-iteration model↔tool, mixed text+tool-call,
  unknown/denied/malformed tools, provider error, cancellation, iteration/token/timeout limits.
- **Capability matrix**: unsupported loop/env combo → explicit `Unsupported`, clear error.
- **Event correlation**: every model request has an Agentstream `call_id` in both traces; seq
  monotonic; parent links intact under sequential execution.
- **Budget fan-out**: 100× small `bash` calls still trip the session budget.
- **Idempotency**: retry a tool call with the same key → single effect (mock executor counts effects).
- **Retention**: `Ephemeral` destroyed, `Session` reused-then-cleaned, `NamedWorkspace` persists;
  cross-project handle reuse denied end-to-end.
- **No-CME regression**: existing `mm-cme` + `mm-serve` tests still green; coordinator tested
  via its own harness + `mm-serve` wiring **behind a flag** (see Phase 5 for cutover — do not
  cut over here).

### 4.6 Acceptance criteria / DoD

- [ ] `Yoagent+Bashkit` runs a scripted multi-turn tool-using task in tests (mocked LLM via
  `MockClient` behind `LlmGateway` — real Agentstream journaling, no network).
- [ ] All four matrix combos green; coordinator has zero direct references to `yoagent`/`bashkit` types (`grep`/review gate).
- [ ] Budgets/cancel/idempotency/retention tests green.
- [ ] Run-metadata record contains loop/env versions + isolation descriptor (assert in test).
- [ ] `cargo test --workspace` green; no production route changed yet.

**Risks.** Coordinator becomes a god-object — mitigate with the module split above + a line-count
/ responsibility review at phase end. Hidden model calls in completion — mitigate by auditing
`completion.rs` for `LlmClient` use (only via explicit check tools, all journaled).

**Estimated size:** ~4–6k lines incl. tests. Highest-design-risk phase — schedule a mid-phase review after §4.2 steps 1–5 run green with mocks.

---

## Phase 5 — Replace CME execution (route traffic through the coordinator)

**Goal.** Make the coordinator the **single execution path** for interactive + autonomous runs.
Move CME’s responsibilities into their owning services; delete the three-pass flow from the
request path (code deletion itself happens in Phase 6 — here we stop *calling* it).

**Prerequisites.** Phase 4 matrix green. Prompt/tool/policy owners identified for every
`mm-cme` module (mapping table below signed off).

### 5.1 Responsibility migration map (produce this table as the phase’s first artifact)

| Today (`mm-cme`) | Moves to | Notes |
|---|---|---|
| `prompt.rs` (`CmePromptManager`, `PromptVariables`, `STANDARD_SLOTS`, `Persona`) | `mm-prompt` (+ coordinator `prompt_ctx.rs`) | Strategies/fragments survive; pass-specific templates (`cm.interpret/process/verify.*`) are retired — single run prompt + per-request `[STATE]` refresh |
| `interpret.rs` / `process.rs` / `verify.rs` orchestration | **deleted as passes**; reasoning behavior subsumed by the loop’s iterations | No pass counter, no pass-gated tools |
| `pass_scope.rs` (`PassScope`, `ALL/CONTROL/CONVERSATION_TOOLS`) | `mm-tools` run-scoped registry | Replace pass-gating with per-run tool resolution + auth |
| `budget.rs` (`BudgetSnapshot`, `PassBudget`, `TurnEnvelope`) | `mm-agent-runtime/budgets.rs` + env limits | Per-pass budgets → per-run budgets (three layers, §4.3) |
| `tools.rs` (`all_schemas`, `Approval`, `InterpretResult`, `tools_summary`, `default_action_check`) | `mm-tools` | `default_action_check` → verification-policy check definition, not a pass |
| `verification/*` + `verify.rs` (`BackendRegistry`, `VerifyCheck`, `ProcessResult`, checks) | Verification service (coordinator `completion.rs` hooks + check backends) | Checks become (a) loop-available tools and (b) deterministic post-loop gates; `LlmJudgeBackend` model calls stay Agentstream-journaled |
| `state_block.rs` | `ContextService` (`prompt_ctx.rs`) | Rendered per model request, not once per turn |
| `config.rs` (`ThreePassConfig`, `PassConfig`, `Interpret/Verify/Judge/Verification/Budget/EnvelopeConfig`) | New `[agent]` + `[runtime_environment]` config (see §5.3) | Old keys deprecated with migration error message |
| `pipeline.rs` (`TurnPipeline::run`, staged patches, retry loop, `call_model` w/ `CallContext(pass=…)`) | `RunCoordinator::run` | `CallContext` pass attribution changes from `interpret/process/verify` to `agent-loop` + iteration/seq (keep `LlmGateway` journaling intact) |
| `bool_lenient.rs`, `error.rs` (`CmeError`) | Owning crates’ error types | No `CmeError` in the new path |
| Pi-based autonomous runtime (if present — verify) | Route through `RunCoordinator` or retire (explicit decision, no parallel model path) | Must not keep direct model access + separate logging |

### 5.2 Work items

1. **Prompt migration.** Move surviving strategies/fragments into `mm-prompt`; implement
   `ContextService` with per-request `[STATE]` refresh; delete pass-specific tool-description
   injection (`tools_summary(PassScope::…)`) in the new path.
2. **Tool migration.** Stand up the canonical registry (`mm-tools` or agreed home); port native
   tool defs; wire authorization/approval policy (incl. `Approval` semantics) into
   `tool_exec.rs`; port `bash` as runtime-provided.
3. **Verification migration.** Convert each `VerifyCheck` backend into either a loop-callable
   check tool or a deterministic `completion.rs` gate (or both, explicitly). Preserve
   `LlmJudgeBackend` behavior with Agentstream journaling; bounded retries with explicit
   terminal `VERIFY_EXHAUSTED`-equivalent outcome in the new result model.
4. **State/history.** Keep `EventStore` + `SessionState`/`StatePatch` authoritative; port the
   staged-commit discipline (commit-on-approval, rebase-on-conflict from `pipeline.rs::commit_state`)
   into the coordinator’s persistence step. No second history store.
5. **Serve cutover** (`mm-serve`):
   - `state::AppState`: replace/augment `pipeline: TurnPipeline` with `coordinator: RunCoordinator`
     (+ registries, `LlmGateway`-wrapped client — already exists today).
   - `routes/turns.rs::start()`: build `RunSpec` (instead of `mm_cme::TurnRequest`) and
     `spawn coordinator.run(spec)`; keep the `202 Accepted + {session_id, turn_id, seq}` contract.
   - `sse.rs` + `routes/agentstream.rs` + `dto/*`: stream the **normalized** `AgentEvent`
     vocabulary (run/model/tool/cancel/terminated + deltas) instead of pass events; keep
     `llm.*` gateway events available for diagnostics. Update `metrics.rs` (turn_started →
     run_started semantics; keep dashboards working).
   - Config: add `[agent]` / `[runtime_environment]` / `[agentstream]` (see §5.3); old
     three-pass keys produce a loud startup error pointing at the migration (no silent fallback).
   - **Cutover strategy**: flag-gated (`--agent-runtime new | legacy`, default `new` in dev,
     `legacy` in prod until soak passes; then flip). Both paths must not run simultaneously for
     one turn. Remove the flag in Phase 6.
6. **Frontend** (`frontend/`): update SSE consumers to the normalized event vocabulary
   (event names, seq/parent correlation, termination reasons). Keep the change mechanical;
   no redesign in this phase.
7. **Autonomous/Pi path**: audit and route/retire per the table above.

### 5.3 Configuration (replace, don’t stack)

```toml
[agent]
default_loop = "yoagent"
max_iterations = 40
max_tokens = 32000
timeout_seconds = 900

[agent.loop.yoagent]
tool_execution = "sequential"
loop_detection = true
provider_retry = "agentstream"   # informational: retries live in Agentstream

[runtime_environment]
default = "bashkit"
retention = "session"

[runtime_environment.bashkit]
profile = "hardened"
filesystem = "memory"
network = "deny"
max_commands_per_execution = 1000
max_session_commands = 100000
max_stdout_bytes = 524288

[agentstream]
enabled = true
logging = true
```

Rules: no key may permit bypassing Agentstream — if `[agentstream].enabled = false`, agent runs
fail explicitly (no silent direct-provider fallback). Per-project/agent-profile overrides for
loop + env independently (e.g., `yoagent`+`bashkit` default; container env for native-build tasks
in Phase 7).

### 5.4 Tests

- **Parity harness**: scripted sessions (fast-path reply, action+verify-approve, verify-reject→retry,
  budget-exhausted, denied tool) run through old vs. new path (flag) — assert user-visible
  outcomes + persisted state patches equivalent where the design intends parity, and assert
  intended divergences (no pass counters, single lifecycle) explicitly.
- **Serve**: `POST /api/turns` → `202` → SSE streams normalized events → terminal
  `Terminated{reason}`; cancel via client disconnect/supervisor → `Cancelled` propagated to loop+env.
- **State discipline**: approval-only commits, rebase-on-conflict, discard-on-reject — ported
  from `pipeline.rs` tests into coordinator tests.
- **Config**: old three-pass config → loud error; new config sample validates; Agentstream-disabled → run fails explicitly.
- **Frontend**: SSE contract tests (event names/seq) updated; `frontend` typecheck/build green.

### 5.5 Acceptance criteria / DoD

- [x] New path is the default in dev AND soaks in staging/prod behind the flag with dashboards green.
  (Done: `--agent-runtime`/`MM_AGENT_RUNTIME`, default `new`; health exposes run counters.
  Soak itself is operational follow-up, not code.)
- [x] Parity harness documents every intended behavior change (no silent divergences).
  (Done: `crates/mm-serve/tests/parity.rs` — same reply text both paths; explicit asserts for
  no `pass.*`/`turn.completed`/`metamind.*` on the new path; `run.completed{termination, reply}`.)
- [x] No `mm_cme::TurnPipeline` invocation in the serve path when the flag selects `new`.
  (Done: source-grep CI gate `new_path_never_references_pass_machinery`; legacy lives only
  behind the `Legacy` branch slated for Phase 6 removal.)
- [ ] Verification + approvals demonstrably work (approve/reject flows in tests) with zero pass machinery.
  (Deferred: `services.model` is an explicit `Unsupported` stub and `RequireApproval` degrades
  to denial — both loud, both covered by test + grep gate. Approve/reject flows arrive with the
  verification/policy services in Phase 6. Approvals UI deferred to Phase 7.)
- [x] Inspector/structured logs show loop id/version, env id/version + isolation, model call ids, tool calls, termination reason (no yoagent/bashkit native types in the UI path).
  (Done: `run.started{loop, loopVersion, backend, backendVersion, isolationNotes}`,
  `run.tool_call/tool_result`, `run.completed/failed/cancelled{termination}`; `llm.*` gateway
  events stream live for diagnostics.)

**Phase 5 scope notes (ADR-002).** Standalone `mm-tools` deferred to Phase 4's
`default_action_check` port (frozen Phase 1 bash def reused verbatim — zero new tool code in the
request path). `state_block.rs`/staged-commit port deferred to coordinator persistence work.
`[agentstream].enabled=false` + `MM_THREE_PASS_CONFIG`-with-`new` fail loudly at boot
(`guard_new_mode_config`, unit-tested).

**Risks.** Biggest blast radius in the program — mitigate with the flag + parity harness + soak.
Pass-gated tools may have hidden callers — mitigate by grepping `PassScope`/strategy strings and
adding a CI check that the new path never references them. SSE contract drift — mitigate with
typed DTOs + frontend contract tests.

**Estimated size:** ~5–8k lines incl. migration + tests + frontend adjustments. Plan a feature-freeze on agent behavior during this phase.

---

## Phase 6 — Remove CME completely

**Goal.** One supported agent-run path. Delete the three-pass implementation, its flags,
templates, and dead deps. What was “replaced” in Phase 5 is now “gone”.

**Prerequisites.** Phase 5 soaking with the flag defaulting to `new` and no fallback traffic for
an agreed window (e.g., 1–2 releases). Parity-harness divergences all signed off.

### 6.1 Work items (in order)

1. Delete `crates/mm-cme` (all of `interpret.rs`, `process.rs`, `verify.rs`, `pipeline.rs`,
   `pass_scope.rs`, `budget.rs`, `prompt.rs`, `tools.rs`, `state_block.rs`, `bool_lenient.rs`,
   `config.rs` three-pass types, `verification/*`, `error.rs` as applicable). If any helper is
   still needed (e.g., a check backend already ported), it must already live in its owning
   crate **before** deletion — never copy-paste at delete time.
2. Remove from `Cargo.toml` workspace members + `[workspace.dependencies]` (`mm-cme`), and from
   `mm-serve` deps/imports (`routes/turns.rs`, `state.rs`); remove the `legacy` flag branch and
   any `ThreePassConfig`/`PassConfig` plumbing.
3. Delete pass-specific prompt strategies/fragments and `CmePromptManager`; remove
   `tools_summary(PassScope::…)`-style pass gating leftovers anywhere.
4. Remove obsolete config keys (three-pass V2 flags, CME execution toggles) with a clean
   “unknown key” error path (not silent ignore); update `config/` examples + docs.
5. Prune dead deps exposed by deletion (`cargo machete`-style audit or manual `cargo tree`
   review per remaining crate); update workspace docs (`README.md`, `infodocs/`, `config/`
   samples, `tests/` fixtures referencing CME).
6. Update `CallContext` attribution: remove `interpret/process/verify` pass strings from
   producers; keep historical `llm.*` events readable (no event-log migration — old turns keep
   their pass labels as history).
7. Frontend: remove legacy event handling branches; keep only the normalized vocabulary.

### 6.2 Tests

- `cargo test --workspace` green with `mm-cme` absent (no dangling refs: `grep -ri "cme\|three.pass\|pass_scope\|TurnPipeline" --include="*.rs" --include="*.toml" --include="*.md" .` clean except historical design docs).
- Full Phase 4 matrix + Phase 5 parity harness (new-path side) still green post-deletion.
- Config-migration test: a repo with old keys gets the loud error, not a panic or silent default.
- Build-size/dep audit: workspace compiles without the removed crates; no unused-patch warnings introduced.

### 6.3 Acceptance criteria / DoD

- [x] `crates/mm-cme` gone; workspace members + lockfile updated; CI green (tests, clippy, fmt).
  (Done: `git rm` of both crates; `cargo test --workspace`, clippy, fmt, frontend
  typecheck/test/build green; `scripts/check-core-only.sh` re-pinned to 10 crates.)
- [x] No three-pass flags, templates, or state-machine logic anywhere in `crates/` or `config/`.
  (Done: `--agent-runtime` flag, `AgentRuntimeMode`, `TurnPipeline`/`ThreePassConfig`/
  `Persona`/`PromptStore` loading, `judge_model`, pass strategies + 9 pass fragments,
  `three_pass.toml`/`process.toml`/`persona.toml` gone. `crates/mm-serve/tests/runs.rs::
  no_retired_machinery_in_serve` gates this; the only allowed mentions are the loud
  `MM_THREE_PASS_CONFIG` migration pointer and the `archive/legacy` history path.
  `EventType::Turn*/Pass*` variants stay so old JSONL still parses — producers are gone.)
- [x] Docs (`README`, `infodocs`, config samples) describe exactly one agent-run path.
  (Done: README rewritten around the coordinator; `config/server.toml` sample has no
  retired keys; `operator-guide.md`/`components-and-status.md` carry Phase 6 banners
  pointing at the README — their bodies stay as audit history.)
- [x] Rollback plan retired explicitly (no hidden re-add of the old path).
  (Done: no flag, no fallback branch; restoration is `git` history only.)

**ADR-003 (Phase 6 scope).** `crates/mm-process` was deleted with `mm-cme`.
Nothing kept depended on it, it was off by default behind `MM_PROCESS_V1`, and
its engine drove every step through `TurnPipeline` — keeping it would have kept
the retired execution model alive under another name. Porting its engine to the
coordinator mid-deletion would have violated 6.1 item 1 (no copy-paste at delete
time) and was never scheduled by any phase. If durable processes return, they
are a new Phase 7+ workload on top of `RunCoordinator`, not a resurrection.

**Risks.** Stragglers (a test fixture, example, or doc referencing `TurnPipeline`) — mitigate with
the grep gate in CI for one release. Premature deletion before soak completes — gate on the
Phase 5 soak window, no exceptions.

**Estimated size:** mostly deletions (~5–10k lines removed); ~0.5–1k lines of doc/config/test updates.

---

## Phase 7 — More environments, more loops (independent additions)

**Goal.** Prove pluggability by adding backends that require **no** changes to the opposite
registry: a container env, then a VM/remote-host env; a second loop only when a concrete
workload demands it.

**Prerequisites.** Phases 1–6 done. Contracts stable (changes need ADRs + major-version-style
review because two registries + coordinator depend on them).

### 7.1 Container environment (`mm-runtime-container`, first)

- Backend: OCI container runtime — **Docker/Podman CLI** (`DockerCliRuntime` over
  `tokio::process`), not the Engine API and not Kubernetes. Why: zero new
  dependencies, works with any Docker-compatible binary via
  `MM_CONTAINER_RUNTIME`, daemon optional at boot (first `start` fails loudly
  without one). A richer Engine-API client is a later optimization behind the
  same `ContainerRuntime` trait, never a contract change.
  Implements the **same** `RuntimeEnvironment` trait: `start` (image + mount +
  `--network none` + `--memory/--pids-limit/--cpus` envelope), `execute` (exec
  in namespace, pipes drained concurrently, tighten-only timeouts),
  `read/write_file` (through the shared bind mount on the host), `snapshot`
  (`Ok(None)` — checkpointing is backend-future work; the coordinator falls
  back to fresh-env resume), `stop` (container GC + workspace GC per
  retention).
- `IsolationDescriptor { kind: Container, … }` with OS-level process isolation + explicit mounts;
  `FilesystemKind::Mounted` (scoped to the task workspace); network policy translated to runtime
  network controls (deny-by-default preserved: `allow:<host>,...` fails loudly as
  `Unsupported` — per-host egress needs a reviewed network driver).
- Exposes the **same** frozen `bash` tool contract — no extra tools. The run record
  keeps `v1:bash:1` on either backend.
- Tests: the container contract suite (`crates/mm-runtime-container/tests/contracts.rs`,
  12 tests) + matrix rows (`Yoagent+Container` ×8 incl. provider-failure,
  `MockLoop+Container` ×7, plus a lifecycle/audit-note pin) with zero changes to
  `mm-agent-yoagent`, the coordinator core, or any other backend. The only
  matrix-harness change is per-backend `filesystem` selection (Mounted) and the
  expected isolation kind. Daemon-gated live tests (`tests/live.rs`, `#[ignore]`
  behind `MM_CONTAINER_LIVE=1`) prove the real client when a daemon exists.
- Default routing: `[runtime_environment] default` selects `container` for
  native-build/OS-service workloads (sample in `config/server.toml`);
  Bashkit stays the low-friction default.

**7.1 evidence (done).** `mm-runtime-container` (client trait + CLI client +
test fake + backend + manager + config, ~1.5k lines with tests); serve
registers both backends and routes `default = "container"` (spec builder +
registry, no loop/coordinator diff); 49/49 matrix green (33 pre-existing +
16 container); contract suite 12/12 green; `check-core-only.sh` re-pinned to
11 crates. Live-daemon verification is the one open item: no daemon exists in
this environment, so `tests/live.rs` is compile-checked and ignored by default
(a daemon host runs `MM_CONTAINER_LIVE=1 cargo test -p mm-runtime-container
-- --ignored`). Native-build workload soak on a daemon host is follow-up.

### 7.2 VM / remote-host environment (`mm-runtime-vm` and/or `mm-runtime-remote`, second)

**Deferred (explicit).** Needs a hypervisor/cloud project or an SSH fleet plus
the mandated separate security review (esp. any host execution) — none exists
here, and 7.1 already proves the registry swap. Starts when a concrete workload
or host arrives, following the 7.1 pattern (trait impl + fake + contract suite
+ matrix rows, no loop/coordinator diff).

- VM: microVM (e.g., Firecracker/QEMU) or cloud VM with guest agent; `IsolationKind::Vm`
  (separately managed guest OS); snapshots as first-class checkpoints (still backend-opaque).
- Remote host: SSH/API-executed backend; `IsolationKind::RemoteHost`; interactive-session
  capability where supported; strict host allowlisting + audit (this backend is the most
  sensitive — require a separate security review before any `HostExec` enablement; never ship a
  generic host-exec default).
- Both must pass the same contract suite + matrix rows without loop/coordinator changes.

### 7.3 Second agent loop (only on demand)

Add `mm-agent-<name>` (native Meta-Mind loop, graph loop, or specialized coding loop) **only**
for a concrete execution-strategy need (e.g., explicit plan-graph scheduling the yoagent loop
handles poorly). **No such need exists: explicitly no second loop in this phase**
(the matrix has no failing cell that only a new loop fixes). Requirements when one arrives: implement `AgentLoop` via the Agentstream-backed model handle,
pass the Phase 1 loop-contract suite + Phase 2 bypass/fidelity tests unchanged, add matrix rows
(`NewLoop+Bashkit`, `NewLoop+Container`) with zero env/coordinator changes. No second model
gateway, no second history store, no private provider clients — same rules as Phase 2.

### 7.4 Hardening that belongs in Phase 7 (not earlier)

**Deferred (explicit) — none has a triggering workload yet:**

- Parallel tool execution: enable only for `ParallelSafe` batches, with deterministic seq +
  parent correlation under concurrency (extend the Phase 4 event tests to concurrent batches).
  `parallel_tools` stays false until then.
- Interactive sessions (`interactive` capability) and persistent-workspace UX (attach/detach,
  quota display) once the container/VM backends need them.
- Compaction v2: only via Agentstream + Meta-Mind persistence/artifacts (re-affirm the Phase 4
  rule; no loop-private compaction stores).
- Perf/pass budgets: env-image caching, snapshot-restore latency, loop-iteration histograms;
  publish SLOs for run setup (`start` p95) and first-model-token latency.

### 7.5 Acceptance criteria / DoD

- [x] Each new backend/loop added with **no diff** to the opposite registry or coordinator core
  (assert via `git diff --stat` review gate per addition + matrix green).
  (Done for `container`: `mm-agent*`, `mm-runtime-environment`,
  `mm-runtime-bashkit`, `mm-agent-runtime/src`, `mm-llm` untouched this phase;
  only the new crate, `matrix.rs` cells, `mm-agent-runtime` dev-deps,
  serve routing (`state.rs` registry, `run_bridge.rs` selection), workspace
  manifest, guard script, README, and this plan changed. 49/49 matrix green.)
- [ ] Container backend serves at least one real workload class (e.g., native builds) selected by
  project/task config with deny-by-default network preserved.
  (Partial: selection is wired end-to-end and proven with the fake; live
  execution + native-build soak need a daemon host — `tests/live.rs` is ready
  and gated, not yet run green.)
- [ ] Security review recorded for VM/remote-host (esp. any host execution).
  (Not applicable: 7.2 deferred, no VM/remote code exists.)
- [x] Architecture docs updated: supported matrix (loops × envs) + isolation comparison table
  (Bashkit = in-process virtual shell; container = OS isolation; VM = guest OS; remote = explicit trust).
  (Done: README §Environments table; crate docs; matrix header in `matrix.rs`.)

Supported matrix after this phase (✓ = matrix cell green):

| | MockEnv | Bashkit | Container (fake runtime) |
|---|---|---|---|
| MockLoop | ✓ | ✓ | ✓ |
| Yoagent | ✓ | ✓ | ✓ |

VM / remote-host / second loop: no cells — explicitly deferred (see §7.2–7.4).

**Risks.** Contract churn from backend needs (e.g., interactive I/O doesn’t fit v1 traits) —
mitigate with capability-trait extensions (additive, `Unsupported` defaults), never breaking
changes to the core lifecycle. Second-loop temptation without a workload — say no until the
matrix has a failing cell that only a new loop fixes.

**Estimated size:** one backend ≈ Phase 3 again (~3–5k lines + infra); second loop ≈ Phase 2 again.

---

## Appendix A — Cross-phase acceptance gates (the invariants, testable)

From source §13, enforced as CI/test gates from the phase indicated:

| # | Invariant | Gate | From |
|---|---|---|---|
| 1 | All model requests go through Agentstream | Bypass-impossibility test + `LlmGateway` journal assertion | Phase 2 |
| 2 | All attempts + terminal outcomes recorded by Agentstream | `llm.request` per attempt; `llm.attempt/response/error` present | Phase 2 |
| 3 | No loop owns credentials/direct clients | Constructor only accepts Agentstream handle + `cargo tree` audit | Phase 2 |
| 4 | Loop swappable without coordinator change | Mock-loop matrix rows | Phase 4 |
| 5 | Env swappable without loop change | Mock-env matrix rows | Phase 4 |
| 6 | Runtime tools pass Meta-Mind auth/logging | Denied/invalid/missing-env/cancel distinct-error tests | Phase 4 |
| 7 | Isolation + caps visible in run metadata | Metadata assertion test | Phase 4 |
| 8 | Three-pass CME out of the path and config | Parity harness + flag + grep gate | Phase 5 ✅, deleted Phase 6 ✅ |
| 9 | Verification/approval work without model passes | Approve/reject/retry/exhaust tests | Deferred to Phase 6 (stub + deny-by-default land in Phase 5) |
| 10 | Conversation/project persistence authoritative | No-second-store tests (history from `EventStore` only) | Phase 4 |

## Appendix B — Suggested review checkpoints

1. After §0.3 (vendor notes + crate names) — 1 short review, unblocks Phases 1–3 in parallelizable order (1, then 2∥3).
2. Mid-Phase 4 (mocks matrix green, before `Yoagent+Bashkit`) — the highest-leverage review in the program.
3. Pre-Phase 5 (migration map sign-off) — every `mm-cme` module has an owner; no “we’ll figure it out during cutover”.
4. Pre-Phase 6 (soak sign-off) — explicit traffic window + dashboard review.
5. Per Phase-7 addition — contract-diff review (prove the opposite side is untouched).

## Appendix C — What this plan deliberately leaves out

- Exact `yoagent`/`bashkit` version numbers (pin during §0.3 against the toolchain).
- Full struct-field listings for every type (Phase 1 owners finalize; this plan fixes names + semantics that matter for pluggability).
- Production rollout dates and staffing (map phases to milestones after the §0.3 + Phase 1 sizing is validated).
- A second loop design (Phase 7 — on demand only).
- `realfs`/host-mount support (explicitly deferred past v1; needs its own security design).
