> **Archived history (Freehand Phase 3):** retained read-only. Every turn runs the loop with the `bash`-only spec; no new `primitive.*` turn-path work.

# HEELO Primitive → Frontend Agent Chat Integration Plan (3 Phases)

**Location:** `design/primitive/` (this file)
**Goal:** make a normal composer send in the left chat flow actually run HEELO primitives and show the existing `ProcessVisualizer` card live — no mock required.
**Status:** Phase 1 built; Phase 2 built (option A, discovery compose + policy gates + bounded revision); Phase 3 built (Dec 2026, see as-built note).
**Grounding:** `primitive_action_visualizer_plan.md` (Phases 1–8 done: `primitive.*` wire types, `EventStoreSink`, `foldPrimitiveProcesses`, `ProcessVisualizer` + graph + log table + selection sync, mock `g-demo` stream, e2e `primitive-process.spec.ts`); `primitive_implementation_plan.md` §2 (COMPOSE/EXECUTE/VERIFY as services, one `bash` tool, one loop); `primitive_design1.md` §7/§8/§11 (graph `Π_t`, directed messaging, VERIFY); code: `crates/mm-serve/src/routes/turns.rs`, `run_bridge.rs`, `state.rs`, `coordinator.rs` (`mm-agent-runtime`), `driver.rs`/`tools.rs` (`mm-agent-yoagent`), `crates/mm-primitive-runtime/src/{events,schedule,graph,revision}.rs`, `frontend/src/{lib/store/agentstream.ts,lib/transcript/reducer.ts,lib/primitive/process.ts,components/chat/{chat-pane,transcript-view}.tsx,components/primitive/process-visualizer.tsx,lib/api/turns.ts,lib/wire/agentstream.ts,e2e/mock-server.mjs}`.

## Current state (why chat stays on the regular loop)

```
Composer (chat-pane.tsx:startTurn POST /api/turns {text})
  → turns.rs:start() → build_spec(bash + 6 substrate tools, substrate header)
  → tokio::spawn(run_and_record(spec))
  → RunCoordinator.run_with_tap → YoagentLoop (request.tools = bash+substrate)
  → run.started … llm.* ⇄ run.tool_call/result … run.completed
```

* Frontend display path is **live-ready**: `useAgentstreamStore.records` → `deriveTranscript` (`reducer.ts:196-200` folds any `primitive.*` into `{kind:"primitive-process",turnId,graphId}`) → `TranscriptView` renders `<ProcessVisualizer turnId graphId/>` which folds via `foldPrimitiveProcesses` and subscribes to the store. Any `primitive.*` rows with matching `turnId` appear automatically, in place, with reload/reconnect replay.
* Backend execution path is **absent**:
  1. No COMPOSE decision — every turn goes direct to `RunCoordinator`.
  2. No graph execution — `GraphStore/Scheduler/RevisionManager/ComposeHelper` are never constructed in `mm-serve`/`mm-agent-runtime`/`mm-agent-yoagent`.
  3. No sink — `EventStoreSink::new(store, session, turn)` is only constructed in `crates/mm-primitive-runtime/tests/primitive_transport.rs:118`. Production emits zero `primitive.*` rows.
  4. Model cannot choose it — `build_tool_set` yields `v1:bash:1+substrate×6`; `system_prompt_base` never mentions primitives; `ServePolicy=Allow` + `ServeContext=empty` (no suppression/approval gates from HX-2/HX-3).
* Result: correct behavior today is regular-loop-only. The `g-demo` card in dev/e2e comes from `mock-server.mjs:turnEvents()` which unconditionally emits `graph_snapshot → node_started/finished ×2`, not from real execution.

Non-goals for this plan: new agent loop, graph editing in UI, latent/KV transport, library publish/VALIDATE pipeline, mandatory-composition default. Every primitive capability keeps a non-primitive path (Freehand O12/O15).

---

## Phase 1 — Turn-path wiring (one real primitive turn, behind a flag)

**Goal:** a flagged turn composes a small graph, executes it through `Scheduler`, and streams `primitive.*` into the same session log so the existing chat card shows live — with zero change to unflagged turns.

### 1.1 Config + trigger

Add `[primitive]` to `config/server.toml` + `mm-core::Config`:

```toml
[primitive]
enabled = false            # master kill-switch; false = today's behavior byte-for-byte
mode = "host_heuristic"    # "off" | "host_heuristic" | "model_directed" (Phase 2)
max_nodes = 32
max_parallel = 4
node_timeout_ms = 30_000
max_rounds = 4
revision_rounds = 1        # B for Phase 1; Phase 2 raises per family
```

