# Metamind AI Primitive System — 12-Phase Implementation Plan

**Status:** Design proposal. **Scope:** AI primitive system as a *service provider* to the Metamind system and yoagent agent loop — not a replacement loop.
**Naming:** Family-level implementation names use `*Frame` consistently: `ToolFrame`, `CodeFrame`, `MathFrame`, `KnowledgeFrame`, `AgentFrame`, `DevFrame`, `NavigationFrame`, `HarnessFrame`. Catalog names (`ToolFace`, `CodeFace`) and descriptive coordinator names (`ToolRequestOrchestrator`, `RepositoryAssembler`, `RepositoryChangeCoordinator`, `NeedDrivenSearchCoordinator`, `HarnessComposer`, `SourceLearn`) refer to the underlying library / coordinator, never to the family. Paper-to-design mapping: HEART -> `ToolRequestOrchestrator`, LEGO -> `RepositoryAssembler`, HERMES -> `RepositoryChangeCoordinator`, ANTMAN -> `NeedDrivenSearchCoordinator`, STITCH -> `HarnessComposer`.
**Exclusions (hard):** No latent communication between LLMs. No KV-cache communication, export/import, RoPE re-indexing, or shared-parameter inference backends. `AgentFrame` is text-and-artifact-only (Review / Voting-Selection / Planning-Execution via explicit `PrimitiveMessage`s + `KnowledgePool` structural records).

Primary sources: `design/primitive/HEELO.html` (Jin et al., HEELO, arXiv 2611.07461), `design/primitive/Freehand.html` (Zeng et al., Freehand, arXiv 2612.02442), `design/primitive/primitive_design1.md` (combined runtime design), `design/primitive/primitive_design2.md` (eight families design).

---

## 1. What the two papers actually say — and what we are borrowing

### 1.1 HEELO in one page

