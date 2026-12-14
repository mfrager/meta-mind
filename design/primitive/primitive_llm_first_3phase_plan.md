# HEELO Primitive — LLM-First Redesign: 3-Phase Plan (No Deterministic Task Intelligence)

**Location:** `design/primitive/` (this file)
**Status:** Phases 1–3 implemented (Phase 1: LLM COMPOSE + resident execution + advisory triage + top-down graph UI; Phase 2: LLM VERIFY + selective LLM-guided revision with evidence-linked `primitive.revision` rows; Phase 3: independent VALIDATE-before-publish route, provisional/validated library states, AutonomyProfile scaffolding, model-chosen timeouts, Freehand resource meter, small-N eval report).
**Goal:** eliminate all haphazard deterministic task processing from the primitive path and make every task-intelligence decision an LLM decision, per the original HEELO + Freehand papers.
**Model:** `nvidia/nemotron-3-ultra-550b-a55b` for all primitive LLM operations (compose, resident execution, relevance, verify-assist, revise-assist).

## 0. Problem statement

The current `mm-serve` primitive path makes task-intelligence decisions deterministically:

- `primitive_gate.rs::split_steps()` splits user text on `then / and then / after` and falls back to two hard-coded mock steps (`plan the incident review`, `summarize the incident timeline`) for short inputs.
- `primitive_gate.rs::should_run_primitive()` routes on `STEP_VERBS` keyword hits, `/primitive` prefix, `then` joins, and `>200 chars + 2 verbs`.
- `primitive_run.rs::EchoExecutor` returns `did {request}` with ~15ms sleep and no model call.
- `primitive_catalog.rs` + `ComposeHelper` routes needs via TF-IDF/deterministic prefilter to a 9-item seed catalog, with stub fallback nodes (`need:stub:{index}`) for uncovered needs.
- `failed_primitives()` + auto-replan is a fixed retry (`Replan` + `Reactivate`) with no diagnosis.
- `prompt_fragment()` hard-codes a host-composed story.

None of this is in the papers. HEELO's formalism is:

- `Π_t = COMPOSE(q, C_t; L, Π_{t-1}, φ_{t-1})` — composition is a model operation over the request, library, prior graph, and prior feedback.
- `P_i = (a_i, M, d_i)` — each primitive carries resident competence `M` (a shared base LLM conditioned on its resource), not a deterministic echo.
- Relevance assessment is a per-primitive applicability judgment, not surface similarity.
- `(v_t, φ_t) = VERIFY(q, Π_t, S_t, o_t)` with `φ_t = (e_t, I_t, u_t)` — verification produces evidence-linked failure attribution and revision guidance; revision is selective (`C_{t+1} = C_t ∪ {φ_t}`), not blind retry.
- Freehand: the harness owns mechanics, resource visibility, and hard boundaries; **the model owns strategy, granularity, decomposition, and memory decisions**.

Deterministic code is legitimate **only** at the host boundary: policy enforcement, sandboxing, budgets, audit logging, evidence collection (test/build exit codes), graph validation (acyclicity, caps), and telemetry. It must never decide *what the task means, how to decompose it, which primitive applies, what an argument should be, whether output is good, or what to fix*.

## Design principles (normative, apply to all 3 phases)