Trigger (Phase 1 keeps it dumb and explicit):
* `enabled=false` or `mode="off"` → exactly today's `build_spec` → coordinator path.
* `mode="host_heuristic"` → `should_compose(text) -> bool` in new `crates/mm-serve/src/primitive_gate.rs`:
  * default: explicit opt-in — text starts with `/primitive ` or contains ≥2 imperative clauses / `then|after|and then` join, or length > 200 chars with ≥2 verbs. Log the decision as `internal.action{decision: compose|direct, reason}` so the dock shows why.
  * always allow force: `POST /api/turns {text, mode:"primitive"|"direct"}` overrides the heuristic; extend `StartTurnRequest` + `frontend/src/lib/api/turns.ts:startTurn()` with optional `mode`. Frontend sends nothing by default (no UI change yet).
* Unit tests: table test for heuristic + override precedence; retired-config guard if `[primitive]` has unknown keys (fail loudly, same style as `guard_retired_config`).

### 1.2 Execution service (`mm-serve` owns it, reuses primitives crates)

New module `crates/mm-serve/src/primitive_run.rs` (pure wiring, no new mechanism):

```rust
pub struct PrimitiveRunDeps {
  pub graphs: Arc<GraphStore>,            // process-wide; per-turn graph id
  pub scheduler: Arc<Scheduler>,
  pub bus: Arc<mm_primitive_messaging::MessageBus>,
  pub executor: Arc<dyn NodeExecutor>,    // Phase 1: EchoExecutor + ToolPassthroughExecutor
  pub registry: Arc<mm_primitive_registry::Registry>, // read-only in Phase 1
}
```

* `AppState::build()` constructs it when `primitive.enabled` (else `None`). `GraphStore::with_config(GraphConfig{max_nodes,…})`.
* Phase 1 executors (no resident-model calls yet, deterministic so tests are hermetic):
  * `EchoExecutor`: returns `PrimitiveOutput{result: Success, summary: "did {request}", usage: default}` after 10–50 ms. Proves the pipe.
  * `ToolPassthroughExecutor`: runs the node's `request` as a single `bash` command through the same `BashkitManager` the coordinator uses, capped by `env_limits`. This is the HX live-eval pattern (hermetic doubles behind `bash`) without inventing a new tool.
* COMPOSE in Phase 1 is intentionally trivial: `compose_linear_or_fanout(text) -> (TaskGraph)`:
  * split text on `then|and then|after` → 2–4 nodes; node 0 `prim-plan`, rest `prim-exec` (same ids as mock `g-demo` so the card reads coherently); chain edges `result:true`.
  * registry lookup is stubbed: `PrimitiveId::new()` per node + `interface-only` descriptor check. Full discovery (`mm-primitive-discovery` FTS + assess) arrives in Phase 2.
* `run_and_record()` branch (pseudocode, keeps existing ordering guarantees):

```rust
if primitive_should_run(&cfg, &text, mode_override) {
  let graph = compose_linear_or_fanout(&text, &deps)?;
  let sink = EventStoreSink::new(&store, session_id, Some(turn_id));
  emit_snapshot(&sink, &graphs.get(&graph)?.0);          // snapshot first
  append_started(&store, …);                               // existing run.started still opens the turn
  scheduler.run_to_completion_with_sink(&graphs, &graph, &executor, &bus,
    &|node| format!("prim-{session_id}"), budget, cancel, &sink).await?;
  emit_abandoned_finishes(&sink, &graphs, &graph);        // on cancel path
  append_terminal(…run.completed{reply: joined summaries}…);
} else { existing coordinator path }
```

* Ordering: `run.started` before scheduler (mirrors current `run → llm.* ⇄ tool_* → terminal`); gateway `llm.*` rows are absent in Phase 1 primitive turns (no model calls yet) — transcript shows user bubble + primitive card + assistant reply from joined summaries. This is deliberate: proves persistence/transport without entangling the loop.
* Cancellation: thread `cancel: CancellationToken` into `RoundArgs`; `DELETE /api/turns/{id}` fires it; scheduler returns `Cancelled` → `abandon()` + `emit_abandoned_finishes` + `run.cancelled`. Test with 2-node graph + mid-run cancel.
* Failure mapping: `ScheduleError::{Deadlock,RoundBound,Unknown}` → `run.failed{reason}` + failed rows (reuse `NodeFinishedStatus::Failed/Timeout/Abandoned`); `sink.dropped()` counter logged via `metrics` (telemetry loss never fails the run, per `events.rs` contract).
* Budgets: reuse `RunSpec.limits` + `env_limits` for node count/wall-clock; check before each round. No new budget type in Phase 1.