**Problem — the last mile to the real world.** Frontier models + their harnesses still fail ordinary end-to-end tasks (Terminal-Bench 4.0: GPT-5.6 Sol + Codex 37.3%, Claude Opus 5 + Claude Code 51.8%). Failure is not "resource unreachable" but "resource reached, competence to *apply it in context* missing": a tool call must ground every argument (often from an earlier call's output) and respect environment rules; retrieved code must be adapted to its target *and* its dependents; a proof method applies only where its conditions hold; a sourced answer must stay faithful. HEELO frames this at two levels inside `R(q,H)` (Eq. 1): each unit must be applied to the task's own objects, and the harness-construction procedure `F` must decide which units the task needs and how results combine.

**Core construct — agent-native primitive.** `P_i = (a_i, M, d_i)`: reusable resource `a_i` + resident LLM `M` + discovery/invocation interface `d_i`. Invoked with NL request `x_i` in context `c_i`, the resident conditions on the resource and returns `(r_i, m_i) = M([a_i; c_i; x_i])` (Eq. 2): a result *plus* directed messages `m_{i→j}` (requirements `r_i` places on others, or task-relevant info). One base model can serve many primitives conditioned on different resources; where an exact procedure exists, deterministic code replaces `M`. Passive artifacts become active participants. Interface `d_i` is what the harness reads *instead of* the resource (schema descriptor, contract selection side, WorkerCard, scope+contract, etc.).

**Three mechanisms around primitives (this is HEELO, not the primitives themselves):**

1. **Library selection + composition (`COMPOSE`).** `Π_t = COMPOSE(q, C_t; L) = ({(i,x_i)}_{i∈A_t}, E_t)` (Eq. 4): activation set `A_t`, localized requests `x_i`, dependency edges `E_t` carrying results/messages to consumers. Candidates found by retrieval over interfaces *or* whole-library scan; primitives may self-assess relevance `(s_i,u_i) = M^assess(P_i,x,C_t)` (Eq. 3). Only activated primitives run, so cost follows `|A_t|`, not library size `N`. Need with no covering primitive is left to the harness itself.
2. **Evidence-based execution + improvement.** Round: primitives act `(r_i,m_i)=P_i(x_i;c_i^t)` (Eq. 5), `EXECUTE` integrates task state `S_t` and records evidence `o_t` (build/test/compiler/traces; where nothing runs, results are evidence), `VERIFY(q,Π_t,S_t,o_t) → (v_t, φ_t)`, `φ_t=(e_t,I_t,u_t)`: failures, implicated primitive IDs, revision guidance. Failed build/test ⇒ `v_t=fail`, no model override. Verification can also run per-step or *as* a primitive. On failure: `C_{t+1}=C_t∪{φ_t}`, `Π_{t+1}=COMPOSE(q,C_{t+1};L,Π_t,φ_t)` (Eq. 6) — revise only what `φ_t` implicates, keep the rest, bounded by `B` revision rounds. Same-round message delivery is required so a requirement found mid-round can still be met that round.
3. **Validation + publishing (between tasks).** `L_{k+1} = L_k ⊕ {P̃: VALIDATE(P̃)=pass}` (Eq. 7). Candidates mined from artifacts / harvested from verified runs / proposed from failures enter *only* via this separate path with domain evidence (tests, compiler, source, matched dev runs). Task success ≠ library admission.

**Three proved properties (companion studies):** (a) demand-bounded activation — need-driven activation stays bounded by task demand however large `N` grows; (b) task-conditioned composition beats best fixed harness under identified conditions; (c) coverage/retrieval ceiling — similarity retrieval caps what assessment can see, motivating whole-library or assessment-first selection.

**Eight families (each solves one kind of last-mile):** Tool (ToolRequestOrchestrator+ToolFace: schema–function `(s_i,f_i)` → resident grounds args → invoke → validate; 25,519 tools, 16,464 live), Code (RepositoryAssembler+CodeFace: `(C_i,I_i,D_i,V_i,X_i,M_i)`, ASSESS vs ADAPT split, carried tests, repository-level matching), Math (Method Contracts: `Pre_c(θ)∧Obl_c(θ) ⇒ G_c(θ)`, two-sided selection/execution representation, self-advertisement + commitment gate + ranking/runoff, Lean as authority), Knowledge (SourceLearn: `M_0=Construct(D)`, `M_S=SelfLearn`, `M_T=TaskLearn(G)`; grounded reconstruction + preservation gate; source stays authoritative), Agent (reusable Review / Voting-Selection / Planning-Execution patterns + Knowledge Pool organizer — *we take patterns + pool only, not latent transport*), Dev (RepositoryChangeCoordinator: repo files as components, dynamic activation, local modify-only-own-artifact, directed collaboration, execution, diagnosis `φ=(e,c,u)`), Navigation (NeedDrivenSearchCoordinator: static substrate partition `T=P(I)`, WorkerCards, revisable Need Graph `G_t=(N_t,Δ_t)`, two-stage retrieve-then-coordinate routing, recovery by reframing need, evidence synthesis), Harness (HarnessComposer: validated control ops with application scope + composition contract, offline deficiency→mechanism→test→matched-run admission, composer chooses intent + deterministic compiler wires/checks graph, e.g. State Guard; fall back to seed harness on compile failure).

**Headline evidence:** Dev 37.3%→55.5% Terminal-Bench 4.0 (same backbone); Harness 73.0%→80.5% SWE-bench Verified + 60.0%→72.2% Terminal-Bench 2.0 at 2.7–4.3% composition cost; Tool 55.8%→75.1% ToolBench, Code 0.318→0.513 delivery, Agent 58.8%→75.3% mean, Navigation 45.6%→58.3% GAIA-Text-103, Math 84.2%→95.0% Putnam hit@5, Knowledge +14.3 over Hybrid RAG. `heelo.dev` MCP: 9/46→39/35 tasks, ~2× less time, 1.55× lower cost per completed task. Analysis: gain is *inside* the primitive; the *task* decides which primitives run.

### 1.2 Freehand in one page

**Thesis — bitter lesson for harnesses.** Every harness preset is a decision made *before the model sees the task*. For weak models presets are a crutch; for frontier models they become a cage. Audit of 8 harnesses on three axes: **A1** strategy guidance (multi-K-word prompts, prescribed research→strategy→execute lifecycles, reminders), **A2** action/observation interfaces (10–34 built-in tools + MCP, fixed timeouts), **A3** memory (threshold auto-compaction at 80–90%). All three are fixed pre-task; the model decides with in-task evidence.

**Design — one line: give the model a shell, its own memory, and a meter; let it decide everything else.** (~200-word runtime description, no workflow rules.) *Shell with model-controlled time*: one general `bash` execution primitive, caller-chosen `timeout` per command (long synchronous waits replace polling loops). *Memory as a file*: conversation history lives in the environment as editable `transcript.json` in the provider's native message format — pruning, subtask-boundary resets, checkpointing, even inserting screenshots become ordinary shell actions. *Meter not rules*: per-turn footer reports context/token/cost/elapsed; host enforces hard ceilings (permissions, sandbox, total budgets) but never dictates strategy. One general mechanism replaces file tools, image viewers, compactors, memory interfaces.

**Headline evidence (5 domains × 3 frontier families, 11 settings):** +5.1pp mean over first-party harnesses at 49% lower cost and fastest mean runtime (17–62% longer for others in lockstep rerun); beats OpenCode/Pi/DeepSeek/mini-swe-agent everywhere. Ablations isolate causes: removing self-management keeps accuracy, +19%/+7% cost (memory saves cost on long horizons, ~zero overhead on short: 0.2% edit rate on AutomationBench → 78–92% on OSWorld); restoring Codex prompt+tools −3.8pp/−2.5pp at +68%/+53% cost (prescription is the score+cost driver); bash-only-but-fixed mini-swe-agent −3.5pp at +35% cost (control, not simplicity, matters). Lower-tier models reverse (first-party wins by 5–7pp) — crutch-to-cage interaction confirmed. Trajectories: bespoke scripts over tool-chaining, wait-instead-of-poll, sawtooth memory (48.7K peak vs 241.6K monotonic, −66% cost on exemplar).

### 1.3 What we combine, what we refuse

**Combine:** HEELO's *reusable competence architecture* (resource-owning primitives, task-specific graphs, directed messages, evidence VERIFY, selective revision, validated publishing) with Freehand's *decision authority principle* (minimal model-facing surface, general execution, model-controlled memory/time, meter visibility vs host enforcement, capability-adaptive scaffolding).

**Structural resolution of the tension:** available structure ≠ mandatory structure. The primitive library, graph representation, relevance assessment, verification profiles, multi-pattern coordination are *available services* the model may invoke through the shell; they are never mandatory stages. The Freehand observe–reason–act loop stays the only loop. This is exactly `primitive_design1.md` §19's recommendation: do not make HEELO the outer loop.

**Refuse:** anything requiring the inference backend to expose or merge hidden states: latent-operator composition, KV-cache export/import/concatenation, RoPE re-indexing, cross-attention aggregation, shared-parameter alignment assumptions. Rationale: Metamind's `mm-llm`/`mm-agentstream` gateway serves API-model providers (no cache access), and both design docs stage latent support as optional/backend-gated (`primitive_design2.md` §6.8: text patterns first, latent last, never a dependency of the runtime). We implement `AgentFrame` stage 1 only.

---

## 2. Metamind integration — primitive system as service provider

Metamind today (README + `crates/`): `POST /api/turns` → coordinator `mm-agent-runtime` runs `mm-agent-yoagent` loop (yoagent 0.27.9 stateless `agent_loop`, `Sequential` tools, no sub-agents/MCP/skills/auto-compaction — already Freehand-lean) against a `RuntimeEnvironment` (`mm-runtime-bashkit` in-process virtual shell or `mm-runtime-container` OCI isolation; identical frozen `v1:bash:1` tool). Every model call goes through `mm-agentstream::LlmGateway` (journaled `llm.request`/deltas, `prompt.rendered`, `internal.action/error`, `state.updated`, `run.*` lifecycle). `mm-agent` owns loop contracts (`AgentLoop`, `AgentRunServices`: `ArtifactStore`, `ContextService`, `PolicyGate`, `ToolExecutor`), `mm-prompt` owns prompt tree, `mm-serve` owns HTTP/SSE.

**Integration rule:** primitives never bypass the gateway, never become extra model tools, never fork the loop. They are *workspace-resident services* reachable through the one `bash` tool plus a tiny read-only registry CLI, with authoritative checks enforced outside the model:

```
yoagent loop (mm-agent-yoagent)  ←→  LlmGateway (mm-agentstream)   [only model path]
       ↕ bash tool only
RuntimeEnvironment (bashkit/container)  — task workspace: transcript.json (editable copy),
  task.json, state.json, artifacts/, evidence/, primitives/ (registry cache), scripts/
       ↕ localhost service calls (no model path)
Primitive service (new crates, §3) — registry, *Frames, VERIFY, composer/compiler,
  validator/publisher — reads workspace + artifact store, writes evidence/reports
       ↕ events
agentstream log (immutable audit) + mm-serve snapshot/SSE + coordinator budgets/policy
```

Concretely: (a) discovery is `primitives search/inspect` shell commands returning compact descriptors, *not* prompt-injected catalogs; (b) invocation is shell-invoked (`primitives invoke …` or running a primitive's script) with typed JSON boundary, so the transcript stays native and small; (c) VERIFY/diagnosis run as host services whose reports land in `evidence/` + `internal.action` events — the model can request them but cannot override `fail`; (d) graphs/messages are workspace files (`graph.json`, `mailbox/`) the model edits, scheduled by a service; (e) publishing writes to a versioned library outside the task workspace after independent `VALIDATE`.

---

## 3. New crate layout (additive, workspace members)

```
crates/mm-primitive-core/        # PrimitiveId/Ulid, family enum, descriptor, request/response,
                                 #   message kinds, evidence/verification/report types, budgets
crates/mm-primitive-registry/    # ToolFace/CodeFace-style catalogs, search (FTS+vector optional),
                                 #   versioning, dependency resolution, local cache
crates/mm-primitive-discovery/   # relevance assessment protocol (proposal, not activation)
crates/mm-primitive-messaging/   # typed bus over workspace mailbox/ + mpsc; Result/Requirement/
                                 #   Context/Warning/RevisionRequest; same-round delivery
crates/mm-primitive-verify/      # VERIFY engine, Evidence model, per-family profiles,
                                 #   failure attribution (direct vs suspected)
crates/mm-primitive-runtime/     # task-graph service (optional DAG), scheduler, revision manager,
                                 #   workspace layout, resource meter snapshot
crates/mm-primitive-validate/    # VALIDATE + publish pipeline, immutable versions, provenance
crates/mm-tool-frame/            # ToolFrame + ToolFace catalog + ToolRequestOrchestrator coordinator
crates/mm-code-frame/            # CodeFrame + CodeFace mining + ASSESS/ADAPT
crates/mm-math-frame/            # MathFrame Method Contracts + Lean orchestration (no proving in Rust)
crates/mm-knowledge-frame/       # KnowledgeFrame SourceLearn + grounding/preservation gates
crates/mm-agent-frame/          # AgentFrame TEXT-ONLY patterns + KnowledgePool (no latent/ KV)
crates/mm-dev-frame/             # DevFrame RepositoryChangeCoordinator: index/activate/modify/collaborate/diagnose
crates/mm-navigation-frame/      # NavigationFrame NeedDrivenSearchCoordinator: territories/NeedGraph/route/recover
crates/mm-harness-frame/         # HarnessFrame HarnessComposer: scope+contract ops + deterministic compiler
```

Shared: `mm-core` Ulid/ids, `mm-agent::services::{ArtifactStore,ContextService,PolicyGate}` traits, `mm-runtime-environment` execution/files, `mm-agentstream` event types, `mm-graph`/`mm-substrate` for persisted relations where useful (descriptors/dependencies/provenance — never tensors/payloads). All new crates `#![forbid(unsafe_code)]`, async-trait boundaries, `serde_json` only at the outer boundary (Math/Dev/Nav keep structured internals).

---

## 4. The 12 phases

> Each phase lists: **Goal · Paper grounding · Metamind touchpoints · Build · Acceptance**. A phase is done only when its acceptance checks pass; later phases may not weaken earlier Freehand minimalism (no new model tools, no mandatory stages, no threshold auto-compaction).

### Phase 1 — Freehand substrate: shell + editable memory copy + meter (no new tools)

**Goal:** Lock the minimal model-facing surface the whole plan preserves: one `bash` tool, ~200-word runtime description, model-chosen timeouts, editable working-memory copy, per-turn meter; host keeps all boundaries.

**Grounding:** Freehand §3 + `primitive_design1.md` §§3–4, 9–10, 14. A1→no prescribed workflow in prompt; A2→single `ExecRequest{command,timeout,working_dir}` replacing tool fragmentation, Tokio async processes/sessions/streaming, output-to-file not forced-into-context; A3→`transcript.json` editable copy vs immutable audit log, native message format, no default threshold compaction; meter `ResourceSnapshot{turn,context_tokens,input/output totals,cost,elapsed,remaining,active_processes}` as footer; layered `Model→Runtime API→authz→sandbox→env` with `CapabilityGrant`.

**Metamind touchpoints:** `mm-agent-yoagent` prompt hook (`MetaTurnHook`/`context_hook`) trims system prompt to runtime description + primitive-service pointer + security note; `mm-runtime-bashkit`/`mm-runtime-container` already expose frozen `v1:bash:1` — add per-call timeout passthrough within host max, session handles, streaming-to-file; workspace layout `task.json/transcript.json/state.json/artifacts/evidence/checkpoints/scripts/logs` under environment files; meter computed from gateway usage + env `ResourceUsage`, rendered as turn footer; `mm-agentstream` keeps immutable log (`prompt.rendered`, `llm.*`, `internal.action`, `state.updated`) while `transcript.json` is the model's editable copy — document the split explicitly.

**Build:** (1) rewrite system prompt to ≤250 words describing env, `bash`+timeout semantics, transcript/meter locations, discovery CLI, boundaries; delete workflow/tool/memory prescriptions; (2) `ExecRequest/ExecResult{exit_code,stdout,stderr,elapsed,timed_out}` normalization + async session table (spawn/poll/input/kill, persist large output to file, return ref); (3) workspace initializer + `transcript.json` editor protocol (read/prune/summarize/checkpoint/insert-artifact-ref) with audit-log separation; (4) `ResourceSnapshot` footer after every turn + `meter snapshot` CLI; host ceilings (`ResourceLimits`, `RunLimits`, network deny-by-default, secret grants) unchanged and outside model control.

**Acceptance:** prompt ≤250 words, single model tool, model timeout honored up to host max; short-task transcripts untouched (no auto-compaction), long-task sawtooth possible via shell; meter present every turn; all model calls still gateway-journaled; container + bashkit parity on a smoke task.

### Phase 2 — Primitive substrate: identity, descriptor, registry, discovery-as-CLI

**Goal:** A working primitive can be registered, discovered, inspected, loaded, invoked, versioned — without ever injecting the catalog into the prompt.

**Grounding:** HEELO §3.2–3.3 + `primitive_design1.md` §§5–6 + `primitive_design2.md` §1. `P_i=(a_i,M,d_i)`; descriptor ≠ resource; `PrimitiveRequest{task,objective,inputs}/PrimitiveOutput{result,messages,artifacts,evidence}`; `RelevanceAssessment{applicable,proposed_use,prerequisites,expected_outputs,uncertainty}` as proposal; `PrimitiveRegistry{get,search,load}` + family/capability/constraint filtering + version selection + lazy resource load.

**Metamind touchpoints:** new `mm-primitive-core/registry/discovery`; registry backed by `mm-graph`/`mm-substrate` relations + content-addressed artifact store (`ArtifactRef{id,version,hash,media_type}` via `mm-agent::services::ArtifactStore`); discovery exposed as `primitives search --family --query --limit` / `primitives inspect <id>` / `primitives load <id>` shell commands; search hits emit `internal.action{discovery}` events, never prompt mutations.

**Build:** (1) `PrimitiveId(Ulid)`, `PrimitiveVersion`, `PrimitiveFamily` (8 variants), `PrimitiveDescriptor{id,name,description,family,version,interface,dependencies,constraints,validation_profile}`, `ResourceHandle` enum (Tool/Code/Knowledge/Method/AgentPattern/RepoComponent/Territory/HarnessOp/Custom) with resource stored separately from descriptor; (2) `PrimitiveExecutor::invoke(request,context)` async trait + `ResidentModel::generate` + `ModelProfileId` (shared base allowed) vs `Deterministic` executor enum; (3) registry with exact/semantic search over descriptors only, dependency resolution, immutable versions; (4) assessment endpoint returning `RelevanceAssessment` — model may invoke/reject/investigate, never auto-activates.

**Acceptance:** register→search→inspect→invoke→version round-trip on a fixture primitive; descriptor search never loads full resource; prompt size unchanged as catalog grows (spot-check token counts); assessment reachable but non-binding.

### Phase 3 — `ToolFrame`: NL tool invocation with resident argument grounding (ToolRequestOrchestrator + ToolFace)

**Goal:** First complete resident-competence demonstration: caller states need in NL; the ToolFrame grounds typed args, executes, validates.

**Grounding:** HEELO Tool family + App. B.1/C.1/D.1 + `primitive_design2.md` §2. Resource `(s_i,f_i)` schema–function; `T={(s_i,f_i)}`; pipeline NL→load schema→resident resolves args→deterministic validation→invoke `f_i`→validate response→result+summary+evidence; resolver handles coercion/enum/units/ranges/formats/defaults/binding-from-upstream, never invents missing values (→`ClarificationNeeded` session); ToolRequestOrchestrator: decompose→semantic search over descriptors→value resolution→invoke→per-step VERIFY (4 criteria)→targeted revision `B=3`; ToolFace 25,519-schema discipline (names/types/required/ranges/formats/enums/defaults/units/returns/side-effects, reviewed not inferred).

**Metamind touchpoints:** `mm-tool-frame` + `ToolFace` catalog tables; `ToolImplementation::{Native,Http,Mcp,Process,Script}` executed via `RuntimeEnvironment` (bashkit/container) under `CapabilityGrant` (per-task secrets, network allowlist); `ResolvedArguments{values,provenance: UserRequest|PreviousResult{id,field}|ExplicitDefault|UserClarification}` persisted; `ToolStatus::{Success,ClarificationNeeded,NeedsAuthorization,SchemaResolutionFailure,ConstraintViolation,RuntimeFailure}` mapped to `internal.action/error` + evidence.

**Build:** (1) `ToolResource{schema,implementation,execution_policy}`, `ToolSchema/Parameter/ReturnSchema`, JSON-Schema validation (`jsonschema`), `reqwest`/process executors; (2) strict resolver prompt contract (schema + localized NL + predecessor context → structured args) + deterministic gate (types/ranges/enums/required/grounding); (3) session persistence for clarification/auth multi-step; (4) ToolRequestOrchestrator coordinator as workspace service (decompose→retrieve→resolve→invoke→validate→revise), ToolFrame never calls sibling tools or rewrites global plan.

**Acceptance:** grounds values from NL + upstream results; rejects missing/violating args with structured errors (no silent substitution); clarification sessions resume; output-schema validation; provenance auditable; ToolBench-style fixture: NL multi-step task passes with `|A_t|`-proportional cost.

### Phase 4 — VERIFY: independent, evidence-backed, authoritative

**Goal:** The part that stays strong even in the most minimal runtime: model proposes, evidence disposes. No model override of deterministic failure.

**Grounding:** HEELO §3.3 Eqs. 5–6 + `primitive_design1.md` §11. `(v_t,φ_t)=VERIFY(q,Π_t,S_t,o_t)`, `φ_t=(e_t,I_t,u_t)`; `EXECUTE` runs what the task can run; local (carried: args/schema, component tests) vs task-level (integrated acceptance) levels; deterministic fail authoritative; per-step, end-of-round, or as-a-primitive placements; `Inconclusive` allowed internally for missing evidence (not a third HEELO verdict).

**Metamind touchpoints:** `mm-primitive-verify` service + `Evidence{id,task_id,source: Compiler|TestRunner|Runtime|ExternalService|SchemaValidator|ModelAssessment|HumanApproval,observed_at,result: Pass|Fail|Warning|Inconclusive,artifacts,provenance}`; `VerificationReport{verdict: Pass|Fail|Inconclusive,failures,implicated,guidance,evidence}`; per-family profiles table (software→build/tests/lints; API→schema+resource state; math→Lean; research→coverage/consistency; knowledge→fidelity; nav→need-resolution; workflow→end-state); reports → `evidence/` + `internal.action{verification}` with `state.updated` only on commit.

**Build:** (1) evidence collector (stdout/stderr/exit, test XML, compiler diags, HTTP/resource-state checks, model-assessment notes) with provenance; (2) profile registry + `VerificationEngine::verify(task,state,evidence)`; (3) failure record `{criterion,artifact,error,producer,consumers,edges,certainty: direct|suspected}` feeding Phase-5 revision; (4) `verify` CLI (`verify run --profile …`, `verify explain`) the model may call anytime; host pins mandatory checks for high-risk ops (destructive/financial/external) regardless of model preference.

**Acceptance:** failing build/test/schema always yields `Fail` even if model claims success; missing evidence yields `Inconclusive` not `Pass`; `φ_t` names implicated IDs + guidance; profiles differ by domain fixture; verification path covered by unit + golden-report tests.

### Phase 5 — Optional task graph + directed messaging (model-controlled composition)

**Goal:** Make HEELO composition available without making it mandatory: simple tasks use shell/one primitive; complex tasks opt into an explicit dependency graph with directed requirement flow.

**Grounding:** HEELO Eq. 4 + §3.3 + `primitive_design1.md` §§7–8. `Π_t=(A_t,E_t)` task-local (not template); incremental compose (need→discover→inspect→select→localize→edge→execute→extend); acyclic dataflow + message-only non-blocking edges + explicit iteration/revision boundaries + bounded waits + SCC check + iteration limits; three channels: result propagation, directed requirements (owner-only mutation), no latent channel (explicitly omitted); same-round delivery so mid-round requirements can still be met.

**Metamind touchpoints:** `mm-primitive-runtime` (graph store `graph.json`) + `mm-primitive-messaging` (workspace `mailbox/` + in-process `mpsc`, persisted to agentstream); `TaskGraph{nodes: Activation{id,primitive_id,request,state},edges: Dependency{from,to,channels}}`; `PrimitiveMessage{from,to,task_id,kind: Result|Requirement|Context|Warning|RevisionRequest,payload: Text|Structured|Artifact|Evidence}`; scheduler runs independent nodes concurrently via `RuntimeEnvironment`, respects DAG + budgets.

**Build:** (1) graph CRUD CLI (`graph init/add-node/add-edge/set-request/run-node/status/abandon`) + validator (reachability, termination, no unbounded loops, dependency satisfaction); (2) message bus with verbatim delivery (no central rewrite), per-component locks, transactional staging; (3) incremental composer helper (retrieval→assessment→compatibility subset) the model *may* call; (4) `abandon` path: graph discarded, direct execution continues with artifacts intact.

**Acceptance:** model can solve fixture without any graph; can build/edit/run graph incrementally; diamond + fan-out dependencies route results correctly; requirement message revises recipient same-round; cycle rejected with diagnostic; unaffected artifacts survive graph edits.

### Phase 6 — `DevFrame`: repository components as active participants (RepositoryChangeCoordinator-lite)

**Goal:** Prove directed collaboration: each repo component owns its artifact, mutates only itself, and routes interface-change requirements along real dependencies.

**Grounding:** HEELO Dev family + Apps. B.6/C.6/D.6 + `primitive_design2.md` §7. Files default granularity (later modules); dynamic activation from issue+repo (localize→dependency-expand, never instantiate per-file); `DevRequest{objective,component,incoming_messages,diagnostics}` → `DevOutput{updated_artifact?,messages,local_validation}` (participation without mutation allowed); verbatim message delivery, interleaved modify/collaborate; post-merge execution (build/test/lint/repro); diagnosis `φ=(e,c,u)` by non-mutating model, no override of compile/test fail; next round preserves uncontradicted work, drops stale, activates newly implicated.

**Metamind touchpoints:** `mm-dev-frame`: indexer (`syn`+`cargo metadata`+`cargo check/test` diags, `rust-analyzer` optional) → dependency graph → candidate registry; transactional workspace snapshots (stage→detect-conflict→integrate→build/test→commit-version); held-out eval tests excluded from agent view where benchmarks require; per-component locks prevent concurrent same-file writes.

**Build:** (1) indexer (files→symbols→imports/refs→callers/consumers→test association); (2) activation planner returning `A⊆{1..N}` with per-component `{local objective,deps,targets,action: inspect|modify|validate,plan}` — inactive ⇒ zero model calls; (3) local-modify prompt contract (own artifact + objective + incoming + diags only, never whole repo/global plan); (4) collaboration templates (interface/dep/field/representation/behavior/test-change messages) + execution harness + diagnosis model.

**Acceptance:** multi-component fixture (e.g. `user_id: i64→ULID` rippling to API/auth/tests/migrations) routes requirements and converges; inactive files cost nothing; conflicting edits detected; diagnosis implicates correct components (direct vs suspected labeled); Terminal-Bench-style issue passes with preserved-work diff.

### Phase 7 — `CodeFrame`: reusable components that adapt themselves (RepositoryAssembler + CodeFace)

**Goal:** Reuse ≠ retrieval: the component owner adapts implementation/contract/deps/tests to the target; repo-level constraints stay at the coordinator.

**Grounding:** HEELO Code family + Apps. B.2/C.2/D.2 + `primitive_design2.md` §3. `P_i=(C_i,I_i,D_i,V_i,X_i,M_i)`; mining: parse→`G_R=(V,E_call∪E_data∪E_struct)`→weighted community detection→semantic refine (merge/split, internalize helpers, record externals, attach tests/docs)→isolated compile+test gate; ASSESS (no mutation, `UNSUITABLE` when capability mismatch) vs ADAPT (may change impl/signatures/reps/deps/config, never silently replace capability); strict adapt prompt (own pack + requirement + target slice `{module_path,exports,sibling sigs}` + diags/messages; output full replacement + updated contract/deps + outgoing requirements + carried-test disposition + test log); coordinator RepositoryAssembler flow (decompose→retrieve k/req→assess→compatible-subset→localize→adapt→route→assemble→build/test→diagnose/reactivate); `TestDisposition::{Retained,Rewritten,DroppedDonorSpecific}` with justification gate.

**Metamind touchpoints:** `mm-code-frame`: `CodeFace` library (content-addressed impls + contracts), mining jobs as container tasks (untrusted repos), `ComponentContract{exports,behavior,module_path}`, `DependencyClosure{internal,external}` completeness check before admission.

**Build:** (1) Rust mining pipeline (`syn`, `cargo metadata`) + community-detection + refinement + isolation validator; (2) `assess`/`adapt` endpoints with strict I/O schemas; (3) test runner (component-then-repo + target-specific) + disposition ledger; (4) matching selector (mutual-compatibility subset, small-k retrieval + assessment rerank).

**Acceptance:** mined component compiles alone with complete closure; `UNSUITABLE` correctly refuses capability-mismatch; adaptation preserves capability, updates contract/deps, carries or justifies every test; repo reconstruction fixture improves over retrieve-and-paste baseline with carried-test evidence.

### Phase 8 — `KnowledgeFrame`: persistent source-grounded models (SourceLearn-lite)

**Goal:** Long-lived, auditable understanding of authoritative sources: reusable structure learned once, cited always, source stays boss.

**Grounding:** HEELO Knowledge family + Apps. B.4/C.4/D.4 + `primitive_design2.md` §5. `SourceModel{entities,relations,regions}` of `SemanticUnit{statement,properties,mechanisms,conditions,exceptions,relations,citations}`; lifecycle `M_0=Construct(D)` (partition→entities→relations→provisional+cites) → `M_S=SelfLearn` (gaps/exceptions/deps) → `M_T=TaskLearn(D,M_S;G)` (failures point back to source regions, never memorize answers); grounded reconstruction pipeline (signal→inspect region→compare→reconstruct→cite+entailment→preservation→commit/reject; negative claims need stating passages); `GroundingDecision{supported,citations,reason}`; activation = model fragments + direct source evidence under token budget (`ActivatedKnowledge{model_fragments,source_evidence,unresolved_questions}`).

**Metamind touchpoints:** `mm-knowledge-frame` over `mm-graph`/`mm-substrate` (entities=RDF resources, units=versioned claims, citations=provenance edges, revisions=immutable versions) + object-store sources; fits `mm-context` budgets; every answer fragment traceable to `evidence/`.

**Build:** (1) region partitioners (docs: sections; code: modules+deps) + entity/relation extractors; (2) three-stage learning jobs with cite-every-unit invariant; (3) grounding gate (entailment check incl. LLM-judge with excerpt spans) + preservation gate (prior supported meanings entailed or broadened, else withhold); (4) budget-aware activator (whole-model if fits else relevant-region slices preserving structure).

**Acceptance:** every unit cited; unsupported edit rejected by grounding gate; regression edit rejected by preservation gate; task-answer injection without source support rejected; activation returns both learned structure + direct evidence within budget; source-fidelity eval beats cache-answers baseline.

### Phase 9 — `NavigationFrame`: need-conditioned search (NeedDrivenSearchCoordinator-lite)

**Goal:** Search cost follows unresolved needs, not corpus size: activate workers only where the Need Graph says evidence is missing.

**Grounding:** HEELO Navigation family + Apps. B.7/C.7/D.7 + `primitive_design2.md` §8. Static substrate `T=P(I)={τ_1..τ_M}` + `WorkerCard{territory,description,content_types,topics,entities}` fixed per query; workers share one search interface, differ by territory, return `WorkerReport{evidence,progress,uncertainty,suggested_needs}`; Need Graph `G_t=(N_t,Δ_t)`, `InformationNeed{description,status: Unresolved|Partial|Resolved,evidence,attempts,progress,dependencies}`; revise (resolve/refine/add/dep/merge/prune) + evidence selection; routing `n_t=Select(G_t)`, `i_t=Route(n_t,G_t,C)` (stage-1 non-LLM sparse+exact+dense+RRF bounded candidates → stage-2 LLM territory pick with deps), `r_t=Exec(w_{i_t},n_t,τ_{i_t})`; recovery `{Reframe,Reroute,Fallback}` mutates the *need*, never worker/map; synthesis checks support/deps/conflicts/residual/confidence; budgets (per-need attempts, total worker calls, per-worker actions, territory depth, need-expansion cap).

**Metamind touchpoints:** `mm-navigation-frame`: territory indexes (doc collections, repo subtrees, DB regions, spec sets) as registry entries; routing loop as workspace service with `Need Graph` file + worker-call ledger → `internal.action{navigation}` events.

**Build:** (1) deterministic partitioner + WorkerCard generator + territory indexes; (2) `NavigationWorker::search(need,territory)` impls (bounded, territory-scoped); (3) Need-Graph store + revision rules + two-stage router; (4) recovery policies + synthesis checker with support matrix.

**Acceptance:** distractor-growth fixture (16× space, ~constant evidence) shows ~flat worker activations; two-stage routing finds correct territory within candidate bound; recovery reframes/reroutes stalled needs; synthesis refuses with unresolved needs listed; GAIA-style fixture resolves with cited evidence under budget.

### Phase 10 — `MathFrame`: self-advertised proof methods + Lean authority

**Goal:** Methods compete to explain how they'd prove *this* goal; Lean alone decides what counts as proved.

**Grounding:** HEELO Math family + Apps. B.3/C.3/D.3 + `primitive_design2.md` §4. Method Contract `Pre_c(θ)∧Obl_c(θ) ⇒^{Action_c} G_c(θ)`; two-sided: selection side (name/explanation, typical target, applies/excludes, verified-material manifest, id — no Lean) vs execution side (scaffold, compiled example, Mathlib decls, preconditions, obligations, target, verification record); `MethodProposal{target_instance,action,required_facts,supporting,offers,role: Main|Support,score}` with concrete commitments; commitment gate (offers + grounded target + concrete op + cited material, else demote; lexicographic role→score→stable-id); optional neighbor runoff; Lean loop (instantiate→preconditions→generate→compile→repair from diags, configurable budget ~10) — Rust orchestrates, never reimplements kernel.

**Metamind touchpoints:** `mm-math-frame`: contract registry + Lean sandbox (containerized `lake env lean`, artifact cache, diag→location mapping); proposals/attempts → `evidence/` + reports.

**Build:** (1) `MethodContract` schema + two-sided serializers + verification-record attachment; (2) self-advertisement fan-out (all contracts propose, no top-k pre-cut) + gate + ranker + runoff; (3) Lean service (filegen→compile→capture→map errors→persist success→repair loop); (4) contract validator (scaffold compiles, example valid, preconditions explicit, obligations non-omitted).

**Acceptance:** unsupported main nomination demoted; ranking deterministic on ties; generated proof compiles in sandbox; contract without compiling scaffold rejected; Putnam-style holdout: annotated reference method in top-5 at target rate on fixture set.

### Phase 11 — `HarnessFrame`: validated control ops + deterministic task-specific harness compiler (HarnessComposer-lite)

**Goal:** Task harnesses composed from *implemented, tested, proven-useful* control parts — never generated control code per task.

**Grounding:** HEELO Harness family + Apps. B.8/C.8/D.8/E + `primitive_design2.md` §9. `HarnessResource{operation,scope: ApplicationScope{positive,exclusion,expected_effects},contract: CompositionContract{inputs,outputs,env_setup,deps},implementation,tests,validation}`; offline library growth (baseline runs→failures→deficiency groups→mechanism→impl→mechanism tests→matched A/B→admit w/ scope+contract); composer (task req + exec spec + budget + seed workflow + available interfaces → intent; model chooses, compiler checks) → deterministic compiler (resolve→contract-validate→wire→control-flow check (reachability/termination/no-unbounded-loops/deps/branch-continuation)→typed Rust plan→structural validate; bounded intent-revision, else seed harness); exemplar ops (State Guard, Check Replay, First-Failure Localizer, Contract-Case Explorer, Discriminating-Oracle Runner, Domain-Trace Template, Environment-Capability Runner); runtime isolation (controls enforced by runtime, not prompt-obeyed).

**Metamind touchpoints:** `mm-harness-frame`: operation registry + `HarnessGraph{nodes{nodes: HarnessNode{id,primitive_id,operation,config}},edges{condition: Always|OnSuccess|OnFailure|Predicate},entry,termination}` compiled to coordinator policy (shared execution state: history + intermediates); State Guard snapshots/restores protected paths around actor actions (host-enforced, actor cannot disable via script).

**Build:** (1) scope+contract schema + op SDK (deterministic or validated-impl); (2) deficiency-mining job from agentstream failure clusters; (3) composer + compiler passes + structural validator + seed fallback; (4) initial ops: State Guard + First-Failure Localizer + Check Replay (each with behavioral tests + matched-run evidence).

**Acceptance:** each op admitted only with passing tests + scope + complete contract + positive matched-run delta; invalid intent fails compilation with diagnostics and falls back to seed (never runs invalid controls); State Guard restores protected files and reports paths; compiled plan passes reachability/termination/loop checks.

### Phase 12 — `AgentFrame` text-only + publishing/evolution + adaptive autonomy + joint evaluation

**Goal:** Close the loop with reusable multi-agent *patterns* (no hidden-state tricks), a trustworthy publish path, capability-aware scaffolding, and the ablation discipline that proves each piece earns its keep.

**Grounding:** HEELO Agent family minus latent (§5.2/B.5/C.5/D.5, `primitive_design2.md` §6 shorn of §6.5–6.6) + HEELO §§3.3/5.4/analysis + Freehand §§5–6 + `primitive_design1.md` §§12–13, 15, 17–18 + `primitive_design2.md` §§10–12, 14.

**12a. `AgentFrame` text-only.** Patterns as reusable operators over explicit messages only: `Review{solver,critic,max_iters,termination}` (critic evaluates, solver revises), `VotingSelection{solvers,selector,candidate_limit,selection_contract}` (selector reads *candidate texts+evidence*, never caches), `PlanningExecution{planner,executor,feedback}` (plan→execute→refine). Organizer per-query selects composition (never one fixed team); `KnowledgePool{task_signature,selected_patterns,composition_graph,outcome}` stores compact which-structure-worked records (not transcripts) as structural guidance. **Hard ban restated:** no `export_cache/import_cache`, no `KvCacheHandle`, no concatenation, no RoPE/position surgery, no cross-attention, no same-weights requirement — backend capability for latent state is *not defined*; proposals to add it are rejected at review.

**12b. Selective revision (cross-family).** `RevisionManager{task,acceptance,graph/trajectory,report,artifacts/evidence,preserved}` surfaces `φ_t` to the model; model chooses edits within remaining `B`; artifact versioning + graph state preserved (`PRESERVED` vs `REVISED` vs `RE-RUN` discipline, §12.3 example); verification ≠ publishing (§12.4).

**12c. Validation + publishing + evolution.** Pipeline `task artifact → candidate → VALIDATE → versioned library`: domain checks (compile, carried tests, schema, closure completeness, dev-task A/B, provenance/license, prev-version behavior diff) → `ValidationReport{candidate,verdict,checks,provenance}` → immutable version + compat note → historical reproducibility. Candidate sources: successful scripts/workflows, adapted components, validated integrations, knowledge artifacts, repeated patterns. Model may propose; registry never accepts on recommendation alone.

**12d. Adaptive autonomy.** `AutonomyProfile{model_id,reasoning_tier,guidance: Minimal|Moderate|Structured}` — stronger models get leaner discovery text, fewer suggestions, terse feedback; weaker models get guided discovery, explicit dependency hints, structured feedback. Decided by measured evidence per model×task-class (primitive pick rate, graph quality, missed deps, verification catch rate, cost/time per success), never by size threshold alone. Learn from `agentstream` + meter ledgers.

**12e. Evaluation (prove it, don't assume it).** Controlled ablation matrix from `primitive_design1.md` §18 (each row is a run config): exec-only (Freehand baseline) → +library → +mandatory-graph (expect cost: tests prescription penalty) → +model-controlled-graph → +messaging → +evidence-revision → +editable-memory → +adaptive-scaffolding. Metrics: completion/acceptance rates, cost+time per success, tokens/task, activations (+unnecessary), verification FP/FN, revision success + preserved-work ratio, reuse across tasks, memory overhead. Include the two key contrasts: mandatory vs model-chosen composition; full-library retrieval vs assessment-first selection (coverage ceiling). Mirror paper stats: multi-round means ± SD, task-paired permutation + cluster bootstrap, cost at unified list prices, normalized net time with lockstep rerun. Ship `heelo.dev`-analog: expose read-only primitive actions over the existing MCP-less surface (documented CLI + `mm-serve` evidence endpoints) on 40+ real-world tasks with pre-fixed pass criteria; report per-completed-task time/cost deltas.

**Metamind touchpoints:** `mm-agent-frame` (patterns + organizer + pool), `mm-primitive-validate` publish UI (review queue in console), `AutonomyProfile` in server config, eval harness under `tests/` (workspace-gated, container-gated where needed), `export_agentstream_bindings` extended for new `internal.action` payloads.

**Acceptance:** text-only Review/Voting/Planning fixtures pass with message transcripts as sole coordination evidence; KnowledgePool improves structure selection on repeated task signatures; publish path rejects unvalidated candidates and versions accepted ones immutably; autonomy profiles change scaffolding without changing loop/tools; ablation report shows each addition's marginal score/cost/time with significance notes; no latent/KV code paths exist (`grep -ri "kvcache\|kv_cache\|export_cache\|rope" crates/mm-agent-frame` empty — enforced in CI).

---

## 5. Cross-cutting requirements (all phases)

* **Security/resources outside the model:** deny-by-default network/host, per-task `CapabilityGrant{filesystem,network,secrets,operations}`, sandbox (bashkit virtual / container OCI), CPU/mem/time/cost ceilings, explicit approval for destructive/financial/irreversible ops (policy-enforced, never prompt-enforced). Primitives receive least privilege.
* **Auditability:** immutable `agentstream` log vs editable `transcript.json` (§1.3 split); every primitive invoke/verify/revise/publish emits `internal.action/error` with IDs, versions, hashes; `state.updated` only on commit; SSE/snapshot parity preserved.
* **Determinism where it counts:** arg validation, contract checks, compiler, test runners, scope/contract wiring, grounding/preservation gates, commitment gate — all deterministic; models propose, code disposes.
* **No prompt bloat:** descriptors stay out of the system prompt; discovery is on-demand CLI with bounded returns; full resources load lazily. Track static prefix tokens per release (Freehand Table-1 discipline: report `~0.35K` equivalent).
* **Cost/model allocation:** shared base models allowed across primitives; record per-primitive activation + execution costs in meter; allow distinct profiles for activation vs execution vs diagnosis (HEELO §5.4 analysis).

## 6. Risks and mitigations

| Risk | Mitigation |
|---|---|
| HEELO graph becomes mandatory process | Phase-5 `abandon` path + ablation row proving mandatory-graph penalty; review gate on any "required graph" proposal |
| Latent/KV creep (perf temptation) | Hard exclusion + CI grep + architecture review: text+artifact messages are the only bus; document why gateway providers can't support cache sharing |
| Registry bloat → prompt bloat | On-demand CLI only; descriptor/contract separation; retrieval+assessment with bounded returns; token accounting in CI |
| Verification bypass ("model says done") | Host-mandatory checks; `Fail` authoritative; `Inconclusive` ≠ `Pass`; held-out tests hidden |
| Publishing untrusted reuse | Separate `VALIDATE` path with domain evidence + version immutability; task success never auto-publishes |
| Weak-model regression (crutch-to-cage) | `AutonomyProfile` + per-model×task-class measurement; keep `Moderate/Structured` scaffolding available, default `Minimal` only where measured better |

## 7. Suggested build order within the 12 (dependencies)

`1 (substrate) → 2 (registry) → 3 (ToolFrame) → 4 (VERIFY) → 5 (graph+bus) → 6 (DevFrame) → 7 (CodeFrame) → 8 (KnowledgeFrame) → 9 (NavigationFrame) → 10 (MathFrame+Lean sandbox) → 11 (HarnessFrame compiler) → 12 (Agent-text + publish + autonomy + eval)`. First demonstrable end-to-end: Phases 1–5 on Tool tasks (NL→ground→execute→verify→revise). First collaboration demo: Phase 6. Full eight-family coverage: Phase 12 exit.