1. **LLM decides, host enforces.** Any branch that interprets language, decomposes work, selects capabilities, fills arguments, judges quality, attributes failure, or plans a fix is an LLM call to ultra. Deterministic code may only enforce: suppression/approval policy, sandbox/permissions, timeouts/budgets/caps, schema/shape validation, evidence capture, and audit.
2. **No keyword task logic.** Ban `STEP_VERBS`, `then/and then/after` splitting, length+verb-count routing, stopword-tuned descriptions, and mock-compatible fallbacks from any task path. Tests must assert their absence, not their behavior.
3. **No silent stubs or echoes.** Uncovered needs, clarification needs, and authorization needs are LLM-observed outcomes surfaced to the user — never stub nodes with fake `did X` summaries. If the model cannot proceed, it says so and records why.
4. **Resident competence per HEELO §5.** Every primitive execution is `resource + ultra conditioned on that resource + localized request + relevant context → typed result + messages + evidence refs`. Deterministic executors survive only where the papers allow an exact procedure (compiler invocation, schema validator, test runner) **inside** a model-driven step, never as the step itself.
5. **Model-controlled composition per HEELO §7 + Freehand.** No mandatory decompose-then-chain. The model may answer directly, run shell commands, invoke one primitive, or build/edit a graph progressively. The host offers graph operations; it never auto-builds a chain from conjunctions.
6. **Evidence-based VERIFY per HEELO §11, revision per §12.** Deterministic tools collect evidence (exit codes, test output, schema check results); the LLM interprets evidence against acceptance criteria, attributes failures to `I_t`, and writes `u_t`. Re-execution preserves unaffected work.
7. **One model profile, auditable.** All primitive LLM calls use `nvidia/nemotron-3-ultra-550b-a55b` unless a primitive descriptor declares a different profile for capability reasons; every call logs model, tokens, cost, latency, prompt version, and resource conditioning.

---

## Phase 1 — LLM COMPOSE + LLM EXECUTE (kill the deterministic front half)

**Replaces:** `split_steps`, `should_run_primitive` heuristic, `ComposeHelper`-only routing, `catalog_descriptors` stub fallback, `EchoExecutor`, `prompt_fragment` host-composed story.

### 1.1 Entry: model decides primitive vs. direct

- Delete the heuristic as a task decider. Keep only two deterministic entry rules (host boundary):
  - Kill-switch: `[primitive] enabled=false` or `mode=off` → regular loop. `mode=primitive` + disabled → regular loop with `mode-override-primitive-but-disabled` reason (existing safety).
  - Explicit user intent: `/primitive …` prefix or `mode=primitive` → primitive path (user explicitly asked).
- Everything else: the actor model itself decides (advisory LLM triage, overridable). The actor sees raw user text, turn history summary, catalog capability list (names + one-line capabilities only), and policy summary, and chooses: answer directly, run shell, invoke one primitive, or build/edit a graph progressively. A small ultra triage helper may propose `{ use_primitive: bool, rationale: string, needs: string[], risks: string[] }`, but it is advisory only and never gates the actor — the actor may ignore it. `needs` are model-written localized requests, not text spans split on conjunctions.
  - Log the triage proposal + actor decision as the routing summary (replaces `internal.action primitive.compose` deterministic routed/uncovered lists).
- Acceptance: no `STEP_VERBS`, no `then` splitter, no char-count rule in the path; unit test scans `primitive_gate` for banned tokens and asserts actor-decision fixtures drive both outcomes (including triage-proposes-direct but actor-chooses-graph and vice versa).

### 1.2 Discovery: LLM relevance assessment over retrieval

Per HEELO §6 (`primitive_design1.md` §6.2) and `primitive_design2.md` discovery:

- Whole-library LLM assessment first (HEELO Prop 3.3): run `RelevanceAssessment` over the whole catalog in one batched ultra call when the catalog fits (the 9-item seed always fits): `{ applicable: bool, proposed_use: string, prerequisites: string[], expected_outputs: string[], uncertainty: float }`, conditioned on need + primitive descriptor + interface + constraints. This removes dependence on any retrieval pool.
- Deterministic retrieval (`DiscoveryService::discover` BM25/vector) is a scaling fallback only for catalogs too large to assess whole (25k-tool scale): top-K recall prefilter, then LLM assessment over the shortlist, plus validation-triggered re-query on miss (reformulate tool query per HEART App.B.1). It must never be the decision.
- The composer LLM (`COMPOSE`) selects the activation set from assessments: it may pick zero, one, or several primitives per need; may merge/split needs; may declare a need uncovered (→ user-visible gap, not a stub node).
- STITCH-style deterministic compiler `K` (host-owned, no task judgment): takes composer intent `I_x` + seed graph, wires contract dependencies, and validates supported primitives, compatibility with execution spec, valid connections, reachable termination, and bounded loops. Invalid candidates return diagnostics to the composer for bounded correction; if correction fails, retain the seed graph. Assumed validly executable once validated (`V(H_comp)=1`).
- Catalog descriptions must be written for model comprehension (capability, applies-when, not-when, inputs/outputs, cost class), not tuned to defeat a deterministic prefilter (remove the "avoid filler words / notably the" hack in `primitive_catalog.rs`).
- Acceptance: fixture test where surface-similar but inapplicable primitive outranks the applicable one on lexical score, and the LLM assessment still selects the applicable one; stub-node constructor deleted or gated behind `#[cfg(test)]` fixtures only.