### 1.3 Files touched

| File | Change |
|---|---|
| `crates/mm-serve/src/state.rs` | add `Option<Arc<PrimitiveRunDeps>>` to `AppState`; build when enabled |
| `crates/mm-serve/src/run_bridge.rs` | branch in `run_and_record`; `append_started/terminal/failure` reused unchanged |
| `crates/mm-serve/src/routes/turns.rs` | accept `mode` override; call `primitive_gate::should_compose` |
| `crates/mm-serve/src/primitive_gate.rs` | **new**: heuristic + override + tests |
| `crates/mm-serve/src/primitive_run.rs` | **new**: compose-stub + scheduler driver + sink wiring |
| `config/server.toml`, `mm-core::Config` | `[primitive]` section |
| `frontend/src/lib/api/turns.ts` | optional `mode` field (no UI yet) |

### 1.4 Tests + acceptance

* Rust: `primitive_gate` unit (heuristic table + override); `primitive_run` integration (temp `EventStore`, 3-node chain → assert `SessionStarted, RunStarted, PrimitiveGraphSnapshot, NodeStarted, NodeFinished ×3, RunCompleted`, `seq` 1..N, every row has `turnId`, `sink.dropped()==0`); cancel test (cancel after first `NodeStarted` → `Abandoned` finishes + `RunCancelled`); disabled-flag test (no `primitive.*` rows, byte-identical to today).
* Frontend: **no code change**; existing `process.test.ts` + `reducer.test.ts` placement tests still pass. Manual: `enabled=true`, send `plan the incident review then summarize the incident timeline` → one full-width card between user bubble and reply, rows flip `running→done` in place, detail shows exact `request` text; reload mid-run reconstructs identically.
* Exit gate: flagged turn shows live card from real `Scheduler` (not mock); unflagged turns produce zero `primitive.*` rows; `cargo clippy -D warnings`, `cargo test`, frontend `npm test/typecheck/eslint` green.

---

## Phase 2 — Model-directed composition (primitives as a real choice)

**As built (Dec 2026):** option A, host-composed. The model sees the seed
catalog as context in `system_prompt_base` under `mode = "model_directed"`;
routing still runs host-side per need (`ComposeHelper::compose_step` over a
9-descriptor Tool/Code seed catalog, `catalog_top_m` shortlist, stub
fallback for uncovered needs). `primitive_cli.rs` ships the read-only
`search|inspect|assess` surface (bounded, JSON, no blob opens) but is not
yet wired into the loop's `bash` tool — that loop-exec wiring, resident-model
node execution (`LlmGateway`), a real VERIFY verifier (current verdict is
`failed_primitives`, an envelope check), and Math/Knowledge/Agent/Dev/
Navigation/Harness families remain follow-ups. Policy: config-driven
`suppressed_terms` (deny) + `approval_terms` (held in v1, reason preserved);
revision is `Replan`+`Reactivate` on implicated nodes, bounded by
`revision_rounds`. No frontend changes.

**Goal:** the model (not just the host heuristic) can invoke primitives, with discovery, policy, and budgets enforced host-side.

### 2.1 Discovery + COMPOSE as a service

* Wire real `mm-primitive-discovery` (FTS over `PrimitiveRegistry`) + `ComposeHelper::compose_step` / `mm-harness-frame::{compose_scopes,compile,correct_bounded}` into `PrimitiveRunDeps`. Replace Phase 1 `compose_linear_or_fanout` with:
  1. Model or host calls `compose(text, catalog_views)` → `CompiledPlan {ops, edges}` → `GraphStore::create + add_node/add_edge` → `emit_snapshot`.
  2. `validate()` + `check_flow` before scheduling; invalid candidates get bounded correction else seed/direct fallback (never fail the turn on compose error — fall back to regular loop and log `internal.error`).
* Catalog views are scope-only (`name/description/capability`, never full resources — O1/descriptor isolation). Phase 2 ships Tool + Code families first (smallest `ToolFace/CodeFace` seed); Math/Knowledge/Agent/Dev/Navigation/Harness behind `family_allowlist` config.

### 2.2 Model surface (stay Freehand-legal: still one tool)

Two options, pick one (recommend A for Phase 2):