### 1.3 Execution: resident-model primitives (HEELO §5.2–§5.3)

- Replace `EchoExecutor` with `ResidentModelExecutor`:
  - For each `Activation`, build a resident prompt: system = primitive descriptor + resource handle (tool schema, code component contract, knowledge source scope, etc.) + localized request + relevant context (predecessor results along `result` channels, directed `requirement/context` messages, workspace artifact refs — never full blobs unless needed).
  - Call ultra. Parse structured output: `{ result: success|clarification|auth|failed|partial, data, summary, messages[], artifacts[], evidence_refs[], argument_provenance }`.
  - Deterministic layer validates shape (JSON schema), checks policy on outputs (suppression/approval re-check before side effects), captures usage (tokens/cost), and appends evidence refs. It never invents `summary` text.
- Clarification / auth / partial are first-class LLM outcomes with session continuation (per `ToolFrame` §2.4 session design), not failures. The turn pauses for user input or approval instead of fabricating a result.
- Messaging (§8): LLM-produced `PrimitiveMessage{to, kind, payload}` entries are routed on the `MessageBus`; same-round delivery preserved. Deterministic code routes and persists; only the model authors content.
- Acceptance: live-model test (ignored by default, runs with provider env) asserting a two-need turn returns non-echo summaries grounded in the resource (e.g. `check` totals reflect provided numbers, not `did …`); no `sleep(15ms)` fake latency; usage records show `model_calls > 0`.

### 1.4 Prompt + API surface changes

- Replace `prompt_fragment()` host-composed paragraph with a Freehand-minimal system addition: environment description, execution/graph/discovery operations available, resource meter location, security boundaries. No prescribed workflow, no "host decides whether a request becomes a graph" language.
- `POST /api/turns {mode}` semantics unchanged (`primitive`/`direct` overrides), but heuristic reason strings (`multi-step-join`, `long-multi-verb`) are replaced by `llm-triage-primitive` / `llm-triage-direct` with rationale IDs.
- Telemetry: `internal.action` rows carry `{ triage_rationale, assessments, model, tokens }` instead of `{ routed via X, assessmentCost: 1 }`.

### Phase 1 exit criteria

- `split_steps`, `STEP_VERBS`, `EchoExecutor` (`did …`), stub fallback nodes, and mock-compatible short-input steps are deleted from non-test code.
- Every primitive turn with enabled config makes ≥1 ultra call before any `node_finished`; a test with the model stubbed to fail asserts the turn fails loudly (no deterministic success path).
- Existing `primitive_gate`/`primitive_turns` tests that assert keyword routing are rewritten to LLM-triage fixtures.

---

## Phase 2 — LLM VERIFY + selective REVISE (kill blind retry)

**Replaces:** `failed_primitives()` envelope-only check, fixed `Replan+Reactivate` re-arm, missing VERIFY subsystem (`primitive_design1.md` §11–§12).

### 2.1 Evidence collection (deterministic) vs. verdict (LLM)

- Deterministic collectors (host-owned, no judgment): build/test/lint exit codes + output, schema validators, HTTP status + resource state reads, file/artifact hashes, timeout/cancel flags. Each item becomes `Evidence{source, observed_at, result: pass|fail|warning|inconclusive, artifacts, provenance}`.
- `VERIFY` LLM call (ultra): input = original request + acceptance criteria + graph + node outputs + evidence records + resource meter. Output = `VerificationReport{verdict: pass|fail|inconclusive, failures[], implicated[], guidance[]}` mapping to `(v_t, φ_t)`, `φ_t=(e_t, I_t, u_t)`.
  - Deterministic failures (failed build, failed test, suppressed-contact contact attempt, schema violation) are **authoritative inputs** the model cannot override — the prompt states them as hard constraints and the host re-checks `verdict=pass` against zero failing hard evidence (a second deterministic gate that flips `pass→fail` if hard evidence failed, never `fail→pass`).
  - `inconclusive` (missing evidence) triggers targeted evidence collection, not a pass.
- Local validation stays per-primitive (resident model self-check + deterministic schema/test). Task-level VERIFY is model-judged; host invocation is mandatory only at the task boundary and for high-risk operations (writes, publishes, sends, payments). Mid-run the actor may request VERIFY as a service whenever it wants. The two levels are logged separately.

### 2.2 Selective revision (no full-trajectory retry)

- `RevisionManager` becomes an applier, not a decider: it receives LLM-written `RevisionGuidance{action, targets, rationale}` and rewrites/re-arms **only** `I_t` nodes, preserving `Done` nodes, artifact versions, and successful messages. Blind `Replan+Reactivate` of all failed nodes without new localized requests is banned.
- The revise-assist LLM call sees: prior graph, verification report, implicated outputs + evidence, preserved-work list, remaining revision budget `B`. It returns: per-target disposition (`rewrite-request | change-resource | add-dependency | drop-with-acknowledgement | escalate-to-user`) + new localized requests + updated edges. The host enforces `B` (`revision_rounds`) and graph caps; the model spends it.
- `emit_abandoned_finishes` / cancel path unchanged (host-owned lifecycle, not task intelligence).
- Acceptance: fixture where round 1 fails one node of three; assert round 2 re-runs only the implicated node with a new model-written request, preserves the other two outputs byte-for-byte, and emits `primitive.revision{round, implicated, guidance}` with LLM rationale.

### 2.3 Budgets, timeouts, determinism boundaries

- Node timeouts, `max_nodes/max_parallel/max_rounds`, revision budget, and approval holds remain deterministic host enforcement (`GraphConfig`, `RevisionManager::new(cfg.revision_rounds)`, `PrimitivePolicy`). The model sees remaining budget in context (resource meter) and may request early stop; it may never raise a ceiling.
- Flaky-executor tests (`Flaky` fail-once fixtures) are replaced by evidence-fixture tests: the executor fixture returns realistic evidence records, and the VERIFY fixture (recorded ultra response or gated live call) drives attribution.

### Phase 2 exit criteria

- `failed_primitives()` envelope-scan as verdict and hard-coded `Replan/Reactivate` rationale strings are gone; every revision round cites an LLM guidance object with evidence-linked targets.
- A turn with failing hard evidence can never record `run.completed` with `verdict=pass` (negative test).
- `revision` events carry `{ round, implicated, guidance, evidence_ids }` matching `φ_t` shape.

---

## Phase 3 — LLM library growth + proof it matters (validation, eval, cleanup)

**Replaces:** no publishing path, seed-catalog stasis, heuristic-locked evals.

### 3.1 Independent VALIDATE before publish (HEELO §13)

- Candidate generation is an LLM proposal: from preserved artifacts/scripts/workflows the model proposes `{ candidate, resource_ref, contract, tests, provenance, compatibility }`. The registry never accepts a model recommendation at face value.
- Independent validation pipeline (deterministic checks + LLM judge where semantic): compile carried code, run carried tests, check schemas/dependency closure/licenses, replay against held-out development tasks, compare behavior with prior version. Output = `ValidationReport{candidate_id, verdict, checks[], provenance}`. Only `verdict=pass` publishes a new immutable version.
- Seed catalog (`plan/render/post/…`) is demoted to bootstrapping data: each entry needs a validation report or is marked `provisional`. Provisional entries are still executed via resident models (Phase 1 already makes them intelligent), but they cannot be cited as "validated reusables" in evals.

### 3.2 Freehand-minimal runtime posture + adaptive scaffolding