* **A — shell-invoked CLI (no new tool schema, O15 preserved):** expose `primitives search|inspect|assess|invoke`, `graph …`, `mailbox …` as `bash` subcommands (same pattern as `primitive_implementation_plan.md` §2.5). `build_spec()` appends a ~30-line primitive fragment to `system_prompt_base` (catalog excerpt + `request` format + report rule). `build_tool_set` revision stays `v1:bash:1+substrate×6` (no schema change → `check-single-tool.sh` green).
* **B — extra tool schema:** add `primitive.invoke` to `extra_tools` + `tool_registry_revision`. Requires updating `check-single-tool.sh`, static-prefix budget (`check-static-prefix.sh`), and prompt. Only if A proves too clumsy in evals.
* Either way: node execution for resident-model primitives routes through `LlmGateway` (O14 — no direct provider client), with per-node `InvocationBudget` checked before each call and `UsageRecord` returned.

### 2.3 Policy, budgets, messaging, revision

* Replace `ServePolicy::Allow` for primitive subcommands with least-privilege gates: reuse HX patterns — `SuppressionPolicy` (deny-listed contacts/targets → `ToolCallDenied`, sequence stops, denial is a verdict not failure) and `ApprovalPolicy` (`RequireApproval` → degrade to denial in v1, explicit loop event, no writes before grant). `ServeContext` stays empty (no prompt injection).
* `Scheduler` runs with real `MessageBus`: `edge_traffic` emission per routed message (already in `run_round_with_sink`), `RevisionManager` on VERIFY fail → `emit revision` + selective re-plan (`Π_{t+1}`, `revision_round+1`, unchanged artifacts byte-identical — O9). Cap `revision_rounds` per config (default 1, max 3).
* Budgets enforced in three places (all host-side, never prompt-obedience): per-node `InvocationBudget`, per-turn `ResourceBudget` (model calls/tokens/cost/wall/executions), global `meter snapshot`. Over-budget → `RunFailed{BudgetExhausted}` + terminal failed rows.
* History: primitive summaries join `run.completed{reply}` so next-turn `load_history()` works unchanged.

### 2.4 Files touched (Phase 2 deltas)

| File | Change |
|---|---|
| `primitive_run.rs` | real composer + discovery + per-family executors + revision loop |
| `run_bridge.rs:build_spec` | substrate header + primitive prompt fragment; `extra_tools` only for option B |
| `services.rs` | `ServePolicy` → delegating policy (allow sandbox bash, deny-list + approval for primitive targets) |
| `mm-agent-yoagent/driver.rs`, `tools.rs` | no structural change for option A; option B adds `MetaTool` entry + middleware verdicts |
| `frontend` | still no logic change; optional: surface `revisionRound` badge + `denied` reason (already in visualizer) |

### 2.5 Tests + acceptance

* Rust: discovery recall test (whole-library self-assessment beats similarity pool on fixture — Prop 3.3 micro-test); compose→compile→schedule integration for distribution-chain shape (`render→post→attribute`, `OnSuccess/OnFailure` edges); suppression test (denied send stops sequence, `ModelStop` + `DONE suppressed=X`); approval test (no write mtime before `approval.record`); revision test (planted bad link → `Fail` + implicated re-plan → `Pass`, untouched artifacts identical).
* Frontend: existing hardening tests (`hardening.test.ts`) + new `revision-round` fold test (late snapshot merges, `Done` rows preserved).
* Exit gate: model composes a 3+ node graph on a campaign-style query without host forcing; policy denials render as structured rows (not crashes); per-task cost computable from `UsageRecord`s.

---

## Phase 3 — Production hardening, UX parity, rollout

**As built (Dec 2026):** per-node `primitive` id on `node_finished`
(the per-node audit rows already carry outcome + usage); rollout feed in
`GET /api/health` (`telemetryDropped`, `primitiveDeniedSteps`); supervisor
cancel now maps `ScheduleError::Cancelled` to `run.cancelled` + abandoned
finishes (mid-run cancel previously recorded `run.failed`); serve tests for
the empty-graph turn, mid-run cancel, and the health feed; payload audit
test (snapshots/finishes carry no resource bytes or secrets); card renders
policy holds as a structured `data-denied` note (folded from the compose
`internal.action` summary); real-serve e2e (`e2e/primitive-real.spec.ts` +
`playwright.real.config.ts`, boots the debug binary with
dummy `OPENAI_*` env — primitive turns never call the model); docs
(`README` when-the-card-appears, `DESIGN_INDEX` pointer,
`config/server.toml.example`). Deferred with reason: per-node
`internal.action` (node rows already carry the audit fields) and
`state.updated` on commits (reserved for session state so the
`session_state` fold stays sound); session allowlist + V7
monitor (process, no code); loop-exec wiring, resident-model execution,
a real VERIFY verifier, and extra families stay open follow-ups.

**Goal:** ship to default-on for eligible turns without regressing chat perf, bundle, or reliability.

### 3.1 Perf + reliability

* Backend: `GraphConfig.max_nodes` enforced (snapshot bounded test already exists); snapshot payloads carry descriptors only (no resource bytes — `ArtifactRef` links); `emit_snapshot` diffs (revision snapshots merge by node id, frontend memoizes — visualizer already memoizes `LogRow` + 1 Hz ticker); `sink.dropped` metric + alert; `EventStore` same-`seq` ordering + `CLEAN_LOG` ignores `primitive.*` (proven in `primitive_transport.rs`).
* Frontend (only if measured): virtualize/paginate past 200 rows (already scaffolded in `ActionLogTable`); throttle elapsed tickers; `React.memo` graph nodes/edges. No new routes; SSE + `events(from)` paging reused. Bundle budget: `frontend/scripts/bundle-budget.mjs` must stay green (`@xyflow/react` already vendored — verify before adding anything).
* States: empty graph (skeleton `Composing graph…`), single-node run, timeout/deadlock (`ScheduleError` → failed rows with reason), abandoned (muted banner, rows preserved), redacted payloads (ids only, never secrets). All covered by existing `hardening.test.ts` patterns — extend with live-run variants.

### 3.2 Observability + docs

* `internal.action{frame, primitive_id, version, node, outcome, usage}` per node + `state.updated` on commits (audit trail beside agentstream); meter snapshot per turn (tokens/cost/shell/executions/remaining).
* Docs: `frontend/README.md` visualizer section gains “when the card appears (flag + trigger)”; `design/DESIGN_INDEX.md` pointer to this file; `config/server.toml.example` documents `[primitive]` defaults.

### 3.3 Rollout (staged, reversible)

1. `enabled=false` (default): zero behavior change; CI proves it (flag-off test).
2. `enabled=true, mode=host_heuristic` + allowlist of sessions: internal dogfood; dashboard = share of turns composed, `primitive.*` rows/turn, cost/turn, denial rate.
3. `mode=model_directed`: model chooses; monitor excess activation (V7 invariant: keep-all-active must not raise quality — alert if `|A_t|` grows without verdict gain).
4. Default-on for heuristic-eligible turns; mandatory-composition stays a negative-control arm only (must show predicted penalty per `§12.18`, never the default).

### 3.4 Tests + program exit gate

* Full matrix: `cargo test -p mm-agentstream -p mm-primitive-runtime` + `mm-serve` route tests + `cargo clippy -- -D warnings` + frontend `npm test -- --run`, `typecheck`, `eslint`, `npm run build` (budget), `npx playwright test` (`agentstream.spec.ts` + `primitive-process.spec.ts` against **real** `mm-serve`, not just mock — assert one card, in-place row flip, request-text detail, reload identity, Esc-clear + edge-filter chip).
* Program done ⇔ (a) flagged campaign query (`Launch campaign C: render the page, post to two channels under their rules, wrap the links, then attribute clicks`) shows ① graph + ② log in one full-width card with clickable nodes/edges and request-text detail; (b) unflagged simple turns show no card and no layout shift; (c) reload/reconnect reproduces the view with no dup rows; (d) all suites + bundle budget green; (e) rollback is one config flip.

## Appendix — Quick reference

* Turn entry: `frontend/src/lib/api/turns.ts` → `POST /api/turns` → `crates/mm-serve/src/routes/turns.rs:start()` → `run_bridge.rs:build_spec/run_and_record` → `mm-agent-runtime/coordinator.rs` → `mm-agent-yoagent/driver.rs`.
* Primitive emit: `mm-primitive-runtime/src/events.rs` (`EventSink/EventStoreSink/emit_snapshot/emit_abandoned_finishes`) + `schedule.rs:run_round_with_sink/run_to_completion_with_sink` + `revision.rs:*_with_sink`.
* Frontend fold/render: `lib/wire/agentstream.ts` (`EventType` incl. 5 `primitive.*`) → `lib/store/agentstream.ts` (`records`) → `lib/transcript/reducer.ts` (`primitive-process` item, `itemKey` with `graphId`) → `components/chat/transcript-view.tsx` → `components/primitive/{process-visualizer,action-graph-visualizer,action-log-table,selection-detail}.tsx` + `lib/primitive/process.ts`.
* Mock proof: `frontend/e2e/mock-server.mjs:turnEvents()` + `e2e/primitive-process.spec.ts` (replace mock with real serve in Phase 3 e2e).