- Confirm the outer loop stays yoagent-owned observe–reason–act with one general execution surface; primitive graph ops are model-invoked tools/services, not a mandatory pipeline stage (per `primitive_design1.md` §19 + `primitive_runtime1.md`). No mandated research→strategy→execution lifecycle.
- Model-chosen timeouts: the model sets per-command `timeout_s` (Freehand range 1–86400s, default 120s); the host enforces only the hard max. The 15ms fake latency is banned.
- Working memory is `transcript.json` in provider-native format, editable via shell (inspect/prune/condense/checkpoint, including multimodal blocks); host adopts the edit if well-formed/API-valid, else reverts with error feedback. Authoritative event log stays immutable. No threshold auto-compaction as default.
- Resource meter is a one-line per-turn footer plus inspectable file: `[harness] turn <t> | context <c> tokens | total in <i> (cached <k>) out <o> | $<d> | <m> min elapsed`. It informs; it never prescribes what to do.
- Optional `AutonomyProfile{model_id, reasoning_tier, orchestration_guidance}` config: ultra runs `Minimal` guidance; weaker models may get `Moderate/Structured` discovery hints. Guidance level changes prompt scaffolding only, never reintroduces deterministic deciders.

### 3.3 Evaluation: ablations that test LLM-dependence

Per `primitive_design1.md` §18, run controlled comparisons (all on ultra unless the ablation says otherwise):

| Configuration | What it tests |
|---|---|
| General execution only | Freehand baseline |
| + LLM-composed optional graphs | Value of model-chosen composition |
| + LLM relevance assessment | Value of applicability judgment over lexical retrieval |
| + directed messaging | Value of primitive-to-primitive coordination |
| + LLM VERIFY + selective revision | Value of evidence-linked diagnosis |
| + editable memory | Long-horizon efficiency |
| + validated library growth | Reuse across tasks |

Metrics: task completion, acceptance-criterion pass rate, cost/success, wall-clock, tokens, unnecessary activations, VERIFY false-pos/neg rates, revision success rate, preserved-work ratio, reuse rate, memory overhead. Mandatory-vs-model-selected composition comparison is required (it directly tests whether HEELO mechanisms add value when chosen, per §18).

### 3.4 Cleanup + docs

- Delete or quarantine: `split_steps` tests asserting mock steps, `STEP_VERBS` routing tests, `EchoExecutor` snapshot tests, prefilter-tuning comments ("avoid filler words / notably the"), `assessmentCost: 1` accounting, host-composed `prompt_fragment` text.
- Update `design/primitive/primitive_implementation_plan.md`, frontend primitive docs, and `config/server.toml` comments to describe the LLM-first path: triage → assess → compose → resident-execute → VERIFY → selective-revise → (separate) validate/publish.
- Keep the demo query runnable end-to-end on ultra: `plan the launch review then check the arithmetic totals then summarize the timeline` must now produce model-composed needs, resident-grounded totals, and an evidence-linked verify — not three echoes joined by `;`.

### 3.5 Execution-plan graph renders top-down

- The UI execution-plan graph (ActionGraphVisualizer over `TaskGraph` nodes/edges) lays out top-down (root at top, dependents below), not left-to-right. Node selection syncs with the action log table (selecting a node highlights the matching row and vice versa); edge selection shows channel/message detail.
- This is a layout-only constraint on the existing read projection over `GraphStore` + `Scheduler` + `MessageBus` events; no graph editing in v1.

### Phase 3 exit criteria

- Zero non-test references to banned deterministic deciders (`STEP_VERBS`, `split_steps` task use, `EchoExecutor`, stub fallback, `did {request}` summaries).
- Publishing path exists with independent validation; no direct model→registry write.
- Eval report (even small-N) shows the LLM-first path outperforming or matching the retired deterministic path on quality while reporting cost honestly.

---

## Explicit non-goals (this redesign does not…)

- …replace yoagent's loop, bashkit's execution plane, or the host trust/lifecycle boundary (`primitive_runtime1.md` §§2–3, §13 stay).
- …expose credentials, raise budgets, or weaken sandboxing — all host-enforced.
- …implement latent KV-cache messaging (text transport first, per §8.3).
- …add graph editing UI or new agent loops (visualizer stays a read projection).
- …write any code — this file is the plan; implementation follows after review.
