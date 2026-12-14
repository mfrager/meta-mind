> **Archived history (Freehand Phase 3):** retained read-only. Every turn runs the loop with the `bash`-only spec; no new `primitive.*` turn-path work.

# Metamind AI Primitive System — Detailed Implementation Plan (Phase 0 + 12 Phases)

**Version:** 5.1 (process-hardened)
**Supersedes:** v5.0. All v5.0 content is retained; this version reworks the *process* itself: it adds a feasibility spike, reorders risk, makes budgets enforceable, and tightens every phase's exit criteria from "green tests" to "measured outcomes".
**Status:** Design proposal, implementation-ready. **Scope:** the AI primitive system as a *service provider* to the Metamind runtime and its yoagent loop — not a replacement loop, not a second agent.
**Naming:** family implementations are `*Frame`: `ToolFrame`, `CodeFrame`, `MathFrame`, `KnowledgeFrame`, `AgentFrame`, `DevFrame`, `NavigationFrame`, `HarnessFrame`. Catalogs are `ToolFace`, `CodeFace`. Coordinators are descriptive: `ToolRequestOrchestrator` (HEART), `RepositoryAssembler` (LEGO), `RepositoryChangeCoordinator` (HERMES), `NeedDrivenSearchCoordinator` (ANTMAN), `HarnessComposer` (STITCH), `SourceLearn`.
**Hard exclusions:** no latent communication between LLMs; no KV-cache exchange, export/import, concatenation, RoPE re-indexing, or shared-parameter inference backends. `AgentFrame` is text-and-artifact only.
**RDF/OWL layer:** every critical structure in §2.3 (descriptor, version, interface, resource, dependency, constraint, task graph, activation, message, evidence, verification report, usage, publication, validation lineage) has an OWL class, an ABox mapping, a named graph, a shape check, and a load/store path through `cubecast`. §13 is normative: it fixes the TBox, the IRI grammar, the graph layout, the query catalog, the Rust interface, and the ontology test plan. §13.18 assigns the RDF increment of each of the twelve phases; an increment is part of that phase's exit gate.
**Runtime plane:** §14 is normative for execution. It incorporates the runtime-extension design (`design/primitive/primitive_runtime1.md`): `RuntimeBackend`/`RuntimeManager`, per-session `ExecutionSession`, the PyO3 CPython backend with explicit interpreter-state semantics, the shared `RuntimeFilesystem` and staged-workspace model, the `python`/`node`/`runtime` shell commands, the unified meter, cancellation across loop → shell → interpreter, and the two-level backend/instance lifecycle. It keeps the Freehand constraint that these are *inside* the one `bash` tool, never additional model tools, and assigns a runtime increment to every phase (§14.17).

Primary sources: `design/primitive/HEELO.html` (Jin et al., arXiv 2611.07461), `design/primitive/Freehand.html` (Zeng et al., arXiv 2612.02442), `design/primitive/primitive_design1.md`, `design/primitive/primitive_design2.md`.

---

## 0. Executive summary (new in v5.0)

This plan specifies a reusable **AI primitive system** that ships as a *service provider* to the Metamind runtime and its single yoagent loop. It is not a second agent, not a replacement loop, and not a mandatory pipeline. Every HEELO mechanism (COMPOSE, EXECUTE, VERIFY, VALIDATE) is an available service invoked by the model or by host policy; the Freehand constraints (one `bash` tool, editable memory, host-enforced boundaries) are hard invariants verified in CI.

**What you are building, in one paragraph.** A catalog of reusable, versioned, validated primitives (8 families) plus a runtime plane that lets the model run code in several languages through the one `bash` tool. Primitives carry their own competence (resident model or deterministic executor), communicate by directed messages, and are admitted to the library only through independent validation. Evidence decides verdicts; revision is selective; the model chooses whether to compose a graph at all.

**The three numbers that gate everything.**
- `B=3` default revision rounds (Tool/Dev), `5` per module (Code), `10` Lean compilations, `ρ=3` routings per need.
- `24,000` activation token budget (Knowledge).
- `1` model-facing tool. Any increase is a plan violation.

**Non-negotiables (CI-enforced).** One tool (`check-single-tool.sh`); no latent/KV transport (`check-no-latent.sh`); static prefix budget (`check-static-prefix.sh`); descriptor/resource isolation (`check-descriptor-isolation.sh`); ontology sync and shapes (`check-ontology-sync.sh`, `check-ontology-shapes.sh`); O1–O17 each have a machine-checked test.

**Build order.** P0 (spike) → P1 → P2 → P3 → P4 → P5 → P6 → P7 → P8 → P9 → P10 → P11 → P12. Milestones: M0 (end P0, spike green), M1 (end P4), M2 (end P6), M3 (end P8), M4 (end P11), M5 (end P12). P0 is a hard gate: no phase starts until the spike report is committed. A mechanism with a failed V-result is fixed or feature-flagged off — never silently kept.

**How to use this document.** §1 is the contract (fidelity ledger). §2 is architecture. §3 is the test infrastructure you build once. §4 is the 12 phases (the work). §9 is the conformance matrix (paper element → phase → test). §10 is concrete schemas. §11 is rollout/flags. §12 is the V-experiment suite. §13 is the RDF/OWL layer (normative). §14 is the runtime plane (normative). Read §0, §1.2, §1.5, and §2.1 before touching code; the rest is reference.

### 0.1 Document conventions (new in v5.0)

- **MUST/SHOULD/MAY** are used in the RFC 2119 sense.
- A *phase exit gate* is a set of executable assertions; "green" means CI passes them, not that a human reviewed them.
- `PrimId`, `TaskId`, etc. are `Ulid` newtypes; never reuse a raw string where a typed id exists.
- Cross-references use `§x.y` (section) and `Pn` (phase). `Vn` = validation experiment, `NCn` = negative control, `On` = obligation.
- All paths are relative to the project root unless stated.
- Code sketches are illustrative of the contract, not compilable as-is; the pinned crate versions in `Cargo.toml` are authoritative.

### 0.2 What changed since v4.0 (new in v5.0)

1. Restructured §4 phase headers to lead with **Inputs / Outputs / Dependencies / Exit artifacts** so a phase can be picked up cold.
2. Added §0 executive summary, §0.1 conventions, §0.2 change log, and §17 implementation scaffold (crate tree, first-PR checklist, coding standards).
3. Consolidated the 17 negative controls (NC1–NC17) into a single machine-readable table in §12.17 with owning phase and test file.
4. Added a "decision record" (§18) capturing the non-obvious choices (IRI grammar, single task graph, staged workspace, in-process vs worker default) with rationale and revisit triggers.
5. Tightened cross-references: every V-experiment and negative control now points at its owning phase and test file; obligations O1–O17 retain their primary-test mapping in §8 and gain CI-gate references where a gate exists.
6. Added per-phase **Estimated effort** and **Risk** lines (rough, for planning only).
7. No semantic change to the RDF TBox, the runtime traits, or the obligation set; v4.0 and v5.0 are interoperable at the design level.

### 0.4 Implementation note (LLM-first 3-phase plan, Phase 3)

Unversioned note, not a plan change: Phase 3 of
`design/primitive/primitive_llm_first_3phase_plan.md` is implemented in
`crates/mm-serve` (`primitive_validate.rs`, `routes/primitive.rs`) with
`POST /api/primitive/candidates` (LLM propose → deterministic checks + LLM
judge → publish only on pass), provisional/validated library states,
`[primitive].autonomy` prompt scaffolding, model-chosen per-node timeouts
(host-clamped), and the Freehand resource-meter footer. Small-N eval:
`evaluation/reports/phase3_eval.md`. No TBox, trait, or obligation change.

---

### 0.3 What changed since v5.0 (v5.1, process-hardened)

1. **Added Phase 0 — Feasibility spike** (§4) that de-risks cubecast, PyO3, and bashkit-builtin integration before any phase commits; the spike is the only place a "no" answer may change the plan.
2. **Composition is now explainable and reversible (P5):** every activation carries a `rationale` (≤280 chars, required at checkpoint) and `graph compose --dry-run` validates without scheduling.
3. **Knowledge representation policy is versioned (P8):** policy changes produce a new version with provenance; staleness blocks activation rather than silently falling back.
4. **Math self-advertisement gains a deterministic domain pre-filter (P10)** that is measured (not asserted) for recall 1.0, keeping the batched call within context as the library grows.
5. **Harness admission gains an online path with a human review queue (P11)** alongside the offline pipeline; admission bar is identical, approver differs.
6. **§11.7 rollback/disaster-recovery runbook** and **§11.8 observability schema** added; every event now carries a common envelope.
7. **§13 core-vs-full load profile** lets early phases (P1–P4) load only `prim-core` + `prim-tool`, keeping family vocabularies out of deployments that do not use them.
8. **Mutation testing layer (§3, layer 9)** added to catch gates that pass their mutants.
9. Exit criteria tightened from "green tests" to "measured outcomes" where a V-experiment owns the mechanism.

---

## 1. Fidelity ledger — what the paper requires the build to contain

This section is the contract the rest of the plan is checked against. If a phase does not build an item here, it is out of scope; if an item here has no phase, the plan is incomplete.

### 1.0 What the two papers establish

**HEELO — the last mile.** Frontier models inside their own harnesses still fail ordinary end-to-end tasks (Terminal-Bench 4.0: GPT-5.6 Sol + Codex 37.3%, Claude Opus 5 + Claude Code 51.8%). The failure is not reach but *application*: a call must ground its arguments (often in an earlier result) and obey environment rules; retrieved code must fit its target and its dependents; a proof method applies only where its conditions hold; an answer must stay faithful to its source. The paper names three aspects — application in context, composition (what one step returns or requires must reach the steps that consume it), and evidence-driven revision (a failure must be traced to the work it implicates) — and observes that existing systems keep the resource but leave the competence with the caller, so every harness rebuilds it and nothing learned survives the task.

**The construct.** An agent-native primitive equips a reusable resource with a resident LLM and an interface: `P_i=(a_i,M,d_i)`, invoked as `(r_i,m_i)=M([a_i;c_i;x_i])`. The resident is what makes it agent-native: it gives the resource a natural-language interface, applies it in context, and emits messages to other primitives. One base model can serve a whole library conditioned on different resources; where an exact procedure exists, code replaces the resident. Resources become active participants rather than passive artifacts.

**The three mechanisms.** `COMPOSE` selects candidates through their interfaces or their own relevance assessments and builds a task-specific graph `Π_t=({(i,x_i)},E_t)`; only activated primitives run, so cost tracks `|A_t|`, not library size. Execution runs the graph in rounds, integrates task state, `EXECUTE`s what the task can run, and `VERIFY`s against that evidence into `(v_t,φ_t)` with `φ_t=(e_t,I_t,u_t)`; revision re-plans only what `φ_t` implicates, within `B` rounds. Between tasks, `VALIDATE` admits new or improved primitives through a path separate from task success.

**The theory.** Activation is bounded by demand (`|A_q| ≤ K(q) ≤ ρD(q) ≤ min{|L_q|,ρD(q)}`); per-task composition beats the best fixed harness exactly when its utility-weighted selection loss is below `Γ_fixed=Σ min(μ_i ḡ_i,(1−μ_i)κ̄_i)`; and any reranker of a similarity-retrieved pool is capped by that pool's recall, which is why whole-library self-assessment escapes the ceiling.

**The eight families and their evidence.** Tool (25,519 ToolFace schemas; 55.8%→75.1% ToolBench), Code (1,424 components, 0.318→0.513 delivery, with carried tests and the five primitive fields carrying most of the margin), Math (82 Lean-checked contracts; 84.2%→95.0% Putnam hit@5, 5.8%→12.5% downstream proving), Knowledge (source models; +14.3 over Hybrid RAG, gains on both touched and untouched regions), Agent (reusable Review/Voting/Planning patterns; 58.8%→75.3% mean, with structure selection rather than organizer model driving the gain), Dev (files as components; 37.3%→55.5% Terminal-Bench 4.0; messages and diagnosis each worth several points), Navigation (territories + Need Graph; 45.6%→58.3% GAIA-Text-103; 16× space grows participation only 1.23×), Harness (validated control ops + compiler; 73.0%→80.5% SWE-bench Verified, 60.0%→72.2% Terminal-Bench 2.0 at 2.7–4.3% composition cost). The heelo.dev platform, exposing real-world actions through MCP, moves two frontier agents from 9/46 completed tasks to 39 and 35, at roughly half the time and 1.55× lower cost per completed task.

**The analysis lessons.** The gain lives inside the primitive (budget-matched self-refinement over raw schemas reaches 34.2% against 75.1%; read-only access to the same components reaches 0.3544 against 0.5134); what the primitive carries matters (withholding carried tests drops delivery to 0.4796); channels must keep their meaning (removing Dev messages costs 5.7 points on Terminal-Bench 4.0); excess activation costs accuracy, not just calls; and a strong model pays off most in diagnosis, while a smaller model can do the work inside primitives at much lower cost.

**Freehand — presets become cages.** Every harness preset is a decision made before the model sees the task. Audited across eight harnesses: multi-thousand-token behavioural prompts (A1), 10–34 built-in tools with fixed timeouts (A2), and threshold auto-compaction (A3). For weaker models these are a crutch; for frontier models they override better in-task decisions. The alternative is one line — a shell, the model's own memory, and a meter — with the host keeping only boundaries: permissions, sandbox, total budgets. Evidence: +5.1 points on average across 11 settings at 49% lower cost and fastest mean runtime; restoring a first-party prompt and tool suite inside the same loop *lowers* score and raises cost by 53–68%; a bash-only harness that still fixes workflow and timeouts trails at higher cost; and the ordering reverses on lower-tier models.

**What that means for this plan.** HEELO supplies the reusable competence architecture; Freehand supplies the decision-authority constraint. The design therefore builds every HEELO mechanism as an *available service* with a non-primitive path beside it, keeps exactly one model-facing tool and one loop, and treats the mandatory-composition arm as a measured negative control rather than a default.

### 1.1 The formal objects

| Paper object | Meaning | Where it is built |
|---|---|---|
| `P_i = (a_i, M, d_i)` (Def. 3.1) | resource, resident LLM/deterministic executor, interface | `mm-primitive-core` descriptor; per-family resource types |
| `(r_i,m_i) = M([a_i; c_i; x_i])` (Eq. 2) | result **plus** directed messages | `PrimitiveOutput{result,messages,…}`; messaging bus |
| `P_i(x_i;c_i^t)` (Eq. 5) | invocation inside a round, with routed context | frame invoke path + `PrimitiveContext` |
| `Π_t = COMPOSE(q,C_t;L) = ({(i,x_i)}_{i∈A_t}, E_t)` (Eq. 4) | activation set, localized requests, edges | Phase 5 graph service + per-family composers |
| `(s_i,u_i) = M_assess(P_i,x,C_t)` (Eq. 3) | self-assessed relevance + proposed use | Phase 2 discovery protocol; per-family assessors |
| `o_t = EXECUTE(S_t)` | run what the task can run, record evidence | Phase 1 exec + Phase 4 evidence collector |
| `(v_t,φ_t)=VERIFY(q,Π_t,S_t,o_t)`, `φ_t=(e_t,I_t,u_t)` | verdict, failures, implicated primitives, guidance | Phase 4 verifier + per-family profiles |
| `C_{t+1}=C_t∪{φ_t}`, `Π_{t+1}=COMPOSE(q,C_{t+1};L,Π_t,φ_t)` (Eq. 6) | selective revision on evidence | Phase 5 scheduler + Phase 12b revision manager |
| `L_{k+1}=L_k⊕{P̃: VALIDATE(P̃)=pass}` (Eq. 7) | validated library growth | Phase 12c publish pipeline |
| `\|A_q\| ≤ K(q) ≤ ρD(q) ≤ min{\|L_q\|, ρD(q)}` (Prop. 3.1) | demand-bounded activation | Phase 9 counters; Phase 12e checks |
| `Γ_fixed = Σ min(μ_i ḡ_i, (1−μ_i)κ̄_i)` (Prop. 3.2) | when per-task composition beats fixed | Phase 11 fixed arms; Phase 12e estimator |
| `hit@k ≤ 1[S_m(q)∩U_q ≠ ∅]` (Prop. 3.3) | retrieval ceiling | Phase 2 retrieval accounting; Phase 10/12e |

### 1.2 Behaviours the system must exhibit (numbered obligations, each mapped to a test)

- **O1 — competence travels with the resource.** Calling a primitive must not require the caller to hold the resource's schema, contract, source model, or proof scaffold in its own context. Test: caller context token count is invariant to resource size (ArtifactRef only).
- **O2 — natural-language request, typed boundary.** Each family accepts a localized NL request `x_i` and returns a typed result; argument/schema/contract checks are deterministic.
- **O3 — grounded values only.** No invented values; unresolvable inputs return `ClarificationNeeded` (or family equivalent) with a resumable session.
- **O4 — carried validation.** A primitive validates its own step before returning (schema, carried tests, contract compile, citation support, need resolution, contract wiring) and reports structured failure.
- **O5 — directed messages.** A primitive can emit requirements/context to named primitives; the recipient owns its own artifact and applies them; messages are delivered verbatim, possibly within the same round.
- **O6 — activation is a choice.** Only the activation set runs; cost scales with `|A_t|`; a primitive that is not activated consumes no model calls.
- **O7 — assessment is a proposal.** Applicability is judged by the primitive (or a shared assessor), returned as data, never auto-activated.
- **O8 — evidence outranks opinion.** A failed build/test/compile/schema check is authoritative; `Inconclusive` never counts as pass.
- **O9 — revision is selective.** Only work implicated by `φ_t` is redone; unaffected artifacts are preserved and identifiable.
- **O10 — task success ≠ library admission.** Publishing requires independent `VALIDATE` with domain evidence; versions immutable.
- **O11 — library growth is bounded in effect.** Adding irrelevant primitives must not increase per-task activation or prompt size.
- **O12 — harness decisions stay with the model.** No mandatory graph, no prescribed workflow, no threshold compaction, no fixed command timeout beyond the host ceiling.
- **O13 — boundaries are host-enforced.** Permissions, sandbox, budget ceilings, and irreversible-action approvals do not depend on prompt obedience.
- **O14 — one model path.** Every model call of every frame goes through `mm-agentstream::LlmGateway`; no frame holds provider credentials or an HTTP client.
- **O15 — one loop, one execution tool.** Yoagent owns the control loop; the model receives exactly one execution tool (`bash`). Language runtimes, frames, and primitive services are *commands inside that shell*, never additional tool schemas. Test: the model-facing tool list is exactly one entry, asserted by schema snapshot and by a grep gate on tool registration.
- **O16 — runtime substitutability.** A language is selected by name, a runtime by implementation (`python` → `cpython-pyo3` | `cpython-wasm` | `monty` | `python-worker`). Adding a backend must require changes only in its own crate and registration table: no change to the loop, the shell tool adapter, the frame registry, or the artifact interface. Test: the mock backend and a second real backend (Node) are added with a diff confined to their crates; the multi-language parity suite runs unchanged.
- **O17 — durable state is files and artifacts, not interpreter memory.** Python globals, imported modules, and shell variables are conveniences; a restored session reproduces work from the workspace and the graph, never from a serialized interpreter. Test: restore with a fresh interpreter after a checkpoint, and the same artifacts and verification verdicts are produced.

### 1.3 Family mechanism matrix (the load-bearing detail per family)

| Frame | Resource `a_i` | Interface `d_i` | COMPOSE | VERIFY | Revision | Library life |
|---|---|---|---|---|---|---|
| Tool | schema–function `(s_i,f_i)` | schema descriptor | decompose → semantic search over descriptors → value resolution (each result feeds next) | per-step result validation on 4 criteria | re-plan from feedback, `B=3` | built ahead (ToolFace 25,519), immutable during task |
| Code | `(C_i,I_i,D_i,V_i,X_i)` + resident | contract `I_i` | DECOMPOSE requirements → top-2 assess → MATCH smallest compatible set | carried tests `V_i` + synthesized target tests + diagnosis | reactivate implicated, ≤5 rounds/module | built ahead (CodeFace 1,424), grows from verified runs |
| Math | Method Contract `(x_c, Pre_c, G_c, S_c, Obl_c)` | selection side | self-advertisement over whole library, commitment gate, tiered ranking, optional runoff top-10 | Lean compiles each attempt | whole-proof repair, ≤10 compilations | 82 contracts, admitted only when Lean artifacts compile |
| Knowledge | source model `M` of authoritative `D` | source scope + entity/unit index | activation `A_B(M,q)`: whole model if ≤B, else relevant regions | grounded reconstruction + preservation gate; audits | revise implicated regions, recalibrate representation policy | one primitive per source; grows on publish path |
| Agent | recurring MAS computation pattern | pattern contract | Organizer maps query → composition plan using Knowledge Pool | in-primitive critic/selector | inside pattern (critic feedback loop) | fixed library of patterns (text-only here) |
| Dev | repository component (default: file) | repository itself (activation reads repo) | dynamic activation: localize → dependency expand → local objectives | bug diagnosis `φ=(e,c,u)` from task-visible checks | re-plan within `B=3`, preserve uncontradicted work | induced by the repository; new files become primitives |
| Navigation | one territory of the information space | WorkerCard | one unresolved need → ≤1 worker per step; Need Graph update | need-resolution assessment: resolved/partial/unresolved | reframe / reroute / fallback, ≤ρ routings per need | induced per query; partition fixed during execution |
| Harness | implemented control operation (fixed at test time) | application scope + composition contract | composer reads whole catalog → intent; deterministic compiler wires seed graph | candidate-graph structural validity + in-run checks | diagnostics back to composer, bounded; else seed harness | mined offline from failures; admitted on tests + matched-run gain |

### 1.4 What is deliberately *not* built

- **Agent latent transport.** The paper's Agent Primitives exchange KV caches on one shared model with RoPE re-indexing. Metamind's gateway serves API providers without cache access; re-creating this would require a private inference server and would violate O14. Replacement: the same three patterns with explicit `PrimitiveMessage` payloads (candidate text, critique, evidence) and a `KnowledgePool` of structural records. The *reported* effect of Agent Primitives (structure selection, not organizer model) is preserved and tested; the latent-transport mechanism and its ablation are out of scope.
- **Paper numbers as acceptance thresholds.** We do not require 0.5134 delivery or 0.975 hit@5 on our fixtures. We require the *directional* effects and the *invariants* (O1–O17), plus reproducible measurement apparatus so real numbers can be obtained on real libraries.
- **Mandatory HEELO-as-loop.** Eq. 4–6 are implemented as services invoked by the model or host policy, never as an obligatory pipeline. This is the Freehand reconciliation and is itself tested (Phase 12e "mandatory-graph" arm must show the predicted penalty).

### 1.5 Freehand constraints that gate every phase

`A1` no prescribed workflow in the prompt; `A2` one general execution interface with model-chosen timeout (host ceiling only); `A3` memory is an editable file in native message format, no threshold auto-compaction; meter reports, host enforces; minimal static prefix. Each phase's exit gate re-checks: (a) model-facing tool count, (b) static prefix tokens, (c) absence of new mandatory stages, (d) presence of a non-primitive path for every primitive-assisted capability.

---

## 2. Architecture

### 2.1 Topology

```
POST /api/turns
   │
mm-agent-runtime (coordinator: budgets, policy, lifecycle)
   │
mm-agent-yoagent loop  ──►  mm-agentstream::LlmGateway  ──►  provider   [only model path]
   │  one tool: bash (v1:bash:1)
   ▼
RuntimeEnvironment facade (§14)
   ├── Bashkit shell + VFS  ── builtins, pipelines, python/node/runtime/frame commands
   ├── RuntimeManager       ── RuntimeBackend registry, language→runtime resolution, lifecycle
   │      ├── cpython-pyo3  ── embedded CPython (persistent | fresh | worker)
   │      ├── node          ── JavaScript/TypeScript backend
   │      └── container     ── OCI isolation for untrusted code
   │  workspace/: task.json transcript.json state.json graph.json mailbox/ artifacts/ evidence/
   │              scripts/ logs/ memory/working.md runtime/meter
   │
   │  shell-invoked CLI + localhost service calls (never a model path)
   ▼
Primitive services: registry · discovery · messaging · verify · graph/scheduler · revision
                    tool-frame · code-frame · math-frame · knowledge-frame
                    agent-frame · dev-frame · navigation-frame · harness-frame
   │
   ├──► cubecast RDF (§13): catalog · task · validation · provenance · usage · release
   │
   └──► evidence/, graph.json, mailbox/, internal.action events ──► agentstream (immutable) ──► SSE/snapshot
```

Rules: frames never call the provider directly; frames never add model tools; frames write only their own artifacts plus `evidence/` and `mailbox/`; the coordinator owns budgets and lifecycle; the agentstream log is the audit record while `transcript.json` is the editable model copy. The runtime plane has exactly one model-facing entry (`bash`); every language and every frame is reached as a command inside it, and the runtime manager is a dispatcher, not an orchestrator (§14.0).

### 2.2 Crates and dependency direction

```
mm-runtime-manager     ← backend traits (RuntimeBackend/Request/Output/Context/Filesystem), registry,
                         resolution, lifecycle; no shell, no yoagent dep
mm-runtime-environment ← facade + ExecutionRequest/Result mapping over the manager (no shell, no frames)
mm-runtime-python      ← manager, pyo3 (feature "python"); CPython embedding, GIL worker actor
mm-runtime-node        ← manager, node/quickjs (feature "node"); second backend, proves O16
mm-exec-session        ← environment, manager, workspace, meter, cancellation; session registry

mm-primitive-core      ← no deps on frames; ids, descriptors, messages, evidence, budgets, errors
mm-primitive-ontology  ← core, cubecast (features "graph", "owl"), mm-graph; TTL bootstrap,
                         encoders/decoders, shape checks, query catalog, export/import
mm-primitive-registry  ← core, mm-primitive-ontology, mm-graph/substrate, artifact store
mm-primitive-discovery ← core, registry, resident model
mm-primitive-messaging ← core, workspace mailbox
mm-primitive-verify    ← core, environment, artifact store
mm-primitive-runtime   ← core, registry, messaging, verify, environment (graph, scheduler, revision)
mm-primitive-validate  ← core, registry, verify (publish pipeline)

mm-tool-frame          ← core, registry, discovery, verify, environment
mm-code-frame          ← core, registry, discovery, verify, environment, sandboxed mining
mm-dev-frame           ← core, registry, messaging, verify, environment
mm-math-frame          ← core, registry, discovery, verify, lean-runner
mm-knowledge-frame     ← core, registry, verify, mm-graph, mm-context
mm-navigation-frame    ← core, registry, discovery, verify, retrieval index
mm-agent-frame         ← core, messaging, verify  (text-only patterns)
mm-harness-frame       ← core, registry, verify, coordinator policy hooks
```

No frame depends on another frame; cross-family work happens through `core` contracts plus messaging. Shared types live once in `core`; family-specific types never leak into `core`.

### 2.3 Core data contracts (normative)

```rust
pub struct PrimitiveId(pub Ulid);
pub struct PrimitiveVersion { major: u32, minor: u32, patch: u32 }
pub enum PrimitiveFamily { Tool, Code, Math, Knowledge, Agent, Dev, Navigation, Harness }

pub struct PrimitiveDescriptor {
    pub id: PrimitiveId, pub name: String, pub description: String,
    pub family: PrimitiveFamily, pub version: PrimitiveVersion,
    pub interface: InterfaceDescriptor,          // selection-side only
    pub resources: Vec<ResourceRef>,             // handles, never payloads
    pub dependencies: Vec<PrimitiveDependency>,
    pub constraints: Vec<Constraint>,
    pub validation_profile: ValidationProfileId,
    pub provenance: Provenance,
}

pub enum ResourceHandle {
    Tool(ToolResourceRef), Code(CodeResourceRef), Knowledge(SourceModelRef),
    Method(MethodContractRef), AgentPattern(PatternRef), RepoComponent(ComponentRef),
    Territory(TerritoryRef), HarnessOp(HarnessOpRef), Custom(ArtifactRef),
}

pub struct PrimitiveRequest {
    pub task_id: TaskId, pub node_id: Option<NodeId>,
    pub objective: String, pub inputs: serde_json::Value,
    pub context: Vec<ContextFragment>, pub budget: InvocationBudget,
}
pub struct PrimitiveOutput {
    pub result: ResultEnvelope,          // Success | Partial | Clarification | Unauthorized | Failed | Inconclusive
    pub summary: Option<String>,
    pub messages: Vec<PrimitiveMessage>,
    pub artifacts: Vec<ArtifactRef>,
    pub evidence: Vec<EvidenceId>,
    pub usage: UsageRecord,              // model calls, tokens, cost, wall time, executions
    pub session: Option<SessionId>,
}

pub struct PrimitiveMessage {
    pub id: MessageId, pub task_id: TaskId, pub round: u32,
    pub from: PrimitiveId, pub to: PrimitiveId,
    pub kind: MessageKind,               // Result | Requirement | Context | Warning | RevisionRequest
    pub payload: MessagePayload,         // Text | Structured | Artifact | Evidence
    pub correlation: Option<NodeId>, pub created_at: DateTime<Utc>,
}

pub struct RelevanceAssessment {
    pub primitive_id: PrimitiveId, pub applicable: bool,
    pub proposed_use: String, pub prerequisites: Vec<String>,
    pub expected_outputs: Vec<String>, pub uncertainty: f32,
    pub evidence: Vec<EvidenceId>,
}

pub struct Evidence {
    pub id: EvidenceId, pub task_id: TaskId, pub round: u32,
    pub source: EvidenceSource,          // Compiler | TestRunner | Runtime | ExternalService |
                                         // SchemaValidator | ModelAssessment | HumanApproval | Diff
    pub result: EvidenceResult,          // Pass | Fail | Warning | Inconclusive
    pub subject: EvidenceSubject,        // artifact/component/need/citation set under test
    pub command: Option<String>, pub exit_code: Option<i32>,
    pub artifacts: Vec<ArtifactRef>, pub provenance: Provenance,
}

pub struct VerificationReport {
    pub verdict: Verdict,                // Pass | Fail | Inconclusive
    pub failures: Vec<ObservedFailure>,
    pub implicated: Vec<ImplicatedPrimitive>,   // { id, certainty: Direct|Suspected, rationale }
    pub guidance: Vec<RevisionGuidance>,
    pub evidence: Vec<EvidenceId>,
    pub profile: ValidationProfileId,
}

pub struct Activation { pub node: NodeId, pub primitive: PrimitiveId,
                        pub request: String, pub state: ActivationState }
pub struct Dependency { pub from: NodeId, pub to: NodeId, pub channels: ChannelSet }
pub struct TaskGraph { pub id: GraphId, pub task_id: TaskId,
                       pub nodes: BTreeMap<NodeId, Activation>, pub edges: Vec<Dependency>,
                       pub revision_round: u32 }
```

### 2.4 Persistence

- **Relational/embedded** (registry, versions, validation records, usage ledger): tables `primitives`, `primitive_versions`, `resources`, `dependencies`, `assessments`, `validations`, `activations`, `messages`, `evidence`, `reports`, `usage`.
- **Graph** (`mm-graph`/`mm-substrate`, named graphs): descriptor relations, family membership, dependency edges, provenance, validation lineage, knowledge-frame entities/units/citations. Never store executable payloads or tensors.
- **Object store** (content-addressed): implementations, contracts, source snapshots, Lean scaffolds, territory indexes, test bundles. `ArtifactRef{id,version,hash,media_type,size}` is the only handle that crosses a boundary.

**Source-of-truth split (normative; specified in §13.2).** The graph bullet is not a cache. `cubecast` is the system of record for the semantic records — library primitives and versions, descriptors, publications, validation lineage, task graphs, activations, messages, evidence, verification reports, usage records, and provenance. The relational tables of §10.4 are the durable write-ahead journal for in-flight counters plus a materialized read model rebuilt from RDF; the workspace JSON files (`graph.json`, `state.json`, `evidence/`) are projections generated *from* RDF at each checkpoint and are never the source for a decision. A resume or a cross-task query must succeed with the workspace projections deleted.
- **Workspace** (per task, model-visible): `task.json`, `transcript.json`, `state.json`, `graph.json`, `mailbox/`, `artifacts/`, `evidence/`, `scripts/`, `logs/`, `checkpoints/`, plus the runtime plane's `memory/working.md` (model-owned notes) and `runtime/meter` (§14.10). The first ten are projections or task records; `memory/` and `runtime/` are runtime-owned surfaces that the model reads and writes only through the shell.
- **Immutable audit**: agentstream JSONL. Every frame action writes `internal.action{frame, primitive_id, version, node, outcome, usage}`; failures write `internal.error`; commits write `state.updated`.

### 2.5 CLI surface (the model's only door to primitives)

```
primitives search --family tool --query "..." --limit 5 [--json]
primitives inspect <id> [--version x.y.z] [--interface-only]
primitives assess <id> --request "..." [--json]
primitives invoke <id> --request "..." [--inputs @file] [--session <id>] [--json]
primitives session resume <id> --answer "..."
graph init|add-node|add-edge|set-request|run|status|abandon|explain
verify run --profile <p> [--subject ...] | verify explain <report-id>
mailbox list|show|send|ack
meter snapshot
library validate <candidate> | library publish <candidate> | library status
```
All commands are bounded-output, support `--json`, and never inject data into the prompt automatically. Exit codes: 0 success, 2 usage, 3 clarification required, 4 authorization required, 5 verification fail, 6 budget exhausted, 7 unavailable.

### 2.6 Budgets and accounting

`InvocationBudget{model_calls, input_tokens, output_tokens, wall_time, executions, cost_micros}`; per-task `ResourceBudget` aggregates invocations + revisions. Every frame returns `UsageRecord`; the coordinator enforces ceilings before each model call and each execution. Accounting distinguishes: library construction, composition/assessment, primitive execution, adaptation, verification, revision, publishing. Reports must let an evaluator recompute per-completed-task cost.

A single per-session `MeterSnapshot` (§14.10) aggregates what the three planes know: LLM tokens/cost from the gateway, shell commands and workspace bytes from bashkit, runtime executions/CPU/wall from the runtime manager. It is the only object the model is shown (`runtime/meter`), it is append-only telemetry derived from the same events that produce `UsageRecord`s, and it is never an authorization input — the host's ceilings are checked independently before every call.

### 2.7 Concurrency and scheduling

Graph nodes with satisfied dependencies run concurrently, bounded by `max_parallel`; message-only edges never block completion; artifact writes are staged then committed; per-artifact locks (component path, source region, territory) prevent conflicting writes; a global scheduler enforces round boundaries so verification observes a consistent `S_t`.

The execution plane is deliberately less concurrent than the graph. One shell command per execution session at a time, and one execution per interpreter instance; concurrency comes from independent sessions and from the graph's parallel nodes calling the *service* API, not from sharing a shell. Interpreter access is an actor: a bounded command channel to one dedicated worker, no Tokio mutex held across a blocking call, no lock held across an `await` (§14.12).

### 2.8 Security

Deny-by-default network/host; per-task `CapabilityGrant{filesystem,network,secrets,operations}`; frames receive least privilege (a ToolFrame gets only its tool's secret; a mining job gets no credentials); irreversible operations require policy approval independent of the model; all external calls logged with request/response hashes.

Embedding CPython with PyO3 is an integration mechanism, not a sandbox (§14.13). In-process Python has the host process's file descriptors, environment, and native-extension capabilities, none of which bashkit's virtual shell constrains once a C extension is loaded. The default for model-generated Python is therefore the worker/container boundary; in-process execution requires an explicit host policy flag and a trusted-task marker. Credentials are brokered per request and never placed in the shell environment or a Python module global.

### 2.9 Error taxonomy

`PrimitiveError::{NotFound, VersionMismatch, ResourceUnavailable, InvalidRequest, SchemaViolation, ClarificationRequired, Unauthorized, BudgetExhausted, ExecutionFailed, ValidationFailed, ContractViolation, CycleDetected, Deadlock, Internal}`. Every variant maps to a `ResultEnvelope` status and a CLI exit code; none is silently swallowed.

### 2.10 Determinism and replay

Fixtures pin: model responses (recorded), retrieval indexes, artifact hashes, clock, RNG seed. Replaying a task from `agentstream` + workspace must reproduce the same verification verdicts and the same activation set (given same assessment inputs). Nondeterministic components (LLM sampling, Lean timing) are isolated behind `ModelBackend`/`Runner` traits with recorded doubles.

---

## 3. Test and validation infrastructure (built once, used by every phase)

### 3.1 Layers

1. **Unit** — pure functions: resolvers, validators, rankers, gates, compilers, graph checks. Fast, no I/O.
2. **Property** — invariants over generated inputs (activation bound, DAG acyclicity, budget monotonicity, message delivery, idempotent replay).
3. **Contract/golden** — serialized descriptors, reports, compiled harness plans, evidence bundles compared against checked-in goldens.
4. **Integration** — frame + registry + environment + verifier on a fixture task, with recorded model responses.
5. **Adversarial/negative** — the failure cases each phase must reject.
6. **Evaluation/benchmark** — small but real task sets measuring the paper's directional effects.
7. **Soak/perf** — concurrency, long-horizon memory, library-size scaling.
8. **Ontology round-trip** — encode → store → query → decode → compare for every record type in §13.8, with golden TTL, hash equality, and shape-check coverage (positive and violating instance per check). This layer is what proves the RDF representation is load-bearing rather than an archive.
9. **Mutation (v5.1)** — for every gate (grounding, preservation, commitment, contract, safety, ownership) and every verifier profile, a mutation harness flips one condition at a time (remove a check, weaken an assertion, swap a verdict) and asserts the gate still rejects. A gate that passes a mutant is a gate with no teeth; this is what prevents "green by weakening" from creeping in. Run nightly, not per-PR.

### 3.2 Fixtures and doubles

- `FixtureEnv`: bashkit-backed workspace with scripted files and deterministic command outputs.
- `RecordedModel`: replays `llm.request → llm.response` pairs captured from a real run; supports fault injection (timeout, malformed JSON, partial stream, schema-violating args, hallucinated citation, invalid Lean, wrong tool choice).
- `FakeToolServer`: local HTTP with schema-conformant and deliberately broken endpoints, latency and failure modes.
- `FixtureRepo`: small Rust workspace with cross-file dependencies (`user_id` type ripple), carried tests, a broken variant, and a held-out test set unavailable to the agent.
- `FixtureCorpus`: documents with regions, distractor expansion, contradictions, and a citation oracle.
- `LeanStub`: fast accept/reject oracle for CI plus a container-gated real Lean job.
- `TerritorySet`: M territories with controlled evidence density and distractors.
- `HarnessOpSet`: three control ops with contracts, one intentionally invalid.
- `MockRuntime`: a `RuntimeBackend` that echoes source, returns scripted stdout/stderr/exit codes, records every request, and can fail on demand (unavailable, timeout, panic). Used to test dispatch without an interpreter.
- `PythonHarness`: a real CPython instance behind a feature flag (`MM_PYTHON_LIVE=1`), with fixtures for globals persistence, `--fresh`, exception tracebacks, file exchange, hostile scripts, and a kill-the-worker case; skipped with a typed reason when CPython is absent, never silently passed.
- `MultiLangHarness`: Python and Node backends over one workspace, used for the O16 substitution test (same artifact bytes from both paths).

### 3.3 CI gates (per PR and nightly)

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # unit+property+contract+integration (mock)
cargo test -p <crate> --features container-live   # MM_CONTAINER_LIVE=1, nightly
cargo test -p mm-primitive-ontology         # encode/decode, shape checks, query catalog, reload
cargo test -p mm-primitive-ontology --features cubecast-persistent   # RocksDB round trip
cargo test -p mm-runtime-manager           # resolution, lifecycle, limits, cancellation (MockRuntime)
cargo test -p mm-runtime-python --features python   # PyO3 backend; skipped with a reason if CPython absent
cargo test -p mm-exec-session              # session isolation, workspace staging, meter
scripts/check-single-tool.sh                # model-facing tool registry must contain exactly `bash`
scripts/check-no-latent.sh                  # grep gate for KV/latent symbols
scripts/check-static-prefix.sh              # fails if prompt/tool-schema tokens exceed budget
scripts/check-descriptor-isolation.sh       # descriptor search must not load resources
scripts/check-ontology-sync.sh              # every prim: IRI in Rust constants is declared in
                                            # ontology/primitive/*.ttl and vice versa; no orphans
scripts/check-ontology-shapes.sh            # runs the S1–S22 shape queries against the golden store
```

Coverage expectations: every public contract type has a round-trip test; every error variant is produced by at least one test; every gate (grounding, preservation, commitment, contract, safety) has a positive and a negative test; every phase's acceptance list is executable.

### 3.4 Statistical protocol (for evaluation phases)

Task-paired comparisons; ≥3 rounds or ≥5 seeds for stochastic paths; report mean ± SD and paired permutation or cluster bootstrap by task family; pre-register pass criteria; report false-pass rates under the composed distribution, not only under each family's own fixtures; report cost components separately (composition vs execution vs revision).

### 3.5 Adversarial corpora (shared)

Prompt injection inside tool output/documents; malicious tool response; truncated evidence; contradictory sources; stale dependency closure; wrong relevance self-assessment; a graph with a cycle or unbounded loop; a harness candidate that violates its contract; a proof that "compiles" with `sorry`; a citation that does not entail its claim; a need that never resolves; a clarification loop; budget exhaustion mid-round; cancellation mid-execution.

---

## 4. The 12 phases

Each phase is specified as: **Goal · Paper grounding · Inputs (crates, files, flags) · Outputs (artifacts, APIs, CLI) · Dependencies (phases, external services) · Design · Build steps · Interfaces · Config & defaults · Telemetry · Failure modes · Acceptance · Test plan (unit / property / contract / integration / adversarial / evaluation / perf) · Exit gate · Exit artifacts (what must exist in the repo to call the phase done).** Inputs/Outputs/Dependencies/Exit artifacts are the v5.0 additions; they are derivable from the existing subsections but are now stated explicitly so a phase can be picked up cold.

Every phase also carries one RDF increment (§13.18) and one runtime increment (§14.17): the record types it must encode and the graph it writes, and the runtime capabilities its work depends on. Both are part of the phase's exit gate, not parallel workstreams, because a record that cannot be stored and reloaded cannot be audited, and a capability that cannot execute cannot be verified.

---

### Phase 0 — Feasibility spike (new in v5.1)

**Goal.** De-risk the three integrations the whole plan depends on *before* any phase commits: cubecast round-trip of a primitive record, PyO3 embedding of CPython in the Metamind binary, and a bashkit custom builtin that dispatches to a Rust function. Nothing in P1–P12 is started until these three compile and pass a smoke test in CI.

**Why this is a process improvement.** v5.0 assumed these worked. If cubecast's transaction semantics, PyO3's GIL model, or bashkit's builtin API surprise us in P2/P1, the cost is a rewrite of the substrate. A one-week spike converts an unknown into a measured constraint and pins the crate versions we actually need.

**Inputs.** `cubecast` (rev `6660668`), `pyo3` (version chosen in spike), `bashkit` (version chosen in spike), a throwaway crate `mm-spike`.
**Outputs.** `docs/spike-report.md` with: (a) cubecast encode→store→query→decode→compare result for one `Primitive` + `PrimitiveVersion` + `Dependency`, including export/reload into a fresh store; (b) PyO3 embedding smoke test printing `sys.version` and importing a stdlib module, on the CI OS; (c) bashkit custom builtin smoke test that receives args and returns stdout/stderr/exit; (d) chosen crate versions pinned in a spike `Cargo.toml`.
**Dependencies.** none.
**Exit artifacts.** spike report committed; `mm-spike` crate builds in CI on Linux (and macOS if targeted); a note in §11.2 listing the pinned versions. `mm-spike` is temporary: retained through P1–P2 as a regression reference, removed at P3 exit once all three smoke paths have real-crate successors (§14.17: P1 manager/mock, P2 ontology, P3 real CPython); `docs/spike-report.md` is kept as history.
**RDF/runtime increment.** none — Phase 0 is pre-substrate; it produces constraints, not records.
**Estimated effort.** 1 engineer-week. **Risk.** Medium — but it *removes* risk from P1–P2.

**Hard gate.** If (a) fails, §13's RDF layer is re-scoped before P2 starts. If (b) fails, P1's Python runtime is feature-gated off and the plan ships bash-only until resolved. If (c) fails, the whole single-tool surface is re-evaluated. The spike is the only place where a "no" answer is allowed to change the plan; after it, the plan is fixed.

---

### Phase 1 — Freehand substrate: one shell, editable memory, meter

**Inputs (new in v5.0).** `mm-prompt`, `mm-runtime-environment`, `mm-agentstream`, bashkit, container backends; no frame crates yet.
**Outputs.** prompt template ≤250 words; `ExecRequest`/`ExecResult`; workspace initializer (§10.5 incl. `memory/working.md`, `runtime/meter`); transcript serializer; meter; `check-single-tool.sh`.
**Dependencies.** none (substrate).
**Exit artifacts.** golden prompt; golden meter footer; golden `ExecResult` JSON; tool-registry snapshot test.

**Goal.** Fix the model-facing surface for the whole system: one `bash` tool with model-chosen timeouts, a ~200-word runtime description, an editable working-memory copy in native message format, a per-turn meter, and host-enforced boundaries. Nothing later may widen this surface.

**Paper grounding.** Freehand §3 and Appendices B (verbatim prompt, tool schema, editing protocol) and C (accounting); `primitive_design1.md` §§3–4, 9–10, 14. Three audited presets to avoid: A1 behavioural guidance, A2 specialized tool suites + fixed timeouts, A3 threshold compaction.

**Design.**
1. **Prompt.** ≤250 words: what the environment is; that `bash` takes `command`, optional `timeout_s`, optional `cwd`; where `transcript.json`, `state.json`, `task.json`, `meter`, and `primitives` live; that primitives exist and are optional; what is forbidden by policy. No workflow, no tool preferences, no memory instructions, no verification ritual.
2. **Execution.** `ExecRequest{command, timeout_s, cwd, env_allowlist}` → `ExecResult{exit_code, stdout_ref, stderr_ref, elapsed, timed_out, truncated, pids}`. Long output goes to files with a returned path plus a bounded preview; interactive sessions get handles with `stdin`, `poll`, `signal`; the model chooses duration up to `host_max_timeout`. Cancellation propagates to child processes.
2a. **Runtime plane.** `RuntimeEnvironment` is a facade over bashkit plus a `RuntimeManager` (§14). The shell parses `python`, `node`, `runtime …`, `frame …`, and `primitives …`; the manager resolves a language to a registered `RuntimeBackend`, executes against the shared workspace, and returns a `RuntimeOutput` that the shell renders as an ordinary command result. No second model tool appears. P1 ships the trait, the mock backend, the session registry, and the unified meter; the real CPython backend lands behind `runtime.python.enabled` once its isolation mode is chosen.
3. **Memory.** `transcript.json` is the provider-native message array (roles, tool calls, multimodal blocks) stored in the workspace and editable by ordinary shell commands. `agentstream` keeps the immutable record. A documented invariant: the model may rewrite its working copy but cannot delete evidence or audit records; `verify` reads evidence from `evidence/` and artifact hashes, not from the transcript.
4. **Meter.** After each turn: context tokens, cumulative input/output tokens, cost estimate, elapsed, execution time, remaining budget, running processes, active primitives. Visibility only; ceilings enforced by the coordinator.
5. **Boundaries.** Filesystem scopes, network policy, secret grants, per-run `RunLimits`, irreversible-action approvals. All host-side.

**Build steps.**
- 1.1 Rewrite the prompt template in `mm-prompt`; add a golden test asserting word count and absence of banned phrases ("first", "you must", "always", "step 1", "plan then").
- 1.2 Extend `mm-runtime-environment` execution types with timeout/session/streaming-to-file; implement in both bashkit and container backends; keep the frozen `v1:bash:1` tool schema (only the argument schema gains optional fields).
- 1.2a Add `mm-runtime-manager` (`RuntimeBackend`, `RuntimeRequest`/`Output`, registry, resolution, lifecycle) and `mm-exec-session` (session registry, workspace staging, meter); register `MockRuntime` and the `runtime list|info|health` command; add `check-single-tool.sh`. Details in §14.5–§14.8, §14.15.
- 1.3 Workspace initializer with the layout in §2.4; transcript serializer that preserves native blocks and rejects lossy conversions.
- 1.4 Meter computation from gateway usage + environment `ResourceUsage`; footer renderer; `meter snapshot` CLI.
- 1.5 Audit separation tests: editing `transcript.json` must not alter `agentstream` records or `evidence/` hashes.

**Design rationale.** One tool rather than a suite: every additional tool both widens the static prefix and narrows the action space (Freehand's A2 finding), and the shell can express file reads, searches, patches, builds, tests, and GUI scripting at the granularity the task needs. Timeout is a per-call argument rather than a policy because the correct duration is task evidence the model has and the host does not; the host keeps only a ceiling. Memory is a file rather than an API because editing a file is already a skill the model has, and the native message format means pruning, checkpointing, and multimodal insertion need no new interface. The meter exists because a model cannot trade cost against progress it cannot see; it reports and never prescribes.

**Edge cases.** Empty command → no-op with exit 0 and no session. Command producing no newline for minutes → streamed to file, preview returns the head and tail. Binary output → base64 preview plus artifact ref, never inline. Timeout exactly at the ceiling → allowed, marked `timed_out=false` if it finished. Cwd outside the workspace → policy error, not a silent clamp. Environment variable request outside the grant → `Unauthorized` with the variable name. Transcript edit that removes the last assistant message → next turn re-sends the system prompt and the remaining messages, audit unchanged.

**Rollback.** The phase ships as a prompt/exec/workspace change behind `primitive.enabled=false`. If the A/B on the current suite regresses, revert the prompt template and the workspace initializer; execution and meter changes are additive and remain.

**Interfaces.** `mm-agent::services::{ToolExecutor, ContextService}`, `mm-runtime-environment::{ExecutionRequest, ExecutionResult, ResourceUsage}`, `mm-agentstream` events.

**Config.** `prompt.max_words=250`, `exec.host_max_timeout_s=3600`, `exec.preview_bytes=8192`, `meter.enabled=true`, `memory.auto_compaction=false`.

**Telemetry.** `prompt.rendered{words,tokens,hash}`, `run.tool_call/result{timeout_s,timed_out,output_bytes}`, `meter.snapshot`, `transcript.edited{bytes_before,bytes_after,op}`.

**Failure modes.** Timeout honored but host ceiling exceeded → clamp + warn in result. Session leak → reaped at run end. Transcript malformed by edit → next turn fails with a clear repair hint, audit intact. Meter drift → reconcile against gateway usage totals.

**Acceptance.** Prompt ≤250 words; exactly one model tool; model timeout respected; output > preview goes to file; short tasks show zero transcript edits; long task can sawtooth; meter present every turn; editing transcript cannot change evidence; both environments pass the same smoke task.

**Test plan.**
- *Unit*: timeout clamping; preview truncation; native-format round-trip for text, tool call, image block.
- *Property*: for any command sequence, sum of reported usage equals gateway totals within tolerance; transcript edits never reduce evidence count.
- *Contract*: golden prompt; golden meter footer; golden `ExecResult` JSON.
- *Integration*: scripted 12-turn task in bashkit and container; verify identical event shape and reply.
- *Adversarial*: edit transcript to claim success while test fails → verification still fails; command that ignores SIGTERM → killed at host ceiling; huge output → no context blowup.
- *Perf/soak*: 200-turn run with periodic transcript pruning; peak context bounded; no fd/process leaks.

**Exit gate.** Freehand invariants A1–A3 and minimal-prefix budget are asserted in CI; every later phase inherits `check-static-prefix.sh`. Runtime gates: O15 holds (one tool, snapshot-enforced), a mock-backed `runtime list` works in both bashkit and container, the session registry passes its isolation test, the meter reconciles with gateway usage, and `cargo test -p mm-runtime-manager -p mm-exec-session` is green.

---

### Phase 2 — Primitive substrate: identity, descriptor, registry, discovery

**Inputs.** `mm-primitive-core`, `mm-graph`/substrate, artifact store, cubecast (features `graph`,`owl`).
**Outputs.** `PrimitiveDescriptor`, `PrimitiveRegistry`, discovery service, `primitives` CLI, fixture primitives, migration scripts.
**Dependencies.** P1 (workspace layout).
**Exit artifacts.** round-trip tests; `check-descriptor-isolation.sh`; search latency report at 10k descriptors.

**Goal.** A primitive can be registered, discovered, inspected, assessed, loaded, invoked, and versioned — with the catalog never entering the prompt and resources loaded lazily.

**Paper grounding.** Def. 3.1; Eq. 2–3; §3.2 (interface `d_i` read instead of the resource); §3.3 library `L`; Prop. 3.3 (assessment reach vs retrieval ceiling); `primitive_design1.md` §§5–6; `primitive_design2.md` §1.

**Design.**
1. **Descriptor vs resource.** Descriptor holds selection-side data only: name, one-paragraph capability statement, when it applies / when it does not, input/output contract summary, cost class, constraints, validation profile, provenance, version. Resource bytes live in the artifact store and load only on `invoke`.
2. **Families.** Eight `PrimitiveFamily` variants with family-specific `ResourceHandle`; a `PrimitiveExecutor` trait with `assess`, `invoke`, `validate_local`. Family crates implement it; `core` never enumerates family logic.
3. **Registry.** Exact id/version lookup; filtered search (family, constraint, capability tag, cost class); dependency resolution with cycle detection; version pinning and "latest compatible"; tombstones for withdrawn versions.
4. **Discovery.** Two modes, both recorded: (a) similarity retrieval over descriptors (FTS + optional embeddings) returning top-`m` with scores; (b) whole-library assessment (`assess` per candidate, batched) which escapes the Prop. 3.3 ceiling. Discovery returns compact records; `inspect` returns the full interface; `load` materializes the resource.
5. **Assessment protocol.** `assess(primitive, request, context) → RelevanceAssessment`. Deterministic pre-filter (family/constraint/availability) before any model call. Assessment cost is metered and attributed to composition, not execution.
6. **Invocation envelope.** Normalizes `Success | Partial | Clarification | Unauthorized | Failed | Inconclusive`, always carrying `messages`, `artifacts`, `evidence`, `usage`, optional `session`.

**Build steps.**
- 2.1 `mm-primitive-core` types (§2.3) + error taxonomy + `ResultEnvelope` + `UsageRecord`.
- 2.2 Registry storage: SQL tables + graph projection; migration scripts; content-addressed resource writes.
- 2.3 `primitives` CLI (`search/inspect/assess/invoke/load`) with bounded output and `--json`.
- 2.4 Discovery service with retrieval adapter trait (`RetrievalIndex`) and batch assessor; per-query `hit@m`, `recall@m`, assessment cost recorded.
- 2.5 Fixture primitives: one deterministic (echo/transform), one model-resident (schema grounding), one failing-on-purpose.
- 2.6 `scripts/check-descriptor-isolation.sh`: search/inspect must not open resource blobs (assert via instrumented store).

**Consistency and caching.** Descriptor writes are transactional with their graph projection; a descriptor is readable only after its resource blob is committed and hashed. `load` caches by `(id, version, resource_hash)` with an LRU bound; cache entries are invalidated by hash change, never by name. Search indexes are rebuilt on publish and are versioned so an evaluation can pin the index it used. A withdrawn version remains resolvable for historical tasks but is excluded from discovery and from new activations.

**Explicitly out of scope here.** Ranking quality (family-specific selection lives in the frames), authorization of the caller (the coordinator's policy gate), and any semantic interpretation of a request (assessment only). Keeping these out is what lets the registry stay a catalog rather than becoming an agent.

**Interfaces.** `PrimitiveRegistry{get,search,load}`, `PrimitiveExecutor`, `ResidentModel`, `ArtifactStore`.

**Config.** `registry.search.top_m=20`, `registry.assess.batch=50`, `discovery.mode=retrieval|whole_library|hybrid`, `discovery.max_assessments_per_task=200`.

**Telemetry.** `internal.action{discovery,mode,candidates,assessed,cost}`, `registry.hit{id,version}`, `primitive.invoke{id,duration,usage}`.

**Failure modes.** Descriptor/version mismatch → `VersionMismatch`; resource missing → `ResourceUnavailable` with a repair hint; assessment timeout → skip candidate with recorded reason; duplicate registration → reject with existing id.

**Acceptance.** Register→search→inspect→assess→invoke→version round-trip; search never loads resources; prompt tokens unchanged as the catalog grows from 10 to 10,000 descriptors; assessment reachable but never auto-activating; every envelope variant produced by a fixture.

**Test plan.**
- *Unit*: filter semantics; version resolution; cycle detection in dependencies; envelope mapping.
- *Property*: for random catalogs, `search` returns ≤ limit and never returns withdrawn versions; `load` is idempotent and hash-stable.
- *Contract*: golden descriptor JSON; golden assessment JSON; stable CLI output schemas.
- *Integration*: 1,000 synthetic descriptors; retrieval top-10 recall measured against planted gold; whole-library assessment recall compared to retrieval-only (must be ≥).
- *Adversarial*: descriptor claiming capability it lacks (assessment must be able to say no); resource swapped after registration (hash mismatch blocks invoke); 10k distractors added (prompt tokens flat, search latency bounded).
- *Evaluation*: instrument `hit@m` and `recall@m` for later Prop. 3.3 checks.
- *Perf*: search p95 < 100 ms at 10k descriptors; inspect < 20 ms.

**Exit gate.** O1, O6, O7, O11 demonstrated by test; CLI documented; no descriptor text in the system prompt.

---

### Phase 3 — `ToolFrame`: natural-language invocation with resident grounding

**Inputs.** P2 registry, resident model, `mm-runtime-environment`.
**Outputs.** `ToolResource`, resolver + deterministic gate, executors (HTTP/process/script/MCP), session store, `ToolRequestOrchestrator`, `ToolFace` loader.
**Dependencies.** P2, P4 (verify, partial).
**Exit artifacts.** golden resolver prompts/outputs; 5-step nested integration test; V1 harness scaffold; `mm-spike` removed (crate deleted, workspace membership and `check-core-only.sh` updated, `docs/spike-report.md` kept).

**Goal.** The first complete resident-competence path: caller states a need; the `ToolFrame` grounds typed arguments against its own schema, validates, invokes, and returns a structured result with provenance.

**Paper grounding.** Tool family (§3.4, App. B.1, C.1, D.1); `ToolRequestOrchestrator` COMPOSE = request decomposition (asks the user for missing details, writes an invocation plan) + semantic search over schema descriptors + value resolution grounded in the query and earlier results, each step's result becoming the next step's context; VERIFY = per-step result validation on four criteria; targeted revision `B=3`; ToolFace discipline of manually authored schemas; heelo.dev session/clarification semantics.

**Design.**
1. **Resource.** `ToolResource{schema: ToolSchema, implementation: ToolImplementation, execution_policy}`; `ToolSchema{name,description,parameters[{name,type,required,constraints,default,units,description}],returns,side_effects}`; implementations: `Native`, `Http`, `Mcp`, `Process`, `Script`.
2. **Resolution.** Prompt contract: given (schema, localized request, predecessor results, task constraints), emit arguments **plus** per-argument provenance (`UserRequest | PreviousResult{node,field} | ExplicitDefault | UserClarification`). Deterministic gate then enforces: type coercion, enum membership, numeric range, string format, unit normalization, required presence, unknown-field rejection, and "grounded" check — a value with no provenance is rejected.
3. **Clarification.** Unresolvable required field → `ClarificationNeeded` with one precise question, a `SessionId`, and the partial arguments; `session resume` continues rather than starting over; sessions expire per policy.
4. **Four validation criteria.** (i) task completion — does the result answer this step's request; (ii) argument consistency — do returned fields contradict what was sent; (iii) execution validity — status/exit/HTTP code and shape; (iv) constraint satisfaction — policy, rate, quota, side-effect rules. Each criterion yields `Evidence`, and the step verdict is `Fail` if any hard criterion fails.
5. **Orchestrator.** Plan → for each step: retrieve candidates (descriptor search) → per-candidate assessment → choose → localize request → resolve → invoke → validate → on failure revise (re-plan step, re-bind values, or ask user), `B=3`. The orchestrator is a workspace service; it never lets a `ToolFrame` call another tool or rewrite the global plan.
6. **Provenance ledger.** Every invocation persists arguments + provenance + tool version + endpoint + response hash. Auditable after the fact.

**Build steps.**
- 3.1 Schema types + JSON-Schema validation (`jsonschema`) + unit normalization table.
- 3.2 Resolver prompt + deterministic gate + provenance extractor; reject-on-ungrounded rule.
- 3.3 Executors: `reqwest` HTTP with retry/timeout policy, process/script via `RuntimeEnvironment`, MCP client adapter gated by capability.
- 3.4 Session store + `session resume` CLI + expiry.
- 3.5 Four-criterion validator producing `Evidence`; result summarizer.
- 3.6 `ToolRequestOrchestrator` with plan artifact (`plan.json`), per-step records, revision loop `B=3`.
- 3.7 `ToolFace` catalog loader: strict schema authoring checks (description present, types valid, side-effects declared, example invocation compiles against schema).

**Schema authoring rules (ToolFace discipline).** A schema is admissible only if: every parameter has a type, a description, and either `required` or a default; every enum is closed and documented; units are named (`usd_cents`, `seconds`, `iso8601_date`) rather than implied; formats are declared (`email`, `url`, `uuid`, `ulid`); numeric ranges are explicit when the API enforces them; side effects are declared (`none | idempotent | destructive | financial | external_communication`); the return shape is described including error shapes; and one example invocation validates against the schema. Schemas are authored or generated from a specification and then reviewed; they are never inferred from prose documentation at invocation time.

**Worked flow.** Request: "email the March invoice from Acme to our accountant and log it." Plan: (1) `mail.search` with `{from: "acme", subject_contains: "invoice", month: 3}`; (2) `mail.get_attachment` with `{message_id: <step1.id>, name_contains: "invoice"}`; (3) `drive.upload` with `{path: <step2.artifact>, folder: "invoices"}`; (4) `mail.send` with `{to: <contact from task>, attachment: <step3.file_id>}`. Step 2's `message_id` provenance is `PreviousResult{node:1, field:"results[0].id"}`; step 4's `to` is `UserRequest`. If the accountant address is absent, the orchestrator stops before step 4 with one clarification and a session id, keeping steps 1–3 results bound; resuming supplies only the missing field.

**Cost model.** Resolution and validation calls are charged to composition; the tool invocation itself to execution; a clarification round to composition. The orchestrator records all three so an evaluator can compute the composition share, which must stay a small fraction of a completed task (the paper's harness analogue is 2.7–4.3% of one actor attempt).

**Interfaces.** `mm-tool-frame::{ToolResource, Resolver, ToolValidator, ToolRequestOrchestrator}`; uses `CapabilityGrant` for secrets and network allowlists.

**Config.** `tool.resolve.max_repairs=2`, `tool.revision.rounds=3`, `tool.sessions.ttl_s=3600`, `tool.http.timeout_s=30`, `tool.validation.criteria=[completion,consistency,execution,constraint]`.

**Telemetry.** `tool.plan{steps}`, `tool.resolve{attempts,ungrounded_rejected}`, `tool.invoke{tool_id,version,status,latency}`, `tool.validate{criterion,result}`, `tool.session{opened,resumed,expired}`.

**Failure modes.** Model invents an account id → gate rejects, one retry with the explicit missing-field question. Tool returns extra fields → consistency check warns, schema check fails if strict. Auth missing → `NeedsAuthorization` with the exact scope. Rate limit → `Warning` + policy-driven backoff, not silent retry. Endpoint drift → `SchemaResolutionFailure` recorded as a candidate primitive defect.

**Acceptance.** Grounds values from NL and from upstream results; never substitutes an ungrounded value; clarification resumes; all four criteria produce evidence; provenance complete for every argument; multi-step task passes on fixtures; `|A_t|`-proportional cost.

**Test plan.**
- *Unit*: coercion matrix (string→int, "3 days"→duration, currency units); enum/format/range rejection; provenance validator.
- *Property*: for generated schemas and requests, accepted argument sets always satisfy the schema; rejected sets never invoke the implementation.
- *Contract*: golden resolver prompts and outputs; golden `ToolResult` for each status.
- *Integration*: 5-step nested task (search → detail → create → update → verify) against `FakeToolServer`, including one step whose input comes from step 2's nested field.
- *Adversarial*: hallucinated required value; prompt injection in tool output attempting to change the plan; tool returning 200 with wrong shape; expired session; duplicate side-effect request (idempotency key).
- *Evaluation*: budget-matched control — same model calls spent on self-refinement over raw schemas vs `ToolFrame` grounding; `ToolFrame` must win on the fixture suite (directional replication of the paper's 34.2% vs 75.1% contrast).
- *Perf*: resolution p95 < 2 s at 20-candidate retrieval; 100 sequential invocations without fd growth.

**Exit gate.** O2, O3, O4 for the tool family; sessions and provenance audited; no tool schemas in the system prompt; `mm-spike` deleted from the workspace (all three spike paths superseded: bashkit builtin by P1 shell adapters, cubecast round-trip by P2 `mm-primitive-ontology`, PyO3 embedding by P3 `mm-runtime-python` behind `runtime.python.enabled`) with pinned versions carried in §11.2 and `Cargo.toml`, and `cargo metadata --no-deps` no longer lists it.

---

### Phase 4 — VERIFY: independent, evidence-backed, authoritative

**Inputs.** P1 exec, artifact store, policy gate.
**Outputs.** `EvidenceStore`, `VerificationEngine`, profile registry, attribution engine, `verify` CLI, mandatory-check policy.
**Dependencies.** P1.
**Exit artifacts.** golden reports per profile; verdict combination table test; false-pass harness.

**Goal.** A verification service whose verdict the model cannot override, with per-family profiles, direct-vs-suspected attribution, and usable revision guidance.

**Paper grounding.** §3.3 `EXECUTE`/`VERIFY`, Eq. 5–6; `φ_t=(e_t,I_t,u_t)`; "a failed build or test sets `v_t=fail`, and no model judgment overrides it"; verification may run per-step, end-of-round, or as a primitive; App. E.3 (three-valued need assessment, false-pass measurement, hidden checks stronger than task grading); `primitive_design1.md` §11.

**Design.**
1. **Evidence model.** Sources: compiler, test runner, runtime, external service, schema validator, model assessment, human approval, diff. Subject points at the artifact/component/need under test. Command + exit code retained where applicable.
2. **Profiles.** `software` (build, tests, lints, repro), `api` (response schema + resource state), `math` (Lean compile), `knowledge` (citation support + preservation), `navigation` (need resolved/partial/unresolved), `workflow` (end-state predicates), `harness` (graph structural validity), `repo-change` (diff scope + task-visible tests).
3. **Verdict rule.** Any hard `Fail` ⇒ `Fail`. All required checks `Pass` ⇒ `Pass`. Missing required evidence or only soft results ⇒ `Inconclusive`. Human approval is a first-class evidence source with recorded identity.
4. **Attribution.** `ObservedFailure{criterion, artifact, error, producer, consumers, edges, certainty}`. Direct: the failing artifact is produced by exactly one activated primitive and the error names it (compiler error in generated file). Suspected: integration/runtime failures with multiple candidate producers; list ranked candidates with rationale.
5. **Guidance.** Machine-usable `RevisionGuidance{action: Replan|Rebind|Reactivate|ActivateNew|RequestClarification|Escalate, targets, rationale}` that Phase 5 and 12b consume directly.
6. **Placement.** `verify run` callable anytime; end-of-round verification by the scheduler; per-step validation inside frames; verification itself registerable as a deterministic primitive.

**Build steps.**
- 4.1 `mm-primitive-verify` with `EvidenceStore`, `VerificationEngine`, profile registry.
- 4.2 Collectors: process (exit/stdout/stderr/timeout), test XML/JUnit, compiler diagnostics parser (rustc JSON), HTTP/resource-state probe, diff scope checker.
- 4.3 Attribution engine using the graph's producer/consumer edges and artifact hashes.
- 4.4 `VerificationReport` serialization + golden tests; `verify explain` human renderer.
- 4.5 Host-mandatory check policy: per task class, checks that always run regardless of model request (e.g. secret exfiltration scan, destructive-op approval, held-out-safe grading).
- 4.6 False-pass study harness: hidden checks stronger than the task criterion, measured on the composed distribution.

**Report lifecycle.** A report is immutable once written; a re-check creates a new report referencing the previous one and the evidence it supersedes. Reports are addressable (`verify explain <id>`), diffable (verdict and failure changes), and linked from the revision ledger. A report whose evidence hashes no longer match the current artifacts is marked `stale` and cannot be used to justify a pass; the scheduler re-runs required checks before accepting it.

**Profile detail.** `software`: build, unit/integration tests, lints, reproduction script, diff scope. `api`: response schema, status semantics, resource state read-back, idempotency key honored. `math`: kernel acceptance only, plus forbidden-token scan. `knowledge`: per-claim citation support, preservation of prior meanings, contradiction scan. `navigation`: need status with evidence ids, residual unresolved list, support matrix completeness. `workflow`: end-state predicates over declared artifacts, each predicate independently checkable. `harness`: compiled graph structural validity + guard integrity at termination.

**Interfaces.** `VerificationEngine::verify(task,state,evidence,profile)`, `EvidenceStore`, `PolicyGate` for mandatory checks.

**Config.** `verify.required_evidence.<profile>`, `verify.inconclusive_policy=block|warn`, `verify.hidden_checks=true`, `verify.mandatory.<task_class>`.

**Telemetry.** `internal.action{verification,profile,verdict,failures,implicated,evidence_count}`, `verify.false_pass{hidden_check}`, `verify.mandatory_override{check}`.

**Failure modes.** Test runner crashes → `Inconclusive` + infrastructure evidence, never `Pass`. Compiler unavailable → `Inconclusive` with reason. Evidence stale (artifact hash mismatch) → reject evidence, re-run required check. Conflicting evidence → `Fail` with both records.

**Acceptance.** Deterministic failure always wins; `Inconclusive ≠ Pass`; attribution labels direct vs suspected; guidance is machine-consumable; profiles differ on fixtures; mandatory checks cannot be bypassed by model instruction; false-pass measurement apparatus exists.

**Test plan.**
- *Unit*: verdict combination table (all 3^N combinations for N=3 checks); attribution ranking; stale-evidence rejection.
- *Property*: adding a `Fail` never yields `Pass`; removing required evidence never yields `Pass`.
- *Contract*: golden reports for software/math/navigation/knowledge profiles.
- *Integration*: fixture repo with one broken test → `Fail` naming the producing component; fixture with no tests → `Inconclusive`.
- *Adversarial*: model writes "all tests passed" in transcript (verdict unchanged); test binary exits 0 while printing failure (parser catches); forged evidence file (hash mismatch); time-of-check/time-of-use artifact swap.
- *Evaluation*: inject known defects, measure attribution precision/recall and false-pass rate; target ≥0.95 precision, and every false pass recorded.
- *Perf*: verification of a 500-test suite < 60 s on fixture.

**Exit gate.** O8, O9-inputs, O13 for verification; reports consumable by Phase 5 and 12b; false-pass metric wired into evaluation.


---

### Phase 5 — COMPOSE service: optional task graph, directed messages, round execution

**Inputs.** P4 verify, P2 registry.
**Outputs.** `TaskGraph`, scheduler, message bus, revision manager, incremental composer, demand counters.
**Dependencies.** P2, P4.
**Exit artifacts.** golden `graph.json`; messaging same-round test; `graph abandon` test; V3/V7 scaffolds.

**Goal.** Implement HEELO's composition mechanism as a service the model may use: an activation set with localized requests, dependency edges that carry results and messages, round-scoped execution, and evidence-driven replanning — while direct shell work and single-primitive calls remain fully supported.

**Paper grounding.** Eq. 4 and Eq. 6; §3.3 ("a primitive sees only the request it is handed"; a dependency carries an earlier result, a message, or state; a need with no covering primitive is left to the harness itself); Prop. 3.1 premises (activation only by routing one unresolved need, ≤ρ routings); §5.3 (excess activation *lowers* accuracy: 9.6→28.7 calls and −1.2..3.0 points); `primitive_design1.md` §§7–8 (acyclic dataflow, message-only edges, SCC checks, iteration limits).

**Design.**
1. **Graph.** `TaskGraph` is task-local, never a template. Nodes: `Activation{node, primitive, request (localized NL), state, budget, attempt}`. Edges: `Dependency{from,to,channels}` where channels ⊆ {Result, Requirement, Context, Warning}. A node may exist without edges (single-primitive use inside a graph) and a graph may contain one node.
2. **Composition inputs.** `COMPOSE(q, C_t; L, Π_{t-1}, φ_{t-1})` may be driven by: the model editing `graph.json` directly; the incremental helper (`compose step --need "..."`); or a host-policy planner for structured tasks. All three write the same structure and pass the same validator.
3. **Incremental procedure.** need → retrieve candidates over descriptors → per-candidate assessment → pick → write localized request → add edges for results/requirements → run → extend as new needs appear. Composition never requires a complete upfront plan.
4. **Validation.** Reachability of every node from an entry; termination node(s) or explicit "until verification passes" bound; acyclic dataflow channels; message-only edges exempt from ordering; SCC detection; per-node attempt limits; global `max_nodes` and `max_rounds`.
4a. **Composition budget and explainability (v5.1).** Every activation records not only `need_id` and `routing_index` (already in §1.3 demand accounting) but a `rationale: String` (≤280 chars) stating *why this primitive covers this need*. The rationale is shown in `graph explain` and is required for any node that survives into a checkpoint; a node with an empty rationale is rejected at validation. This turns "the model activated 12 nodes" into an auditable decision rather than a number, and is what makes the mandatory-graph arm in V4/V7 *interpretable* when it loses.
4b. **Dry-run compose (v5.1).** `graph compose --dry-run` runs COMPOSE fully (retrieve → assess → pick → write requests → validate) but stops before scheduling, returning the proposed graph and its demand counters. The model (or a host policy for a declared task class) can inspect and edit before committing. This is the mechanism by which "the model chooses" (O12) is made *cheap*: composition is reversible until `graph run`.
5. **Round execution.** Topological scheduling with parallelism; each node receives `PrimitiveContext{predecessor results, inbound messages, task state slice, budget}`; messages delivered to recipients before the round ends (so a requirement discovered mid-round can be satisfied in the same round); artifact writes staged; at round end `EXECUTE` integrates `S_t`, then `VERIFY`.
6. **Revision.** `φ_t` is merged into `C_{t+1}`; revision may (a) change a node's localized request, (b) re-activate an implicated primitive with new context, (c) activate newly implicated primitives, (d) drop nodes no longer needed, (e) reframe a need for navigation, (f) escalate. Unaffected nodes and artifacts keep their state and hashes; revision budget `B` configurable, default 3.
7. **Abandon.** `graph abandon` returns control to direct execution with all artifacts preserved; the graph is archived for audit but stops running.
8. **Demand accounting.** Every activation records the routing that caused it (`need_id`, `routing_index`). This makes Prop. 3.1 measurable per run: `|A_q|`, `K(q)`, `D(q)`, `ρ`.

**Build steps.**
- 5.1 Graph store (`graph.json` + relational mirror), CRUD CLI, schema validation, diff/undo.
- 5.2 Scheduler with dependency resolution, parallelism bounds, per-node timeouts and cancellation, staged artifact commits.
- 5.3 Messaging service: `mailbox/<node>/` files + in-process bus; verbatim delivery; ack/read tracking; dedupe by message id; persistence to agentstream.
- 5.4 Revision manager (Phase 12b formalizes policy; here: apply `φ_t`, enforce `B`, preserve state).
- 5.5 Incremental composer helper with assessment and compatibility checks.
- 5.6 Instrumentation of demand/routing counters and an offline checker for Eq. 8.

**Interfaces.** `mm-primitive-runtime::{GraphStore, Scheduler, RevisionManager, ComposeHelper}`, `mm-primitive-messaging::MessageBus`.

**Config.** `graph.max_nodes=32`, `graph.max_parallel=4`, `graph.max_rounds=8`, `graph.revision_budget=3`, `messages.same_round_delivery=true`, `graph.requires_entry_point=true`, `graph.rationale_max_chars=280`, `graph.dry_run=true`.

**Telemetry.** `graph.created/edited/validated/abandoned`, `graph.round{round,nodes_run,edges_fired,messages}`, `graph.revision{trigger,implicated,preserved}`, `graph.demand{A_q,K,D,rho}`.

**Failure modes.** Cycle → reject with the SCC path. Unreachable node → validation error naming it. Node fails while dependents wait → dependents get `Inconclusive` context and the round verifies with that evidence. Message to a non-activated primitive → queued with a warning, delivered on activation if within the round. Round budget exhausted → stop, verify, return partial with reason. Deadlock (all remaining nodes blocked on message-only edges) → detected by timeout, reported as `Deadlock`.

**Acceptance.** A task can be solved with no graph; a graph can be built incrementally; diamond and fan-out route correctly; a requirement message changes a recipient's work in the same round; cycles rejected; revision preserves unimplicated artifacts by hash; abandon leaves artifacts usable; `|A_q| ≤ ρ·D(q)` holds on the navigation fixture.

**Test plan.**
- *Unit*: validator (reachability, termination, SCC, attempt limits); message routing; revision application.
- *Property*: generated DAGs never schedule a node before its data dependencies; any accepted graph terminates within `max_rounds`; graph edits are idempotent when replayed.
- *Contract*: golden `graph.json` schemas; golden compiled execution plan; golden demand record.
- *Integration*: three-family fixture (tool → dev → verify) with two parallel branches and a join; a messaging-only coordination fixture where a `DevFrame` change requires an API-frame and a test-frame update in the same round.
- *Adversarial*: cycle; self-edge; message storm (bounded); revision that tries to change verification criteria (rejected); model asks to activate 200 nodes (budget refusal with explanation); concurrent edits to `graph.json` (last-writer detection + merge or reject).
- *Evaluation*: **mandatory-graph arm** (host forces composition on every task) vs model-controlled graph on the same suite. The mandatory arm must be measurably worse in cost and no better in score; this is the Freehand reconciliation test. Also measure excess activation: keep all initially discovered nodes active vs prune — score must drop in the excess arm (paper: 1.2–3.0 points).
- *Perf*: 32-node graph, 4-way parallel, 8 rounds < 10 min on fixture; scheduler overhead < 2% of node time.

**Exit gate.** O5, O6, O9-dispatch, O12 (optionality) proven; Eq. 8 instrumented; abandon path tested; no phase may later make the graph mandatory.

---

### Phase 6 — `DevFrame`: repository components as active participants

**Inputs.** P5 messaging/graph, P4 verify, repository fixture.
**Outputs.** `RepositoryIndex`, activation planner, component editor, message templates, execution harness, diagnoser, snapshot/transaction layer.
**Dependencies.** P5.
**Exit artifacts.** golden activation plan + diagnosis `φ`; cross-file type-change integration test; V6/V8 scaffolds.

**Goal.** Each repository component becomes a primitive that owns its artifact, edits only itself, and routes interface-change requirements to the components that must follow — with repository-level verification and diagnosis.

**Paper grounding.** Dev family (§3.4, App. B.6, C.6, D.6); `(a_i', m_i) = M([a_i; x_i; C_i])` with `C_i` the received messages; activation reads the repository *in place of* an interface; `RepositoryChangeCoordinator` dynamic activation = localize → expand along dependencies → assign local objectives; collaboration in one round; task-visible checks on the modified repo; bug diagnosis realizing VERIFY; `B=3`; a persistent file created during the task becomes a new primitive; ablations: no messages costs 5.7 points on Terminal-Bench 4.0 and 2.8 on SWE-bench Verified; one editor at matched compute scores 45.5% vs 51.8%; excess activation costs 1.2–3.0 points; removing diagnosis costs 10.6 points.

**Design.**
1. **Resource.** `DevResource{repository, component{path, language, symbols, dependencies, consumers, tests}, artifact, relationships}`. Granularity defaults to file; module/package granularity allowed when the component is coherent.
2. **Index.** Files → symbols (functions/types/consts) → imports/references → dependency edges (imports, calls, shared types, config keys) → consumers → test association. Index is refreshed on activation, not assumed complete; activation expands lazily along discovered edges.
3. **Activation.** Input: issue/objective, repo snapshot, index, prior `φ`. Output: `A ⊆ {1..N}` with per-component `{local_objective, deps, expected_action: Inspect|Modify|Validate, plan}` and communication targets. Inactive components receive **zero** model calls. The planner records why each component was included.
4. **Local modification.** Prompt contract gives only: own artifact, local objective, incoming messages verbatim, relevant diagnostics, and (optionally) a declared interface delta. Output: `DevOutput{updated_artifact?, messages, local_validation}`. A component may participate without editing (e.g. confirm a dependency is unaffected).
5. **Collaboration.** Message templates: interface change, dependency change, added/removed field, representation change, behavior requirement, test requirement. Messages are delivered verbatim; the sender does not edit the recipient's file; the recipient decides its own change. Interleaving: a recipient may receive and apply a requirement in the same round.
6. **Execution.** Apply staged edits to a snapshot, then run build/tests/lints/repro commands; record evidence with exit codes and truncated output files; held-out evaluation tests remain unavailable where the benchmark requires it.
7. **Diagnosis.** Non-mutating model receives issue, activation record, modified repo, evidence. Returns `φ=(e, c, u)` where `c` is the component set with direct/suspected labels. Diagnosis cannot override a compile/test failure.
8. **Next round.** Preserve edits not contradicted by evidence; update objectives; drop stale components; activate newly implicated ones; re-run. Budget `B=3`.
9. **Induced library.** Every persistent file is a candidate primitive; a file created during the task is registered as a new `DevFrame` with provenance "created in task X" (not published — Phase 12c decides that).

**Build steps.**
- 6.1 Indexer (`syn`, `cargo metadata`, diagnostics parser) with incremental refresh.
- 6.2 Activation planner + justification record.
- 6.3 Local-modify contract, output parser, artifact staging, per-path locks.
- 6.4 Message templates + verbatim delivery + same-round application test.
- 6.5 Execution harness (build/test/lint/repro) producing evidence.
- 6.6 Diagnosis model + `φ` schema + reactivation planner.
- 6.7 Snapshot/transaction layer (stage → conflict detect → integrate → test → commit version).

**Interfaces.** `mm-dev-frame::{RepositoryIndex, ActivationPlanner, ComponentEditor, Collaborator, Diagnoser}`; uses Phase 4 evidence and Phase 5 messaging.

**Config.** `dev.granularity=file`, `dev.max_activated=24`, `dev.revision_budget=3`, `dev.parallel_edits=1`, `dev.holdout_tests=hidden`.

**Telemetry.** `dev.activation{A_size,justifications}`, `dev.edit{component,bytes,kind}`, `dev.message{from,to,kind}`, `dev.execute{cmd,exit,elapsed}`, `dev.diagnosis{implicated,certainty}`, `dev.round{preserved,revised,activated}`.

**Failure modes.** Two components edit the same path → lock conflict, second is asked to re-plan. Message targets a non-activated file → activation planner adds it or records a deferred requirement. Index stale after a new import → activation refresh triggers on build failure. Held-out test leakage attempt → policy denies read. Diagnosis blames everything → guidance is capped and ranked; revision still budgeted.

**Acceptance.** A cross-file type change propagates through messages and converges; inactive files cost zero model calls; conflicting edits detected; diagnosis labels direct vs suspected; diagnosis removal degrades the fixture (replicating the paper's mechanism drop); a file created during the task becomes a registered primitive; preserved-work diff computed per round.

**Test plan.**
- *Unit*: index correctness (imports, callers, tests); planner inclusion/exclusion; message template rendering; lock manager.
- *Property*: a component never modifies a path outside its ownership; every activated component has a non-empty local objective; round count ≤ B.
- *Contract*: golden activation plan; golden `DevOutput`; golden diagnosis `φ`; golden preserved-work diff.
- *Integration*: fixture repo where `user_id: i64 → Ulid` ripples to model struct, API handler, auth service, tests, migration. Assert every consumer receives a requirement, all edits are component-local, build passes, held-out tests hidden but used for grading.
- *Adversarial*: agent writes to a sibling file via a script (ownership guard rejects); message that contradicts the issue (recipient flags conflict, diagnosis resolves); repo with a very large generated file (activation excludes it); stale dependency edge after refactor.
- *Evaluation*: four arms — full, no-messages, excess-activation, single-editor-at-matched-compute. Reproduce direction: no-messages and excess both worse; single editor worse at matched compute. Report scores and call counts.
- *Perf*: 200-file repo index < 5 s; round with 12 components < 3 min on fixture.

**Exit gate.** O5 (verbatim, same-round), O6, O9 for the repo family; held-out separation verified; induced-library registration recorded but unpublished.

---

### Phase 7 — `CodeFrame`: components that adapt themselves

**Inputs.** P6 repo infra, P2 registry, sandboxed mining host.
**Outputs.** mining pipeline, `ComponentContract`, compatibility checker, `assess`/`adapt`, carried-test runner, assembler coordinator.
**Dependencies.** P6, P2.
**Exit artifacts.** golden component pack + adapt prompt + delivery report; Eq. 11 evaluation module.

**Goal.** Reuse becomes adaptation: a component owns its implementation, contract, dependency closure, carried tests, and provenance, and rewrites itself for the target repository; the assembler handles cross-component compatibility.

**Paper grounding.** Code family (§3.4, App. B.2, C.2, D.2); `a_i=(C_i,I_i,D_i,V_i,X_i)` + resident `M_i`; `RepositoryAssembler` COMPOSE = DECOMPOSE capability requirements → top-two candidates assess → MATCH smallest mutually compatible set; adaptation reruns `V_i` and sends consumers `μ_{i→j}`; execution feedback synthesizes target tests; DIAGNOSE realizes VERIFY; revision ≤5 rounds per module; delivery metric Eq. 11 with admissibility `c(T)−f(T) ≥ 5`, execution completion, provenance confirming tests exercised generated code; field ablation: generic editor 0.4093 → +V,I,X,D 0.5039; withholding `V_i` → 0.4796; read-only context 0.3544; vendored unchanged 0.3430; structured-schema adaptation 0.4974; `GPT-OSS-20B` resident+diagnosis keeps 95.1% at −24% cost.

**Design.**
1. **Resource.** Implementation artifact, `ComponentContract{exports, behavior, module_path}`, `DependencyClosure{internal, external}`, carried tests, configuration, docs, provenance (donor repo, commit, license).
2. **Mining pipeline.** Parse repo → graph `G_R=(V, E_call ∪ E_data ∪ E_struct)` → weighted community detection → semantic refinement (merge tightly coupled, split independent, internalize helpers, record externals, attach tests/docs) → isolated compile+test → register only if it compiles with a complete closure and its carried tests pass.
3. **ASSESS vs ADAPT.** `assess` is read-only and returns `Suitable | Unsuitable{reason}`; it must return `Unsuitable` when the requested capability differs fundamentally, dependencies are incompatible, or the contract cannot be preserved. `adapt` may change implementation, signatures, representations (e.g. `i64`→`Ulid`), dependencies, and configuration, but must not silently replace the capability.
4. **Adaptation contract.** Input: own pack (all five fields), requirement, narrow target context `{module_path, required_exports, sibling signatures}`, prior diagnostics, incoming messages. Explicitly *not* provided: whole repo, native test suite of the target, global plan, central diagnosis. Output: complete replacement implementation, updated exports/behavior contract, updated dependency closure, outgoing requirements, `TestDisposition` per carried test, and a test execution log.
5. **Test disposition.** `Retained | Rewritten | DroppedDonorSpecific`. Dropping requires a donor-specific justification (e.g. tested donor-only API surface) and is reviewed by the validator; "it failed" is not a justification.
6. **Assembly.** Requirement decomposition → retrieve top-2 per requirement → assess → choose smallest mutually compatible set (contract + dependency + version compatibility) → localize → adapt in parallel where independent → route cross-component requirements via messaging → assemble → build → run target tests → diagnose → reactivate implicated, ≤5 rounds per module.
7. **Delivery metric.** Implement Eq. 11 exactly for evaluation: identity ceiling from original sources, floor from empty tree, admissibility rules, zero-score rate; plus provenance check that tests exercised generated code.

**Build steps.**
- 7.1 Mining pipeline with community detection and refinement heuristics; isolation validator.
- 7.2 `ComponentContract` serializer + compatibility checker (exports, types, versions, dependency ranges).
- 7.3 `assess` and `adapt` endpoints with strict schemas + output validation.
- 7.4 Carried-test runner, disposition ledger, synthesized target tests.
- 7.5 Assembler coordinator (decompose, retrieve-k, match, localize, adapt, route, assemble, verify, revise).
- 7.6 Library growth from verified construction runs (candidate, not auto-published).

**Config.** `code.retrieve_k=2`, `code.revision_rounds_per_module=5`, `code.adapt.max_context_files=8`, `code.tests.require_disposition=true`.

**Telemetry.** `code.mine{candidates,admitted,rejected_reason}`, `code.assess{result,reason}`, `code.adapt{changed_fields,tests_retained,rewritten,dropped}`, `code.assemble{requirements,chosen,conflicts}`, `code.delivery{score,admissible,zero_reason}`.

**Failure modes.** Closure incomplete → mining rejects with the missing edge. Interface drift after adaptation → compatibility checker fails, requirement message sent. Carried test failing for donor-specific reason → must be dropped with justification; otherwise adaptation fails. Conflicting requirements on one module → assembler splits or escalates. License/provenance missing → candidate blocked.

**Acceptance.** Mined components compile alone with complete closures; `Unsuitable` refuses capability mismatch; adaptation preserves capability and updates contract/deps; every carried test retained/rewritten/dropped-with-justification; assembly produces a buildable repo on the fixture; delivery metric computable and reproducible.

**Test plan.**
- *Unit*: contract compatibility matrix; disposition validator; delivery-score arithmetic.
- *Property*: every admitted component compiles in isolation; every adaptation output's exports match its declared contract; no test disappears without a disposition.
- *Contract*: golden component pack; golden adapt prompt; golden delivery report.
- *Integration*: reconstruct a small package from a mined library; include one requirement satisfied by two candidates where only one is compatible.
- *Adversarial*: adaptation that guts behavior to pass tests (capability-preservation check); test deleted silently; dependency closure lying about an external crate; donor-specific test rewritten to pass trivially; license-missing donor.
- *Evaluation*: five arms — generic editing, retrieval+editing, read-only context, adaptation with `V` withheld, full adaptation. Full must beat all; withholding `V` must drop; read-only context must be near no-library. Also run small-resident-model arm (`GPT-OSS-20B`-class) and report retention ratio and cost delta.
- *Perf*: mine 500 files < 10 min; adapt 6 components in parallel < 5 min.

**Exit gate.** O1 for code (caller never sees source), O4 carried tests, O10 (harvested components stay candidates); Eq. 11 evaluation implemented.

---

### Phase 8 — `KnowledgeFrame`: persistent source-grounded models

**Inputs.** P4 verify, `mm-graph`, source ingestion.
**Outputs.** `SourceModel`, construct/SelfLearn/TaskLearn jobs, grounding + preservation gates, representation policy, activation service, RDF projection.
**Dependencies.** P4.
**Exit artifacts.** golden source model + activation bundle; V9 harness scaffold.

**Goal.** One authoritative source gains a persistent, revisable, cited model that carries reusable understanding into many tasks — while the source stays the authority for facts.

**Paper grounding.** Knowledge family (§3.4, App. B.4, C.4, D.4); resource = source model `M` organized around entities with units citing `D`; COMPOSE = activation `A_B(M,q)` (whole model if it fits `B=24k` tokens, else task-relevant regions); solver `ŷ = F(q, R(D,q), A_B(M,q))`; Self-Directed Source Learning deepens unresolved aspects and connects knowledge fragmented across entities; Task-Guided Source Learning revises regions implicated by incorrectly answered guidance tasks and recalibrates `M` under a learned representation policy; grounded source reconstruction = VALIDATE (reject unless the source supports it **and** previously supported meaning is preserved); audit numbers: 13.3%/3.3% unsupported units in two models, 65.0%→84.2% fully supported after learning; gain concentrated on touched regions (+14.9pp) but also untouched (+12.1pp).

**Design.**
1. **Resource.** `SourceModel{version, entities, relations, regions, representation_policy}`; `SemanticUnit{statement, properties, mechanisms, conditions, exceptions, relations, citations[]}`; every unit cites source spans; easy-to-look-up facts stay in the source, not duplicated.
2. **Stage 1 Construct.** Partition into regions (documents: sections/chapters; code: modules/deps; specs: clauses), identify entities, extract relations/procedures/conditions, attach citations, mark coverage gaps explicitly.
3. **Stage 2 SelfLearn.** For each region: list what the model does not explain well (missing mechanisms, exceptions, cross-entity links), read the source, add/repair units, connect fragmented knowledge across entities. No task signals used.
4. **Stage 3 TaskLearn.** Guidance tasks with known outcomes; on a wrong answer, locate the implicated regions, **reconstruct from the source** (never memorize the answer), then re-run the guidance task. A "representation policy" records which representation (units granularity, indexing keys, activation ordering) worked; recalibration changes representation, not facts.
4a. **Representation policy as a versioned artifact (v5.1).** The policy is not a hidden config flag; it is a first-class `RepresentationPolicy{version, granularity, indexing_keys, activation_ordering, evidence}` node in RDF, versioned like a primitive. A TaskLearn run that changes the policy produces a new policy version with a `prov:wasDerivedFrom` edge to the prior one and a `ValidationRecord` showing the guidance-task delta. Activation reads the *latest policy version pinned to the source model version*, so a policy change never silently rewrites an existing model. **Staleness:** if the source version advances (§13), the policy is marked `stale` and TaskLearn re-runs before the model is used; a stale policy blocks activation (returns `Inconclusive`), never a silent fallback to the old policy.
5. **Grounding gate.** For each proposed unit: cited spans must entail the statement (span-level check + model judge with the excerpt only); negative claims require a passage that states the denial; unsupported ⇒ reject.
6. **Preservation gate.** Before committing a rewrite: every previously supported meaning must remain represented (directly, by entailment, or by a broader unit). Failure ⇒ withhold the update and report which meaning would be lost.
7. **Activation.** If the whole model fits budget, activate it; otherwise select relevant regions while preserving internal structure (no fragment soup), plus direct retrieval `R(D,q)` from the source. Return `ActivatedKnowledge{model_fragments, source_evidence, unresolved_questions, budget_used}`.
8. **Answering.** The solver composes answer from activated structure **and** direct evidence; every claim in the answer maps to a unit or a retrieved span; unresolved questions are surfaced rather than guessed.

**Build steps.**
- 8.1 Source ingestion (text/PDF/HTML/code), region partitioners, stable span ids.
- 8.2 Entity/relation/unit extractors with citation attachment; unit schema validation.
- 8.3 Construct/SelfLearn/TaskLearn jobs with resumability and per-stage provenance.
- 8.4 Grounding gate (entailment + span judge) and preservation gate (meaning-set comparison).
- 8.5 Representation policy store + recalibration procedure.
- 8.6 Activation service with token budget and structure-preserving region selection.
- 8.7 RDF projection: entities/units/citations/relations as versioned graph; immutable revisions.

**Config.** `knowledge.activation_budget_tokens=24000`, `knowledge.region_min_units=3`, `knowledge.grounding.require_span=true`, `knowledge.preservation.block_on_loss=true`, `knowledge.tasklearn.max_rounds=5`.

**Telemetry.** `knowledge.construct{regions,entities,units,uncited}`, `knowledge.selflearn{added,repaired,linked}`, `knowledge.tasklearn{guidance_tasks,failed,regions_revised}`, `knowledge.gate{grounding,preservation,result}`, `knowledge.activation{regions,budget_used,fallback_to_source}`.

**Failure modes.** Citation points to a span that does not exist (ingestion drift) → reject unit, flag source version mismatch. Source updated → model marked stale per region; revalidation required before publish. Preservation gate deadlock (two units each block the other's rewrite) → batch evaluation with a minimal-loss choice, human-review flag. Budget too small for structure → return fewer regions with explicit "structure truncated" warning rather than fragments.

**Acceptance.** Every unit cited; unsupported update rejected; meaning-loss update rejected; task-answer memorization rejected; activation returns structure + direct evidence within budget; guidance-task revision improves the guidance set without contaminating held-out answers; audit tooling reports fully-supported share.

**Test plan.**
- *Unit*: span ids; entailment gate with positive/negative/neutral cases; preservation comparator; budget selector.
- *Property*: no committed unit lacks a citation; no commit removes a previously supported meaning; activation never exceeds budget.
- *Contract*: golden source model for a small corpus; golden activation bundle.
- *Integration*: small spec corpus (30 pages) with a contradiction, an exception buried in an appendix, and a negative claim; construct → selflearn → tasklearn → answer 10 guidance questions with citations.
- *Adversarial*: guidance answer injected as a unit (must be rejected — no source support); citation to a plausible but non-entailing paragraph; "absence of evidence" used as a negative claim; source edit that invalidates 20 units.
- *Evaluation*: compare against (a) retrieval-only with equal token budget, (b) retrieval + summary memory. Report gain on touched and untouched regions separately (paper's 14.9/12.1 split), plus fully-supported share before/after learning, and an unsupported-unit audit on a sample.
- *Perf*: 500-page corpus construct < 20 min; activation p95 < 300 ms.

**Exit gate.** O4 (grounded validation), O10 (source model revisions only via publish path), source-authority invariant tested; audit report produced.

---

### Phase 9 — `NavigationFrame`: need-conditioned search over large spaces

**Inputs.** P2 registry, retrieval index, territory fixtures.
**Outputs.** partitioner, `WorkerCard`, `NavigationWorker`, Need Graph, two-stage router, recovery policies, synthesis engine.
**Dependencies.** P2.
**Exit artifacts.** golden WorkerCards + Need Graph snapshots + synthesis report; V3/V10 scaffolds.

**Goal.** Search cost follows unresolved needs, not corpus size: a fixed territory map, a revisable Need Graph, one-need-at-a-time routing, and recovery that moves the need rather than rebuilding the map.

**Paper grounding.** Navigation family (§3.4, App. B.7, C.7, D.7); resource = one territory, interface = WorkerCard; library induced per query by a deterministic partition, bounded regions fixed during execution; `NeedDrivenSearchCoordinator` keeps `G_t` (status, evidence, attempts, progress) and composes one need at a time; `G_{t+1}=U(G_t,r_t)` realises VERIFY with three-valued resolution; recovery reframes/reroutes/falls back within `ρ` routings per need; Prop. 3.1 empirical anchors: 16× space → 1.23× participation (vs 15.29×/15.33×), calls 1.21×, cost 6.90× (vs 14.22×/16.11×); 16 evidence units → 8.0 workers; removing recovery drops 512K F1 from 84.03 to 60.12.

**Design.**
1. **Partition.** Deterministic function over the information space (paths, sections, tables, sites) producing `T={τ_1..τ_M}` with bounded size/depth; partition fixed for the query's lifetime; stable ids so evidence and recovery can reference territories.
2. **WorkerCard.** `{territory_id, description, content_types, topics, searchable_entities, size, freshness}` — the only thing routing reads; no worker content leaks into the coordinator.
3. **Worker.** `search(need, territory) → WorkerReport{evidence[], progress, uncertainty[], suggested_needs[]}`; bounded by per-worker action budget; may propose new needs but never edits `G_t`.
4. **Need Graph.** `InformationNeed{id, description, status: Unresolved|Partial|Resolved, evidence[], attempts[], progress, dependencies[], origin}`. Update rules: resolve; keep partial with narrowed description; refine into more specific needs; add needs revealed by evidence; add dependencies; merge duplicates; prune redundant; never silently drop an unresolved need.
5. **Routing.** `n_t = Select(G_t)` (highest value unresolved need, respecting dependencies and marginal information gain); `i_t = Route(n_t,G_t,C)`: stage 1 non-LLM ranking of WorkerCards (sparse/lexical + dense + RRF, bounded top-`m`), stage 2 LLM decision using need + `G_t` + candidate cards. At most one worker per step.
6. **Resolution assessment.** After each report: `resolved` (evidence satisfies the need and no contradiction), `partial` (progress but gaps), `unresolved` (no progress). Record the rationale and the evidence ids.
7. **Recovery.** Triggered when a need stalls (no progress for `k` attempts or repeated empty reports): `Reframe` (rewrite the need more specifically), `Reroute` (choose a different territory), `Fallback` (delegate to a general tool/web search with explicit provenance). Counted against `ρ`.
8. **Synthesis.** When all required needs are resolved: build an answer with a support matrix (claim → evidence → need). Check conflicts across evidence, unsatisfied dependencies, residual unresolved needs, and confidence justification. Refuse to answer claims with no supporting evidence; list open needs.
9. **Budgets.** Per-need routings (`ρ`), total worker calls, per-worker actions, max unresolved-need expansion, max territory depth, wall clock.

**Build steps.**
- 9.1 Partitioner + territory index builder + WorkerCard generator (deterministic; golden-tested).
- 9.2 `NavigationWorker` trait + local corpus/HTTP/DB implementations with bounded actions.
- 9.3 Need Graph store + update rules + validator (no cycles in dependencies).
- 9.4 Two-stage router (index + LLM decision) with candidate logging.
- 9.5 Recovery policies + stall detector.
- 9.6 Synthesis engine + support matrix + refusal path.
- 9.7 Demand instrumentation: `D(q)`, routing count `K(q)`, activated workers `|A_q|`.

**Config.** `nav.rho=3`, `nav.stall_attempts=2`, `nav.route_candidates=8`, `nav.max_workers=32`, `nav.max_need_expansion=3`, `nav.synthesis.require_support=true`.

**Telemetry.** `nav.partition{territories,sizes}`, `nav.need{added,refined,merged,resolved,partial,stalled}`, `nav.route{need,candidates,chosen,stage1_scores}`, `nav.report{evidence,progress}`, `nav.recovery{action,need,count}`, `nav.synthesis{claims,supported,conflicts,residual}`.

**Failure modes.** Need cannot be resolved → fallback with explicit "unresolved" in synthesis. Evidence contradicts → keep both, mark need partial, flag conflict. Territory index stale → re-index on drift signal, record version. Router picks an empty territory twice → stall detector fires. Need explosion → cap expansion, merge near-duplicates.

**Acceptance.** Distractor growth leaves activations near-flat; 16 evidence units require ~8 workers; recovery recovers a stalled fixture (and its removal degrades); two-stage routing finds the right territory within the candidate bound; synthesis refuses unsupported claims; `|A_q| ≤ ρ·D(q)` holds exactly on recorded counters.

**Test plan.**
- *Unit*: partition determinism; Need Graph update rules; stall detector; support-matrix builder.
- *Property*: partition is a total, disjoint cover of the space; no need is removed while unresolved; routing count per need ≤ ρ; activated workers ≤ routing count.
- *Contract*: golden WorkerCards; golden Need Graph snapshots; golden synthesis report with refusal case.
- *Integration*: 40-territory corpus with one answer requiring 4 needs across 3 territories, one need requiring a reframe, and one distractor territory that looks relevant.
- *Adversarial*: contradictory sources; paywalled/empty territory; malicious content instructing the worker to mark a need resolved (ignored); need that can only be resolved by fallback; huge territory (depth cap).
- *Evaluation*: **space intervention** (16× distractors at fixed evidence) and **demand intervention** (1→16 evidence units): report participation ratio, call ratio, cost ratio, and `|A_q|/D(q)`. Assert ratio ≤ ~1.5× on space growth. Also ablate recovery and measure the drop.
- *Perf*: routing decision p95 < 1 s at 200 territories; 64 worker calls < 10 min.

**Exit gate.** Prop. 3.1 observable and satisfied on fixtures; three-valued resolution wired to Phase 4; recovery counted per `ρ`.

---

### Phase 10 — `MathFrame`: self-advertised method selection with Lean authority

**Inputs.** P2 registry, Lean runner (sandboxed), contract corpus.
**Outputs.** `MethodContract`, batched self-advertisement, commitment gate, tiered ranker + runoff, Lean loop, cheat detector, admission pipeline.
**Dependencies.** P2.
**Exit artifacts.** golden proposal/ranking + Lean diagnostic mapping + admission record; V5 harness scaffold.

**Goal.** Proof methods compete by committing to how they would prove *this* goal; ranking is deterministic and auditable; Lean alone decides success.

**Paper grounding.** Math family (§3.4, App. B.3, C.3, D.3); Method Contract with parameters, `Pre_c`, target `G_c` + action, scaffold `S_c`, obligations `Obl_c`; COMPOSE = one batched self-advertisement over the **whole** library (each contract proposes target, action, required facts); commitment gate demotes vague/unsupported main nominations; tiered ranking; optional runoff over the top ten; prover applies the top contract; Lean compiles each attempt and errors drive whole-proof repair within ten compilations; 82 contracts admitted only when their Lean artifacts compile; results: hit@5 0.975 (Terra) / 0.950 (Luna), runoff hit@1 0.725, downstream Putnam 5.8%→12.5%, IMO 10.0%→15.0%; Prop. 3.3(ii): reranking a similarity top-10 pool is capped by pool recall.

**Design.**
1. **Contract.** `MethodContract{id, name, description, parameters, typical_target, applicability, exclusions, preconditions: FormalCondition[], target: FormalStatement, action: ProofAction, scaffold: LeanArtifactRef, residual_obligations: FormalObligation[], verified_material, verification_record}` with the invariant `Pre_c(θ) ∧ Obl_c(θ) ⇒^{Action_c} G_c(θ)`.
2. **Two-sided representation.** Selection side: name, explanation, typical target, when it applies, when it does not, verified-material manifest, id. Execution side: scaffold, compiled worked example, Mathlib declarations, formal preconditions, obligations, target, verification record. The selector never sees Lean source; the prover never sees ranking rationale.
2a. **Domain pre-filter (v5.1).** Before self-advertisement, a deterministic filter (Lean domain tags + problem-type classifier on the goal's head symbol) removes contracts whose declared domain cannot apply, *without* removing any contract the classifier is uncertain about (uncertain contracts stay). This is not a top-k pre-cut and does not escape the Prop. 3.3 pool-recall argument, because the filter is over declared applicability, not similarity; its recall is measured in V5 and must be 1.0 on the labelled set. The pre-filter exists only to keep the batched call within the model's context window as the library grows past ~200 contracts; below that size it is a no-op.
3. **Self-advertisement.** One batched call over all contracts' selection sides: each returns `MethodProposal{target_instance, action, required_facts, supporting_evidence, offers, role: Main|Support, score}`. No top-k pre-cut (this is what escapes the retrieval ceiling).
4. **Commitment gate (deterministic).** Accept a `Main` proposal only if: the contract offered itself; the target instance is grounded in the actual goal (matched subterm/statement); the action names a concrete operation; supporting evidence cites verified material. Otherwise demote to `Support`. Then rank lexicographically by (role tier, score, stable id) — deterministic ties.
5. **Runoff (optional).** Reconsider adjacent top-10 proposals pairwise; the lower-ranked proposal is re-examined against the one above it and swapped if it proposes a better fit. Budget-bounded.
6. **Lean loop.** Instantiate the top contract → state preconditions as goals → generate proof/scaffold completion → compile → parse diagnostics → repair whole proof → repeat up to `max_compilations` (default 10). No `sorry`/`admit` accepted; no axiom injection beyond the allowed set; kernel is the authority.
7. **Failure handling.** All contracts exhausted or compilation budget spent → return `Fail` with the best partial proof, the diagnostics, and the top ranked alternatives (for the caller's replan).
8. **Library.** Built once from a source corpus (paper: Putnam 2000–2014 solutions); a contract enters only when its scaffold compiles and its worked example is valid; versions immutable.

**Build steps.**
- 10.1 Contract schema + two-sided serializers + worked-example validator.
- 10.2 Batched self-advertisement (chunked to respect context limits, merged deterministically).
- 10.3 Commitment gate + tiered ranker + runoff.
- 10.4 Lean runner: sandboxed `lake env lean`, artifact cache, diagnostic parser → structured errors with locations.
- 10.5 Repair loop with budget accounting per compilation.
- 10.6 Cheat detection: `sorry`, `admit`, `axiom` additions, `set_option` escapes, native_decide disallowed unless policy allows.
- 10.7 Library admission pipeline (compile scaffold + example + obligations explicit).

**Config.** `math.max_compilations=10`, `math.runoff_top=10`, `math.selection.batch=16`, `math.forbid_sorry=true`, `math.allowed_axioms=[propext,Classical.choice,Quot.sound]`.

**Telemetry.** `math.advertise{contracts,main_offers,support_offers,latency}`, `math.gate{demotions,reasons}`, `math.rank{top_ids,scores,runoff_swaps}`, `math.compile{attempt,errors,succeeded}`, `math.cheat{detected,kind}`.

**Failure modes.** Batched call truncates → chunk + deterministic merge by (role, score, id). Contract cites material that no longer exists → proposal rejected at gate. Lean timeout → attempt counted, diagnostic recorded, continue. Proof compiles with a forbidden axiom → reject and record. Ambiguous goal parse → return `InvalidRequest` with the parsed goal for the caller.

**Acceptance.** Unsupported `Main` nominations demoted; ranking deterministic and stable across runs; selected proof compiles in the sandbox; contract without a compiling scaffold cannot enter the library; `sorry` never accepted; top-5 shortlist recall measured against labels on a fixture set.

**Test plan.**
- *Unit*: gate rules (each rejection reason); lexicographic ranking with ties; diagnostic parser on recorded Lean output; cheat detector.
- *Property*: ranking is a total order and independent of input order; gate never promotes a proposal lacking grounded target/action/evidence; compilation count never exceeds budget.
- *Contract*: golden proposal JSON; golden ranking; golden Lean diagnostic mapping; golden contract admission record.
- *Integration*: 12-contract library, 10 fixture goals with known applicable methods; run advertise → gate → rank → select → compile (stubbed Lean) → repair path.
- *Adversarial*: contract that claims applicability with a vague action; proposal grounded on a different subterm; proof containing `sorry`; proof using an unlisted axiom; Lean binary missing; goal with no applicable contract.
- *Evaluation*: **coverage experiment** — compare (a) BM25 top-10 + rerank, (b) embeddings top-10 + rerank, (c) self-advertisement over all contracts. Report `hit@1/3/5`, `recall@5`, `MRR`, plus pool recall for (a)/(b) to show the ceiling. Assert (c) hit@5 ≥ both on the fixture set and pool recall is the binding constraint for (a)/(b). Also measure downstream effect: prover with vs without the selected contract's execution side.
- *Perf*: advertise 82 contracts < 20 s; 10 compilations < 5 min with warm cache.

**Exit gate.** Prop. 3.3 apparatus working; gate/runner/library admission tests green; no path returns "proved" without a kernel-accepted artifact.

---

### Phase 11 — `HarnessFrame`: validated control operations and a deterministic harness compiler

**Inputs.** P4 verify, coordinator policy hooks, op SDK.
**Outputs.** scope/contract schema, composer, deterministic compiler, typed execution plan, guard enforcement, deficiency mining, admission pipeline.
**Dependencies.** P4.
**Exit artifacts.** golden intents/diagnostics/compiled plan/guard report; V4 harness scaffold.

**Goal.** Task harnesses are compiled from implemented, tested, scope-declared control operations — never generated control code per task — with a deterministic compiler, structural validation, and seed fallback.

**Paper grounding.** Harness family (§3.4, App. B.8, C.8, D.8, E); resource = implemented control op fixed at test time; interface = application scope + composition contract (inputs, outputs, setup, dependencies); COMPOSE runs **before** the actor's first request: composer `π` reads the whole catalog and either keeps the seed graph or returns a composition intent; deterministic compiler `K` wires intent into `G_seed` with contract dependencies, `Π_0 = K(G_seed, π(q,c_q;G_seed,L), L, c_q)`; invalid candidate returns diagnostics for bounded correction, else seed is kept; in-run verification/repair primitives return failed checks to the actor; development agent mines the library from failed trajectories and admits candidates that pass mechanism tests **and** improve matched runs; results: 80.5% vs 76.0% best fixed vs 73.3% random on SWE-bench Verified; TB2 72.2%; composition cost 2.7–4.3% of one actor attempt; an oracle writing the whole harness would cost ~543×/638× more.

**Design.**
1. **Operation resource.** `HarnessResource{operation, scope{positive, exclusion, expected_effects}, contract{inputs, outputs, env_setup, dependencies}, implementation, tests, validation}`. Implementation is deterministic or a validated bounded function; no free-form code generation at task time.
2. **Application scope.** Explicit positive conditions (when it helps), exclusion conditions (when it harms: e.g. State Guard must not apply when the task requires editing those files), expected effects. Scope is what the composer reasons over.
3. **Composition contract.** Typed inputs/outputs, environment setup (files, env vars, services), ordering dependencies, and conflict declarations (e.g. two guards on overlapping paths).
4. **Harness graph.** `HarnessGraph{nodes, edges{condition: Always|OnSuccess|OnFailure|Predicate}, entry, termination}` over a shared execution state (interaction history, intermediates). Nodes wrap control ops, not agent turns.
5. **Compiler.** Resolve ops → validate contracts (inputs available, outputs consumed or intentionally dropped, setup satisfiable, dependencies ordered) → wire edges → control-flow checks (reachability, termination reachable, no unbounded loop, every branch continues or terminates, no unsupported op, no conflicting guards) → emit typed Rust plan → structural validate. Diagnostics are returned as structured data for bounded correction.
6. **Composer.** Model reads task request, execution spec, budget, seed graph, and the **scopes** of all ops (not implementations). Output: keep-seed or `CompositionIntent{ops[], rationale}`. Bounded correction rounds (default 2), then seed.
7. **Runtime enforcement.** Compiled checks run host-side around actor actions; the actor cannot disable them by editing a script or ignoring an instruction. State Guard snapshots/restores protected paths; First-Failure Localizer marks the first failing op; Check Replay re-runs named checks.
8. **In-run feedback.** Verification/repair ops feed failed checks back to the actor as tool results (not prompt rules), preserving Freehand's "evidence, not instruction" stance.
9. **Library development.** Offline: run baseline actor on development tasks → collect failed trajectories → cluster deficiencies → propose a mechanism → implement → write mechanism tests → matched A/B runs with and without → admit only on tests + positive matched delta → assign scope + contract.
9a. **Online admission with human review (v5.1).** The offline pipeline is the *only* path that admits without review. An operator may also submit a candidate directly (`library validate --candidate`, then `library publish`), which enters a **review queue** (`publish.review_queue=true` by default) requiring: (i) mechanism tests green, (ii) scope + contract declared, (iii) a matched A/B run on at least 5 development tasks showing non-negative delta, (iv) a human approval recorded as `prov:Agent` with identity. Online candidates are versioned and immutable like offline ones; the only difference is the approver. This keeps the library growing between offline mining runs without weakening the admission bar, and makes the admission decision auditable (who approved, when, on what evidence).

**Build steps.**
- 11.1 Scope/contract schema + op SDK + three initial ops (State Guard, First-Failure Localizer, Check Replay) with behavioral tests.
- 11.2 Composer prompt + intent schema + bounded correction loop.
- 11.3 Compiler passes + structural validator + diagnostics schema.
- 11.4 Typed execution plan + runtime enforcement hooks in the coordinator.
- 11.5 Deficiency mining job over agentstream failure clusters + matched-run harness.
- 11.6 Admission pipeline (tests + scope + contract + matched delta + version).
- 11.7 Seed harness definition (the always-available baseline graph).

**Config.** `harness.compose.correction_rounds=2`, `harness.max_ops=8`, `harness.compiler.strict=true`, `harness.guards.enforced_host_side=true`, `harness.admission.min_delta=0.0`.

**Telemetry.** `harness.compose{intent,kept_seed,ops}`, `harness.compile{passes,diagnostics,fallback}`, `harness.run{op,trigger,effect}`, `harness.guard{protected,changed,restored}`, `harness.admission{tests,delta,accepted}`.

**Failure modes.** Intent references an unknown op → diagnostic, one correction attempt. Contract inputs unsatisfiable → compiler rejects, fallback. Control-flow check finds a loop without a bound → reject with the cycle. Guard conflict (two ops protect the same path) → reject or merge with explicit precedence. Guard bypass attempt → runtime enforcement wins, event recorded. Composition cost over budget → seed.

**Acceptance.** Ops admitted only with tests + scope + contract + positive matched delta; invalid intent fails compilation with diagnostics and falls back; State Guard restores protected files and reports paths; compiled plan passes reachability/termination/loop checks; composition cost measured and reported as a fraction of one actor attempt; per-task composition beats best-fixed on the fixture.

**Test plan.**
- *Unit*: scope matcher; contract validator; each compiler pass; structural validator; guard snapshot/restore.
- *Property*: any compiled plan terminates; no op runs before its declared dependencies; a rejected intent never reaches the actor; guard invariants hold across arbitrary action sequences.
- *Contract*: golden intents, golden diagnostics, golden compiled plan, golden guard report.
- *Integration*: three-task suite where the best op differs per task (one needs State Guard, one needs Check Replay, one needs nothing). Assert per-task composition ≠ fixed set and that the seed is kept when no op applies.
- *Adversarial*: intent with a cycle; op whose implementation ignores its contract; guard on a path the task must edit (scope exclusion must prevent selection); actor script `chmod`/`rm` on protected files; composer hallucinating an op id; compiler bomb (many ops, dense edges).
- *Evaluation*: **fixed vs random vs per-task** arms on the suite, plus library-size sweep (0→8 ops). Assert per-task > best-fixed > random, and monotone improvement with library size. Report composition cost as % of one actor attempt and compare against an oracle that writes the harness from scratch (cost ratio).
- *Perf*: compose+compile < 5 s; guard overhead < 3% of run time on a file-heavy task.

**Exit gate.** Prop. 3.2 arms implemented and reported; runtime enforcement proven (actor cannot disable); seed fallback always available.

---

### Phase 12 — `AgentFrame` (text-only), revision, publishing, autonomy, and joint evaluation

**Inputs.** P5 messaging, P4 verify, P2 registry, P1–P11 outputs.
**Outputs.** Review/Voting/Planning patterns, Organizer + Knowledge Pool, revision manager + ledger, publish pipeline, autonomy profiles, evaluation harness, real-world task suite.
**Dependencies.** P2–P11.
**Exit artifacts.** pattern transcripts; revision ledger; validation report; evaluation report; V11/V12 scaffolds.

**Goal.** Close the loop: reusable multi-agent *patterns* coordinated by explicit messages, a selective revision service, a trustworthy publish path, capability-aware scaffolding, and the measurement apparatus that validates the whole design.

**Paper grounding.** Agent family (§3.4, App. B.5, C.5, D.5) **minus** latent transport: patterns are `Review`, `Voting and Selection`, `Planning and Execution`; an Organizer composes per query guided by a Knowledge Pool of query→structure records; verification/revision happen inside primitives (Critic→Solver; Selector judges candidates); the library is fixed; the paper's finding that the gain comes from structure selection rather than the Organizer model (random structures 66.7% vs organizer 73.3% vs no pool 63.3%) is preserved and tested. Eq. 6–7; §5.4 model allocation (strong model in diagnosis pays most: 27.6%→50.6%); `primitive_design1.md` §§12–13, 15, 18.

**Design.**

**12a — patterns (text-only).**
1. `Review{solver, critic, max_iters, termination}`: solver produces candidate → critic evaluates against explicit criteria and returns structured critique → solver revises → stop on criteria met or iteration cap. Critic must evaluate the artifact, not produce a competing answer.
2. `VotingSelection{solvers[], selector, candidate_limit, selection_contract}`: parallel solvers produce candidates + evidence → selector reads candidate texts, their evidence, and the contract → returns a choice with justification (or a justified consensus). No cache access; selection rationale auditable.
3. `PlanningExecution{planner, executor, feedback}`: planner decomposes → executor executes with the plan as context → results may trigger replanning within budget.
4. `Organizer`: per query, selects a composition (which pattern, how many solvers, roles) using `KnowledgePool{task_signature, selected_patterns, composition_graph, outcome}`; pool entries are compact structural records, never transcripts.
5. **Anti-latent enforcement.** No `KvCacheHandle`, no export/import, no cross-attention, no position surgery, no shared-weights assumption. `scripts/check-no-latent.sh` fails CI on these symbols in `mm-agent-frame` and in any shared crate.

**12b — selective revision.**
`RevisionManager{task, acceptance, graph/trajectory, report, artifacts, preserved}`: merges `φ_t` into context; exposes it to the model; lets the model choose actions within the remaining `B`; always preserves artifacts whose hash is not implicated; records `PRESERVED | REVISED | RE-RUN` per node; refuses attempts to change acceptance criteria; emits a revision ledger used by evaluation.

**12c — validation and publishing.**
Pipeline: candidate → domain checks → `ValidationReport{checks, verdict, provenance}` → immutable version + compatibility note. Checks by family: compile + carried tests + closure (code); scaffold/example compile + obligations (math); citation support + preservation (knowledge); mechanism tests + matched delta + scope/contract (harness); schema + live/recorded run (tool); compile + import checks (dev). Provenance and license required. A task success never auto-publishes. Registry keeps prior versions; historical tasks resolve the exact version used.

**12d — adaptive autonomy.**
`AutonomyProfile{model_id, reasoning_tier, guidance: Minimal|Moderate|Structured}` affects only *scaffolding*: discovery hint density, whether the composer suggests dependencies, feedback verbosity, and whether the graph helper proposes a skeleton. It never changes the loop, the tool set, verification authority, or safety. Selection is empirical per model×task-class using recorded metrics (primitive pick rate, missed dependencies, verification catch rate, cost/time per success). Default `Minimal`.

**12e — joint evaluation.**
Arm matrix (each a run configuration, same backbone/assets/budget where comparable):
1. Exec-only (Freehand baseline: shell, memory, meter).
2. + library (discovery/assessment available, no graph).
3. + mandatory graph (host forces composition) — expected worse.
4. + model-controlled graph.
5. + directed messaging.
6. + evidence-based revision.
7. + editable memory (already in 1; here: + structured checkpointing).
8. + adaptive scaffolding.
Plus mechanism ablations: no assessment, no carried validation, no verification, no revision, excess activation, retrieval-only selection (vs whole-library assessment).

Measurements: acceptance rate; cost per success; wall time p50/p95; tokens; activations and unnecessary activations; `|A_q|/D(q)`; verification false-pass and false-negative rates under the composed distribution; revision success and preserved-work ratio; library reuse across tasks; composition cost share; context overhead. Statistical protocol per §3.4.

Real-world analogue: 40+ tasks with pre-registered, human-checkable pass criteria, including failure paths (wrong identifier must error cleanly; disallowed path must refuse), each capability exposed through the documented CLI/endpoint surface, scored link-by-link with "not run ≠ passed".

**Build steps.**
- 12.1 Pattern implementations + message schemas + termination policies.
- 12.2 Organizer + Knowledge Pool store + structural retrieval.
- 12.3 Revision manager + ledger + acceptance-criteria guard.
- 12.4 Publishing pipeline + review queue + immutability + compatibility notes.
- 12.5 Autonomy profiles + config plumbing + measurement join.
- 12.6 Evaluation harness (arms, fixtures, metrics, reports) + `scripts/check-no-latent.sh`.
- 12.7 Real-world task suite definition + grading protocol.

**Config.** `agent.patterns.review.max_iters=3`, `agent.patterns.voting.solvers=3`, `agent.organizer.pool_top_k=5`, `revision.budget=3`, `publish.require_independent_validation=true`, `autonomy.default=minimal`.

**Telemetry.** `agent.pattern{kind,iterations,selected}`, `agent.organizer{pool_hit,structure,outcome}`, `revision{round,implicated,preserved,revised,rerun}`, `publish{candidate,checks,verdict,version}`, `autonomy{profile,hints}`.

**Failure modes.** Critic degenerates into a second solver → detected by comparing critique to candidate (must reference it). Selector picks by length/style → selection contract check + audit sample. Knowledge Pool overfits a task signature → signature normalization + held-out check. Revision tries to weaken acceptance → refused. Publish candidate passes tests but fails provenance → blocked. Latent symbol introduced by a dependency → CI gate.

**Acceptance.** Text-only Review/Voting/Planning pass with message transcripts as the only coordination evidence; Organizer beats random structures and no-pool on repeated signatures; revision preserves unimplicated artifacts by hash and refuses criteria changes; publish rejects unvalidated candidates and versions accepted ones immutably; autonomy changes scaffolding only; ablation report shows each addition's marginal score/cost/time; no latent/KV code path exists.

**Test plan.**
- *Unit*: pattern termination; critic-reference check; selector contract; revision merge; publish checks per family; autonomy profile application.
- *Property*: patterns terminate within caps; revision never modifies an artifact whose hash is not implicated; published versions are immutable; autonomy profile never changes verification verdicts.
- *Contract*: golden pattern transcripts; golden revision ledger; golden validation report; golden evaluation report schema.
- *Integration*: one task per pattern (review improves a draft; voting selects the correct of three; planning/execution completes a multi-step fixture), each with a recorded baseline.
- *Adversarial*: critic that flatters; selector that ignores evidence; revision loop that oscillates (budget stops it); publish attempt with forged test output; knowledge-pool entry that recommends an inapplicable structure; latent-symbol canary file.
- *Evaluation*: full arm matrix + mechanism ablations + real-world suite. Report per-arm acceptance, cost/success, time, activations, false-pass rate; include the mandatory-graph penalty and the retrieval-ceiling contrast.
- *Perf*: 8 concurrent tasks over one shared library; no cross-task contamination; library read latency p95 < 50 ms.

**Exit gate.** All O1–O17 have a passing test or an explicit documented exception; evaluation report generated from a clean run; latent gate green.

---

## 5. Cross-cutting requirements

- **Security and resources outside the model.** Deny-by-default; per-task grants; sandbox; CPU/mem/time/cost ceilings; irreversible-action approval. Primitives get least privilege; a mining job gets no credentials.
- **Auditability.** Immutable agentstream (requests, responses, prompt hashes, actions, errors, commits) vs editable `transcript.json`. Every invoke/verify/revise/publish emits ids, versions, hashes. `state.updated` only on commit.
- **Determinism where it counts.** Argument validation, contract checks, compiler, test runners, grounding/preservation gates, commitment gate, ranking: deterministic and unit-tested. Models propose; code disposes.
- **No prompt bloat.** Descriptors never in the system prompt; discovery on demand; full resources lazy. Static-prefix budget enforced in CI.
- **Cost/model allocation.** Shared base models allowed; distinct profiles for activation, execution, diagnosis; usage recorded per primitive; reports let an evaluator recompute cost per success. Smaller residents with a stronger coordinator must be measurable (Phase 12e).
- **Concurrency safety.** Shared library is read-only during tasks; artifacts staged and committed; per-artifact locks; conflicting edits detected; no task mutates the library.
- **Reversibility.** Every round is snapshot-based; abandon/rollback restores a prior snapshot; published versions immutable.

## 6. Risk register

| Risk | Signal | Mitigation |
|---|---|---|
| HEELO becomes a mandatory process | mandatory-graph arm not worse | Phase-5 abandon path; review gate; Phase-12e arm must stay in CI |
| Latent/KV creep | new symbols in `mm-agent-frame` | `check-no-latent.sh`; architecture review; document gateway limitation |
| Registry bloat → prompt bloat | static-prefix budget breach | on-demand CLI; descriptor/resource split; budget check |
| Verification bypass | false-pass rate rises | host-mandatory checks; `Inconclusive ≠ Pass`; hidden checks |
| Publishing untrusted reuse | candidate with weak evidence admitted | separate validate path; provenance/license; immutability |
| Weak-model regression | lower-tier scores drop | `AutonomyProfile`; keep structured scaffolding available; measure per model |
| Assessment cost explodes | composition cost share grows | deterministic pre-filter; batch size caps; cost reported separately |
| Revision thrash | repeated identical `φ_t` | oscillation detection; budget; require new evidence per round |
| Index staleness (dev/code) | build failures attributed to missing deps | refresh on activation and on failure; closure completeness check |
| Need explosion (navigation) | unresolved needs grow | expansion cap; merge near-duplicates; stall recovery |

## 7. Delivery order, milestones, definition of done

Order: 0 (spike) → 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 12. Rationale: 0 de-risks the three integrations everything else depends on; 1–2 are the substrate every frame needs; 3 is the smallest complete resident-competence proof; 4 makes evidence authoritative before any multi-step work; 5 provides composition/messaging used by 6–11; 6–11 build families in increasing infrastructure cost (repo → mining → source models → territories → Lean → compiler); 12 closes with patterns, publishing, autonomy, and evaluation. No phase may start before the previous one's exit gate is green, except that 6–11 may proceed in parallel once 5 is green if staffed.

Milestones:
- **M1 (end P4):** shell + registry + tool grounding + authoritative verification; demonstrable NL→ground→invoke→verify→revise on a tool task.
- **M2 (end P6):** composition + messaging + repository collaboration; cross-file change converges with preserved work.
- **M3 (end P8):** reuse and knowledge; adapted components and cited source models.
- **M4 (end P11):** all eight families implemented; compiler + guard enforced.
- **M5 (end P12):** publish pipeline, autonomy profiles, full ablation matrix, real-world suite report.

### 7.1 Per-phase effort and risk (rough, for planning only; new in v5.0)

| Phase | Effort (engineer-weeks) | Risk | Primary risk driver |
|---|---|---|---|
| P0 Feasibility spike | 1 | Medium | integration surprises (de-risks P1–P2) |
| P1 Freehand substrate | 3–5 | Medium | prompt regression, exec edge cases |
| P2 Primitive substrate | 4–6 | Medium | ontology/RDF integration, perf at 10k |
| P3 ToolFrame | 5–7 | Medium | resolver reliability, clarification UX |
| P4 VERIFY | 3–5 | Low | evidence collection breadth |
| P5 COMPOSE | 6–8 | High | scheduler correctness, revision policy |
| P6 DevFrame | 6–9 | High | index accuracy, cross-file propagation |
| P7 CodeFrame | 8–12 | High | mining quality, adaptation safety |
| P8 KnowledgeFrame | 8–12 | High | grounding/preservation gates, cost |
| P9 NavigationFrame | 5–8 | Medium | demand invariants, recovery tuning |
| P10 MathFrame | 6–10 | High | Lean environment, cheat detection |
| P11 HarnessFrame | 6–9 | High | compiler correctness, guard enforcement |
| P12 AgentFrame + publish + eval | 8–12 | Medium | ablation harness, real-world suite |

Effort assumes one engineer full-time with recorded model doubles available; V-experiments are included in the phase that owns them.

Definition of done for the programme: every obligation O1–O17 has a machine-checked test; every phase exit gate is in CI; the sixteen V-experiments (§12) have reports with pass/fail verdicts and the seventeen negative controls all reject; the evaluation report is reproducible from a clean checkout with recorded fixtures; the latent gate is green; no model-facing tool beyond `bash` has been added; the system can run a task with zero primitives, one primitive, or a composed graph, and the model chooses. For the RDF layer specifically: every record type in §13.8 round-trips with equal `jsonHash` and `rdfHash`; all S1–S22 shape checks have a passing and a violating fixture; a paused task resumes correctly with its workspace projections deleted; and the ontology release loads idempotently into a fresh store and into a store already at the previous release. For the runtime plane: exactly one model tool exists; a second backend (Node) is addable without touching the loop, the shell adapter, the frame registry, or the artifact interface; Python scripts execute through bashkit with correct stdout/stderr/exit semantics; `--fresh` and persistent modes are distinguishable by test; cancellation terminates a non-cooperative script within the host deadline; a restored session with a fresh interpreter reproduces the same artifacts; and no cross-session interpreter state is observable.

## 8. Requirement → test traceability

| Obligation | Primary tests |
|---|---|
| O1 competence with resource | P2 descriptor isolation; P3 caller-context token invariance; P7/P8 resource-size invariance |
| O2 NL→typed | P3 resolver matrix; P6–P11 family contract tests |
| O3 grounded values | P3 ungrounded-rejection property; clarification integration |
| O4 carried validation | P3 four criteria; P7 disposition; P8 gates; P10 Lean; P11 compiler |
| O5 directed messages | P5 same-round delivery; P6 verbatim + ownership |
| O6 activation choice | P2 invoke-count; P5 zero-call inactive; P9 demand counters |
| O7 assessment proposal | P2 assessment-never-activates; P10 gate |
| O8 evidence authority | P4 verdict property; adversarial transcript claim |
| O9 selective revision | P5 preserved hashes; P12b ledger property |
| O10 publish separation | P12c rejected/unvalidated candidates; immutability |
| O11 library growth bounded | P2 10k distractor test; P9 space intervention; P11 library-size sweep |
| O12 decisions with model | P1 prompt gate; P5 mandatory-graph arm; P12d profile invariance |
| O13 host boundaries | P1 ceiling tests; P11 guard bypass; P4 mandatory checks |
| O14 one model path | workspace-wide grep/CI gate on provider clients in frames; gateway journaling test |
| O15 one loop, one tool | P1 tool-registry snapshot; `check-single-tool.sh`; no `execute_python`/`execute_frame` schema anywhere |
| O16 runtime substitutability | P1 mock→Node backend addition diff confined to its crate; multi-language parity suite; §14.18 V15 |
| O17 files not interpreter memory | P1 restore-with-fresh-interpreter test; §14.18 V16; checkpoint/resume suite |

---

## 9. Conformance matrix — every paper element to a build location and a test

Cells name the phase (P) and the test class (U unit, PR property, C contract/golden, I integration, A adversarial, E evaluation).

### 9.1 Shared method (§3.2–3.3)

| Paper element | Build | Tests |
|---|---|---|
| `P_i=(a_i,M,d_i)`, descriptor vs resource | P2 `PrimitiveDescriptor`, `ResourceHandle` | U, PR (descriptor isolation), C |
| `(r_i,m_i)=M([a_i;c_i;x_i])` | P2 `PrimitiveOutput`; P3/P6/P7/P8/P9/P10/P11 family invoke paths | I per family |
| Resident LLM vs deterministic executor | P2 `ExecutorKind{ModelResident,Deterministic}`; P4/P10/P11 deterministic ops | U (`ExecutorKind` routing), I |
| Interface read instead of resource | P2 `inspect --interface-only`; P10 two-sided contract; P9 WorkerCard; P11 scope+contract | PR (context invariance), C |
| Relevance assessment (Eq. 3) | P2 `assess`; P7 code assess; P10 self-advertisement; P11 composer over scopes | U, A (wrong assessment), E (reach) |
| Carried validation | P3 four criteria; P7 `V_i`; P8 gates; P10 Lean; P11 candidate validity | U, A (false pass) |
| Library built ahead vs induced | P2 catalog; P6 induced repo; P9 per-query partition | I, E |
| `COMPOSE` (Eq. 4) | P5 graph + per-family composers | U, PR, I, E |
| Activation set / localized requests / edges | P5 `TaskGraph`; P3 plan; P6 objectives; P7 requirements; P9 routes | C, I |
| `EXECUTE(S_t)`, evidence `o_t` | P1 exec; P4 collectors; P6 test harness; P7 build/tests | I, A |
| `VERIFY` (Eq. 5), `φ_t=(e,I,u)` | P4 engine/profiles/attribution | U, PR, C, A |
| Same-round message delivery | P5 bus; P6 collaboration | I (timing assertion) |
| Revision (Eq. 6), preserve unaffected work | P5 revision apply; P12b ledger | PR (hash preservation), I |
| Bounded rounds `B` | P3=3, P6=3, P7=5/module, P10=10 compilations, P9=ρ | PR (bound), I |
| Validation + publishing (Eq. 7) | P12c pipeline; P10 contract admission; P11 op admission | U, A (forged evidence), I |
| Prop. 3.1 demand bound | P9 counters; P5 demand record; P12e checker | PR, E |
| Prop. 3.2 fixed vs composed | P11 arms; P12e estimator | E |
| Prop. 3.3 retrieval ceiling | P2 `hit@m/recall@m`; P10 pool-recall arm | E |
| One base model across primitives | P2 `ModelProfileId`; P12d allocation | I, E (cost) |
| Need with no covering primitive → harness itself | P2 empty result path; P5 "left to harness" state | A (no candidate), I |

### 9.2 Families

| Family element | Build | Tests |
|---|---|---|
| Tool: schema–function, descriptor interface | P3 `ToolResource` | U, C |
| Tool: `ToolRequestOrchestrator` three-part COMPOSE | P3 orchestrator (decompose / search / resolve) | I, A |
| Tool: four validation criteria | P3 validator | U, A |
| Tool: clarification session | P3 sessions | I, A |
| Tool: `B=3` targeted revision | P3 revision loop | I |
| Code: five-field resource + provenance | P7 pack | C |
| Code: DECOMPOSE → top-2 assess → MATCH | P7 assembler | I, E |
| Code: adaptation ownership, consumer requirements | P7 adapt + messaging | I, A |
| Code: carried tests + synthesized tests + disposition | P7 test runner | U, A |
| Code: diagnosis + ≤5 rounds/module | P7 assembler revision | E |
| Code: delivery metric Eq. 11 | P7 evaluation module | U, E |
| Math: contract + two-sided representation | P10 schema/serializers | C |
| Math: self-advertisement over whole library | P10 batched advertise | I, E |
| Math: commitment gate + tiered ranking + runoff | P10 gate/ranker | U, PR, E |
| Math: Lean authority + repair budget | P10 runner/repair | A (sorry), I |
| Math: admission only when artifacts compile | P10 admission | A, I |
| Knowledge: source model, units, citations | P8 construct | U, C |
| Knowledge: SelfLearn / TaskLearn | P8 jobs | I, E |
| Knowledge: activation `A_B` | P8 activator | PR (budget), E |
| Knowledge: grounded reconstruction + preservation | P8 gates | A (unsupported/memory loss) |
| Agent: Review / Voting / Planning patterns | P12a | I per pattern |
| Agent: Organizer + Knowledge Pool | P12a | E (pool vs no pool vs random) |
| Agent: in-primitive verification | P12a critic/selector | A (flattery, style selection) |
| Dev: component ownership + local edit | P6 editor | PR (ownership), A |
| Dev: dynamic activation | P6 planner | E (excess activation) |
| Dev: directed messages, one round | P6 collaborator | I, A |
| Dev: bug diagnosis + `B=3` | P6 diagnoser | E (ablation) |
| Dev: induced library, new file → primitive | P6 registry hook | I |
| Nav: deterministic partition + WorkerCard | P9 partitioner | U, C |
| Nav: Need Graph + update | P9 store/rules | PR, C |
| Nav: one need → ≤1 worker, ρ routings | P9 router/recovery | PR, E |
| Nav: three-valued resolution | P9 assessment | U, I |
| Nav: synthesis with support matrix | P9 synthesizer | A (unsupported claim) |
| Harness: scope + composition contract | P11 schema | C |
| Harness: composer + deterministic compiler | P11 composer/compiler | U, PR, A |
| Harness: bounded correction + seed fallback | P11 fallback path | A (invalid intent) |
| Harness: runtime-enforced guards | P11 enforcement | A (bypass) |
| Harness: offline deficiency mining + admission | P11 mining/admission | E (matched delta) |
| Harness: composition cost share | P11 telemetry | E |

### 9.3 Analysis claims we must be able to reproduce (directionally)

| Claim | Measurement built in | Phase |
|---|---|---|
| Gain is inside the primitive, not extra inference | matched-budget self-refinement vs grounding arm | P3 |
| Access ≠ adaptation | read-only context / vendored arms | P7 |
| Carried tests carry the margin | withhold-`V` arm | P7 |
| Source model > equal-budget retrieval | equal-token retrieval arm, touched/untouched split | P8 |
| Assessment reach beats rerank ceiling | pool recall vs whole-library hit@k | P10 |
| Messages carry cross-file coordination | no-messages arm | P6 |
| Excess activation costs accuracy | keep-all-active arm | P6 |
| Diagnosis drives revision | no-diagnosis arm | P6 |
| Space growth ≠ participation growth | distractor intervention | P9 |
| Recovery matters | no-recovery arm | P9 |
| Fixed < per-task composition | fixed / random / per-task arms | P11 |
| Library size helps up to coverage | 0..8 sweep | P11 |
| Structure selection, not organizer model | random-structure and no-pool arms | P12a |
| Strong model best spent on diagnosis | allocation arms | P12d/e |

## 10. Concrete schemas and layouts

### 10.1 `graph.json`

```json
{
  "schema": "mm.graph.v1",
  "task_id": "01J...",
  "revision_round": 2,
  "entry": ["n1"],
  "nodes": [
    {"node":"n1","primitive":"01J...","version":"1.2.0","family":"tool",
     "request":"find the invoice email from acme in march",
     "state":"done","attempt":1,"budget":{"model_calls":4,"executions":2},
     "demand":{"need_id":"need-1","routing_index":1}},
    {"node":"n2","primitive":"01J...","version":"0.4.1","family":"dev",
     "request":"change user_id to Ulid in models/user.rs and notify consumers",
     "state":"pending","attempt":0}
  ],
  "edges": [
    {"from":"n1","to":"n2","channels":["Result","Requirement"]},
    {"from":"n2","to":"n1","channels":["Warning"],"nonblocking":true}
  ]
}
```

Validation rejects: a cycle across blocking channels; a node unreachable from `entry` without `"detached": true`; a `Result` edge into a node that declares no such input; `attempt > max_attempt`; more than `max_nodes`.

### 10.2 Message on disk (`mailbox/n2/0007.json`)

```json
{"schema":"mm.message.v1","id":"01J...","task_id":"01J...","round":2,
 "from":"01J...","to":"01J...","kind":"Requirement",
 "payload":{"type":"Structured","value":{
   "change":"field type","path":"models/user.rs::User.id",
   "from":"i64","to":"Ulid","breaking":true,
   "consumers_must":["update signature","update serialization","add migration"]}},
 "correlation":"n1","created_at":"2026-12-03T10:00:00Z","acked":false}
```

### 10.3 Evidence and report

```json
{"schema":"mm.evidence.v1","id":"ev-...","task_id":"...","round":2,
 "source":"TestRunner","result":"Fail","subject":{"kind":"artifact","artifact":"art-..."},
 "command":"cargo test -p billing","exit_code":101,
 "artifacts":["log-..."],"provenance":{"producer":"n4","cmd_hash":"..."}}

{"schema":"mm.verification.v1","verdict":"Fail","profile":"software",
 "failures":[{"criterion":"tests","artifact":"art-...","error":"2 tests failed",
              "producer":"n4","consumers":["n5"],"certainty":"Direct"}],
 "implicated":[{"id":"...","certainty":"Direct","rationale":"failing test names symbol in this file"}],
 "guidance":[{"action":"Reactivate","targets":["..."],"rationale":"repair serialization"}],
 "evidence":["ev-..."]}
```

### 10.4 Registry DDL (excerpt)

```sql
CREATE TABLE primitives (id TEXT PRIMARY KEY, family TEXT NOT NULL, name TEXT NOT NULL,
  created_at TEXT NOT NULL, withdrawn INTEGER NOT NULL DEFAULT 0);
CREATE TABLE primitive_versions (id TEXT NOT NULL, version TEXT NOT NULL, descriptor_json TEXT NOT NULL,
  resource_hash TEXT NOT NULL, validation_id TEXT, published_at TEXT,
  PRIMARY KEY (id, version), FOREIGN KEY (id) REFERENCES primitives(id));
CREATE TABLE resource_blobs (hash TEXT PRIMARY KEY, media_type TEXT NOT NULL, bytes BLOB NOT NULL);
CREATE TABLE validations (id TEXT PRIMARY KEY, candidate_hash TEXT NOT NULL, verdict TEXT NOT NULL,
  checks_json TEXT NOT NULL, provenance_json TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE activations (task_id TEXT, node TEXT, primitive_id TEXT, version TEXT, round INTEGER,
  demand_need TEXT, routing_index INTEGER, started_at TEXT, ended_at TEXT,
  PRIMARY KEY (task_id, node));
CREATE TABLE usage (task_id TEXT, scope TEXT, primitive_id TEXT, model_calls INTEGER,
  input_tokens INTEGER, output_tokens INTEGER, cost_micros INTEGER, wall_ms INTEGER);
```

### 10.5 Workspace contract

`task.json` (request, acceptance criteria, constraints, budget, capability grant), `state.json` (integrated task state summary + artifact index), `graph.json` (above), `mailbox/` (messages), `artifacts/` (content-addressed by hash, human-readable aliases in `state.json`), `evidence/` (evidence + reports, one file per record), `scripts/` (model-authored), `logs/` (exec output), `checkpoints/` (snapshots referenced by id), `transcript.json` (editable model copy), `memory/working.md` (model-owned notes, §14.11), `runtime/meter` (read-only meter rendering, §14.10). Invariants: `artifacts/` and `evidence/` are append-only; checkpoint ids are immutable; deleting `transcript.json` never loses task state.

### 10.6 Event schema additions to agentstream

```
internal.action { frame, op, primitive_id?, version?, node?, graph_id?, round?,
                  outcome, usage{model_calls,tokens,cost_micros,wall_ms}, detail? }
internal.error  { frame, op, error_variant, retryable, detail? }
state.updated   { commit_id, artifacts[], evidence[], round }
graph.changed   { graph_id, ops[], validation }
publish.decision{ candidate, verdict, checks[] }
```

`internal.action.detail` is bounded (≤4 KB) and never contains secrets or full tool output; large payloads are artifact references. Bindings regeneration (`export_agentstream_bindings`) must cover these.

## 11. Rollout, flags, and operations

### 11.1 Incremental adoption (no big-bang)

1. **P1 only** ships as a prompt/exec/workspace change behind `primitive.enabled=false`; verify no regression on existing tasks (A/B on the current suite).
2. **P2–P3** enable `primitive.enabled=true` with only the tool family; discovery CLI present but optional. Kill switch: hide the CLI; behavior falls back to plain shell.
3. **P4** enables authoritative verification for tasks that declare acceptance criteria; without criteria, verification is advisory (`Inconclusive`).
4. **P5** enables the graph service. `graph.auto=false` always: nothing composes unless the model or a host policy for a declared task class asks.
5. **P6–P11** enable families one at a time; each has an independent `frames.<name>.enabled` flag and a registry namespace so partial deployments are valid.
6. **P12** enables publishing (review queue only, no auto-publish) and autonomy profiles; evaluation harness runs nightly.

### 11.2 Feature flags (all default-off except P1)

```
primitive.enabled
frames.tool|code|dev|math|knowledge|agent|navigation|harness.enabled
graph.enabled, graph.auto=false
verify.authoritative=true
publish.enabled, publish.auto=false
autonomy.profile=minimal
runtime.python.enabled, runtime.python.mode=persistent|fresh|worker
runtime.node.enabled
runtime.isolation=worker|container|in-process   # default worker; in-process requires a trusted task
runtime.max_instances=4, runtime.max_concurrent_executions=2
```

Every flag has a documented off-behavior and a test that the off-behavior equals the pre-phase behavior (no accidental dependency).

### 11.3 Observability

Dashboards/queries: activation count vs demand ratio; verification verdict mix and false-pass samples; revision rounds distribution and preserved-work ratio; composition cost share; discovery latency/recall; per-family error rates; publish rejection reasons; budget exhaustion points. Alerts: false-pass rate above threshold; `|A_q|/D(q)` drift; graph validation failures spike; guard restoration events in a task class that should not need them; latent-gate violation (build-blocking).

### 11.4 Capacity and latency budgets (initial targets)

Tool resolution p95 ≤ 2 s; discovery search p95 ≤ 100 ms at 10k descriptors; graph scheduling overhead ≤ 2% of node time; verification of 500 tests ≤ 60 s; navigation route p95 ≤ 1 s at 200 territories; knowledge activation p95 ≤ 300 ms; harness compose+compile ≤ 5 s; publish validation ≤ 5 min for a code candidate. Budgets are recorded per run and regressions fail the perf job.

### 11.5 Runbook (common failures)

- **Verification says `Inconclusive` everywhere** → check evidence collectors' exit-code mapping and that the environment reports commands; `verify explain` lists missing required evidence.
- **Graph rejected as cyclic** → `graph explain` prints the SCC path; the model is expected to break the cycle or use a message-only edge.
- **Discovery returns nothing** → confirm the registry namespace and family flag; `primitives search` without filters should still return the seed set.
- **Revision loops without progress** → require new evidence per round (oscillation detector), then surface `φ_t` and stop at `B`.
- **Publish blocked on provenance** → candidate must carry donor repo, commit, license, and the validation run id; no manual override in the normal path.
- **Latent gate failure** → revert the offending dependency; the gate lists file and symbol.

### 11.6 Migration and compatibility

Existing Metamind behavior is preserved: the `v1:bash:1` tool revision stays; prompts change only in P1 and are golden-tested; workspace additions are additive (`graph.json`, `mailbox/`, `evidence/` absent until used); agentstream new event types are additive and older readers must ignore unknown kinds. Registry schema is versioned (`mm.registry.v1`) with forward migrations; published primitive versions are never rewritten, only superseded.

### 11.7 Rollback, downgrade, and disaster recovery (v5.1)

- **Phase-level rollback.** Every phase ships behind its own feature flag (§11.2) defaulting to the pre-phase behavior. Rolling back a phase means flipping its flag off and re-running the phase's exit-gate tests in the off state; no data migration is required because flags are additive.
- **Ontology downgrade.** Refused unless the operator passes `--allow-downgrade` *and* the store has no catalog or task graphs (§13.4). Forward-compatible additions are the only in-place change; breaking releases require a migration script shipped in `ontology/primitive/migrations/<from>-to-<to>.rs` that is run by `library ontology migrate` and is itself tested by round-tripping a fixture store through it.
- **RDF corruption.** Recovery is export→reload: `library ontology export --nq` produces a full N-Quads dump; `library ontology load --from <dump> --fresh-store` rebuilds. V13 measures this path. The relational journal is replayed at boot for any row still present (§13.2), so a crash mid-transaction loses at most the open round.
- **Workspace projection loss.** `graph.json`/`state.json`/`evidence/` are regenerated from RDF on resume (§13.2); deleting them is never a data-loss event. A resume test (V13 arm (c)) deletes them deliberately.
- **Interpreter state loss.** By O17, a restored session never depends on interpreter memory; a fresh interpreter reproduces artifacts from the workspace (V16). There is no "save interpreter" step.
- **Library bad admission.** A published version is immutable (R5), but a *withdrawal* timestamps the publication and records the reason; discovery excludes withdrawn versions; historical tasks still resolve the exact version. Withdrawal requires a `ValidationRecord` citing the defect and is itself a published record.

### 11.8 Observability schema (v5.1)

Every event in §10.6 carries a common envelope so dashboards and alerts are uniform:

```
{ "ts": "<RFC3339>", "run_id": "<ulid>", "task_id": "<ulid|null>", "session_id": "<ulid|null>",
  "frame": "<family|null>", "primitive_id": "<iri|null>", "version": "<semver|null>",
  "node": "<node|null>", "round": <int|null>, "outcome": "<ok|fail|inconclusive|...>",
  "usage": { "model_calls":..,"input_tokens":..,"output_tokens":..,"cost_micros":..,"wall_ms":.. },
  "detail": { ... bounded ≤4KB, no secrets, no full tool output } }
```

- `detail` is bounded and artifact-referenced for large payloads (§10.6).
- All frames emit through `mm-agentstream` only; no frame opens its own log file or HTTP endpoint.
- Alerts (§11.3) are defined over this schema: false-pass rate, `|A_q|/D(q)` drift, graph-validation spike, guard-restoration events, latent-gate violation.
- A new metric requires a schema change (PR reviewed) so dashboards cannot silently drift.

---

## 12. Validation test suite (paper-claim validation)

Unit and integration tests prove the code does what the design says. The V-suite proves the *paper's claims hold in this build* — each experiment is a pre-registered comparison with fixed fixtures, fixed arms, budget parity, and a recorded report. V-experiments are not "nice to have": a phase whose V-experiment cannot run is not complete, because an unmeasured mechanism can silently become decoration.

**Harness mechanics (shared).** Each experiment declares: hypothesis, fixtures, arms, controlled variables (backbone, assets, tests, total inference budget), metrics, pass criteria, statistical test, and the report path under `evaluation/reports/<id>.json`. Runs are task-paired; stochastic paths get ≥5 seeds; results report mean ± SD and a paired permutation or cluster bootstrap by task family. Budget parity is enforced by a shared `UsageLedger` that aborts the run if an arm exceeds the cap. Fixtures are frozen by hash; library construction never sees held-out outcomes. Reports include cost decomposition (composition / execution / revision / verification) so an arm cannot win by hiding cost. V13 and V14 are the two experiments that test the RDF layer itself; they use the same report schema, with `restore` and `query` cost items added.

### 12.1 V1 — competence travels with the resource (Tool)

**Hypothesis.** At matched model calls and tokens, natural-language grounding inside the `ToolFrame` beats self-refinement over raw schemas.
**Fixtures.** 40 multi-step tool tasks (nested arguments, one upstream-bound field per task, 3 with missing required data).
**Arms.** (a) raw schema + model self-refines arguments; (b) `ToolFrame` grounding; (c) `ToolFrame` grounding without provenance gate.
**Metrics.** task pass rate, arg-error rate, clarification correctness, calls and tokens per task.
**Pass criteria.** (b) > (a) on pass rate at ≤1.0× calls; (b) ≥ (c) on arg-error rate; every ungrounded value in (c) is caught when the gate is re-enabled.
**Statistics.** paired permutation over tasks, α=0.05.

### 12.2 V2 — evidence outranks opinion

**Hypothesis.** Verification false-pass rate stays low under the composed distribution and is unaffected by model claims.
**Fixtures.** 60 tasks with injected defects (wrong type, failing test, stale artifact, schema drift, forged pipeline success) plus 60 clean tasks.
**Arms.** verification on; verification off (model self-report); verification with hidden stronger checks.
**Metrics.** false-pass rate, false-negative rate, verdict mix, attribution precision/recall for injected defects.
**Pass criteria.** false-pass ≤ 2% on the injected set; model self-report arm materially higher; every forged-success fixture is caught; attribution precision ≥ 0.9 for single-producer defects.
**Statistics.** Wilson intervals per rate; paired comparison of arms.

### 12.3 V3 — demand-bounded activation

**Hypothesis.** `|A_q| ≤ K(q) ≤ ρD(q)` holds on every run, and library growth alone does not grow the active set.
**Fixtures.** Navigation fixture at 1×, 4×, 16× distractors with fixed evidence; the same task set with the library padded by 1k and 10k irrelevant primitives.
**Arms.** demand-driven routing; fixed fan-out (activate everything discovered).
**Metrics.** `D(q)`, `K(q)`, `|A_q|`, calls, cost, task quality.
**Pass criteria.** inequality holds in 100% of runs; participation ratio ≤ 1.5× under 16× space growth; padded-library arm shows flat `|A_q|` and flat prompt tokens; fixed fan-out arm is worse in cost and no better in quality.
**Statistics.** ratio estimates with bootstrap CIs; per-run assertion is exact, not statistical.

### 12.4 V4 — per-task composition beats the best fixed harness

**Hypothesis.** `E[J(q,H_comp)] > E[J(q,H_fixed)]` on a task distribution with heterogeneous primitive scope.
**Fixtures.** 30 tasks where the best control operation differs by task (guard / replay / none), plus a repository set where the useful component set differs.
**Arms.** seed harness, best fixed subset chosen on development tasks, random composition, per-task composition, oracle composition.
**Metrics.** pass rate, composition cost share, regret vs oracle.
**Pass criteria.** per-task > best-fixed > random; oracle gap reported; composition cost ≤ 5% of one actor attempt.
**Statistics.** paired permutation; report `Γ_fixed` estimate from single-primitive arms (prevalence, in-scope gain, out-of-scope penalty) and compare with the measured gap.

### 12.5 V5 — assessment reach escapes the retrieval ceiling

**Hypothesis.** Whole-library self-advertisement recovers applicable primitives that a similarity pool omits.
**Fixtures.** 80 labelled goals (math contracts) + 200 tool requests, with labels fixed before selection runs.
**Arms.** BM25 top-10 + rerank, embeddings top-10 + rerank, whole-library assessment, whole-library assessment + runoff.
**Metrics.** hit@1/3/5, recall@5, MRR, pool recall for the retrieval arms, assessment cost.
**Pass criteria.** pool recall bounds reranker hit@5 exactly as Eq. 10 predicts; whole-library hit@5 exceeds the best reranker; runoff improves hit@1 without lowering recall@5.
**Statistics.** paired tests per metric; report per-backbone.

### 12.6 V6 — messages carry cross-component coordination

**Hypothesis.** Removing directed requirement messages degrades cross-file changes more than single-file changes.
**Fixtures.** 20 cross-file change tasks, 20 single-file tasks (same repo, same tests).
**Arms.** full collaboration; no messages (components edit in isolation); messages delivered only at round end.
**Metrics.** pass rate by task class, requirement-application rate, preserved-work ratio.
**Pass criteria.** cross-file drop > single-file drop; same-round delivery beats round-end delivery on at least the cross-file class; no arm edits outside ownership.
**Statistics.** difference-in-differences with bootstrap CIs.

### 12.7 V7 — excess activation costs quality

**Hypothesis.** Keeping every discovered primitive active lowers quality and raises calls.
**Fixtures.** 25 repository tasks.
**Arms.** activation pruned to implicated components; keep-all-discovered active; keep-all plus extra validation pass.
**Metrics.** pass rate, calls per task, cost, preserved-work ratio.
**Pass criteria.** pruned ≥ keep-all on pass rate and strictly lower in calls; the effect is not explained by test time (report wall clock).
**Statistics.** paired permutation.

### 12.8 V8 — diagnosis drives selective revision

**Hypothesis.** Evidence-attributed diagnosis improves outcomes over undirected retry, and revision preserves unaffected work.
**Fixtures.** 30 tasks with injected single-component and multi-component defects.
**Arms.** full diagnosis + selective revision; no diagnosis (retry whole plan); diagnosis but revision of everything.
**Metrics.** pass rate, revision rounds, preserved-work ratio, cost per success.
**Pass criteria.** full > no-diagnosis; full > revise-everything in cost and preserved-work; implicated sets match injected defects for ≥80% of single-component cases.
**Statistics.** paired permutation; attribution accuracy with CIs.

### 12.9 V9 — source grounding and preservation

**Hypothesis.** A grounded source model beats equal-budget retrieval, and its gates prevent unsupported or lossy updates.
**Fixtures.** three corpora (spec, code docs, policy) with contradictions, late exceptions, and negative claims; 40 guidance questions with held-out answers.
**Arms.** retrieval-only at equal tokens; retrieval + summary memory; grounded source model; grounded model with preservation gate disabled.
**Metrics.** answer accuracy on touched and untouched regions, citation support rate (audited sample), preservation violations, unsupported-unit rate.
**Pass criteria.** grounded ≥ retrieval+summary on both region classes; gate-disabled arm shows measurable preservation violations while the gated arm shows none; unsupported-unit rate ≤ 5% on the audited sample; no guidance answer appears verbatim in the model.
**Statistics.** paired tests per corpus; audit sample with two raters and adjudication.

### 12.10 V10 — space grows, demand does not

**Hypothesis.** Participation tracks evidence requirements, not corpus size.
**Fixtures.** fixed 8-unit evidence set embedded in 1×/4×/16× distractor corpora; a second fixture scaling required evidence 1→16 in a fixed corpus.
**Arms.** need-conditioned routing; partition-and-search-everything; flat retrieval with equal budget.
**Metrics.** workers activated, calls, cost, accuracy, cost growth ratio.
**Pass criteria.** participation ratio ≤ 1.5× at 16× space; workers ≈ 0.5× evidence units in the demand sweep (paper: 8.0 for 16 units); accuracy not lower than the flat baseline.
**Statistics.** ratio with bootstrap CI; per-task pairing.

### 12.11 V11 — library reuse and publishing integrity

**Hypothesis.** A validated library improves repeated work, and nothing enters it without independent evidence.
**Fixtures.** 25 task pairs sharing capabilities; a candidate set of 10 primitives (6 valid, 4 defective: failing test, missing provenance, contract mismatch, scope lie).
**Arms.** fresh per task; shared library; shared library with unvalidated candidates admitted.
**Metrics.** pass rate, cost per task, reuse count, candidate rejection reasons, post-publish regression rate.
**Pass criteria.** shared ≥ fresh on pass rate at lower cost per task; all 4 defective candidates rejected with the correct reason; admitting them lowers pass rate measurably; published versions immutable under attempted overwrite.
**Statistics.** paired cost comparison; exact rejection assertions.

### 12.12 V12 — crutch-to-cage guardrail

**Hypothesis.** Added scaffolding helps a weak model and hurts a frontier model, so guidance must be capability-adaptive rather than fixed.
**Fixtures.** the same 20 tasks, two model tiers.
**Arms.** minimal scaffolding; moderate; structured; mandatory composition.
**Metrics.** pass rate, cost, turns, unnecessary activations.
**Pass criteria.** on the frontier tier, minimal ≥ structured and mandatory composition is worse; on the weak tier, structured > minimal; the default stays minimal unless a task class shows otherwise. If the frontier ordering does not reproduce, the *autonomy defaults* are wrong and must be re-measured before release, not argued away.
**Statistics.** interaction test (tier × scaffolding) with paired bootstrap.

### 12.13 V13 — the graph is the record, not a mirror

**Hypothesis.** After a process restart, an export/import cycle, or deletion of the workspace projections, every decision the system makes is identical, because no decision-relevant fact lives only in a JSON file.
**Fixtures.** 30 tasks paused at three points (after composition, after a failed verification, before publish), each with a workspace projection that can be deleted independently; one forced kill between the RDF commit and the journal clear.
**Arms.** (a) JSON registry/workspace only; (b) RDF catalog + workspace projection; (c) RDF catalog with the projection deleted before resume; (d) RDF catalog restored from a N-Quads export into a fresh store.
**Metrics.** resume success rate; decision-equivalence rate (activation set, verification verdict and implicated set, publish decision, cost total); artifact hash match; restore wall time.
**Pass criteria.** (b), (c), and (d) equal (a)'s pre-pause decisions on 100% of tasks; (a) fails every cross-task query (dependents, lineage) and at least one resume; no decision differs when the projection is deleted; the kill test loses no committed record and duplicates none.
**Statistics.** exact per-task assertions; report restore-time distribution.

### 12.14 V14 — graph-backed catalog answers equal the in-memory index

**Hypothesis.** SPARQL over `urn:mm:graph:prim:catalog` is a real selection path, not an archive: candidate sets match the in-memory index exactly at 10k descriptors and stay inside the latency budget.
**Fixtures.** 10,000 synthetic descriptors (8 families, realistic label/interface size, 3 versions each for 10%), 500 frozen queries (family filter, substring, dependency closure depth 1–5, published-version resolution), and a concurrent publisher invalidating the cache mid-run.
**Arms.** in-memory index only; RDF query only; RDF query + generation-keyed cache.
**Metrics.** set equality of returned candidate IDs (not order), recall@5 difference, p95/p99 latency, stale-hit count after publish, composition cost share.
**Pass criteria.** RDF-only set equality on 500/500 queries; p95 ≤ 250 ms, p99 ≤ 600 ms; zero stale hits in the cache arm (generation bump is observable); cache arm not slower than the index arm beyond 10%.
**Statistics.** per-query exact equality; latency quantiles with bootstrap CIs.

### 12.15 V15 — runtime substitutability is real

**Hypothesis.** A second language backend can be added without touching the loop, the shell adapter, the frame registry, or the artifact interface, and produces byte-identical artifacts for an equivalent transformation.
**Fixtures.** Ten small data transformations implemented twice (Python and Node) over the same inputs; a diff audit of the change that adds the Node backend; 40 scripted `bash` sessions that select the backend by language name.
**Arms.** Python-only; Python + Node registered; Node added by a patch that also touches the shell adapter (the anti-pattern).
**Metrics.** files changed per added backend by crate; artifact hash equality; command exit/stdout parity; session startup cost; number of model-visible tools.
**Pass criteria.** The clean addition changes only `mm-runtime-node` plus one registration line and one config key; artifact hashes equal on 10/10 transformations; tool count stays exactly 1; the anti-pattern patch is rejected in review by the dependency test (`mm-runtime-manager` has no yoagent dependency, `mm-runtime-node` has no bashkit dependency).
**Statistics.** exact assertions; report per-transformation parity.

### 12.16 V16 — interpreter state is explicit and session-scoped

**Hypothesis.** Persistent, `--fresh`, and worker modes have the documented state semantics, no state crosses sessions, and a restore from checkpoint never depends on interpreter memory.
**Fixtures.** Three scripted sequences per mode (define-and-read a global; import a module then shadow it; write a file then read it from bash); two sessions running the same script concurrently; a checkpoint/kill/restore cycle; one script that ignores cancellation.
**Arms.** persistent interpreter; `--fresh` per script; worker process per session; persistent with a shared interpreter pool (the anti-pattern).
**Metrics.** state visibility matrix (expected vs observed); cross-session leak count; restore success and artifact equality; cancellation latency; orphan process count.
**Pass criteria.** state matrix matches §14.7 exactly; zero cross-session leaks; restore with a fresh interpreter reproduces artifacts and verdicts on 100% of checkpoints; cancellation terminates within the host deadline in worker and container modes and is reported as `timed_out` in in-process mode when the script does not cooperate; zero orphans after shutdown.
**Statistics.** exact per-cell assertions; cancellation latency distribution.

### 12.17 Negative controls (must fail)

Each of these is a test that asserts a *bad* configuration is rejected, so a green suite cannot be achieved by weakening checks:

- `NC1` a proof containing `sorry` is accepted (must be rejected).
- `NC2` a test suite that did not run is reported as passed (must be `Inconclusive`/`Fail`).
- `NC3` a knowledge unit citing a non-entailing span is committed (must be rejected).
- `NC4` a graph with a data cycle compiles (must be rejected).
- `NC5` a harness intent referencing an unknown op reaches the actor (must fall back to seed).
- `NC6` an unvalidated candidate is published (must be blocked).
- `NC7` a component edits a sibling artifact (must be blocked).
- `NC8` a need is marked resolved by a worker without evidence (must stay unresolved).
- `NC9` a primitive call injects text that changes the system prompt (must have no effect).
- `NC10` a latent/KV symbol appears in `mm-agent-frame` (build must fail).
- `NC11` a descriptor whose recomputed `rdfHash` differs from the stored `prim:rdfHash` is accepted on load (must be rejected as `OntologyDrift`).
- `NC12` a second publication reuses an existing version IRI and silently overwrites its quads (must be rejected; versions are immutable).
- `NC13` a passing verification report cites evidence about an artifact that does not exist in the store (must be rejected at report write).
- `NC14` a task graph with a cycle over blocking channels is stored as valid (must be rejected before the graph is written).
- `NC15` a model-requested timeout above `host_max_timeout_s` is honored instead of clamped (must clamp and report `timed_out`).
- `NC16` a Python exception is surfaced as an infrastructure `RuntimeError`/host failure instead of a script result with a nonzero exit code and a traceback diagnostic (must be the latter).
- `NC17` two sessions share one interpreter instance and can read each other's globals (must be impossible; the pool must key by session).

### 12.18 Reporting and gates

A release candidate ships with: the V-report bundle, the negative-control results, the static-prefix budget report, the false-pass audit sample, the cost decomposition table, the ontology conformance report (shape-check coverage, round-trip hashes, release-load log), and the runtime conformance report (backend matrix, state-visibility matrix, cancellation latencies). Phase exit gates consume V-results where the phase owns a mechanism (P1→V15/V16, P3→V1, P4→V2, P5→V3/V7, P6→V6/V8, P7→V4-partial, P8→V9, P9→V10, P10→V5, P11→V4, P12→V11/V12; the RDF increments of P2/P4/P5/P9/P12→V13/V14). A mechanism with a failed V-result is either fixed, or explicitly downgraded in the design (feature-flagged off, documented as unvalidated) — never silently kept.

---

## 13. RDF/OWL representation on cubecast

This section designs the semantic layer for every structure the rest of the plan treats as critical. It is written to be implementable against the `cubecast` engine as it exists (pinned at revision `6660668` in `infodocs/graph-and-plugins.md`), not against an idealized RDF store: the constraints that shape the design — no RDF-star, no reasoner in the OWL manager, graph IRIs registered ahead of time, one writer per RocksDB directory, serialization only on the single-store adapter — are stated where they bite.

### 13.0 Scope, design rules, and non-goals

The graph is the place where the system's *semantic* facts live: what a primitive is, what it promises, what version was published, which activation produced which artifact, what evidence was observed, what failed, what was implicated, what it cost, and where it came from. It is not a second copy of the workspace and not a blob store.

**Design rules (normative).**

- **R1 — Semantics, not bytes.** Only handles cross into RDF. Implementations, repository snapshots, Lean scaffolds, territory indexes, test bundles, and model transcripts stay in the object store or workspace; the graph holds `Artifact` nodes with hashes and media types. Tensors and KV-cache material are excluded outright (§1.4).
- **R2 — Every stored record has a stable IRI.** Stored data contains no blank nodes. Blank nodes are permitted only inside the TBox (restriction expressions) and are never admitted by the ABox writer. Reason: blank-node scope is engine-local, blank-node subjects cannot be written to a read-only satellite, and hashing/round-trip comparison needs identity that survives export and reload.
- **R3 — OWL is the vocabulary of record; enforcement is code plus shapes.** `cubecast`'s OWL manager stores and validates schema structure but does not reason over cardinalities or disjointness. Therefore every axiom that matters operationally has a corresponding S-check (§13.11) and a Rust validator call on the write path. An axiom without a check is documentation; an axiom with a check is a guarantee.
- **R4 — A bounded, pre-registered graph set.** `cubecast`'s multi-graph registry is file-authoritative and has no online graph creation; unregistered graphs yield empty results and failed writes. The primitive layer therefore uses a fixed graph list (§13.3) plus yearly read-only archive graphs declared at deploy time. Per-task graphs are *not* created dynamically.
- **R5 — Versions are immutable; only pointers move.** A `prim:PrimitiveVersion` node and its subgraph are written once. Nothing rewrites one. Publication adds a `prim:Publication`; withdrawal timestamps that publication and records the reason in a provenance activity. This is O10 made physical.
- **R6 — No RDF-star.** `cubecast` reports quoted triples as `Unsupported`. Every statement that needs identity or attributes is reified as a named node (§13.9): dependency edges, task edges, observations, implications, and validation checks.
- **R7 — Every multi-quad write is one transaction.** `RdfTransaction` commits atomically and rolls back on drop. Record writes that span more than one node (descriptor + interface + constraints, report + failures + implications) use it.
- **R8 — Export must be sufficient to rebuild.** A full N-Quads export of the primitive graphs, loaded into an empty store at the same ontology release, must reproduce every decision (V13). Anything needed for that but absent from the export is a design bug.
- **R9 — The model never sees SPARQL and never names a graph.** The single `bash` tool reaches typed CLI commands only (§2.5); SPARQL is an internal capability of the primitive service and of the `graph` tool's permission-checked read path.
- **R10 — The ontology ships with the binary.** TBox modules are embedded with `include_str!` and loaded at boot, so a deployment cannot run code against a newer or older vocabulary than it was built with.

**What the graph is for (each use is a §13.13 query).**

1. *Selection* — find candidates by family, capability text, scope, and constraint compatibility without loading resources (O1, O7).
2. *Closure* — compute a primitive's dependency closure and, in reverse, everything a change would affect (revision impact, O9).
3. *Lineage* — reconstruct which validation run, evidence, and donor revision admitted a published version (O10).
4. *Attribution* — given a failure, find the activation, artifact, producer, and version it implicates, and every other task that version has failed in (O8, diagnosis).
5. *Accounting* — roll usage up by task, scope, family, and version, so per-completed-task cost is recomputable after the fact (Freehand meter, §2.6).
6. *Audit* — answer “why is this here?” for any record by following `prov:` edges, without replaying a transcript.

**Non-goals.** No general OWL DL reasoning or consistency checking; no SHACL engine (shapes are SPARQL queries plus Rust checks); no full-text index in the graph (substring search is bounded and budgeted, §13.21); no storage of prompts, transcripts, secrets, tokens, or artifact bytes; no cross-store transactions; no per-tenant graph explosion.

**Load profile — core vs full (v5.1).** The TBox ships as modules (§13.4), but not every phase needs every module. P2/P4/P5 (registry, verify, compose) require only `prim-core.ttl` + `prim-tool.ttl` (if tool family is on). Family modules (`prim-code`, `prim-dev`, `prim-math`, `prim-knowledge`, `prim-navigation`, `prim-harness`, `prim-agent`) load only when that family's flag is on (§11.2). The boot loader reads the enabled-family set from config and loads the union; a store at a given release may therefore contain a *subset* of the TBox. Shapes S1–S22 are split the same way: core shapes (S1, S3, S4, S10, S11, S12, S14, S19, S21) always run; family shapes run only when the family is on. This keeps the early phases (P1–P4) cheap and prevents an unneeded family's vocabulary from constraining a deployment that does not use it. A full release load (all modules) is the default for development and for the V-suite.

### 13.1 Why the semantic layer is RDF and not another table

The alternative — more columns in §10.4 — fails on exactly the operations the paper's mechanisms need. Dependency closure is transitive and recursive; revision impact is a reverse walk over provenance; validation lineage is n-ary (candidate → checks → evidence → run → donor); evidence is polymorphic in its subject (artifact, component, need, citation set, version); messages form a graph, not a queue; and the same record type is written by eight families with family-specific extensions. In a relational schema each of those becomes either a recursive CTE, a nullable-column fan, or a join table per family. In RDF each is a predicate, and the query is a property path. The cost is real — scan-heavy text search, careful canonicalization, no schema migrations for free — and §13.21 budgets it rather than pretending it away.

OWL (rather than plain RDFS) is used because the descriptor is a *contract*: families are disjoint, a version has exactly one interface and one validation profile, resources are typed, and a publication points at exactly one validated version. Declaring those axioms gives the schema a single checked representation, lets `cubecast`'s OWL manager answer hierarchy and applicability questions, and makes the TBox diffable in review. Enforcement stays in code because the engine does not reason (§13.0 R3).

### 13.2 Source-of-truth split (amends §2.4 and §10.4)

| Store | Holds | Authority | Rebuild direction | Consequence of loss |
|---|---|---|---|---|
| **cubecast RDF** (7 graphs) | descriptors and versions, interfaces, resources, dependencies, constraints, profiles, publications, validation records and checks, task graphs, activations, edges, messages, evidence, verification reports, usage records, provenance, ontology releases | **system of record** for every semantic record | — | task cannot be resumed or audited; publish lineage unprovable |
| **Relational journal** (§10.4) | in-flight usage counters, per-round activation counters, publish queue state | write-ahead journal while a round is open; reconciled then cleared | replayed into RDF at round boundary and task end; on crash, replayed at boot | at most the open round's counters, recoverable from agentstream |
| **Workspace JSON** (`graph.json`, `state.json`, `mailbox/`, `evidence/`) | the model-visible projection of the current task | projection only | generated from RDF at every checkpoint | none for decisions; the model loses its view until regenerated |
| **Agentstream JSONL** | immutable request/response/action/commit audit | independent audit, not derived from RDF | — | audit gap (not a state gap) |
| **Object store** | artifact bytes by hash | system of record for bytes | referenced by `prim:Artifact` | artifacts unresolvable; evidence cannot be re-run |

Rules that follow from the split:

- A write is acknowledged to the coordinator only after the RDF transaction commits. The journal row is deleted after commit; a row still present at boot means “replay me”, and replay is idempotent by record IRI (R5, R7).
- `graph.json` is regenerated from RDF when the task resumes, when the projection digest in `state.json` does not match the RDF task revision, and on `graph status`. It is never edited by the model.
- `evidence/` files are the human-readable rendering of `prim:Evidence` nodes; the node is authoritative. A missing file is regenerated; a differing file is an error (`OntologyDrift`), not a silent overwrite.
- §10.4's tables remain valid DDL, but their role is restated: `primitives`, `primitive_versions`, `validations`, `activations`, `usage` are the journal and the read model, not the record. The `descriptor_json` column becomes a cache whose hash must match `prim:descriptorHash`.

### 13.3 Namespaces, IRI grammar, and graph layout

**Namespaces.**

| Prefix | IRI | Use |
|---|---|---|
| `prim:` | `urn:mm:prim:` | every class, property, and individual of this ontology |
| `mmont:` | `urn:mm:ontology:primitive:` | ontology releases (`…:3.0.0`) |
| `prov:` | `http://www.w3.org/ns/prov#` | activities, agents, derivation |
| `dcterms:` | `http://purl.org/dc/terms/` | titles, descriptions, version relations, sources |
| `owl:`, `rdfs:`, `xsd:`, `rdf:` | standard | vocabulary |

`urn:mm:prim:` is deliberately distinct from the Being-substrate `urn:mm:` terms in `crates/mm-graph/src/names.rs`. The two vocabularies share a prefix stem but no term: a test asserts that no `urn:mm:prim:*` IRI appears in `all_graphs()` and no `urn:mm:graph:{identity,user,…}` IRI is accepted by the primitive store's allowlist. Keeping them separate means the LLM-facing substrate fragment can never accidentally expose primitive internals, and the Being seed cannot be invalidated by an ontology release.

**IRI grammar.** Segments are lowercase; ULIDs are uppercase Crockford base32; version segments are `v<major>.<minor>.<patch>`; derived child IRIs append a fixed suffix or a content hash. No IRI contains a literal value, a task objective, a file path, or a model output.

| Record | Pattern | Example |
|---|---|---|
| Primitive | `urn:mm:prim:<family>:<ULID>` | `urn:mm:prim:tool:01J9Z0K3Q4` |
| Version (descriptor) | `urn:mm:prim:<family>:<ULID>:v<semver>` | `urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0` |
| Interface | `<version>:iface` | `…:v1.2.0:iface` |
| Constraint | `<version>:con:<n>` (n = 0-based, stable order) | `…:v1.2.0:con:0` |
| Library dependency | `urn:mm:prim:dep:<sha256-16>` | `urn:mm:prim:dep:9f2c…` |
| Resource | `urn:mm:prim:res:<sha256-16>` | `urn:mm:prim:res:41ab…` |
| Profile | `urn:mm:prim:profile:<name>.<major>` | `urn:mm:prim:profile:software.1` |
| Validation record | `urn:mm:prim:val:<ULID>` | `urn:mm:prim:val:01JB…` |
| Check result | `<validation>:check:<n>` | `…:check:3` |
| Publication | `urn:mm:prim:pub:<ULID>` | `urn:mm:prim:pub:01JB…` |
| Task | `urn:mm:prim:task:<ULID>` | `urn:mm:prim:task:01JB7Q2M8X` |
| Task graph | `<task>:graph` | `…:graph` |
| Activation (node) | `<task>:node:<n>` | `…:node:2` |
| Task edge | `<task>:edge:<n>` | `…:edge:0` |
| Message | `<task>:msg:<ULID>` | `…:msg:01JB7R…` |
| Evidence | `<task>:ev:<ULID>` | `…:ev:01JB7S…` |
| Report | `<task>:report:<n>` | `…:report:1` |
| Usage | `<task>:use:<n>` | `…:use:7` |
| Artifact | `urn:mm:prim:artifact:<sha256>` | `urn:mm:prim:artifact:5d…` |
| Release | `urn:mm:ontology:primitive:<semver>` | `urn:mm:ontology:primitive:3.0.0` |
| Provenance activity | `urn:mm:prim:act:<ULID>` | `urn:mm:prim:act:01JB…` |

Determinism matters here: `(task, node index)` and `(version, constraint index)` are derived from the record contents, so re-encoding the same logical record after a crash produces the same IRI and replay is idempotent. Node indices are the composition order, not a hash, because `graph explain` and human logs need a readable order; the node's identity across revisions is the pair `(task, node)`, and a re-planned node keeps its index and increments `prim:attempt`.

**Graph layout.**

| Graph IRI | Access | Contents | Writer | Retention |
|---|---|---|---|---|
| `urn:mm:graph:prim:schema` | rw (release load only) | TBox: classes, properties, restrictions, controlled terms, ontology header | boot / operator `library ontology load` | permanent |
| `urn:mm:graph:prim:catalog` | rw | `Primitive`, `PrimitiveVersion`, `InterfaceDescriptor`, `ResourceRef`, `Dependency`, `Constraint`, `ValidationProfile`, `Publication` | registry | permanent; withdrawn versions kept |
| `urn:mm:graph:prim:validation` | append-only | `ValidationRecord`, `CheckResult`, validation artifacts refs | publish pipeline | permanent |
| `urn:mm:graph:prim:provenance` | append-only | `prov:Activity`, `prov:Agent`, derivation edges for builds, validations, publications | all writers | permanent |
| `urn:mm:graph:prim:usage` | rw | `UsageRecord` per invocation scope, rollup anchors | runtime, verify, publish | 400 days, then archive |
| `urn:mm:graph:prim:task` | rw | active `Task`, `TaskGraph`, `Activation`, `TaskEdge`, `PrimitiveMessage`, `Evidence`, `VerificationReport`, `ObservedFailure`, `Implication`, `Guidance`, `Session`, `Artifact`, `Need`, `NeedGraph`, `Territory`, `WorkerCard`, `SourceModel`, `SourceRegion`, `KnowledgeUnit`, `Citation`, `Claim`, `HarnessPlan`, `AgentPattern`, `PatternRun`, `KnowledgePoolEntry`, `RepoComponent` | runtime and frames | task closed + 30 days → archive |
| `urn:mm:graph:prim:task:archive:<YYYY>` | ro satellite | archived task records | retention job (operator) | 7 years |
| `urn:mm:graph:prim:release` | rw (boot only) | `OntologyRelease` nodes, module hashes, migration ledger | boot / operator | permanent |

Why a single active task graph rather than a graph per task: `cubecast` requires every graph to be registered in `config/graphs.rdf` before it can be written, and its registry has no online graph-creation surface. A graph-per-task design would either fail on the first task of every deploy or force an operator edit per task. Task isolation is therefore by subject and `prim:partOfTask`, with retention moving whole tasks into a yearly archive satellite. The archive is a *read-only* satellite, so a query that spans live and archived tasks is a cross-store join that `cubecast` already supports; the same query is why the archive graph is a satellite rather than a separate database.

**Graph registration.** `config/graphs.rdf` gains one `onto:Store` entry for the primitive store with `registration` blocks for the six writable graphs, and one entry per archive year with `access>ro`. Startup fails loudly (`GraphOpen`) when a graph listed in the ontology manifest is absent from the registry, so “the graph silently returns empty” cannot happen. The registration file is versioned with the deployment; adding a year is a one-line operator change performed before the retention job runs, and the retention job refuses to start if the target archive graph is not registered.

### 13.4 Ontology modules, releases, and load order

```
ontology/primitive/
  prim-core.ttl          # record top, catalog records, task records, properties, controlled terms
  prim-tool.ttl          # ToolPrimitive, ToolVersion, tool-specific predicates
  prim-code.ttl          # CodePrimitive, CodeVersion, five-field resource, carried tests
  prim-dev.ttl           # DevPrimitive, RepoComponent, local-objective records
  prim-math.ttl          # MathPrimitive, MethodContract, obligations, Lean artifacts
  prim-knowledge.ttl     # KnowledgePrimitive, SourceModel, regions, units, citations, claims
  prim-agent.ttl         # AgentPrimitive, AgentPattern, PatternRun, KnowledgePoolEntry
  prim-navigation.ttl    # NavigationPrimitive, Territory, WorkerCard, Need, NeedGraph
  prim-harness.ttl       # HarnessPrimitive, HarnessOp, HarnessPlan, guards
  prim-shapes.rq         # S1–S22 as commented SPARQL queries, one per shape
  prim-release.ttl       # release manifest: version, module list, module hashes
  CHANGELOG.md           # per-release added/changed/deprecated terms, mirroring ontology/CHANGELOG.md
```

`.ttl` rather than the existing `.rdf` extension is deliberate: `cubecast`'s format detection maps `.rdf` to RDF/XML, and while the loader passes an explicit `RdfFormat::Turtle`, a future tool that detects by extension would silently misparse the schema. The `.ttl` extension is unambiguous and the content stays Turtle, matching the existing files' syntax. A gate (`check-ontology-sync.sh`) parses every module and fails on a parse error, so the extension cannot hide a syntax mistake.

**Release manifest.** `prim-release.ttl` declares one `prim:OntologyRelease` with `prim:releaseVersion`, `prim:releaseHash` (SHA-256 over the sorted module hashes), one `prim:module` node per file with `prim:modulePath` and `prim:contentHash`, and `prim:previousRelease` when applicable. The manifest is the only mutable thing about a release; the modules are content-addressed by it.

**Load sequence (boot, idempotent).**

1. Open the store (§13.12) and confirm the graph allowlist against `config/graphs.rdf`.
2. Parse `prim-release.ttl`; verify the manifest hash and every module hash against the embedded bytes. A mismatch is `OntologyDrift` and aborts boot — a binary must never run against a vocabulary it was not built with (R10).
3. If `urn:mm:graph:prim:release` already contains a release with the same `prim:releaseHash`, stop. This is the normal path and costs one indexed lookup.
4. Otherwise parse each module with `cubecast::rdf::parse_quads(RdfFormat::Turtle, bytes, Some(base))`, rewrite every quad's graph to `urn:mm:graph:prim:schema`, and insert all modules in **one transaction**. Then insert the release node and the migration-ledger entry in the same transaction. Partial schema loads are therefore impossible.
5. Run `OwlManager::with_graph(store, schema).validate(GraphScope::Graph(schema))` and record the report; error-severity findings abort boot, warnings are logged and surfaced in `library status`.
6. Run the S-checks over the schema graph itself (declared range classes exist, no orphan properties, no deprecated term used by a current module).

Downgrade (loading an older release over a newer one) is refused unless the operator passes `--allow-downgrade`, and then only into a store with no catalog or task graphs, because old shapes cannot reinterpret new records. Forward-compatible additions are the only in-place change: a new release may add classes, properties, and controlled terms; it may not change a range, remove a term still referenced, or change the meaning of an existing property. Those are breaking releases and require a migration (§13.16).

**Write-path restriction on the TBox.** Programmatic `OwlManager` writes (`create_class`, `update_class`, `create_property`, `update_property`) are forbidden on `urn:mm:graph:prim:schema`. `update_class` removes every quad whose subject is the class and re-inserts only the modelled fields; `update_property` removes *every* statement for the property subject in that graph. Either would strip labels, annotations, and `owl:deprecated` markers that the TTL carries. The TTL is the only writer; `OwlManager` is used read-only for hierarchy, applicable-class/property queries, and validation.

**Self-containment.** `OwlManager::validate` resolves only within the graph it is given, so the TBox must declare every class and property it references. `owl:imports <http://www.w3.org/ns/prov#>` is metadata (cubecast does not resolve imports) and the provenance terms used in the ABox are declared locally as `prim:`-side axioms where a check needs them (`prim:generatedBy rdfs:subPropertyOf prov:wasGeneratedBy`).

### 13.5 TBox — core module (`prim-core.ttl`)

Abridged only in comments, not in axioms: every class and property below is loaded. `owl:AllDisjointClasses` is avoided because `cubecast`'s schema model records disjointness per class (`owl:disjointWith`), and a block the manager cannot read would be an axiom without a check.

```turtle
@prefix prim:    <urn:mm:prim:> .
@prefix owl:     <http://www.w3.org/2002/07/owl#> .
@prefix rdf:     <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs:    <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd:     <http://www.w3.org/2001/XMLSchema#> .
@prefix prov:    <http://www.w3.org/ns/prov#> .
@prefix dcterms: <http://purl.org/dc/terms/> .

<urn:mm:ontology:primitive:3.0.0> a owl:Ontology ;
    rdfs:label "Metamind AI Primitive System ontology"@en ;
    rdfs:comment "Vocabulary for primitive descriptors, task graphs, evidence, verification, usage, and publication lineage."@en ;
    owl:versionInfo "3.0.0" ;
    owl:versionIRI <urn:mm:ontology:primitive:3.0.0> ;
    owl:imports <http://www.w3.org/ns/prov#> ;
    dcterms:license <https://www.apache.org/licenses/LICENSE-2.0> .

# --- record top -------------------------------------------------------------
prim:Record a owl:Class ;
    rdfs:label "record"@en ;
    rdfs:comment "Anything the primitive system stores as a first-class node."@en .
prim:CatalogRecord a owl:Class ; rdfs:subClassOf prim:Record ;
    rdfs:label "catalog record"@en .
prim:TaskRecord a owl:Class ; rdfs:subClassOf prim:Record ;
    rdfs:label "task record"@en .
prim:CatalogRecord owl:disjointWith prim:TaskRecord .

# --- catalog ----------------------------------------------------------------
prim:Primitive a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "primitive"@en ;
    rdfs:comment "Stable identity of a reusable resource plus its interface; versions hang below it."@en .
prim:PrimitiveVersion a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "primitive version"@en ;
    rdfs:comment "An immutable descriptor: interface, resources, dependencies, constraints, profile, provenance."@en ;
    rdfs:subClassOf
        [ a owl:Restriction ; owl:onProperty prim:hasInterface ; owl:cardinality 1 ] ,
        [ a owl:Restriction ; owl:onProperty prim:hasValidationProfile ; owl:cardinality 1 ] ,
        [ a owl:Restriction ; owl:onProperty prim:versionOf ; owl:cardinality 1 ] .
prim:InterfaceDescriptor a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "interface descriptor"@en ;
    rdfs:comment "Selection-side description. Must be sufficient to judge applicability without loading the resource."@en .
prim:ResourceRef a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "resource reference"@en ;
    rdfs:comment "A handle to a resource held outside RDF: hash, media type, size, locator kind, opaque locator."@en .
prim:ToolResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:CodeResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:MathResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:KnowledgeResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:AgentPatternResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:RepoComponentResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:TerritoryResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:HarnessOpResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:ArtifactResource a owl:Class ; rdfs:subClassOf prim:ResourceRef .
prim:Dependency a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "dependency"@en ;
    rdfs:comment "Reified library dependency: edge identity plus kind, version range, and blocking flag."@en .
prim:Constraint a owl:Class ; rdfs:subClassOf prim:CatalogRecord .
prim:BudgetConstraint a owl:Class ; rdfs:subClassOf prim:Constraint .
prim:PermissionConstraint a owl:Class ; rdfs:subClassOf prim:Constraint .
prim:SchemaConstraint a owl:Class ; rdfs:subClassOf prim:Constraint .
prim:ResourceConstraint a owl:Class ; rdfs:subClassOf prim:Constraint .
prim:ScopeConstraint a owl:Class ; rdfs:subClassOf prim:Constraint .
prim:ValidationProfile a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "validation profile"@en ;
    rdfs:comment "Named evidence requirements a version must satisfy before publication."@en .
prim:ValidationRecord a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "validation record"@en .
prim:CheckResult a owl:Class ; rdfs:subClassOf prim:CatalogRecord .
prim:Publication a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "publication"@en ;
    rdfs:comment "Admission of exactly one validated version into the library."@en .
prim:PrimitiveProvenance a owl:Class ; rdfs:subClassOf prov:Entity ;
    rdfs:label "primitive provenance"@en .
prim:OntologyRelease a owl:Class ; rdfs:subClassOf prim:CatalogRecord .
prim:OntologyModule a owl:Class ; rdfs:subClassOf prim:CatalogRecord .
prim:CatalogState a owl:Class ; rdfs:subClassOf prim:CatalogRecord ;
    rdfs:label "catalog state"@en ;
    rdfs:comment "Single node carrying the catalog generation used for cache invalidation."@en .

# --- task records -----------------------------------------------------------
prim:Task a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:TaskGraph a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Activation a owl:Class ; rdfs:subClassOf prim:TaskRecord ;
    rdfs:label "activation"@en ;
    rdfs:comment "One node: a primitive version invoked with a localized request."@en .
prim:TaskEdge a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:PrimitiveMessage a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Evidence a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:VerificationReport a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:ObservedFailure a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Implication a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Guidance a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:UsageRecord a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Artifact a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Session a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:RepoComponent a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:CitationSet a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Need a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:NeedGraph a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Territory a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:WorkerCard a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:SourceModel a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:SourceRegion a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:KnowledgeUnit a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Citation a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:Claim a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:HarnessPlan a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:HarnessOp a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:AgentPattern a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:PatternRun a owl:Class ; rdfs:subClassOf prim:TaskRecord .
prim:KnowledgePoolEntry a owl:Class ; rdfs:subClassOf prim:TaskRecord .

# --- controlled terms -------------------------------------------------------
prim:ControlledTerm a owl:Class .
prim:ActivationState a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:EvidenceSource a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:EvidenceResult a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:Verdict a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:MessageKind a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:Channel a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:GuidanceAction a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:UsageScope a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:ExecutorKind a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:Resolution a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:Certainty a owl:Class ; rdfs:subClassOf prim:ControlledTerm .
prim:DependencyKind a owl:Class ; rdfs:subClassOf prim:ControlledTerm .

prim:statePending a prim:ActivationState .
prim:stateRunning a prim:ActivationState .
prim:stateDone a prim:ActivationState .
prim:stateFailed a prim:ActivationState .
prim:stateClarification a prim:ActivationState .
prim:stateAbandoned a prim:ActivationState .
prim:sourceCompiler a prim:EvidenceSource .
prim:sourceTestRunner a prim:EvidenceSource .
prim:sourceRuntime a prim:EvidenceSource .
prim:sourceExternalService a prim:EvidenceSource .
prim:sourceSchemaValidator a prim:EvidenceSource .
prim:sourceModelAssessment a prim:EvidenceSource .
prim:sourceHumanApproval a prim:EvidenceSource .
prim:sourceDiff a prim:EvidenceSource .
prim:resultPass a prim:EvidenceResult .
prim:resultFail a prim:EvidenceResult .
prim:resultWarning a prim:EvidenceResult .
prim:resultInconclusive a prim:EvidenceResult .
prim:verdictPass a prim:Verdict .
prim:verdictFail a prim:Verdict .
prim:verdictInconclusive a prim:Verdict .
prim:kindResult a prim:MessageKind .
prim:kindRequirement a prim:MessageKind .
prim:kindContext a prim:MessageKind .
prim:kindWarning a prim:MessageKind .
prim:kindRevisionRequest a prim:MessageKind .
prim:channelData a prim:Channel .
prim:channelMessage a prim:Channel .
prim:channelOrder a prim:Channel .
prim:actionReactivate a prim:GuidanceAction .
prim:actionRepair a prim:GuidanceAction .
prim:actionReplace a prim:GuidanceAction .
prim:actionReroute a prim:GuidanceAction .
prim:actionEscalate a prim:GuidanceAction .
prim:scopeComposition a prim:UsageScope .
prim:scopeExecution a prim:UsageScope .
prim:scopeVerification a prim:UsageScope .
prim:scopeRevision a prim:UsageScope .
prim:scopePublishing a prim:UsageScope .
prim:scopeLibrary a prim:UsageScope .
prim:executorModelResident a prim:ExecutorKind .
prim:executorDeterministic a prim:ExecutorKind .
prim:resolutionResolved a prim:Resolution .
prim:resolutionPartial a prim:Resolution .
prim:resolutionUnresolved a prim:Resolution .
prim:certaintyDirect a prim:Certainty .
prim:certaintySuspected a prim:Certainty .
prim:depRequires a prim:DependencyKind .
prim:depSuggests a prim:DependencyKind .
prim:depConflicts a prim:DependencyKind .

# --- object properties ------------------------------------------------------
prim:hasVersion a owl:ObjectProperty ; rdfs:domain prim:Primitive ;
    rdfs:range prim:PrimitiveVersion ; rdfs:label "has version"@en .
prim:versionOf a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:Primitive ;
    owl:inverseOf prim:hasVersion .
prim:hasInterface a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:InterfaceDescriptor .
prim:usesResource a owl:ObjectProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:ResourceRef .
prim:hasDependency a owl:ObjectProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:Dependency .
prim:dependsOn a owl:ObjectProperty ;
    rdfs:domain prim:Dependency ; rdfs:range prim:Primitive .
prim:hasConstraint a owl:ObjectProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:Constraint .
prim:hasValidationProfile a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:ValidationProfile .
prim:profile a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:VerificationReport ; rdfs:range prim:ValidationProfile .
prim:executorKind a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:PrimitiveVersion ; rdfs:range prim:ExecutorKind .
prim:generatedBy a owl:ObjectProperty ;
    rdfs:subPropertyOf prov:wasGeneratedBy ; rdfs:range prov:Activity .
prim:attributedTo a owl:ObjectProperty ;
    rdfs:subPropertyOf prov:wasAttributedTo ; rdfs:range prov:Agent .
prim:derivedFrom a owl:ObjectProperty ;
    rdfs:subPropertyOf prov:wasDerivedFrom ; rdfs:range prov:Entity .
prim:publishedVersion a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:Publication ; rdfs:range prim:PrimitiveVersion .
prim:supersedes a owl:ObjectProperty ;
    rdfs:domain prim:Publication ; rdfs:range prim:Publication .
prim:validatedBy a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:Publication ; rdfs:range prim:ValidationRecord .
prim:hasCheck a owl:ObjectProperty ;
    rdfs:domain prim:ValidationRecord ; rdfs:range prim:CheckResult .
prim:module a owl:ObjectProperty ;
    rdfs:domain prim:OntologyRelease ; rdfs:range prim:OntologyModule .
prim:validationArtifact a owl:ObjectProperty ;
    rdfs:domain prim:ValidationRecord ; rdfs:range prim:Artifact .
prim:partOfTask a owl:ObjectProperty ;
    rdfs:domain prim:TaskRecord ; rdfs:range prim:Task .
prim:graphOfTask a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:TaskGraph ; rdfs:range prim:Task .
prim:entryNode a owl:ObjectProperty ;
    rdfs:domain prim:TaskGraph ; rdfs:range prim:Activation .
prim:hasNode a owl:ObjectProperty ;
    rdfs:domain prim:TaskGraph ; rdfs:range prim:Activation .
prim:nodeOf a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:TaskGraph ;
    owl:inverseOf prim:hasNode .
prim:hasEdge a owl:ObjectProperty ;
    rdfs:domain prim:TaskGraph ; rdfs:range prim:TaskEdge .
prim:edgeFrom a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:TaskEdge ; rdfs:range prim:Activation .
prim:edgeTo a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:TaskEdge ; rdfs:range prim:Activation .
prim:activatesVersion a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:PrimitiveVersion .
prim:produced a owl:ObjectProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:Artifact .
prim:messageFrom a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:PrimitiveMessage ; rdfs:range prim:Activation .
prim:messageTo a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:PrimitiveMessage ; rdfs:range prim:Activation .
prim:correlation a owl:ObjectProperty ;
    rdfs:domain prim:PrimitiveMessage ; rdfs:range prim:Activation .
prim:payloadArtifact a owl:ObjectProperty ;
    rdfs:domain prim:PrimitiveMessage ; rdfs:range prim:Artifact .
prim:subjectArtifact a owl:ObjectProperty ;
    rdfs:domain prim:Record ; rdfs:range prim:Artifact .
prim:subjectComponent a owl:ObjectProperty ;
    rdfs:domain prim:Evidence ; rdfs:range prim:RepoComponent .
prim:subjectNeed a owl:ObjectProperty ;
    rdfs:domain prim:Evidence ; rdfs:range prim:Need .
prim:subjectCitationSet a owl:ObjectProperty ;
    rdfs:domain prim:Evidence ; rdfs:range prim:CitationSet .
prim:subjectVersion a owl:ObjectProperty ;
    rdfs:domain prim:Record ; rdfs:range prim:PrimitiveVersion .
prim:hasEvidence a owl:ObjectProperty ;
    rdfs:domain prim:VerificationReport ; rdfs:range prim:Evidence .
prim:hasFailure a owl:ObjectProperty ;
    rdfs:domain prim:VerificationReport ; rdfs:range prim:ObservedFailure .
prim:hasImplication a owl:ObjectProperty ;
    rdfs:domain prim:VerificationReport ; rdfs:range prim:Implication .
prim:hasGuidance a owl:ObjectProperty ;
    rdfs:domain prim:VerificationReport ; rdfs:range prim:Guidance .
prim:implicatesActivation a owl:ObjectProperty ;
    rdfs:domain prim:Implication ; rdfs:range prim:Activation .
prim:implicatesVersion a owl:ObjectProperty ;
    rdfs:domain prim:Implication ; rdfs:range prim:PrimitiveVersion .
prim:guidanceTarget a owl:ObjectProperty ;
    rdfs:domain prim:Guidance ; rdfs:range prim:Activation .
prim:demandNeed a owl:ObjectProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:Need .
prim:resolutionEvidence a owl:ObjectProperty ;
    rdfs:domain prim:Need ; rdfs:range prim:Evidence .
prim:inTerritory a owl:ObjectProperty ;
    rdfs:domain prim:Record ; rdfs:range prim:Territory .
prim:hasNeed a owl:ObjectProperty ;
    rdfs:domain prim:NeedGraph ; rdfs:range prim:Need .
prim:runsPattern a owl:ObjectProperty ;
    rdfs:domain prim:PatternRun ; rdfs:range prim:AgentPattern .
prim:usesPattern a owl:ObjectProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:AgentPattern .
prim:usesSourceModel a owl:ObjectProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:SourceModel .
prim:hasRegion a owl:ObjectProperty ;
    rdfs:domain prim:SourceModel ; rdfs:range prim:SourceRegion .
prim:hasUnit a owl:ObjectProperty ;
    rdfs:domain prim:SourceRegion ; rdfs:range prim:KnowledgeUnit .
prim:hasCitation a owl:ObjectProperty ;
    rdfs:domain prim:KnowledgeUnit ; rdfs:range prim:Citation .
prim:supportsClaim a owl:ObjectProperty ;
    rdfs:domain prim:Citation ; rdfs:range prim:Claim .
prim:citesSource a owl:ObjectProperty ;
    rdfs:domain prim:Citation ; rdfs:range prim:SourceRegion .
prim:planOp a owl:ObjectProperty ;
    rdfs:domain prim:HarnessPlan ; rdfs:range prim:HarnessOp .
prim:seedOp a owl:ObjectProperty ;
    rdfs:domain prim:HarnessPlan ; rdfs:range prim:HarnessOp .
prim:guardedBy a owl:ObjectProperty ;
    rdfs:domain prim:HarnessPlan ; rdfs:range prim:HarnessOp .
prim:poolEntry a owl:ObjectProperty ;
    rdfs:domain prim:PatternRun ; rdfs:range prim:KnowledgePoolEntry .
prim:sessionOf a owl:ObjectProperty ;
    rdfs:domain prim:Session ; rdfs:range prim:Activation .

# --- controlled-term properties (values are individuals, not literals) -------
prim:activationState a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:Activation ; rdfs:range prim:ActivationState .
prim:channel a owl:ObjectProperty ;
    rdfs:domain prim:TaskEdge ; rdfs:range prim:Channel .
prim:dependencyKind a owl:ObjectProperty ;
    rdfs:domain prim:Dependency ; rdfs:range prim:DependencyKind .
prim:messageKind a owl:ObjectProperty ;
    rdfs:domain prim:PrimitiveMessage ; rdfs:range prim:MessageKind .
prim:evidenceSource a owl:ObjectProperty ;
    rdfs:domain prim:Evidence ; rdfs:range prim:EvidenceSource .
prim:evidenceResult a owl:ObjectProperty ;
    rdfs:domain prim:Record ; rdfs:range prim:EvidenceResult .
prim:verdict a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:VerificationReport ; rdfs:range prim:Verdict .
prim:certainty a owl:ObjectProperty ;
    rdfs:domain prim:Implication ; rdfs:range prim:Certainty .
prim:guidanceAction a owl:ObjectProperty ;
    rdfs:domain prim:Guidance ; rdfs:range prim:GuidanceAction .
prim:usageScope a owl:ObjectProperty ;
    rdfs:domain prim:UsageRecord ; rdfs:range prim:UsageScope .
prim:resolution a owl:ObjectProperty ;
    rdfs:domain prim:Need ; rdfs:range prim:Resolution .
prim:previousRelease a owl:ObjectProperty , owl:FunctionalProperty ;
    rdfs:domain prim:OntologyRelease ; rdfs:range prim:OntologyRelease .

# --- datatype properties ----------------------------------------------------
prim:recordedAt a owl:DatatypeProperty ; rdfs:range xsd:dateTime .
prim:createdAt a owl:DatatypeProperty ; rdfs:range xsd:dateTime .
prim:startedAt a owl:DatatypeProperty ; rdfs:range xsd:dateTime .
prim:endedAt a owl:DatatypeProperty ; rdfs:range xsd:dateTime .
prim:publishedAt a owl:DatatypeProperty ; rdfs:range xsd:dateTime .
prim:withdrawnAt a owl:DatatypeProperty ; rdfs:range xsd:dateTime .
prim:name a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:description a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:versionLabel a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:versionOrdinal a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:versionMajor a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:versionMinor a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:versionPatch a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:descriptorHash a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:candidateHash a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:jsonHash a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:rdfHash a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:contentHash a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:mediaType a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:byteSize a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:locator a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:locatorKind a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:interfaceKind a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:selectionSummary a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:requestTemplate a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:inputSchema a owl:DatatypeProperty ; rdfs:range rdf:JSON .
prim:outputSchema a owl:DatatypeProperty ; rdfs:range rdf:JSON .
prim:constraintKey a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:constraintValue a owl:DatatypeProperty ; rdfs:range rdf:JSON .
prim:enforcedBy a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:scopePattern a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:requiredEvidence a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:passThreshold a owl:DatatypeProperty ; rdfs:range xsd:decimal .
prim:profileId a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:checkName a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:checkOutcome a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:checkDetail a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:objective a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:acceptanceCriterion a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:taskState a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:localizedRequest a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:attempt a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:routingIndex a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:graphState a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:revisionRound a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:maxNodes a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:maxParallel a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:blocking a owl:DatatypeProperty ; rdfs:range xsd:boolean .
prim:versionRange a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:payloadText a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:payloadStructured a owl:DatatypeProperty ; rdfs:range rdf:JSON .
prim:round a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:acked a owl:DatatypeProperty ; rdfs:range xsd:boolean .
prim:sequence a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:command a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:exitCode a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:criterion a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:errorText a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:rationale a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:modelCalls a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:inputTokens a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:outputTokens a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:costMicros a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:wallMillis a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:cpuMillis a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:executions a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:modelProfile a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:patternName a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:planState a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:poolEntryKind a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:sessionState a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:pendingQuestion a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:artifactAlias a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:releaseVersion a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:releaseHash a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:modulePath a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:catalogRevision a owl:DatatypeProperty ; rdfs:range xsd:integer .
prim:license a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:sourceUri a owl:DatatypeProperty ; rdfs:range xsd:string .
prim:commitSha a owl:DatatypeProperty ; rdfs:range xsd:string .
```

**Controlled terms are individuals, not strings.** States, results, verdicts, channels, and scopes are IRIs drawn from declared classes (`prim:stateDone`, `prim:resultFail`, `prim:verdictPass`, `prim:channelMessage`, …), and the properties that carry them are **object** properties: `prim:activationState a owl:ObjectProperty ; rdfs:range prim:ActivationState`. This is valid OWL, avoids the `non-datatype-range` warning that `cubecast`'s validator raises for a datatype property whose range is a class, and keeps queries unchanged (`?a prim:activationState prim:stateDone`). A string-valued state was rejected for the reason that matters in practice: `"Done"`, `"done"`, and `"DONE"` would be three states, and a typo would be a valid record. `prim:checkOutcome` and `prim:taskState` stay strings because they are free-form operator-facing values with no closed set; S21 is restricted to the closed sets.

Ranges in OWL do not enforce anything in this engine, so S21 checks every controlled-term value against the declared class. The TBox gives the vocabulary; the shape check gives the guarantee (§13.0 R3).

**One accepted warning.** `prim:inputSchema`, `prim:outputSchema`, `prim:constraintValue`, and `prim:payloadStructured` are datatype properties whose range is `rdf:JSON` — not an XSD datatype, so `OwlManager::validate` reports `non-datatype-range` (warning severity, never an error). The alternative, `xsd:string`, would lose the datatype that tells a reader and a serializer that the lexical form is JSON; the warning is recorded in the boot validation report and surfaced by `library ontology status` rather than suppressed. A test asserts the warning set is exactly these four properties, so a new one cannot hide in the noise.

`prim:recordedAt` is on every record. **Top-level** task records carry `prim:partOfTask` directly: `Task`, `TaskGraph`, `Activation`, `PrimitiveMessage`, `Evidence`, `VerificationReport`, `UsageRecord`, `Artifact`, `Session`, `Need`, `NeedGraph`, `Territory`, `WorkerCard`, `SourceModel`, `HarnessPlan`, `PatternRun`, `RepoComponent`, `CitationSet`. Sub-records (`TaskEdge`, `ObservedFailure`, `Implication`, `Guidance`, `SourceRegion`, `KnowledgeUnit`, `Citation`, `Claim`) inherit the task through their parent and are not required to repeat it; S2 checks both properties — a top-level record must name its task, and every sub-record must be reachable from one. Repeating `partOfTask` on every leaf would double the quad count of a report for no query benefit.

### 13.6 TBox — family modules

Family modules add the two family classes, the family version class, and any predicate that only that family's records use. They do not redeclare core terms and they do not introduce new graphs.

| Module | Adds | Family-specific predicates |
|---|---|---|
| `prim-tool.ttl` | `prim:ToolPrimitive ⊑ prim:Primitive`, `prim:ToolVersion ⊑ prim:PrimitiveVersion` | `prim:endpointTemplate`, `prim:authScheme`, `prim:sideEffectClass` |
| `prim-code.ttl` | `CodePrimitive`, `CodeVersion` | `prim:contractRef`, `prim:carriedTestRef`, `prim:interfaceRef`, `prim:dependencyManifestRef`, `prim:provenanceRef` (the five fields), `prim:moduleRole` |
| `prim-dev.ttl` | `DevPrimitive`, `DevVersion` | `prim:componentPath`, `prim:localObjective`, `prim:ownershipPattern`, `prim:buildTarget` |
| `prim-math.ttl` | `MathPrimitive`, `MathVersion` | `prim:methodContract`, `prim:premise`, `prim:goal`, `prim:proofSketch`, `prim:obligation`, `prim:leanArtifact` |
| `prim-knowledge.ttl` | `KnowledgePrimitive`, `KnowledgeVersion` | `prim:sourceScope`, `prim:entityIndexRef`, `prim:unitIndexRef`, `prim:representationPolicy`, `prim:auditSampleRate` |
| `prim-agent.ttl` | `AgentPrimitive`, `AgentVersion` | `prim:patternKind`, `prim:organizerRole`, `prim:criticRole`, `prim:selectorRole`, `prim:poolKind` |
| `prim-navigation.ttl` | `NavigationPrimitive`, `NavigationVersion` | `prim:territoryCount`, `prim:partitionDigest`, `prim:evidenceDensity`, `prim:needThreshold` |
| `prim-harness.ttl` | `HarnessPrimitive`, `HarnessVersion` | `prim:applicationScope`, `prim:compositionContract`, `prim:opSignature`, `prim:guardKind`, `prim:seedPlanRef` |

Example — the tool module's complete content, showing the pattern every other module follows:

```turtle
@prefix prim: <urn:mm:prim:> .
@prefix owl:  <http://www.w3.org/2002/07/owl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd:  <http://www.w3.org/2001/XMLSchema#> .

prim:ToolPrimitive a owl:Class ;
    rdfs:subClassOf prim:Primitive ;
    rdfs:label "tool primitive"@en ;
    rdfs:comment "A schema-function pair with a descriptor interface and deterministic argument grounding."@en .
prim:ToolVersion a owl:Class ;
    rdfs:subClassOf prim:PrimitiveVersion ;
    rdfs:label "tool primitive version"@en .

prim:ToolPrimitive owl:disjointWith
    prim:CodePrimitive, prim:MathPrimitive, prim:KnowledgePrimitive,
    prim:AgentPrimitive, prim:DevPrimitive, prim:NavigationPrimitive, prim:HarnessPrimitive .

prim:endpointTemplate a owl:DatatypeProperty ;
    rdfs:domain prim:ToolVersion ; rdfs:range xsd:string .
prim:authScheme a owl:DatatypeProperty ;
    rdfs:domain prim:ToolVersion ; rdfs:range xsd:string .
prim:sideEffectClass a owl:DatatypeProperty ;
    rdfs:domain prim:ToolVersion ; rdfs:range xsd:string .
```

Each of the eight primitive classes carries the same seven disjointness statements, so the family partition is 28 triples total and is checkable without `AllDisjointClasses`. The partition is load-bearing: a version typed as two families is a schema error (S4), and a family whose class is missing from the TBox cannot be written at all because the encoder resolves the family token through the declared classes rather than string concatenation.

---

### 13.7 ABox identity, literals, and ordering

**Identity.** The encoder never mints an IRI from a free-text value. A record's IRI comes from its position in a parent (§13.3 grammar), from a content hash (resources, artifacts, dependency edges), or from a ULID assigned once at creation. Consequence: re-encoding an unchanged record after a crash yields byte-identical quads, which is what makes journal replay idempotent and V13's kill test pass.

**Literals.** JSON has more scalar distinctions than RDF; the mapping is fixed so hashes are stable across languages and reloads.

| JSON value | RDF form | Rule |
|---|---|---|
| string | plain literal (`xsd:string` lexical) | no datatype appended; `cubecast` normalizes `xsd:string` to a simple literal on read |
| localized string | `@en` language-tagged literal | only `prim:name`, `prim:description`, `prim:rationale`; the tag is part of the hash |
| integer | `"6"^^xsd:integer` | no leading `+`, no leading zeros |
| decimal | `"0.975"^^xsd:decimal` | fixed scale 3 for probabilities; scale preserved otherwise |
| boolean | `"true"^^xsd:boolean` | lowercase lexical form only |
| timestamp | `"2026-11-14T09:31:00Z"^^xsd:dateTime` | UTC, `Z`, second precision |
| enum | IRI individual | resolved through a declared controlled class; an unknown token is a write error, never a new individual |
| null / absent | no triple | `Option::None` means “delete the predicate”, not “write an empty string” |
| nested object | child node | IRI derived from the parent; child typed with its class |
| array of scalars, order semantic | child nodes with `prim:sequence` | e.g. guidance targets, required evidence, check order |
| array of scalars, order irrelevant | repeated triples on the parent | e.g. `prim:channel`, `prim:hasEvidence` |
| array of objects | one child node per element, each with `prim:sequence` | e.g. failures, implications, units |

**The ordering rule is not cosmetic.** `Vec<Constraint>`, `Vec<ObservedFailure>`, and the ordered requirement list inside a structured message all carry meaning in their order. RDF is a set, so the encoder writes `prim:sequence 0..n-1` on each child and the decoder sorts by it. Two consequences are tested: S12 rejects a duplicate or missing sequence number, and the canonical hash sorts children by `prim:sequence` before serializing, so a permutation of the input `Vec` with the same order produces the same hash.

**Size caps.** `prim:description` ≤ 4 KiB, `prim:payloadStructured` ≤ 8 KiB, `prim:payloadText` ≤ 32 KiB, `prim:inputSchema`/`prim:outputSchema` ≤ 16 KiB each. Above the cap the encoder refuses with `SchemaViolation` and the caller must store an artifact and reference it (`prim:payloadArtifact`). This is the enforcement of R1: the graph never becomes a blob store by accident, and a single oversized payload cannot blow up every subsequent query and export.

**Text safety.** Literals are written through `Literal` constructors, never string-concatenated into SPARQL. The only SPARQL text the primitive service builds is the query template plus bound IRIs that have already passed `Id::new`; free text is passed as a bound value by the query API or escaped with the engine's literal formatter. A test feeds `" } UNION { ?s ?p ?o` through every string field and asserts the resulting query still returns exactly the intended rows.

### 13.8 Record-by-record ABox mapping

Every row is a golden fixture in `mm-primitive-ontology/tests/golden/<type>.ttl`; the decode direction is asserted against the Rust struct, the encode direction against the fixture.

| Rust type (§2.3 and phases) | OWL class | IRI (§13.3) | Graph | Required predicates |
|---|---|---|---|---|
| `PrimitiveDescriptor` (identity) | `prim:Primitive` + family class | `prim:<family>:<ULID>` | catalog | `prim:name`, `prim:hasVersion` |
| `PrimitiveDescriptor` (version) | `prim:PrimitiveVersion` + `<Family>Version` | `<primitive>:v<semver>` | catalog | `prim:versionOf`, `prim:versionLabel`, `prim:versionOrdinal`, `prim:descriptorHash`, `prim:jsonHash`, `prim:rdfHash`, `prim:executorKind`, `prim:hasInterface`, `prim:hasValidationProfile` |
| `InterfaceDescriptor` | `prim:InterfaceDescriptor` | `<version>:iface` | catalog | `prim:interfaceKind`, `prim:selectionSummary`, `prim:requestTemplate` |
| `ResourceRef` + `ResourceHandle` | `prim:<Kind>Resource` | `prim:res:<hash16>` | catalog | `prim:contentHash`, `prim:mediaType`, `prim:byteSize`, `prim:locatorKind`, `prim:locator` |
| `PrimitiveDependency` | `prim:Dependency` | `prim:dep:<hash16>` | catalog | `prim:dependsOn`, `prim:dependencyKind`, `prim:blocking` |
| `Constraint` (all five) | `prim:<Kind>Constraint` | `<version>:con:<n>` | catalog | `prim:constraintKey`, `prim:constraintValue`, `prim:enforcedBy` |
| `ValidationProfileId` | `prim:ValidationProfile` | `prim:profile:<name>.<maj>` | catalog | `prim:profileId`, `prim:requiredEvidence`, `prim:passThreshold` |
| `Provenance` | `prim:PrimitiveProvenance` + `prov:Entity` | `prim:prov:<hash16>` | provenance | `prim:generatedBy`, `prov:generatedAtTime` |
| publication record | `prim:Publication` | `prim:pub:<ULID>` | catalog | `prim:publishedVersion`, `prim:validatedBy`, `prim:publishedAt` |
| validation record | `prim:ValidationRecord` | `prim:val:<ULID>` | validation | `prim:candidateHash`, `prim:verdict`, `prim:hasCheck` |
| `CheckOutcome` | `prim:CheckResult` | `<validation>:check:<n>` | validation | `prim:checkName`, `prim:checkOutcome`, `prim:sequence` |
| `TaskId` / task header | `prim:Task` | `prim:task:<ULID>` | task | `prim:objective`, `prim:taskState`, `prim:createdAt` |
| `TaskGraph` | `prim:TaskGraph` | `<task>:graph` | task | `prim:graphOfTask`, `prim:revisionRound`, `prim:maxNodes`, `prim:entryNode` |
| `Activation` | `prim:Activation` | `<task>:node:<n>` | task | `prim:nodeOf`, `prim:activatesVersion`, `prim:localizedRequest`, `prim:activationState`, `prim:attempt` |
| `Dependency` (task edge) | `prim:TaskEdge` | `<task>:edge:<n>` | task | `prim:edgeFrom`, `prim:edgeTo`, `prim:channel`, `prim:blocking` |
| `PrimitiveMessage` | `prim:PrimitiveMessage` | `<task>:msg:<ULID>` | task | `prim:messageFrom`, `prim:messageTo`, `prim:messageKind`, `prim:round`, exactly one payload |
| `Evidence` | `prim:Evidence` | `<task>:ev:<ULID>` | task | `prim:evidenceSource`, `prim:evidenceResult`, exactly one subject, `prim:round` |
| `VerificationReport` | `prim:VerificationReport` | `<task>:report:<n>` | task | `prim:verdict`, `prim:profile`, `prim:hasEvidence` |
| `ObservedFailure` | `prim:ObservedFailure` | `<report>:failure:<n>` | task | `prim:criterion`, `prim:errorText`, `prim:sequence` |
| `ImplicatedPrimitive` | `prim:Implication` | `<report>:impl:<n>` | task | `prim:certainty`, `prim:rationale`, one of activation/version |
| `RevisionGuidance` | `prim:Guidance` | `<report>:guide:<n>` | task | `prim:guidanceAction`, `prim:guidanceTarget`, `prim:sequence` |
| `UsageRecord` | `prim:UsageRecord` | `<task>:use:<n>` | usage | `prim:usageScope`, `prim:modelCalls`, `prim:inputTokens`, `prim:outputTokens`, `prim:costMicros` (runtime executions also carry `prim:executions`, `prim:wallMillis`, `prim:cpuMillis`) |
| `ArtifactRef` | `prim:Artifact` | `prim:artifact:<sha256>` | task | `prim:contentHash`, `prim:mediaType`, `prim:byteSize` |
| `SessionId` | `prim:Session` | `<task>:session:<ULID>` | task | `prim:sessionState`, `prim:sessionOf` |
| `ClarificationNeeded` payload | `prim:Session` + `prim:pendingQuestion` | as above | task | `prim:pendingQuestion` |
| Navigation `Need` | `prim:Need` | `<task>:need:<n>` | task | `prim:description`, `prim:resolution` |
| Navigation `NeedGraph` | `prim:NeedGraph` | `<task>:needs` | task | `prim:partOfTask`, `prim:hasNeed` |
| `Territory` | `prim:Territory` | `<task>:territory:<n>` | task | `prim:name`, `prim:contentHash` |
| `WorkerCard` | `prim:WorkerCard` | `<task>:worker:<n>` | task | `prim:description`, `prim:inTerritory` |
| `SourceModel` | `prim:SourceModel` | `<task>:source:<n>` | task | `prim:name`, `prim:hasRegion` |
| `KnowledgeUnit` | `prim:KnowledgeUnit` | `<task>:unit:<ULID>` | task | `prim:description`, `prim:hasCitation` |
| `Citation` | `prim:Citation` | `<task>:cite:<n>` | task | `prim:citesSource`, `prim:supportsClaim` |
| `Claim` | `prim:Claim` | `<task>:claim:<n>` | task | `prim:description` |
| `HarnessPlan` | `prim:HarnessPlan` | `<task>:plan:<n>` | task | `prim:planOp`, `prim:seedOp`, `prim:planState` |
| `HarnessOp` | `prim:HarnessOp` | `prim:hop:<name>` | catalog | `prim:opSignature`, `prim:applicationScope` |
| `AgentPattern` | `prim:AgentPattern` | `prim:pattern:<name>` | catalog | `prim:patternName`, `prim:patternKind` |
| `PatternRun` | `prim:PatternRun` | `<task>:pattern:<n>` | task | `prim:runsPattern`, `prim:poolEntry` |
| `KnowledgePoolEntry` | `prim:KnowledgePoolEntry` | `<task>:pool:<n>` | task | `prim:poolEntryKind`, `prim:description` |
| `RepoComponent` | `prim:RepoComponent` | `<task>:component:<n>` | task | `prim:componentPath`, `prim:localObjective` |
| catalog generation | `prim:CatalogState` | `urn:mm:prim:catalog:state` | catalog | `prim:catalogRevision` |
| ontology release | `prim:OntologyRelease` | `mmont:<semver>` | release | `prim:releaseVersion`, `prim:releaseHash`, `prim:module` |

Three mapping decisions worth stating because they are the ones a reviewer would otherwise question:

1. **A version is a descriptor.** There is no separate descriptor node beside `prim:PrimitiveVersion`. The descriptor *is* the immutable version record; a “change to a descriptor” is a new version. This removes an entire class of “descriptor and version disagree” bugs and makes R5 enforceable by a shape check rather than by discipline.
2. **Evidence and reports are task-scoped even when they describe catalog objects.** An `Evidence` about a version is a fact observed during a task, not a property of the version. It carries `prim:subjectVersion` and `prim:partOfTask`; cross-task analysis joins through the version. This keeps the catalog immutable during tasks (§5) while still supporting “has this version ever failed?” (Q8).
3. **`HarnessOp` and `AgentPattern` are catalog records, not task records.** They are admitted through the publish path like any other primitive component; a `PatternRun` or `HarnessPlan` in a task references them by IRI, and sub-records inherit the task through their parent rather than repeating `prim:partOfTask` (13.5).

Family extension rows (one per family, all in the family module): tool adds `prim:endpointTemplate`, `prim:authScheme`, `prim:sideEffectClass` on `ToolVersion`; code adds the five resource links on `CodeVersion` (`prim:contractRef`, `prim:carriedTestRef`, `prim:interfaceRef`, `prim:dependencyManifestRef`, `prim:provenanceRef`); dev adds `prim:componentPath`, `prim:buildTarget`, `prim:ownershipPattern` on `DevVersion` and `prim:componentPath` on `RepoComponent`; math adds `prim:methodContract`, `prim:premise`, `prim:goal`, `prim:proofSketch`, `prim:obligation`, `prim:leanArtifact`; knowledge adds `prim:sourceScope`, `prim:representationPolicy`, `prim:auditSampleRate` plus `prim:entityIndexRef`/`prim:unitIndexRef`; agent adds `prim:organizerRole`, `prim:criticRole`, `prim:selectorRole`, `prim:poolKind`; navigation adds `prim:territoryCount`, `prim:partitionDigest`, `prim:evidenceDensity`, `prim:needThreshold`; harness adds `prim:compositionContract`, `prim:guardKind`, `prim:seedPlanRef`.

### 13.9 Reification rules (no RDF-star)

`cubecast` returns `Unsupported` for quoted triples, so the design reifies deliberately rather than discovering the limitation late. Five patterns cover every n-ary or attributed statement in the system:

1. **Attributed edge.** A `prim:Dependency` or `prim:TaskEdge` is a node with two endpoint properties plus attributes (`dependencyKind`, `versionRange`, `channel`, `blocking`). Endpoints are `owl:FunctionalProperty`, so a malformed edge with two sources is detectable (S11).
2. **Observation.** `prim:Evidence` is a node whose subject is one of five typed predicates (`subjectArtifact`, `subjectComponent`, `subjectNeed`, `subjectCitationSet`, `subjectVersion`), plus source, result, command, exit code, and round. Exactly-one-subject is S14. This is the pattern that makes “evidence about a version” and “evidence about an artifact” the same query shape.
3. **Attribution.** `prim:Implication` links a report to an activation and/or a version with `certainty` and `rationale`; the report links implications with `prim:hasImplication`. An implication is never a bare triple because certainty and rationale are the payload the revision loop consumes.
4. **Check.** `prim:CheckResult` links a `prim:ValidationRecord` to one named check with an outcome, detail, and sequence. The validation verdict is derived from the checks by the publisher and cross-checked by S19; it is stored, not inferred, so a failed check cannot disappear from history.
5. **Activity.** Provenance uses PROV-O: a build/validation/publication is a `prov:Activity`, an operator or service is a `prov:Agent`, and records point at them with `prim:generatedBy`/`prim:attributedTo`, which are declared subproperties of `prov:wasGeneratedBy`/`prov:wasAttributedTo`. Derivation between artifacts uses `prov:wasDerivedFrom` through `prim:derivedFrom`.

**What is not reified.** Plain attributes (`name`, `versionLabel`, `modelCalls`) stay direct triples. Graphs are not used as statement identity: a graph per statement would multiply the registered graph set, break the sat-clause routing model, and make a single record's write span stores. The named-graph boundary is a lifecycle boundary (catalog / task / usage / validation / release), not a statement boundary.

**Multiple values are legal only where the domain says so.** `prim:hasNode`, `prim:channel`, `prim:hasEvidence`, `prim:requiredEvidence`, `prim:usesResource` are multi-valued by design. `prim:versionOf`, `prim:hasInterface`, `prim:edgeFrom`, `prim:edgeTo`, `prim:messageFrom`, `prim:messageTo`, `prim:activatesVersion`, `prim:graphOfTask`, `prim:publishedVersion`, `prim:validatedBy` are functional and checked. The contract's cardinality lives in one place — the TBox — and the checks read it from there at test time, so a TBox edit that relaxes a cardinality also relaxes its check in the same commit.

### 13.10 Worked example (golden fixture `tool-descriptor-and-task.ttl`)

One tool version, its publication, and a two-node task that used it. This is the fixture behind `mm-primitive-ontology/tests/golden/`, and the JSON in §10.1–§10.3 is the projection of the same records.

```turtle
@prefix prim:    <urn:mm:prim:> .
@prefix xsd:     <http://www.w3.org/2001/XMLSchema#> .
@prefix rdf:     <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix prov:    <http://www.w3.org/ns/prov#> .

# ---------- catalog: one tool primitive, version 1.2.0 ----------------------
<urn:mm:prim:tool:01J9Z0K3Q4>
    a prim:ToolPrimitive ;
    prim:name "invoice.lookup" ;
    prim:description "Find invoices by customer and month; return line items and totals."@en ;
    prim:hasVersion <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0> .

<urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0>
    a prim:ToolVersion , prim:PrimitiveVersion ;
    prim:versionOf <urn:mm:prim:tool:01J9Z0K3Q4> ;
    prim:versionLabel "1.2.0" ;
    prim:versionOrdinal 3 ;
    prim:versionMajor 1 ; prim:versionMinor 2 ; prim:versionPatch 0 ;
    prim:descriptorHash "sha256:9c1e0b7a4f2d…" ;
    prim:jsonHash "sha256:0c9d4a1b8e33…" ;
    prim:rdfHash "sha256:41ab7f0c2d19…" ;
    prim:executorKind prim:executorModelResident ;
    prim:hasInterface <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0:iface> ;
    prim:usesResource <urn:mm:prim:res:5d0e9c1a7b3f4421> ;
    prim:hasConstraint <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0:con:0> ;
    prim:hasDependency <urn:mm:prim:dep:9f2c31a0b7d84e12> ;
    prim:hasValidationProfile <urn:mm:prim:profile:tool.1> ;
    prim:generatedBy <urn:mm:prim:act:01J9ZQ1M0A> ;
    prim:recordedAt "2026-11-14T09:31:00Z"^^xsd:dateTime .

<urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0:iface>
    a prim:InterfaceDescriptor ;
    prim:interfaceKind "natural-language+typed" ;
    prim:selectionSummary "Use when customer and month are known but invoice ids are not." ;
    prim:requestTemplate "Find invoices for {customer} in {month}." ;
    prim:inputSchema "{\"type\":\"object\",\"required\":[\"customer\",\"month\"]}"^^rdf:JSON ;
    prim:outputSchema "{\"type\":\"object\",\"required\":[\"invoices\"]}"^^rdf:JSON .

<urn:mm:prim:res:5d0e9c1a7b3f4421>
    a prim:ToolResource ;
    prim:contentHash "sha256:5d0e9c1a…" ;
    prim:mediaType "application/schema+json" ;
    prim:byteSize 2841 ;
    prim:locatorKind "object-store" ;
    prim:locator "cas://tool/invoice-lookup/1.2.0" .

<urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0:con:0>
    a prim:BudgetConstraint ;
    prim:constraintKey "budget" ;
    prim:constraintValue "{\"max_calls_per_invocation\":6,\"max_tokens\":24000}"^^rdf:JSON ;
    prim:enforcedBy "ToolFrame::invoke" .

<urn:mm:prim:dep:9f2c31a0b7d84e12>
    a prim:Dependency ;
    prim:dependsOn <urn:mm:prim:tool:01J9YV7T2C> ;
    prim:dependencyKind prim:depRequires ;
    prim:versionRange ">=1.0.0,<2.0.0" ;
    prim:blocking true .

<urn:mm:prim:profile:tool.1>
    a prim:ValidationProfile ;
    prim:profileId "tool.1" ;
    prim:requiredEvidence "schema-conformance" , "grounded-arguments" ;
    prim:passThreshold "1.0"^^xsd:decimal .

<urn:mm:prim:profile:software.1>
    a prim:ValidationProfile ;
    prim:profileId "software.1" ;
    prim:requiredEvidence "build" , "tests" ;
    prim:passThreshold "1.0"^^xsd:decimal .

# ---------- publication and validation lineage ------------------------------
<urn:mm:prim:pub:01JB2N8R4K>
    a prim:Publication ;
    prim:publishedVersion <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0> ;
    prim:validatedBy <urn:mm:prim:val:01JB2N7X1D> ;
    prim:publishedAt "2026-11-20T16:02:11Z"^^xsd:dateTime ;
    prim:attributedTo <urn:mm:prim:agent:publisher> ;
    prim:supersedes <urn:mm:prim:pub:01J9V0Q2E7> .

<urn:mm:prim:val:01JB2N7X1D>
    a prim:ValidationRecord ;
    prim:candidateHash "sha256:9c1e0b7a4f2d…" ;
    prim:verdict prim:verdictPass ;
    prim:hasCheck <urn:mm:prim:val:01JB2N7X1D:check:0> , <urn:mm:prim:val:01JB2N7X1D:check:1> ;
    prim:validationArtifact <urn:mm:prim:artifact:7e1a0c95b2d4438f> ;
    prim:recordedAt "2026-11-20T15:58:40Z"^^xsd:dateTime .

<urn:mm:prim:val:01JB2N7X1D:check:0>
    a prim:CheckResult ; prim:checkName "schema-conformance" ; prim:checkOutcome "pass" ; prim:sequence 0 .
<urn:mm:prim:val:01JB2N7X1D:check:1>
    a prim:CheckResult ; prim:checkName "grounded-arguments" ; prim:checkOutcome "pass" ; prim:sequence 1 .

# ---------- task, graph, activations, edge ----------------------------------
<urn:mm:prim:task:01JB7Q2M8X>
    a prim:Task ;
    prim:objective "Email Acme about the March invoice total; update the billing model if the schema differs." ;
    prim:acceptanceCriterion "A sent-email artifact and a passing billing test run." ;
    prim:taskState "running" ;
    prim:createdAt "2026-12-03T09:58:02Z"^^xsd:dateTime .

<urn:mm:prim:task:01JB7Q2M8X:graph>
    a prim:TaskGraph ;
    prim:graphOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:revisionRound 2 ; prim:maxNodes 32 ; prim:maxParallel 4 ;
    prim:graphState "running" ;
    prim:entryNode <urn:mm:prim:task:01JB7Q2M8X:node:0> ;
    prim:hasNode <urn:mm:prim:task:01JB7Q2M8X:node:0> , <urn:mm:prim:task:01JB7Q2M8X:node:1> ;
    prim:hasEdge <urn:mm:prim:task:01JB7Q2M8X:edge:0> .

<urn:mm:prim:task:01JB7Q2M8X:node:0>
    a prim:Activation ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:nodeOf <urn:mm:prim:task:01JB7Q2M8X:graph> ;
    prim:activatesVersion <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0> ;
    prim:localizedRequest "find the invoice email from acme in march" ;
    prim:activationState prim:stateDone ;
    prim:attempt 1 ;
    prim:produced <urn:mm:prim:artifact:5d0e9c1a7b3f4421a0c3> .

<urn:mm:prim:task:01JB7Q2M8X:node:1>
    a prim:Activation ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:nodeOf <urn:mm:prim:task:01JB7Q2M8X:graph> ;
    prim:activatesVersion <urn:mm:prim:dev:01J9W4B8C1:v0.4.1> ;
    prim:localizedRequest "change User.id to Ulid in models/user.rs and notify consumers" ;
    prim:activationState prim:statePending ;
    prim:attempt 0 .

<urn:mm:prim:task:01JB7Q2M8X:edge:0>
    a prim:TaskEdge ;
    prim:edgeFrom <urn:mm:prim:task:01JB7Q2M8X:node:0> ;
    prim:edgeTo <urn:mm:prim:task:01JB7Q2M8X:node:1> ;
    prim:channel prim:channelData , prim:channelMessage ;
    prim:blocking true .

# ---------- message, evidence, report ---------------------------------------
<urn:mm:prim:task:01JB7Q2M8X:msg:01JB7R3C9P>
    a prim:PrimitiveMessage ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:messageFrom <urn:mm:prim:task:01JB7Q2M8X:node:0> ;
    prim:messageTo <urn:mm:prim:task:01JB7Q2M8X:node:1> ;
    prim:messageKind prim:kindRequirement ;
    prim:round 2 ;
    prim:payloadStructured "{\"change\":\"field type\",\"path\":\"models/user.rs::User.id\",\"breaking\":true}"^^rdf:JSON ;
    prim:correlation <urn:mm:prim:task:01JB7Q2M8X:node:0> ;
    prim:createdAt "2026-12-03T10:00:00Z"^^xsd:dateTime ;
    prim:acked false .

<urn:mm:prim:task:01JB7Q2M8X:ev:01JB7S1A2B>
    a prim:Evidence ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:round 2 ;
    prim:evidenceSource prim:sourceTestRunner ;
    prim:evidenceResult prim:resultFail ;
    prim:subjectArtifact <urn:mm:prim:artifact:5d0e9c1a7b3f4421a0c3> ;
    prim:command "cargo test -p billing" ;
    prim:exitCode 101 ;
    prim:generatedBy <urn:mm:prim:act:01JB7S0K9T> ;
    prim:recordedAt "2026-12-03T10:04:12Z"^^xsd:dateTime .

<urn:mm:prim:task:01JB7Q2M8X:report:1>
    a prim:VerificationReport ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:verdict prim:verdictFail ;
    prim:profile <urn:mm:prim:profile:software.1> ;
    prim:revisionRound 2 ;
    prim:hasFailure <urn:mm:prim:task:01JB7Q2M8X:report:1:failure:0> ;
    prim:hasImplication <urn:mm:prim:task:01JB7Q2M8X:report:1:impl:0> ;
    prim:hasGuidance <urn:mm:prim:task:01JB7Q2M8X:report:1:guide:0> ;
    prim:hasEvidence <urn:mm:prim:task:01JB7Q2M8X:ev:01JB7S1A2B> ;
    prim:recordedAt "2026-12-03T10:04:30Z"^^xsd:dateTime .

<urn:mm:prim:task:01JB7Q2M8X:report:1:failure:0>
    a prim:ObservedFailure ;
    prim:criterion "tests" ;
    prim:subjectArtifact <urn:mm:prim:artifact:5d0e9c1a7b3f4421a0c3> ;
    prim:errorText "2 tests failed: serialization::roundtrip, api::create" ;
    prim:evidenceResult prim:resultFail ;
    prim:sequence 0 .

<urn:mm:prim:task:01JB7Q2M8X:report:1:impl:0>
    a prim:Implication ;
    prim:implicatesActivation <urn:mm:prim:task:01JB7Q2M8X:node:1> ;
    prim:implicatesVersion <urn:mm:prim:dev:01J9W4B8C1:v0.4.1> ;
    prim:certainty prim:certaintyDirect ;
    prim:rationale "failing test names a symbol in this component" ;
    prim:sequence 0 .

<urn:mm:prim:task:01JB7Q2M8X:report:1:guide:0>
    a prim:Guidance ;
    prim:guidanceAction prim:actionReactivate ;
    prim:guidanceTarget <urn:mm:prim:task:01JB7Q2M8X:node:1> ;
    prim:rationale "repair serialization, then re-run the billing tests" ;
    prim:sequence 0 .

# ---------- usage -----------------------------------------------------------
<urn:mm:prim:task:01JB7Q2M8X:use:7>
    a prim:UsageRecord ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:usageScope prim:scopeExecution ;
    prim:subjectVersion <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0> ;
    prim:modelCalls 4 ; prim:inputTokens 3110 ; prim:outputTokens 402 ;
    prim:costMicros 8120 ; prim:wallMillis 6400 ; prim:cpuMillis 1200 ; prim:executions 2 ;
    prim:modelProfile "resident-small" ;
    prim:recordedAt "2026-12-03T10:02:44Z"^^xsd:dateTime .

# ---------- artifact ---------------------------------------------------------
<urn:mm:prim:artifact:5d0e9c1a7b3f4421a0c3>
    a prim:Artifact ;
    prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
    prim:contentHash "sha256:5d0e9c1a…" ;
    prim:mediaType "text/x-diff" ;
    prim:byteSize 4210 ;
    prim:artifactAlias "models/user.rs.patch" .
```

What this fixture is designed to prove: the catalog subgraph is closed (version → interface, resource, constraint, dependency, profile, activity); the task subgraph is closed (task → graph → nodes/edge → message/evidence/report → failure/implication/guidance → artifact, with usage attached); every n-ary statement has an IRI; no blank nodes appear; and the same records decode into the §2.3 structs without information loss. V13 deletes the JSON projections of this task, reloads from the fixture, and asserts the same activation set, verdict, implicated set, and cost.

### 13.11 Shape checks and write-time validation

Three enforcement points, in order: the Rust validator (authoritative, called before any write), the transactional writer (atomicity and duplicate detection), and the S-checks (periodic and pre-publish sweep, also run in CI over goldens). A record never reaches the store through a path that skips the validator; `PrimitiveStore::insert` is `pub(crate)` and the only public write APIs are typed.

| ID | Invariant | Error code | Enforced |
|---|---|---|---|
| S1 | every `PrimitiveVersion` has exactly one `hasInterface`, and that node is typed `InterfaceDescriptor` | `E-ONTO-101` | write + sweep |
| S2 | every top-level `TaskRecord` has `partOfTask` → existing `Task`; every sub-record is reachable from one; every catalog record is reachable from a `Primitive` or a release | `E-ONTO-102` | write + sweep |
| S3 | `versionOf` exactly one; the primitive's `hasVersion` backlink exists | `E-ONTO-103` | write |
| S4 | a version is typed with exactly one family class | `E-ONTO-104` | write |
| S5 | a published version has `descriptorHash`/`jsonHash`/`rdfHash`, and all three recompute equal | `E-ONTO-105` | publish + load |
| S6 | every `dependsOn` target exists; every `versionRange` parses as a semver range | `E-ONTO-106` | write |
| S7 | `constraintKey` unique per version; every `constraintValue` parses as JSON | `E-ONTO-107` | write |
| S8 | every resource has `contentHash`, `mediaType`, `byteSize`; the hash is 64 hex chars | `E-ONTO-108` | write |
| S9 | every activation's `activatesVersion` exists (published or task-local induced) | `E-ONTO-109` | write |
| S10 | activation → graph → task agree (`nodeOf`/`graphOfTask`/`partOfTask` all the same task) | `E-ONTO-110` | write |
| S11 | task edge endpoints are in the same graph; exactly one `edgeFrom`/`edgeTo`; blocking graph is acyclic | `E-ONTO-111` | write |
| S12 | `sequence` is 0..n-1 with no duplicate under one parent | `E-ONTO-112` | write |
| S13 | message `from`/`to` in the same task; exactly one payload form; ≤ caps | `E-ONTO-113` | write |
| S14 | evidence has exactly one subject predicate; source/result are declared individuals | `E-ONTO-114` | write |
| S15 | report evidence is in the same task; verdict is a declared individual | `E-ONTO-115` | write |
| S16 | implication targets exist (activation in same task, version in catalog) | `E-ONTO-116` | write |
| S17 | guidance target is an activation in the same task | `E-ONTO-117` | write |
| S18 | usage scope declared; numeric fields non-negative; `outputTokens ≤ max_tokens` constraint when one is in scope | `E-ONTO-118` | write |
| S19 | publication → validatedBy → verdict `pass`; checks cover the profile's `requiredEvidence`; version is the one validated | `E-ONTO-119` | publish |
| S20 | release modules all present; every module hash matches the manifest | `E-ONTO-120` | boot |
| S21 | every controlled-term-valued property points at an instance of its declared class | `E-ONTO-121` | sweep |
| S22 | no active‐graph record belongs to a closed task older than the retention window; no archived record is referenced by an active record | `E-ONTO-122` | nightly |

Four representative S-queries. Each returns violating subjects only, so a non-empty result is a failure and the test asserts `0 rows`. The four `PREFIX` lines are prepended to every query the crate sends (`QueryId` constants carry them); they are shown once here to keep the examples readable.

```sparql
PREFIX prim: <urn:mm:prim:>
PREFIX rdf:  <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX xsd:  <http://www.w3.org/2001/XMLSchema#>

# S1 — version without exactly one interface
SELECT ?v WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    ?v a prim:PrimitiveVersion .
    FILTER NOT EXISTS { ?v prim:hasInterface ?i . ?i a prim:InterfaceDescriptor }
  }
}

# S4 — version typed with zero or two families. The family classes are enumerated
# locally rather than read through rdfs:subClassOf, because subclass triples live in
# the schema graph and this query must stay single-graph on the write path.
SELECT ?v (COUNT(DISTINCT ?f) AS ?families) WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    ?v a prim:PrimitiveVersion .
    OPTIONAL {
      ?v a ?f .
      VALUES ?f { prim:ToolVersion prim:CodeVersion prim:MathVersion prim:KnowledgeVersion
                  prim:AgentVersion prim:DevVersion prim:NavigationVersion prim:HarnessVersion }
    }
  }
} GROUP BY ?v HAVING (COUNT(DISTINCT ?f) != 1)

# S9/S10 — activation whose version is missing or whose task chain disagrees
SELECT ?n WHERE {
  GRAPH <urn:mm:graph:prim:task> {
    ?n a prim:Activation ; prim:nodeOf ?g ; prim:partOfTask ?t .
    ?g prim:graphOfTask ?t2 .
    FILTER(?t != ?t2)
    FILTER NOT EXISTS { ?n prim:activatesVersion ?v }
  }
}

# S19 — publication whose validation did not pass or did not cover the profile
SELECT ?pub WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    ?pub a prim:Publication ; prim:validatedBy ?val ; prim:publishedVersion ?v .
    ?v prim:hasValidationProfile ?prof .
    ?prof prim:requiredEvidence ?req .
  }
  GRAPH <urn:mm:graph:prim:validation> {
    ?val prim:verdict ?verdict .
    FILTER(?verdict != prim:verdictPass)
    FILTER NOT EXISTS {
      ?val prim:hasCheck ?c2 . ?c2 prim:checkName ?req ; prim:checkOutcome "pass"
    }
  }
}
```

The S4 query uses `GROUP BY ... HAVING`; the S19 query spans two graphs. Both are supported by the engine, but S19 is a cross-graph join and therefore runs only in the nightly sweep and pre-publish check, never on a hot path.

**Why the write path does not run these queries mid-transaction.** `cubecast`'s `RdfTransaction` exposes `insert`, `delete`, and `commit` — there is no query method, so “insert, query the uncommitted state, roll back on violation” is not available. The design instead evaluates each shape over a `CandidateGraph`: the quads read for the affected subjects before the write, plus the candidate quads, held in memory. One `ShapeSpec` table defines each check once and generates both the Rust evaluator and the S-query text, and a test asserts the two agree on the violating fixture. Cheap structural facts (IRI grammar, literal types, caps, enum membership) are checked directly on the struct before encoding; neighbour facts (does the primitive exist, does the graph agree) come from the pre-write read.

Read-before-write is race-free only because the process is the single writer and holds the per-subject write lock (§13.17); there is no isolation level to lean on, and the plan does not pretend there is one. The nightly sweep is still needed: it catches records written by an older release, a partial archive, or a bug in the evaluator, and it is the only place cross-graph checks run.

---

### 13.12 The `mm-primitive-ontology` crate

**Feature choice.** Metamind already depends on `cubecast` with `default-features = false, features = ["graph"]`. The ontology crate adds `"owl"`:

```toml
cubecast = { path = "…/cubecast/crates/cubecast", default-features = false,
             features = ["graph", "owl"] }
```

`graph` implies `storage` (the Oxigraph adapter and the multi-graph router). `owl` gives `OwlManager` for read-only hierarchy, applicable-property, and schema-validation queries. The `application` feature is deliberately **not** enabled: it pulls every subsystem including HTTP, MCP, document extraction, and MinerU, and the `Cubecast` facade that dispatches `Command` values — none of which this layer needs. The consequence is that the layer talks to `RdfStore`/`OwlManager` directly, which is the same surface `mm-graph` already uses; there is no second engine, no second dependency graph, and no version skew.

**Module layout.**

```
crates/mm-primitive-ontology/
  src/lib.rs                 # PrimitiveStore, Commit, LoadReport
  src/names.rs               # every prim: IRI as a const; sync-gated against the TTL
  src/graphs.rs              # allowlist, registration check, archive resolution
  src/error.rs               # OntologyError → PrimitiveError → CLI exit code
  src/canonical.rs           # N-Quads writer, JCS JSON, rdfHash/jsonHash
  src/encode/catalog.rs      # primitive, version, interface, resource, dependency, constraint
  src/encode/task.rs         # task, graph, activation, edge, message, evidence, report, usage
  src/encode/domain.rs       # knowledge, navigation, harness, agent, dev records
  src/decode/*.rs            # inverse of each encoder; one function per record type
  src/shapes.rs              # S1–S22, single-graph and sweep variants
  src/store.rs               # open/from_shared, transactions, typed writes, queries, export
  tests/golden/*.ttl         # one fixture per record type + the §13.10 composite
  tests/roundtrip.rs         # property tests over generated records
  tests/persistent.rs        # RocksDB reopen, export/import, archive satellite
```

**Public API (the only write surface).**

```rust
pub struct PrimitiveStore {
    backend: GraphBackend,              // keeps the store alive; not Clone
    store: Arc<dyn RdfStore>,
    graphs: GraphSet,                   // schema, catalog, task, validation, provenance, usage, release
}

impl PrimitiveStore {
    pub fn open(path: &Path) -> Result<Self, OntologyError>;
    pub fn in_memory() -> Result<Self, OntologyError>;
    pub fn from_shared(store: Arc<dyn RdfStore>) -> Result<Self, OntologyError>;
    pub fn load_release(&self, manifest: &ReleaseManifest) -> Result<LoadReport, OntologyError>;

    pub fn put_version(&self, d: &PrimitiveDescriptor) -> Result<Commit, OntologyError>;
    pub fn get_version(&self, p: &PrimitiveId, v: &PrimitiveVersion)
        -> Result<Option<PrimitiveDescriptor>, OntologyError>;
    pub fn publish(&self, pubrec: &PublicationRecord) -> Result<Commit, OntologyError>;
    pub fn withdraw(&self, pubrec: &PublicationId, at: DateTime<Utc>) -> Result<Commit, OntologyError>;

    pub fn open_task(&self, t: &TaskHeader) -> Result<Commit, OntologyError>;
    pub fn put_graph(&self, g: &TaskGraph) -> Result<Commit, OntologyError>;
    pub fn set_activation(&self, a: &Activation) -> Result<Commit, OntologyError>;
    pub fn append_message(&self, m: &PrimitiveMessage) -> Result<Commit, OntologyError>;
    pub fn append_evidence(&self, e: &Evidence) -> Result<Commit, OntologyError>;
    pub fn put_report(&self, r: &VerificationReport) -> Result<Commit, OntologyError>;
    pub fn append_usage(&self, u: &UsageRecord) -> Result<Commit, OntologyError>;

    pub fn query(&self, q: QueryId, args: &QueryArgs) -> Result<QueryRows, OntologyError>;
    pub fn export(&self, scope: ExportScope, format: RdfFormat) -> Result<Vec<u8>, OntologyError>;
}
```

`from_shared` is how the service composes with `mm-serve`: the process already owns one `GraphEngine` (`Arc<dyn RdfStore>`), and opening a second handle on the same RocksDB directory would fail at the engine lock. The CLI opens its own store only when no server is running, and then read-only.

**Open and schema load.**

```rust
use std::sync::Arc;
use cubecast::core::config::{StorageBackend, StorageConfig};
use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad};
use cubecast::owl::OwlManager;
use cubecast::rdf::{parse_quads, RdfFormat};

pub fn open(path: &Path) -> Result<PrimitiveStore, OntologyError> {
    let storage = StorageConfig {
        backend: StorageBackend::Persistent,
        path: Some(path.to_path_buf()),
        ..StorageConfig::default()
    };
    let backend = cubecast::graph::GraphBackend::single(&storage)
        .map_err(OntologyError::open)?;
    let store = backend.rdf_store();
    Ok(PrimitiveStore { backend, store, graphs: GraphSet::default() })
}

fn load_module(store: &Arc<dyn RdfStore>, graph: &GraphName, bytes: &[u8])
    -> Result<Vec<Quad>, OntologyError>
{
    let quads = parse_quads(RdfFormat::Turtle, bytes, Some("urn:mm:ontology:primitive:"))
        .map_err(OntologyError::parse)?;
    // The parser returns default-graph quads; every schema quad belongs in one graph.
    Ok(quads.into_iter().map(|q| Quad { graph: graph.clone(), ..q }).collect())
}
```

**Typed write (descriptor).**

```rust
pub fn put_version(&self, d: &PrimitiveDescriptor) -> Result<Commit, OntologyError> {
    validate_descriptor(d)?;                       // IRI grammar, caps, enum membership
    let quads = encode::catalog::descriptor(d, &self.graphs)?;

    // Uniqueness: the same version IRI may be rewritten only with the same rdfHash.
    if let Some(existing) = self.read_hash(&d.version_iri())? {
        if existing != d.rdf_hash {
            return Err(OntologyError::Conflict { iri: d.version_iri(), .. });
        }
    }

    // Neighbour facts are read with the store, not the transaction (none available).
    let candidate = CandidateGraph::assemble(&self.store, &quads, &self.graphs)?;
    shapes::check(&candidate, ShapeSet::WRITE)?;    // same ShapeSpec as S1–S18

    let mut tx = self.store.transaction().map_err(OntologyError::store)?;
    tx.insert(&quads).map_err(OntologyError::store)?;
    let revision = self.bump_catalog_revision(tx.as_mut())?;
    tx.commit().map_err(OntologyError::store)?;
    Ok(Commit { revision, quads: quads.len(), rdf_hash: d.rdf_hash.clone() })
}
```

What this snippet pins down: validation and encoding happen before any store write; encoding is pure and testable without a store; the duplicate check compares hashes rather than overwriting (NC12); shape evaluation uses a candidate graph assembled from the pre-write read, because the transaction cannot be queried; and the catalog revision bump is in the same commit, which is what makes the query cache correct (§13.13).

**Reads and decoding.** A record read is one `QuadPattern` scoped to its graph and subject:

```rust
let quads = self.store.get(
    QuadPattern::new()
        .with_subject(Term::Iri(Id::new(&iri)?))
        .with_graph(self.graphs.catalog.clone()),
)?;
```

Children (interface, constraints, dependencies, failures) are followed by property, not by a graph scan. For a batch (composition reads 20 descriptors), the query uses `VALUES ?v { … }` and returns all rows in one round trip; the decoder groups by subject. N+1 reads are therefore a bug in the caller, not an accepted cost, and the integration test asserts one query per batch.

**Export.** Through the trait object, `serialize` is the default `Unsupported` (the multi-graph router does not override it), so the crate owns a small canonical N-Quads writer in `canonical.rs`; Turtle is rendered by `OxigraphStore::dump_to_string` only in single-store mode. This is a deliberate limitation, stated in the runbook: `library export --format turtle` requires single-store mode; `--format nquads` always works, including in multi-graph mode, because it is built from a `CONSTRUCT`.

**Error mapping.**

| `OntologyError` | Cause | `PrimitiveError` | CLI exit |
|---|---|---|---|
| `Drift` | recomputed hash ≠ stored hash; module hash ≠ manifest | `VersionMismatch` | 5 |
| `Conflict` | IRI exists with a different body | `VersionMismatch` | 5 |
| `Shape { code }` | S-check violation | `SchemaViolation` | 2 |
| `Unavailable` | store or satellite degraded | `ResourceUnavailable` | 7 |
| `Cap` | payload/record over a size cap | `InvalidRequest` | 2 |
| `Parse` | TTL/JSON/range parse failure | `SchemaViolation` | 2 |
| `Store` | engine error | `Internal` | 1 |

### 13.13 Operational query catalog

Every query is a named constant with a golden expected result; the service never accepts SPARQL from the model. Queries that affect a decision (Q3, Q4, Q5, Q9, Q12) fail closed when the relevant store is degraded, because an empty result from a missing satellite would otherwise read as “no dependents” and silently skip a revision.

| ID | Question | Graph(s) | Used by |
|---|---|---|---|
| Q1 | candidates in a family matching text | catalog | discovery |
| Q2 | interface-only descriptor (no resource) | catalog | assess, `inspect --interface-only` |
| Q3 | dependency closure of a version (depth ≤ 5) | catalog | composition, publish check |
| Q4 | reverse dependents of a primitive (impact) | catalog | revision planning |
| Q5 | current published version of a primitive | catalog | invoke resolution |
| Q6 | activation set and states for a task | task | `graph status`, resume |
| Q7 | evidence about an artifact/component/need | task | verification, diagnosis |
| Q8 | tasks where a version was implicated in a failure | task | library health, assessment prior |
| Q9 | usage rollup by scope/family/version | usage (+ catalog) | meter, evaluation |
| Q10 | demand vs activation audit (`D(q)`, `\|A_q\|`) | task | Prop. 3.1 checks |
| Q11 | unresolved/partial needs | task | navigation |
| Q12 | publication lineage (version → validation → checks → artifacts → activity) | catalog + validation + provenance | audit, `library status` |
| Q13 | versions typed with an undeclared class | catalog + schema | nightly sweep |
| Q14 | retention candidates (closed tasks past window) | task | retention job |
| Q15 | catalog revision (cache key) | catalog | cache |
| Q16 | schema release history and migration ledger | release | boot, `library ontology status` |

The same preamble applies to the query catalog.

```sparql
PREFIX prim: <urn:mm:prim:>
PREFIX xsd:  <http://www.w3.org/2001/XMLSchema#>

# Q1 — tool candidates for a request, with selection summaries only
SELECT ?v ?name ?summary ?ordinal WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    ?v a prim:ToolVersion ; prim:versionOf ?p ; prim:hasInterface ?i ;
       prim:versionOrdinal ?ordinal .
    ?p prim:name ?name .
    ?i prim:selectionSummary ?summary .
    FILTER(CONTAINS(LCASE(?name), LCASE("invoice")) || CONTAINS(LCASE(?summary), LCASE("invoice")))
  }
} ORDER BY ?name DESC(?ordinal) LIMIT 20

# Q3 — dependency closure (property path, transitive, cycle-safe)
SELECT DISTINCT ?dep WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    <urn:mm:prim:tool:01J9Z0K3Q4:v1.2.0> prim:hasDependency/prim:dependsOn+ ?dep .
  }
}

# Q4 — reverse dependents (who breaks if this primitive changes)
SELECT DISTINCT ?v WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    ?v prim:hasDependency ?e . ?e prim:dependsOn <urn:mm:prim:tool:01J9YV7T2C> .
  }
}

# Q5 — current published version
SELECT ?v ?ordinal WHERE {
  GRAPH <urn:mm:graph:prim:catalog> {
    ?pub a prim:Publication ; prim:publishedVersion ?v .
    ?v prim:versionOf <urn:mm:prim:tool:01J9Z0K3Q4> ; prim:versionOrdinal ?ordinal .
    FILTER NOT EXISTS { ?later prim:supersedes ?pub }
    FILTER NOT EXISTS { ?pub prim:withdrawnAt ?when }
  }
} ORDER BY DESC(?ordinal) LIMIT 1

# Q9 — cost by scope for one task (recomputable per-completed-task cost)
SELECT ?scope (SUM(?calls) AS ?calls) (SUM(?cost) AS ?micros) WHERE {
  GRAPH <urn:mm:graph:prim:usage> {
    ?u a prim:UsageRecord ; prim:partOfTask <urn:mm:prim:task:01JB7Q2M8X> ;
       prim:usageScope ?scope ; prim:modelCalls ?calls ; prim:costMicros ?cost .
  }
} GROUP BY ?scope
```

Two graph-level details that the implementer must not lose: (a) `cubecast` writes managed data into named graphs, so every query is written with an explicit `GRAPH` clause — a query without one returns nothing and looks like a data bug; (b) `GRAPH ?g` expands to the union of registered graphs, which is convenient for diagnostics but wrong for Q3–Q5, where an archive duplicate would silently change a result. Decision queries name their graph explicitly, and archive graphs are not named in any decision query.

**Cache.** A `CatalogCache` keyed by `(catalogRevision, QueryId, canonical args)` holds decoded results. `catalogRevision` is read once per request from `urn:mm:prim:catalog:state` and bumped in every catalog transaction (Q15). The cache is per process, bounded at 4,096 entries, and dropped entirely when a publication or withdrawal commits. V14's stale-hit test publishes mid-run and asserts zero stale reads.

### 13.14 Lifecycles

**Boot.** Open → allowlist check against `config/graphs.rdf` → release hash check → idempotent schema load (§13.4) → `OwlManager` lint → shape sweep over catalog with `ShapeSet::BOOT` (violations are logged, and an error-severity finding marks the store read-only rather than aborting the server: a corrupted catalog must not take down unrelated tasks) → publish the catalog revision.

**Task open.** One transaction writes `prim:Task`, `prim:TaskGraph`, and the entry activation. The workspace projector then writes `task.json` and an initial `graph.json` from the just-written records; the projection digest is stored in `state.json` and in the task's `prim:graphState` transition.

**Round.** (1) `put_graph` writes the revised graph, new nodes, new edges, and updated localized requests in one transaction, bumping `revisionRound`. (2) Each activation transition is a small transaction on the node (state, attempt, produced artifact). (3) Messages append one transaction each, keyed by message ULID so retries are idempotent. (4) Evidence appends one transaction each. (5) A report is one transaction covering report + failures + implications + guidance, because a report with implications missing is worse than no report. (6) At round close, usage records from the journal are inserted in one transaction, then the journal rows are deleted. The workspace projection is regenerated at the same point, so the model and the graph never disagree about a finished round.

**Crash between (6a) and (6b).** The journal rows remain; boot replays them by record IRI. Because the IRI is deterministic and the insert is a set insert, replay cannot duplicate. If the RDF commit succeeded and the journal clear failed, replay is a no-op; if the RDF commit failed, replay is the recovery. This is the only place where “exactly once” is approximated by idempotence, and V13's kill test targets it.

**Publish.** One transaction on the main store writes: the `ValidationRecord` + its `CheckResult`s (validation graph), the `Publication` (catalog), the `prov:Activity` and its `used`/`wasGeneratedBy` edges (provenance), and the catalog revision bump. All writable primitive graphs are registered on the same store precisely so this can be one transaction; `cubecast` has no cross-store transaction, and a publish split across stores could leave a publication without its validation. If a deployment moves validation to a satellite, publish must fall back to a two-phase “validation first, publication second, reconcile on boot” flow — documented as a deliberate non-default.

**Withdrawal.** Withdrawal is a property of the publication, not a new publication: one transaction sets `prim:withdrawnAt` on the publication and records the reason and actor in a `prov:Activity`. Q5 excludes withdrawn publications with `FILTER NOT EXISTS { ?pub prim:withdrawnAt ?when }`. The version, its subgraph, and the publication itself are never deleted (R5); a withdrawn version remains resolvable by exact IRI so old records still decode.

**Retention and archive.** Nightly: select closed tasks older than 30 days (Q14); insert their records into `urn:mm:graph:prim:task:archive:<YYYY>` on the read-only-to-readers/writable-to-admin satellite; verify the archived quad count per task matches; then delete from the active graph in one transaction. Cross-store atomicity is unavailable, so the order is insert → verify → delete, and a crash after insert leaves duplicates that the next run's verify step detects and the delete step removes. Archive queries are diagnostic only; no decision query reads an archive graph.

**Backup and restore.** `GraphAdmin::backup` (multi-graph) or `OxigraphStore::backup` (single) produces a consistent copy plus `manifest.json` with generation, engine revision, store ids, directories, and quad counts. Restore is manual into a fresh directory; the runbook then requires `library ontology verify --release <semver>` (hash check) and `library verify --sample 100` (recompute `rdfHash` for a random sample of versions) before the server is allowed to serve. A backup that cannot pass both is not a backup.

**Degraded mode.** If a satellite is unavailable, `GraphAdmin::status` reports it and every query that spans it returns `OntologyError::Unavailable` rather than empty rows. The service refuses composition and publish (both depend on catalog/validation completeness) and allows read-only task inspection of the active graph. This is the fail-closed rule from §13.13.

### 13.15 Canonicalization, hashing, and round-trip fidelity

**Canonical N-Quads.** No blank nodes; IRIs already ASCII and normalized by the grammar; literals normalized by the §13.7 table; lines sorted by (subject, predicate, object, graph); one space between terms; ` .` terminator; UTF-8 without BOM. The writer is 80 lines and is the same code used for export and for hashing, so “the hash matches” and “the export is reproducible” cannot diverge.

**Volatile predicates excluded from the hash.** `prov:generatedAtTime`, `prim:recordedAt`, `prim:publishedAt`, `prim:withdrawnAt`, `prim:catalogRevision`, and the `prim:versionOrdinal`-independent ordering of unreferenced children. Everything else is semantic. The exclusion list is a constant with a test that fails if a newly added property name ends in `At` and is not on the list — a cheap guard against accidentally hashing a clock.

**Three hashes, three jobs.**

| Hash | Computed over | Purpose |
|---|---|---|
| `prim:descriptorHash` | canonical JSON (RFC 8785 JCS) of the descriptor struct | identity of the contract; what a caller pins |
| `prim:jsonHash` | SHA-256 of the exact JSON stored in the registry journal | drift detection between journal and RDF |
| `prim:rdfHash` | SHA-256 of canonical N-Quads of the version subgraph | integrity of the stored graph |

On load: recompute `rdfHash` from quads → compare → decode → re-encode to canonical JSON → recompute `descriptorHash` → compare. A mismatch at either step is `OntologyDrift` and the record is not served. This catches the three failure modes that matter: a partial write (quad set changed), a decoder bug (round-trip changed the struct), and a hand edit (both changed).

**Round-trip protocol.** Property tests generate a record from the fixture generator, encode → decode → encode, and assert the two quad sets are equal and the two canonical JSON documents are equal. Contract tests compare against the checked-in golden TTL. Integration tests write to a persistent store, close, reopen, and repeat the comparison. V13 adds the behavioural layer: export, wipe, import, resume, compare decisions.

**Diff.** `library diff <primitive> <v1> <v2>` renders the graph difference grouped by class and predicate: added/removed resources, changed interface fields, new constraints, changed profile. Because versions are immutable, the diff is exact rather than a best-effort text comparison, and it is what a reviewer reads before approving a publication.

---

### 13.16 Versioning and migration of the ontology itself

**Semver for the vocabulary.** *Major*: a range changes, a property's meaning changes, a term is removed, or a cardinality tightens. *Minor*: new classes, properties, or controlled terms; new optional predicates. *Patch*: labels, comments, deprecation annotations. The rule is enforced at review by `check-ontology-sync.sh`: it diffs the TBox against the previous release and fails on a removed term that is still referenced by an encoder, a query, or a golden fixture, and on a changed range without a major bump.

**Deprecation, not deletion.** A term scheduled for removal gets `owl:deprecated true`, keeps its declaration for two minor releases, and its encoder path is deleted only in the major release that removes the term. Records written under the old term remain readable through a decoder alias for the same two releases. This is why `prim:recordedAt` and the `prim:` namespace are append-mostly: a seven-year archive must remain decodable by a current binary.

**Migration ledger without new vocabulary.** Migrations are `prov:Activity` nodes in `urn:mm:graph:prim:release`, with `prov:used` the old release, `prov:generated` the new release, `prov:startedAtTime`/`prov:endedAtTime`, and `rdfs:comment` carrying the human description and the record count. Reusing PROV avoids inventing a migration vocabulary that would itself need versioning. `library ontology status` renders the ledger (Q16).

**Procedure for a breaking release.**

1. Freeze writes to the affected graphs (`frames.*.enabled=false` plus a maintenance flag on the registry).
2. Export the affected graphs to N-Quads; this is the rollback point.
3. Load the new release into a *shadow* store, run the migration encoder against the export, and run the full S-sweep plus a 100-record hash sample.
4. Dual-read: serve a canary task class from the shadow store and compare decisions with the live store for 24 hours (or the fixture suite for a pre-production run).
5. Cut over by swapping the store path in configuration and restarting; the old directory is retained read-only for one release cycle.
6. Record the activity in the ledger and update `infodocs/graph-and-plugins.md` with the release and its hash.

No migration edits records in place in the live store. The only in-place operation permitted is the additive minor release described in §13.4, and even that is a transaction that either fully applies or does not.

### 13.17 Concurrency, transactions, and failure atomicity

- **One writer, many readers.** `cubecast` allows one process to own a RocksDB directory for writes; `mm-serve` owns it and every other component gets `Arc<dyn RdfStore>` through `from_shared`. The CLI opens read-only when the server is up and refuses writes with a typed error explaining why.
- **No transaction spans a model call.** A transaction is opened, quads are inserted, shapes are checked, and it commits — all inside one synchronous block. Holding a RocksDB transaction across an LLM round trip would pin a write lock for seconds and turn a slow provider into a global stall.
- **Lock order.** Registry publish lock → catalog revision → task write lock. Task writes never take the registry lock, and the publisher never takes a task lock. The order is documented and asserted by a stress test that publishes while ten tasks write.
- **Per-task and per-subject serialization.** A task's rounds are serialized by a per-task lock, and within a round writes to the same subject are serialized by a subject lock keyed by IRI. Frames may write concurrently to *different* tasks or to append-only records (messages, evidence, usage), which are independent transactions and cannot conflict by construction (distinct IRIs). The subject lock is what makes the pre-write neighbour read in §13.11 safe without transaction isolation. Concurrent writes to the same artifact record are a caller bug caught by the hash comparison.
- **Batch bounds.** A single transaction is capped at 2,000 quads and 256 records; larger imports chunk by record, each chunk atomic, with the release/import ledger recording progress. This keeps RocksDB write batches bounded and makes a failed 10k-descriptor import resumable rather than all-or-nothing.
- **Conflict detection.** Catalog writes compare the stored `rdfHash`; a differing body for an existing IRI is `Conflict`, not last-writer-wins. Task writes are append-only per IRI, so a retry is idempotent.
- **Verification snapshot.** A round boundary is the consistency point: verification reads the task graph and evidence as of the last committed round and never observes half a round, because the round's graph write is one transaction and report writes happen after evidence is committed.
- **Flush policy.** `flush()` after a task checkpoint and before a backup; not per write. A crash loses at most the unflushed tail, which is exactly the journal's open round.

### 13.18 RDF increments by phase (part of each exit gate)

| Phase | RDF increment | Shape checks | Queries | Added gate |
|---|---|---|---|---|
| **P1** | `prim:Task` header, `prim:Artifact` for large exec output; projection contract (`graph.json` generated from RDF) | S2, S18 | Q6 | task open/close round-trips; projection regenerates from RDF with the file deleted |
| **P2** | catalog: `Primitive`, `<Family>Version`, `InterfaceDescriptor`, `ResourceRef`, `Dependency`, `Constraint`, `ValidationProfile`, `CatalogState`; release load | S1–S8, S21 | Q1, Q2, Q5, Q15 | 10k-descriptor load + reload; hash stability; search p95 |
| **P3** | `ToolVersion` fields, `Session` for clarification, `UsageRecord` for execution | S8, S13, S18 | Q1, Q2, Q5 | tool descriptor golden; session resume after reload |
| **P4** | `Evidence`, `VerificationReport`, `ObservedFailure`, `Implication`, `Guidance` | S14–S17 | Q7 | report with implications reloads identically; NC13 |
| **P5** | `TaskGraph`, `Activation`, `TaskEdge`, `PrimitiveMessage`; revision rounds | S9–S13 | Q6, Q10 | graph resume; blocking-cycle rejection (NC14); same-round message visible |
| **P6** | `RepoComponent`, dev activation ownership, re-plan edits, directed messages | S10–S13 | Q4, Q6 | impact query equals the planner's dependency closure |
| **P7** | code's five resource links, carried-test artifact refs, induced `CodeVersion` | S1–S8 | Q1, Q3, Q4 | five fields survive export/import; carried tests resolvable by hash |
| **P8** | `SourceModel`, `SourceRegion`, `KnowledgeUnit`, `Citation`, `Claim` | S2, S12 | Q7 | citation chain reloads; unsupported-unit audit uses Q7 |
| **P9** | `Need`, `NeedGraph`, `Territory`, `WorkerCard` | S2, S12 | Q10, Q11 | demand/activation audit (Prop. 3.1) computed from the graph, not logs |
| **P10** | `MathVersion` contract fields, obligations, `leanArtifact` refs; validation admission | S5, S19 | Q3, Q12 | admission lineage complete; `sorry` fixture cannot produce a `verdictPass` |
| **P11** | `HarnessOp` catalog records, `HarnessPlan`, guard refs | S6, S19 | Q3, Q12 | compiled plan is a graph record; seed fallback recorded |
| **P12** | `Publication`, withdrawal, usage rollups, retention/archive, V13/V14 | S19–S22 | Q9, Q12, Q14, Q16 | publish transaction atomicity; archive/restore drill; negative controls NC11–NC14 |

Each row is additive: a phase does not begin until the previous phase's records load and decode. The reason for attaching increments to phases rather than a separate ontology milestone is that a record type is only designed correctly once its consumer exists; encoding a descriptor before P2's discovery code exists produces fields nobody queries, and §13.22 treats that as a risk with a usage report.

### 13.19 Security and access control

- **No query surface.** The graph is not exposed over HTTP, MCP, or the model CLI. `cubecast`'s `http`/`mcp` features are not enabled, so there is no accidental server to misconfigure. The only SPARQL is in `mm-primitive-ontology` and the permission-checked `graph` read tool.
- **Typed queries with bound arguments.** Query text is a constant; arguments are IRIs validated by `Id::new` or values bound through the query API. Free text never enters the query string (13.7 test).
- **IRI allowlist.** The encoder refuses an IRI outside `urn:mm:prim:`, `urn:mm:ontology:primitive:`, the standard vocabularies, and the task/primitive patterns it generated. A crafted `prim:name` cannot become a predicate.
- **Graph allowlist.** `GraphSet` lists the six writable graphs and resolves archives by pattern; anything else is `UnknownGraph` before a store call. The allowlist is checked against `config/graphs.rdf` at boot.
- **No secrets.** A redaction pass rejects literals matching credential shapes (bearer tokens, private keys, `sk-` keys, long base64 with high entropy) with `SchemaViolation`, and a test feeds each shape. Provenance actors are service identities (`urn:mm:prim:agent:publisher`), never user emails.
- **Untrusted input.** Hashes supplied by a candidate are recomputed, never trusted; `descriptorHash` in a manifest is a claim until the bytes are rehashed. A publication whose validation record was written by an unregistered activity is rejected by S19's activity check in the publish path.
- **Resource bounds.** Every query has `LIMIT`; the query API enforces a 5 s timeout and a 10,000-row cap; a `CONSTRUCT` export is capped at 250k quads per request. These bounds are what keep a scan-based search from becoming a denial-of-service vector when the catalog is large.
- **Read-only archives.** Archive satellites are opened `ro`; the retention job is the only writer and runs as an operator action, not as part of request handling.

### 13.20 Test plan for the ontology layer

**Fixtures.** `GoldenStore` (in-memory + the §13.10 composite), `RecordGenerator` (proptest strategies per record type with boundary values: empty optional, max-length string, 0 and max integers, each enum member, arrays of length 0/1/32), `PersistenceHarness` (tempdir RocksDB, reopen), `MultiGraphHarness` (main + read-only archive satellite), `CrashHarness` (kill between RDF commit and journal clear), `CorruptHarness` (byte-edited TTL, tampered hash, missing module).

| Layer | What is asserted | Count / shape |
|---|---|---|
| Unit — encode | every record type produces the expected quad set; IRIs match the grammar; literals use the mapped datatypes; caps reject | one test per mapped type (35) + 8 boundary tests |
| Unit — decode | every record type decodes from its golden; optional-absent means no triple; enum unknown is an error | one per type |
| Property | encode→decode→encode is equal; hash invariant under child permutation; sequence round-trips order; no blank nodes emitted | 6 properties × 256 cases |
| Contract | golden TTL per type and the composite; golden query rows; TBox snapshot | 36 record goldens + query goldens |
| Shape | each S1–S22 has a passing fixture and a violating fixture that yields its exact error code | 44 tests |
| Integration | boot → load release → write task → round → report → publish → reopen → identical decisions | 12 flows |
| Multi-graph | archive satellite read-only, cross-store Q12, degraded satellite fails closed | 6 tests |
| Adversarial | duplicate IRI with new body; dangling dependency; two interfaces; two families; cycle over blocking edges; evidence with two subjects; message with two payloads; forged publication; oversized payload; SPARQL-injection string; RDF-star document; 2,001-quad transaction | 13 tests |
| Performance | benches below, in-memory and RocksDB, p95 thresholds enforced in CI | 9 benches |
| Validation | V13 (restart/export/projection-deleted equivalence), V14 (query parity at 10k) | 2 experiments |
| Negative controls | NC11 hash mismatch, NC12 version overwrite, NC13 phantom evidence, NC14 blocking cycle | 4 tests |

**Coverage gates.** Every encoder has a decoder test; every `OntologyError` variant is produced by at least one test; every query constant has a golden result and at least one empty-result case; every `ShapeSpec`'s Rust evaluator and generated SPARQL agree on the violating fixture; every declared property appears in at least one encoder, query, or shape (reported, not failed, to avoid blocking a legitimately reserved term); every module in the manifest is loaded by a test that also tampers with its hash.

**What these tests do not prove.** They do not prove that the OWL axioms are logically consistent (there is no reasoner), that a human reading the TTL would agree with the domain (that is review), or that the decisions made from graph data are correct (that is the V-suite). They prove that the representation is complete, stable, and enforced — which is the precondition for everything else.

### 13.21 Performance budgets and capacity

| Operation | Budget (p95) | Measurement |
|---|---|---|
| `put_version` (single descriptor, ~60 quads) | 6 ms | criterion, RocksDB |
| batch import, 100 descriptors | 250 ms | criterion |
| Q1 candidate search, 10k descriptors | 250 ms | criterion, warm cache |
| Q3 dependency closure, depth 5 | 20 ms | criterion |
| Q4 reverse dependents | 15 ms | criterion |
| Q5 published-version resolution | 5 ms | criterion |
| task checkpoint (200 nodes, 1,000 evidence) | 50 ms | criterion |
| report write (10 failures, 10 implications) | 10 ms | criterion |
| export 10k descriptors to N-Quads | 2 s | criterion |
| import 10k descriptors | 8 s | criterion, chunked |
| boot schema load, warm release present | 40 ms | integration |
| boot schema load, cold (6 modules) | 1.5 s | integration |
| nightly S-sweep, 10k versions | 4 s | job timing |
| store size per descriptor | 6–9 KB | quad count × term size |

**The search ceiling is explicit.** Q1 is a substring scan over labels and selection summaries, not an index. At 10k descriptors it fits the budget; at 50k it will not. The design therefore caps the active catalog at 50,000 versions per deployment and fails `library publish` with a typed capacity error beyond it, rather than letting search degrade silently. Adding a full-text index (cubecast embedding/classify layers, or an external index keyed by version IRI) is the documented next step if a deployment needs more; it is out of scope here because it would introduce a second index that can drift from the graph.

Capacity assumptions: ~40 quads per descriptor version, ~25 per activation, ~15 per message, ~20 per evidence, ~30 per report, ~10 per usage record. A 200-node task with 50 messages, 300 evidence records, 10 reports, and 500 usage records is ~12k quads — small enough that task writes are never the bottleneck and retention is driven by count of tasks, not size of one. At 1,000 tasks/month, the active graph is ~12M quads per month before archival; the 30-day window plus yearly archive keeps the active graph bounded and backup time predictable.

### 13.22 Risks specific to the RDF layer

| Risk | Signal | Mitigation |
|---|---|---|
| RDF becomes a mirror, decisions still read JSON | V13 arm (c) diverges after projection deletion | decision paths read only through `PrimitiveStore`; projection is write-only from RDF; V13 in CI |
| Ontology drift across an upgrade | `OntologyDrift` at boot or load | release hash check (R10), no in-place breaking change, shadow-store migration |
| Hash instability | `rdfHash` differs on reload with no write | canonical literal rules + volatile-predicate list + property test over generated values |
| Blank-node leakage | a stored record has a blank subject | writer refuses blank nodes; S2 sweep; export excludes them by construction |
| Catalog search degrades with growth | Q1 p95 breach at 30k | 50k cap + typed capacity error + documented index path |
| Cross-graph query cost | Q12 slow or wrong under multi-graph | decision queries single-graph; lineage precomputed at publish into `prim:Publication` edges |
| Degraded satellite reads as empty | impact query returns no dependents | fail-closed `Unavailable`; status check before impact analysis |
| Transaction too large | RocksDB write stall during import | 2,000-quad / 256-record cap; chunked resumable import |
| Schema manager wipes annotations | labels/comments disappear after an `OwlManager` update | programmatic TBox writes forbidden; TTL is the only writer |
| Archive duplication | same record in active and archive | insert → verify → delete; idempotent by IRI; next run reconciles |
| Over-modelling | properties no query or shape uses | usage report per property; review gate on new terms |
| Over-trusting OWL | a cardinality assumed enforced but unchecked | R3: every operational axiom has an S-check; TBox review checklist |

### 13.23 What is deliberately not in the graph

- **Artifact bytes, repository snapshots, test bundles, Lean toolchains, territory indexes.** Hashes and locators only (R1).
- **Prompts, full model responses, transcripts, agentstream events.** These live in the immutable audit; the graph stores the *decision* records (evidence, reports, usage), not the conversation.
- **Secrets, credentials, user identifiers beyond the service actor.** Never written; redaction test.
- **Per-token or per-request logs.** Usage is aggregated per invocation scope; per-call detail stays in agentstream.
- **Latent vectors, KV caches, embeddings of prompts.** Excluded by §1.4 and O14; an embedding of a *descriptor* would be an index artifact, not a graph record, and is not part of this design.
- **The Being substrate.** `urn:mm:graph:{identity,user,conversation,…}` is a separate vocabulary and store concern; primitive records never write there, and the substrate fragment never renders primitive internals.

With §13 in place, every critical structure has one representation, one write path, one load path, and one set of checks; the JSON schemas in §10 remain the model-facing projection, and the graph is what makes a task resumable, a failure attributable, a publication provable, and a cost recomputable after the fact.

---

## 14. Execution runtime plane — Bashkit, runtime manager, and sessions

This section incorporates `design/primitive/primitive_runtime1.md` into the plan. That design answers a question §1–§4 left implicit: *what executes the model's commands, and how do non-shell languages fit without becoming additional tools?* The answer is a three-plane split — yoagent controls the loop, bashkit supplies the general shell, a `RuntimeManager` supplies language backends — plus explicit state, metering, cancellation, and isolation rules. Everything below is normative for P1 and for every phase that executes code.

### 14.0 Scope, invariants, and reconciliation

The runtime design changes *how* commands execute, not *what* the model may decide. It adds no model tool, no planning stage, and no orchestration layer.

**Runtime rules (normative).**

- **RR1 — The runtime manager is not an orchestrator.** It resolves a language to a backend, manages instances, enforces limits, and returns results. It never decides which script to write, how to decompose a task, or whether a frame is appropriate. Those are model decisions (§1.5 A1, O12).
- **RR2 — Language is not runtime.** A request names a language (`python`); a policy or flag may name a runtime (`cpython-pyo3`, `python-worker`). The registry distinguishes language, runtime, backend mechanism, version, and environment (§14.4).
- **RR3 — One execution tool, forever.** `bash` is the only model-facing execution surface (O15). `python`, `node`, `runtime`, `frame`, and `primitives` are shell commands. A backend that wants its own tool schema is rejected at review, not accommodated.
- **RR4 — Interpreter memory is never durable.** Globals, imported modules, and shell variables are conveniences; the durable record is the workspace plus the graph (O17, §13.2). Restore starts a clean interpreter.
- **RR5 — Files are the interchange format.** Python and Node exchange data through workspace files, never shared objects or in-process handles. Artifact references keep large outputs out of the prompt.
- **RR6 — The backend receives capabilities, not ambient authority.** A backend gets a `RuntimeContext` (filesystem capability, cancellation token, limits, execution id), not the host's `std::fs`, environment, or network.
- **RR7 — Cancellation crosses three lifecycles.** Loop → shell → runtime → interpreter/worker. Cooperative checks are enough for trusted in-process code; untrusted code runs where the host can terminate the process.
- **RR8 — No host-shell fallback.** If the configured runtime is unavailable, the command fails typed (`RuntimeUnavailable`, exit 7). It never silently runs `/usr/bin/python` or the host's Node.
- **RR9 — The build works without Python.** The PyO3 backend is a Cargo feature; a deployment without CPython still builds, boots, and runs bash plus the mock/Node backends.
- **RR10 — Adding a runtime touches one crate and one registration line.** O16 is an architectural constraint, tested by V15, not an aspiration.

**What changes in earlier sections.** §2.1's `RuntimeEnvironment (bashkit | container)` becomes a facade over bashkit *plus* the runtime manager; §2.2 gains `mm-runtime-manager`, `mm-runtime-python`, `mm-runtime-node`, and `mm-exec-session`; §2.4's workspace gains `memory/working.md` and `runtime/meter`; §2.6's meter gains execution fields; §2.7 becomes intentionally serial per session; §2.8 states that PyO3 is not a sandbox; P1 ships the traits, mock backend, session registry, and meter. §13 is unchanged except that runtime usage records now carry `prim:cpuMillis`.

**What does not change.** The twelve phases, the eight frames, the graph/evidence contracts, the V-suite protocol, the single-tool rule, and the Freehand gates. The runtime plane is substrate for all of them, which is why it is specified here rather than inside a family phase.

### 14.1 Planes and component boundaries

| Plane | Component | Owns | Must not own |
|---|---|---|---|
| Control | yoagent (`mm-agent-yoagent`) | conversation, model requests, streaming, tool-call cycle, turn lifecycle, cancellation token | file formats, interpreter lifecycle, frame choice |
| Execution | bashkit (`mm-runtime-bashkit`) | shell parsing, pipelines/redirection, VFS, environment, cwd, builtins, command dispatch, per-command limits | prompting, planning, Python lifecycle, artifact semantics, authorization |
| Language | `RuntimeManager` + backends | backend registry, language→runtime resolution, instance pool, execution, diagnostics, health | shell parsing, frame choice, policy decisions |
| Session | `ExecutionSession` (`mm-exec-session`) | per-session bash, runtimes, workspace, meter, cancellation, policy handle | cross-session sharing of interpreter state |
| Trust/lifecycle | host (`mm-serve`, `mm-agent-runtime`) | identity, sandbox config, permissions, credentials, budgets, approvals, durable storage, recovery | writing the model's plan or choosing its tools |
| Semantics | §13 (`mm-primitive-ontology`) | usage, evidence, task records, provenance | execution itself |

Two boundary rules are load-bearing and are enforced by dependency direction, not convention: `mm-runtime-manager` does not depend on yoagent, and `mm-runtime-node`/`mm-runtime-python` do not depend on bashkit. If either edge appears, the abstraction has failed and V15 fails with it.

### 14.2 The standard turn, end to end

The turn is the Freehand loop with explicit runtime dispatch. Numbered steps are the contract; the table after them records where each fact lands.

1. The user submits a request.
2. The host loads the yoagent session, restores the workspace, and obtains (or creates) the `ExecutionSession` bound to that session id.
3. yoagent builds the request: system prompt, recent conversation, and exactly one tool description (`bash`).
4. The model decides — possibly to answer without executing anything.
5. If it executes, it calls `bash` with `command` and an optional `timeout_s`/`cwd`.
6. The host policy gate checks session identity, budgets, path scopes, network capability, runtime availability, and approval requirements.
7. bashkit parses the command and evaluates it against the VFS.
8. If the command is a language builtin (`python`, `node`) or a service command (`runtime`, `frame`, `primitives`), bashkit dispatches with parsed arguments — never the raw shell line.
9. `RuntimeManager` resolves the backend, acquires an instance, and executes against the shared workspace with the session's cancellation token and limits.
10. The backend returns `RuntimeOutput` (stdout, stderr, exit code, duration, artifacts, diagnostics); bashkit renders it as an ordinary command result with shell semantics.
11. The tool adapter applies the bounded-result policy, returns the result to yoagent, and the loop continues.
12. On round or task boundaries the runtime usage is folded into the meter, `UsageRecord`s, and (for verification-relevant commands) `Evidence`.

| Fact | Recorded in | Authority |
|---|---|---|
| Command text, timeout, cwd | agentstream `run.tool_call` | audit |
| stdout/stderr/exit | workspace `logs/`, bounded preview in the tool result | workspace |
| Runtime execution (backend, version, duration, CPU) | meter + `prim:UsageRecord` (executions, wall, cpu) | graph |
| Artifact bytes | content-addressed store, referenced by `prim:Artifact` | object store |
| Verification command outcome | `prim:Evidence` (source `Runtime`/`TestRunner`, command, exit code) | graph |
| Script exception | stderr + `RuntimeDiagnostic` list, exit code | workspace |
| Session state | bashkit VFS + workspace snapshot | workspace |

Note the asymmetry: the *audit* is agentstream, the *decision record* is the graph, and the *working material* is the workspace. A command that matters to a verdict must produce `Evidence`; a command that only helps the model think does not need a graph record, and the plan does not inflate the graph with every `ls`.

### 14.3 The one model-facing tool

```json
{
  "name": "bash",
  "description": "Execute commands and scripts in the persistent sandboxed workspace.",
  "parameters": {
    "type": "object",
    "properties": {
      "command":   { "type": "string" },
      "timeout_s": { "type": "integer" },
      "cwd":       { "type": "string" }
    },
    "required": ["command"]
  }
}
```

`cwd` is retained from the frozen `v1:bash:1` schema and is validated against the workspace root; the runtime design's two-field variant is a subset, not a competing schema. There is no `execute_python`, `execute_node`, `execute_frame`, `execute_sql`, or `execute_shell` tool, and no per-language timeout policy in the prompt. The model writes `python analysis.py` because that is what a shell does, not because a tool catalogue told it to.

`check-single-tool.sh` asserts three things on every build: the tool registry contains exactly one entry with name `bash`; no crate outside `mm-agent-yoagent` constructs an `AgentTool`; and the prompt's tool description contains no language- or frame-specific instruction. The gate exists because widening the tool surface is the easiest way to accidentally undo Freehand, and it would otherwise pass every functional test.

**Adapter responsibilities (nothing more).** `BashkitTool` implements the pinned yoagent `AgentTool` interface and does exactly six things: accept `command`/`timeout_s`/`cwd`; resolve the session's `ExecutionSession`; pass the request through the policy gate; execute through bashkit; collect stdout/stderr/exit/telemetry into a bounded result; return it to the loop. It does not parse language syntax, choose a runtime, retry on failure, summarize output with a model, or hold provider credentials. The exact `AgentTool` method signatures are taken from the pinned release (`yoagent 0.27.9`), not guessed and not forked; the adapter's tests use the same trait object the loop uses, so a signature drift fails compilation rather than silently changing behaviour.

**Context management.** yoagent's token tracking and overflow handling stay authoritative for the conversation; the runtime does not compact, summarize, or rewrite the transcript. `memory/working.md` is the model's own durable aid (§14.11), and `transcript.json` is the editable copy. Automatic compaction is a fallback when the configured context policy requires it, never a mandatory task step (A3).

### 14.4 Runtime identity, selection, and pinning

| Concept | Example | Purpose |
|---|---|---|
| Language | `python` | what the model writes |
| Runtime | `cpython-pyo3` | concrete implementation |
| Backend | `embedded-cpython` | execution mechanism |
| Version | `3.14.x` | compatibility |
| Environment | `analysis` | package/dependency configuration |

Registration is explicit and validated at boot:

```rust
pub struct RuntimeManager {
    backends: BTreeMap<RuntimeId, Arc<dyn RuntimeBackend>>,
    language_defaults: BTreeMap<String, RuntimeId>,
    policy: RuntimePolicy,           // allowed runtimes per task class, isolation floor
}

impl RuntimeManager {
    pub fn register(&mut self, backend: Arc<dyn RuntimeBackend>) -> Result<(), RuntimeError>;
    pub fn set_default(&mut self, language: &str, runtime: RuntimeId) -> Result<(), RuntimeError>;
    pub fn resolve(&self, language: &str, requested: Option<&RuntimeId>)
        -> Result<Arc<dyn RuntimeBackend>, RuntimeError>;
    pub fn list(&self) -> Vec<RuntimeInfo>;      // id, languages, version, health, isolation
}
```

Resolution order: explicit `--runtime` (if permitted by policy) → session pin → language default → `RuntimeUnavailable`. A session pins the resolved runtime and version in `state.json` (`runtime.pins`) when the first command runs, so a mid-task deploy cannot change semantics under a running script; the pin is recorded in provenance for published artifacts. Determinism rules: same source + args + runtime version + environment + workspace revision ⇒ same output modulo declared nondeterminism (time, randomness, network); the harness records `runtime.id`, `runtime.version`, and `environment.id` in every `RuntimeOutput` and every evaluation report.

`runtime list`, `runtime info <language>`, and `runtime health` are the diagnostic surface. They are ordinary commands, print bounded text, and are safe for the model to call; they are not a management API (registration is host configuration, not a shell action).

### 14.5 The backend contract

The trait is deliberately small; lifecycle lives one level below it (§14.6).

```rust
#[async_trait]
pub trait RuntimeBackend: Send + Sync {
    fn id(&self) -> RuntimeId;
    fn languages(&self) -> &[String];
    fn info(&self) -> RuntimeInfo;

    async fn execute(&self, request: RuntimeRequest, ctx: RuntimeContext)
        -> Result<RuntimeOutput, RuntimeError>;
    async fn interrupt(&self, execution_id: &str) -> Result<(), RuntimeError>;
    async fn health_check(&self) -> Result<RuntimeHealth, RuntimeError>;
}

pub struct RuntimeRequest {
    pub runtime: RuntimeId, pub source: String, pub filename: Option<String>,
    pub args: Vec<String>, pub cwd: String, pub env: Vec<(String, String)>,
    pub timeout: Duration, pub stdin: Option<Vec<u8>>, pub mode: ExecutionMode,
}

pub struct RuntimeOutput {
    pub stdout: Vec<u8>, pub stderr: Vec<u8>, pub exit_code: i32,
    pub duration: Duration, pub cpu_ms: u64,
    pub artifacts: Vec<RuntimeArtifact>, pub diagnostics: Vec<RuntimeDiagnostic>,
    pub runtime: RuntimeId, pub runtime_version: String, pub environment: Option<String>,
}

pub struct RuntimeContext {
    pub filesystem: Arc<dyn RuntimeFilesystem>,
    pub cancellation: CancellationToken,
    pub limits: RuntimeLimits,
    pub execution_id: String,
}
```

`RuntimeLimits` carries wall time, CPU time, memory, output bytes, file bytes, process count, and network allowance; `RuntimeContext` carries the only authority a backend has. The backend never receives `std::env`, a host path, or a socket.

**Script failure is not infrastructure failure.** A Python exception returns `Ok(RuntimeOutput { exit_code: 1, stderr: traceback, diagnostics: [...] })`; only an unavailable interpreter, a protocol violation, a timeout the host imposed, or a crashed worker returns `Err(RuntimeError)`. This distinction is what lets the shell do `if [ $? -ne 0 ]; then …` and what keeps a model's buggy script from looking like a broken platform. NC16 asserts it.

**Mapping into the rest of the plan.** `RuntimeOutput` becomes the shell's `ExecResult` (§4 P1) with `stdout_ref`/`stderr_ref` when output exceeds the preview cap; `duration`/`cpu_ms` feed the meter; `artifacts` become workspace paths plus `prim:Artifact` refs; and a verification command's output becomes `prim:Evidence` with `prim:command`, `prim:exitCode`, and the artifact it tested. Diagnostics are attached to the tool result (bounded) and to the workspace log, not to the prompt in full.

### 14.6 Lifecycle: backends, instances, sessions

Two levels, because they have different lifetimes:

- **`RuntimeBackend`** — registered once per process (e.g. `cpython-pyo3`), stateless with respect to a task, holds configuration and a pool.
- **`RuntimeInstance`** — one interpreter/worker for one `(session, runtime, environment)` triple, with its own globals, cwd, and module cache.

The instance state machine:

```
Created ──init──► Ready ──acquire──► Busy ──release──► Ready
                    │                  │
                    │                  ├─ reset ──► Ready (state cleared)
                    │                  └─ crash ──► Failed ──recreate──► Ready
                    └─ shutdown ──► Closed
```

Rules: one `Busy` instance per session; a second command in the same session waits or fails with `SessionBusy` (never runs concurrently on the same interpreter); `reset` clears interpreter state without touching workspace files; `crash` is contained to the instance and the session gets a typed error plus a fresh instance on next use; `Closed` releases worker processes and temp directories. Instance creation is bounded by `runtime.max_instances` globally and one per session; idle instances are evicted after `runtime.idle_ttl_s` (default 900) and the model is told nothing about it — the next command just pays startup again.

**Session registry.**

```rust
pub struct ExecutionSession {
    pub id: SessionId,
    pub bash: BashHandle,               // serialized command actor, not a lock
    pub runtimes: Arc<RuntimeManager>,
    pub meter: Arc<SessionMeter>,
    pub workspace: Arc<Workspace>,
    pub cancellation: CancellationToken,
    pub policy: Arc<ExecutionPolicy>,
    pub pins: RwLock<BTreeMap<String, RuntimePin>>,
}

pub struct ExecutionSessionRegistry {
    sessions: DashMap<SessionId, Arc<ExecutionSession>>,
}
```

The registry creates, restores, checkpoints, closes, and expires sessions; it keys interpreter instances by session so NC17's shared-pool bug cannot happen. Restoring a session restores the bash VFS snapshot, the workspace artifacts, the meter baseline, and the runtime pins — **not** a live interpreter (RR4). Rebinding a session to a different model keeps every execution fact and changes only the conversation side.

Shutdown drains: stop accepting commands, cancel in-flight executions, wait up to `runtime.shutdown_grace_s` (default 10), then terminate workers and remove temp roots. The test asserts zero orphan processes and zero leaked temp directories.

---

### 14.7 The Python backend (PyO3) and interpreter semantics

The call chain is fixed:

```
yoagent ── bash tool ── bashkit ── python command ── RuntimeManager ── PyO3Backend ── CPython
```

No shelling out to a host `python`, no Python wrapper around the agent, no second process unless the isolation mode says so.

```rust
pub struct PyO3Backend { config: PythonRuntimeConfig, instances: RuntimeInstancePool }

pub struct PythonRuntimeConfig {
    pub python_version: String,
    pub site_packages: Option<PathBuf>,
    pub enable_site: bool,
    pub max_instances: usize,
    pub mode: PythonExecutionMode,      // Persistent | FreshInterpreter | WorkerProcess
    pub env_root: PathBuf,
}
```

`Persistent` keeps one interpreter per session workspace; `FreshInterpreter` creates a clean namespace per execution; `WorkerProcess` runs CPython in a child the host can terminate. The default is `WorkerProcess` for model-generated code and `Persistent` only under `runtime.isolation=in-process` with a trusted-task marker (§14.13).

**GIL and async.** Python executes on a dedicated worker reached by a bounded command channel; the async shell handler awaits a oneshot reply, never the interpreter. The backend does not hold a Tokio mutex across a blocking call, does not attach to the interpreter while awaiting Rust futures, and bounds the worker pool by `runtime.max_concurrent_executions`. The actor shape is what makes reset, cancellation, and crash recovery possible without racing Python globals:

```
PythonRuntimeInstance ── bounded channel ── dedicated worker ── CPython
        ▲                                          │
        └────────── reply / cancel / reset ────────┘
```

**Interpreter state semantics (normative).** The matrix below is the contract V16 tests cell by cell; any deviation is a bug, not a configuration preference.

| State | Persistent | `--fresh` | Worker |
|---|---|---|---|
| module-level globals | persist across executions in the session | reset each execution | persist within the worker's session |
| imported modules | cached; `import` is not re-executed | fresh import each time | cached in the worker |
| working directory | follows the command's `cwd`; `os.chdir` does not mutate the shell's cwd | same | same |
| environment variables | snapshot of shell env at execution start; Python writes do not propagate back | same | same |
| files | shared workspace, visible from bash immediately after commit | same | same |
| `sys.argv` | script path + args (or `-c` with empty argv[0]) | same | same |
| threads | allowed but must join before return; a lingering non-daemon thread is killed with the instance | killed | killed with the worker |
| `reset` | clears globals/modules, keeps files | n/a | restarts worker |
| crash | instance `Failed`, session gets typed error, next command gets a fresh instance | fresh instance | worker restart |

Two consequences are stated explicitly because they surprise people: `python -c 'x = 42'` followed by `python -c 'print(x)'` prints `42` only in persistent mode; and `python first.py` followed by `python second.py` must not inherit `first.py`'s `__main__` module, so the backend executes each script in a fresh module namespace named from the filename while keeping the interpreter's global namespace persistent. `--fresh` exists so the model can opt out of both behaviours without a reset command.

**Output and exceptions.** stdout and stderr are captured as separate byte streams; `SystemExit(n)` sets exit code `n`; an uncaught exception writes the traceback to stderr, returns exit code `1`, and emits a `RuntimeDiagnostic` with exception type, message, filename, line, and column. The shell sees a normal nonzero command:

```
python transform.py || echo "transform failed"
```

Buffers are bounded (`runtime.max_output_bytes`, default 16 MiB per stream); overflow truncates with a marker, stores the full stream as a workspace artifact, and reports `truncated=true`. Binary output is base64-previewed with a byte count, never injected as text.

**Filesystem.** Python must operate on the same logical workspace as the shell. Two implementations are possible, and the interface hides which one is in use:

| Approach | Mechanism | Strength | Cost |
|---|---|---|---|
| A — VFS bridge | Python file/import hooks call `RuntimeFilesystem` | one namespace, no copying | CPython file and import semantics make a complete bridge large and fragile |
| B — staged workspace | materialize the session's writable subtree into a temp root, run, sync back permitted changes | simple, works with any CPython build | copy cost, sync-back rules, concurrency hazards |

P1–P2 ship **B** behind `RuntimeFilesystem`; A is the replacement if copy cost or semantic gaps (mmap, `os.scandir` edge cases, symlinks) become measurable. Sync-back is allowlisted by path prefix, rejects symlinks that escape the root, enforces `runtime.max_file_bytes`, and commits only after a successful exit; a failed execution keeps its diagnostics and any files under `logs/`, never partial overwrites of artifacts. The workspace revision is captured before staging and re-checked at commit; a concurrent modification fails the commit rather than silently winning.

**Packages and environment.**

```rust
pub struct PythonEnvironment {
    pub id: String,                 // "analysis"
    pub python_version: String,
    pub site_packages: Vec<PathBuf>, // mounted read-only
    pub package_lock: Option<String>,// hash of the lockfile
    pub environment_root: PathBuf,
}
```

`pip install` is a separate capability with its own policy, index allowlist, and resource limits; it never mutates a shared global interpreter. A task that needs a package declares the environment at open (or installs into a session-local root when policy allows), and the environment id is recorded in `state.json` and in the provenance of any published artifact. An unpinned environment is a reproducibility bug, so the harness refuses to record a run whose environment has no lock hash.

**Security qualification, stated plainly.** PyO3 gives Rust control of CPython; it does not sandbox Python. In-process code has the host's file descriptors, environment, and any native extension's syscall access. The isolation matrix is therefore:

| Mode | Isolation | Use |
|---|---|---|
| `in-process` | none beyond the VFS/policy wrappers; native extensions escape them | trusted scripts, tests, hosts that accept the risk |
| `worker` | process boundary; host can kill; rlimits/cgroup | default for model-generated code |
| `container` | OCI boundary, network namespace, read-only mounts | untrusted or credential-adjacent code |

The `RuntimeBackend` is the same in all three; only the instance factory changes. That is why the abstraction is worth its weight: a policy change from `worker` to `container` is a configuration and factory change, not a rewrite of every script path.

### 14.8 Shell integration and command surface

bashkit owns parsing; the backend receives source, args, env, cwd, and limits — never the raw command line. This is what lets the same backend be called by another surface later without depending on bashkit.

| Command | Purpose | Notes |
|---|---|---|
| `python …` | run Python | `script.py [args]`, `-c '<src>'`, `-m <module>`, `--fresh`, `--runtime <id>` |
| `node …` | run JavaScript/TypeScript | same argument shape; proves O16 |
| `runtime list\|info <lang>\|health` | discovery and diagnostics | bounded output; not a management API |
| `frame search\|inspect\|invoke` | frame access | alias of `primitives` subcommands (§14.14) |
| `primitives …` | the primitive CLI of §2.5 | unchanged |

`timeout` remains a shell concern: the model can pass `timeout_s` on the tool call or use a shell `timeout` wrapper if the image provides it; either way the host's per-command, per-runtime, per-turn, per-session, and total budgets are enforced outside the interpreter (§14.10).

Dispatch is an adapter, not a second parser:

```rust
pub struct RuntimeCommand { manager: Arc<RuntimeManager>, language: String }

impl RuntimeCommand {
    async fn execute(&self, args: RuntimeArguments, shell: ShellExecutionContext)
        -> CommandResult
    {
        let backend = self.manager.resolve(&self.language, args.runtime.as_ref())?;
        let request = RuntimeRequest {
            runtime: backend.id(), source: args.source, filename: args.filename,
            args: args.script_args, cwd: shell.cwd(), env: shell.environment(),
            timeout: shell.timeout(), stdin: shell.stdin(), mode: args.mode,
        };
        let output = backend.execute(request, shell.runtime_context()).await?;
        CommandResult::from(output)   // stdout, stderr, exit code, artifacts, diagnostics
    }
}
```

Shell semantics are preserved in both directions:

| Runtime result | Shell behaviour |
|---|---|
| stdout | command stdout (pipeline/redirection applies) |
| stderr | command stderr |
| exit code | shell status |
| host timeout | nonzero status `124` + timeout diagnostic; `timed_out=true` in the tool result |
| cancellation | interrupted command; no partial artifact commit |
| backend unavailable | command error, exit `7`, typed message |
| artifact created | file visible at its workspace path |
| diagnostic | bounded summary in stderr; full list in `logs/` |

Pipelines work because stdin/stdout are streams, not strings: `cat input.json | python transform.py > output.json` uses bounded buffers in P1 and a streaming pipe later; the abstraction does not assume whole-input capture. Interactive Python is out of scope for v1 (`python -i` is rejected with a typed message), because a REPL is a second agent interface and Freehand explicitly favours the model writing scripts over driving an interpreter.

### 14.9 Workspace, artifacts, and atomicity

`RuntimeFilesystem` is the only path a backend has into storage:

```rust
#[async_trait]
pub trait RuntimeFilesystem: Send + Sync {
    async fn read(&self, path: &str) -> Result<Vec<u8>, FilesystemError>;
    async fn write(&self, path: &str, data: &[u8]) -> Result<(), FilesystemError>;
    async fn exists(&self, path: &str) -> Result<bool, FilesystemError>;
    async fn list(&self, path: &str) -> Result<Vec<FilesystemEntry>, FilesystemError>;
    async fn metadata(&self, path: &str) -> Result<FilesystemMetadata, FilesystemError>;
    async fn remove(&self, path: &str) -> Result<(), FilesystemError>;
    async fn rename(&self, from: &str, to: &str) -> Result<(), FilesystemError>;
}
```

Atomicity rules: each command receives a workspace revision; writes are staged; a successful execution commits them; a failed execution keeps diagnostic files and discards artifact writes; concurrent commands in one session are serialized (one active command), and commands in different sessions touch different workspace roots; a commit that detects a revision change fails with `WorkspaceConflict` rather than overwriting. This is the same staged-then-commit rule as §2.7, applied one level down, and it is what makes `python transform.py > out.json` safe when the script fails halfway.

Artifacts: a runtime artifact is a workspace path plus media type and size; large outputs are referenced (`prim:Artifact`, §13) and summarized, never injected. The model reads them with `cat`/`head`/`jq` when it chooses. The tool adapter's bounded-result policy preserves the head and tail, reports total size, stores the full stream under `logs/`, and never silently drops output that could matter to correctness.

Workspace layout is extended from §10.5 with two runtime-owned paths:

| Path | Owner | Visible to model | Authority |
|---|---|---|---|
| `memory/working.md` | model (via shell) | yes | notes only; never evidence |
| `runtime/meter` | host (rendered) | read-only | telemetry; not an input to decisions |
| `logs/` | host/backends | yes | full streams; truncation source |
| `artifacts/` | host (content-addressed) | yes | bytes |
| `scripts/` | model | yes | source it wrote |
| `checkpoints/` | host | paths only | snapshots |

### 14.10 Metering, timeouts, and cost visibility

```rust
pub struct MeterSnapshot {
    pub llm_input_tokens: u64, pub llm_output_tokens: u64,
    pub llm_cached_tokens: u64, pub llm_cost_micros: u64,
    pub shell_commands: u64, pub runtime_executions: u64,
    pub runtime_cpu_ms: u64, pub runtime_wall_ms: u64,
    pub workspace_bytes: u64, pub artifact_bytes_written: u64,
    pub elapsed_ms: u64, pub remaining_budget: BudgetSnapshot,
}
```

Three sources feed one snapshot: the gateway (LLM usage), bashkit (commands, workspace), the runtime manager (executions, CPU, wall). `/runtime/meter` renders a compact text form:

```
Session elapsed: 00:04:12
LLM input tokens: 18,450    output: 3,120    cached: 12,000
Estimated LLM cost: $0.083
Shell commands: 27          Runtime executions: 8
Runtime time: 14.2s         Workspace: 3.8 MB
Remaining: 41% of task budget
```

The model may `cat` it at any time; the host may also inject a one-line meter update through the yoagent turn hook when the remaining budget crosses a threshold. Injection is a courtesy, not a policy: the host always checks budgets before a call, and the meter is never consulted as an authorization source.

**Timeout hierarchy.** Per-command (`timeout_s`), per-runtime execution (`RuntimeLimits.wall`), per-turn, per-session wall clock, and total compute/monetary budget. Each is enforced outside the interpreter: for workers, the host kills the process; for in-process code, the host stops waiting and marks the execution failed while a cooperative cancellation flag is set, and the instance is recycled because it may still be running. A script cannot defeat a timeout by catching `KeyboardInterrupt` or ignoring a flag. NC15 asserts the model cannot raise the ceiling.

**Accounting.** Each execution produces a `prim:UsageRecord` with `prim:usageScope prim:scopeExecution`, `prim:executions`, `prim:wallMillis`, `prim:cpuMillis`, and the cost fields; `prim:modelCalls` stays zero for a pure execution. Runtime identity (id, version, environment) is recorded in the agentstream event and in artifact provenance rather than overloaded onto a model field, so model cost and execution cost remain separable in reports — which is what makes the Freehand cost comparison meaningful.

### 14.11 State planes: transcript, memory, workspace

Four records, one authority each. This resolves the apparent conflict between Freehand's editable transcript and the runtime design's “yoagent session is authoritative”: they describe different objects.

| State | Owner | Mutable by model | Authority | Recovery |
|---|---|---|---|---|
| yoagent session history | loop | no (only via loop) | canonical conversation | from session store |
| agentstream JSONL | host | no | immutable audit | append-only; never rebuilt |
| `transcript.json` | workspace projection | **yes**, by shell edits | editable *copy* for the next request | restored from the last saved projection (edits preserved); digest-checked against session length |
| `memory/working.md` | model | yes | notes, plans, reminders | restored with workspace |
| workspace files | bashkit VFS | yes | task material and artifacts | snapshot/restore |
| §13 graph | primitive service | no (typed writes only) | decisions, evidence, usage | cubecast backup |

`transcript.json` is how Freehand's “model edits its own memory” is realized without letting the model rewrite the audit: edits change what the *next* request sends, are recorded as `transcript.edited{bytes_before,bytes_after,hash}`, and never touch the session store or agentstream. If a task needs to rewrite canonical history (pruning, branching, replay), it uses the explicit session-edit API with a version check and a new branch id — yoagent's checkpointing provides the mechanism; a shell edit does not.

`memory/working.md` is deliberately separate from the transcript: it is prose the model writes for itself (current task, completed steps, artifact paths, remaining work), it survives context compaction because it is a file, and the host never rewrites it. It is not evidence and is never read by verification; a claim that matters must be backed by an artifact or a command result.

Crash recovery order on resume: load session → restore workspace snapshot → apply committed artifact index → regenerate `graph.json` from §13 if stale → start a **fresh** interpreter → set runtime pins from `state.json` → continue. If the snapshot is older than the last committed artifact, the artifact wins and the snapshot is fast-forwarded; if a pin is no longer available, the session fails with `RuntimeUnavailable` rather than silently substituting a different runtime (RR8, O17).

### 14.12 Cancellation, concurrency, and deadlocks

```
user cancel ──► yoagent token ──► bashkit command ──► RuntimeManager ──► instance/worker
```

Cancellation is cooperative where it can be and lethal where it must be. In-process Python gets a flag checked between statements via a periodic hook where the build allows it, and the host stops waiting at the deadline regardless; the instance is then recycled, because a script that ignores the flag may still be running. Worker and container backends receive `SIGTERM`, a grace period, then `SIGKILL`; the execution reports `cancelled` or `timed_out` distinctly. Child processes are killed with the worker's process group, and a boot-time sweeper removes orphaned workers from a previous process.

Concurrency policy: one active command per session; one active execution per interpreter instance; multiple sessions may run concurrently up to `runtime.max_concurrent_executions`; the graph's parallel nodes call *services* (frame invocations, tool calls) rather than sharing a shell, so graph parallelism never becomes interpreter parallelism. Tool execution is configured sequential per session in yoagent for v1; the host may relax that only for sessions with separate workspaces.

Deadlock rules, all enforced by review and by a stress test: never hold a Tokio mutex across a blocking Python call; never hold any lock across an `await` that can block on the runtime; the interpreter actor's queue is bounded and a full queue fails fast with `SessionBusy` rather than waiting forever; lock order is session → instance → workspace, and no code path takes them in another order. `spawn_blocking` is used for the worker handoff, not for unbounded interpreter work, so a burst of sessions cannot exhaust the blocking pool.

### 14.13 Policy and security

Authority is layered, and each layer assumes the one above may be wrong:

| Layer | Responsibility |
|---|---|
| yoagent middleware | gate tool requests, approval policy, audit |
| bashkit | shell limits, VFS boundary, command allowlist |
| RuntimeManager | runtime selection, instance caps, execution limits |
| RuntimeBackend | its own constraints (worker rlimits, container policy) |
| OS/worker/container | process, syscall, network, memory isolation |
| Host | identity, tenant boundaries, credentials, total budget |

Defaults: filesystem read-only outside the session workspace; network denied with a per-domain allowlist; no ambient credentials; no host environment inheritance beyond an explicit allowlist; one session per user/tenant; every execution audited with `runtime.id`, `version`, `environment`, `execution_id`, command hash, and outcome. Approval is required for irreversible operations and for weakening isolation (e.g. `runtime.isolation=in-process` on an untrusted task).

Every limit has exactly one owner, so “the model spent too much” always has a component to point at:

| Limit | Enforced by | Mechanism |
|---|---|---|
| wall time per command | bashkit + backend | deadline + process kill |
| CPU time | worker/container | rlimit/cgroup |
| memory | worker/container | rlimit/cgroup |
| child processes | worker/container | process group + pids cap |
| shell command count | coordinator | pre-call budget check |
| stdout/stderr bytes | backend + adapter | bounded buffers + artifact spill |
| filesystem bytes | workspace | quota + commit check |
| network requests/bytes | policy + backend | allowlist proxy + counters |
| interpreter count | manager | `runtime.max_instances` |
| concurrent executions | manager | `runtime.max_concurrent_executions` |
| total session cost | host | budget ledger, checked before calls |

The model may choose how to spend within these limits; it has no surface that changes one. A test attempts each limit through the shell (not the API) and asserts the typed refusal.

Credentials use a broker: the script calls an approved HTTP capability, the broker injects authorization, and the script receives a result, never a long-lived secret. Secrets are never written to the transcript, `memory/working.md`, or the shell environment. A test greps every workspace file and the prompt for canary secrets after a hostile script attempts to print its environment.

Package installation is its own capability: policy decides whether `pip install` is allowed, which index is reachable, whether the environment is session-local, and how much disk/network it may use. Importing a native extension is allowed only in worker/container modes by default, because that is the point where in-process isolation stops being meaningful.

Threat → control → test:

| Threat | Control | Test |
|---|---|---|
| path escape | canonicalize + prefix check + symlink rejection | hostile `../../etc/passwd` and symlink fixtures |
| resource exhaustion | wall/CPU/memory/output/file caps, process-group kill | infinite loop, fork bomb sketch, 1 GiB stdout |
| secret exfiltration | broker, env allowlist, no secrets in workspace | canary grep + network-deny assertion |
| arbitrary code in host | worker/container default, trusted-task flag for in-process | config test: untrusted + in-process refused |
| package supply chain | index allowlist, lock hash, session-local root | unpinned env run refused by harness |
| cross-session leakage | instance keyed by session, workspace roots separate | NC17, two-session concurrency test |

---

### 14.14 Frame and primitive access

There is one registry and two adapters. The registry is an application service, not a shell feature:

```
                   PrimitiveRegistry / FrameRegistry
                   /                            \
          shell command                    Python binding
       (`primitives`, `frame`)           (`agent_frames` module)
                   \                            /
                    Rust frame implementations
```

- **Shell adapter.** `primitives search|inspect|assess|invoke|session|…` is the canonical CLI of §2.5; `frame …` is a thin alias installed for familiarity, with identical semantics and the same exit codes. `primitives` remains the documented name, so there is one command tree, not two.
- **Python adapter.** `import agent_frames` exposes `search`, `inspect`, `assess`, `invoke`, and `session_resume` as thin clients over the same localhost typed API, authenticated with a per-session capability token. It is not a reimplementation: the module ships with a version check against the service schema and fails closed on mismatch.
- **Policy.** A frame invoked from a script is still reached through one `bash` command, so the tool-level policy gate runs once; the frame service then applies its own grants (a ToolFrame gets only its tool's secret, a mining job gets none). Neither adapter can widen a grant.
- **Optionality.** `HarnessFrame` exists as a catalog entry and a command; nothing in the runtime or the prompt makes it a stage. The same holds for `AgentFrame`, `NavigationFrame`, and `DevFrame` — they are reusable capabilities the model may choose, exactly as §1.4 and O12 require.

The Python binding is where the plan and the runtime design could most easily drift into a second execution surface. The rules that prevent it: the binding makes no model calls, holds no provider credentials, performs no file I/O beyond the workspace, and exposes no operation that the CLI does not expose. A contract test diffs the binding's function list against the CLI's subcommand list and fails on any difference.

### 14.15 Crate and module mapping

The runtime design's logical tree maps onto Metamind crates as follows. Existing crates keep their names; new ones are added to the workspace with the dependency direction below.

| Logical component | Crate | Contents | Depends on |
|---|---|---|---|
| manager (traits live here) | `mm-runtime-manager` (new) | `RuntimeBackend`, `RuntimeRequest/Output`, `RuntimeContext`, `RuntimeFilesystem`, `RuntimeLimits`, `RuntimeError`, registry, resolution, policy, instance pool | std/async only; **no yoagent, no bashkit** |
| facade | `mm-runtime-environment` (existing) | `RuntimeEnvironment`, `ExecutionRequest`/`ExecutionResult` mapping, capability types | `mm-runtime-manager` |
| CPython backend | `mm-runtime-python` (new) | PyO3 embedding, modes, GIL worker actor, diagnostics, environment | manager, `pyo3` (optional feature) |
| Node backend | `mm-runtime-node` (new) | Node/QuickJS embedding, same trait | manager (optional feature) |
| bashkit | `mm-runtime-bashkit` (existing) | shell, VFS, builtins, `runtime`/`python`/`node` command adapters | environment, manager |
| container/worker | `mm-runtime-container` (existing) | OCI/worker instance factory, rlimits, process-group kill | environment |
| sessions | `mm-exec-session` (new) | `ExecutionSession`, registry, workspace staging, meter, pins, cancellation | environment (which re-exports manager types), workspace |
| loop adapter | `mm-agent-yoagent` (existing) | `BashkitTool`, bounded results, sequential-per-session policy | environment, sessions |
| coordinator | `mm-agent-runtime` (existing) | budgets, policy, lifecycle, meter aggregation | sessions |
| frames | `mm-*-frame` (existing plan) | family logic | core/registry/verify; **not** bashkit |

Inside these crates the module names follow the runtime design's tree (`runtime.rs`, `session.rs`, `policy.rs`, `cancellation.rs`, `limits.rs`, `artifacts.rs`, `runtimes/{manager,registry,backend,instance,request,output,errors}.rs`, `runtimes/python/{backend,instance,executor,filesystem,environment,diagnostics}.rs`), so a reader can move between the two documents without a translation table.

Dependency direction, which is the enforceable part of O16:

```
host (mm-serve / mm-agent-runtime)
  └─► mm-exec-session ──► mm-agent-yoagent adapter
        ├─► mm-runtime-environment ──► mm-runtime-manager
        ├─► mm-runtime-bashkit    ──► mm-runtime-environment
        ├─► mm-runtime-container  ──► mm-runtime-environment
        └─► meter / workspace
mm-runtime-manager ◄── mm-runtime-python ──► pyo3
                   ◄── mm-runtime-node   ──► node
mm-*-frame ──► primitive core/registry/verify   (no shell, no runtime)
```

Read the arrows as “depends on”: the manager defines the traits and depends on nothing in this list, the facade depends on the manager, and backends depend on the manager. There is no cycle, and the loop adapter never sees a backend type — only the facade's request/result.

Feature policy: `python` and `node` are Cargo features, off by default, so a build without CPython or Node still produces a working bash-only server (RR9). `worker` enables process isolation; `container` reuses the existing OCI runtime support. `mm-runtime-python` is the only crate permitted to relate to `pyo3`; if embedding requires an `unsafe` block in our code (rather than inside `pyo3`), it gets a crate-level justification and its own audit entry, in the same style as `mm-plugin-abi`/`mm-sharedlib`. `check-core-only.sh` is updated to allow the new crates explicitly rather than by pattern.

### 14.16 Build, packaging, and deployment

| Deployment | Features | Runtimes available | Isolation |
|---|---|---|---|
| minimal | none | bash only | VFS |
| analysis | `python` | bash, CPython | worker |
| polyglot | `python,node` | bash, CPython, Node | worker |
| hardened | `python,node,container` | all | container for untrusted tasks |
| test | none + mock | mock | none |

CPython linking is a deployment decision recorded in the image: dynamically linked against the image's CPython (smaller, requires matching `libpython`) or statically linked (larger, self-contained). `PYO3_PYTHON` is pinned in CI and in the image build; `abi3` is used where the backend does not need version-specific APIs. Python packages live in an environment root with a lock hash (§14.7); the image mounts site-packages read-only and never installs into the system interpreter at runtime.

Boot sequence for the runtime plane: read config → construct manager → register available backends (feature-gated) → health-check each → publish `runtime list` → bind session registry → start orphan sweeper → mark unavailable runtimes in `runtime list` and in `/api/health`. A missing CPython is a degraded capability, not a boot failure; a *pinned* runtime that disappears mid-session is a typed error and a failed resume (RR8). Logs record backend id, version, isolation mode, and instance counts at boot; `/api/system/status` reports them so an operator can see which isolation a deployment is actually using.

### 14.17 Runtime increments by phase and implementation stages

**Stage sequence** (from the runtime design, with its acceptance criterion and the phase gate it feeds). Each stage leaves a working agent.

| Stage | Deliverable | Acceptance | Feeds |
|---|---|---|---|
| S1 | yoagent + bashkit, one session | persistent shell across turns | P1 |
| S2 | session registry | isolated shell state per session | P1 |
| S3 | runtime abstraction + mock | mock executes through bashkit | P1 |
| S4 | PyO3 backend | scripts return proper shell results | P1 (flagged) / P3 |
| S5 | shared workspace | Python and bash exchange files | P1 / P7 |
| S6 | lifecycle | persistent, reset, timeout, cancellation | P1 / P4 |
| S7 | meter | unified LLM + execution usage visible | P1 |
| S8 | working memory | model maintains its own notes | P1 |
| S9 | second runtime | Node uses the same interface | P1 / P7 |
| S10 | frame integration | frames reachable via shell and library | P2 / P5 |
| S11 | isolation hardening | worker/container for untrusted code | P7 |
| S12 | persistence and recovery | checkpoint and restore sessions | P1 / P12 |

**Phase increments.** A phase that needs no new runtime capability says so explicitly; silence would hide an undeclared dependency.

| Phase | Runtime increment | Gate addition |
|---|---|---|
| **P1** | traits, manager, mock backend, session registry, bashkit adapters, meter, memory file, staged workspace, timeout/cancellation | S1–S3, S6–S8; O15; V16 scaffolding (mock modes) |
| **P2** | no new runtime; discovery/inspect are service calls, not shell executions | `primitives` works from a plain bash session |
| **P3** | real CPython behind a flag; `python -c`/script; file exchange; per-command timeout | S4–S5; V15 partial; V16 |
| **P4** | verification commands run through the runtime; exit codes and artifacts become evidence | cancellation test; evidence parity |
| **P5** | graph-parallel nodes call services, not the shell; session serialization asserted | no interleaved commands in one session |
| **P6** | build/test commands through bash; component paths resolved in the shared workspace | workspace staging under a repo-sized tree |
| **P7** | Node backend; worker isolation for untrusted code; carried tests executed per backend | S9, S11; O16; V15 |
| **P8** | extraction scripts in Python; artifacts referenced, not inlined | large-corpus staging/perf |
| **P9** | retrieval/index scripts; no new backend | — (bash + Python as available) |
| **P10** | Lean runs as an external process tool, not a language backend; host-enforced compile timeout | 10-compilation budget enforced |
| **P11** | harness ops executed through the shell; seed fallback recorded | guard/op execution tests |
| **P12** | runtime pins + environment lock recorded for reproducible evaluation; session restore drill | S12; V15/V16; NC15–NC17 |

### 14.18 Test plan for the runtime plane

**Fixtures.** `MockRuntime`, `PythonHarness`, `MultiLangHarness` (§3.2), plus `WorkerHarness` (kill/restart), `HostileScripts` (path escape, fork sketch, huge output, secret print, cancellation-ignoring loop), and `SessionHarness` (two sessions, one registry).

| Layer | Asserted | Shape |
|---|---|---|
| Unit | resolution order; `--runtime` policy; argument parsing (`-c`, script, `-m`, `--fresh`); limit clamping; exception→diagnostic; path validation; pin read/write; meter arithmetic | 24 tests |
| Property | any cancelled execution terminates by deadline; no cross-session visibility; workspace commit is all-or-nothing; meter equals sum of events | 5 properties × 128 cases |
| Contract | `RuntimeOutput` JSON golden; diagnostics schema; `/runtime/meter` rendering; bounded tool result; `runtime list` output | 6 goldens |
| Integration | persistent vs fresh globals; module isolation; file exchange both directions; pipeline/redirection; exit codes; timeout; cancellation; worker kill; crash/restart; restore with fresh interpreter; Node parity; two-session isolation | 14 flows |
| Adversarial | path escape; symlink escape; secret print; fork sketch; 1 GiB stdout; cancellation-ignoring loop; native-extension import in-process; `pip install` without policy; model timeout above ceiling; `python -i`; unpinned environment | 12 tests |
| Perf | startup, per-exec overhead, throughput, memory per instance, staging 100 MB, 4 concurrent sessions | 8 benches |
| Validation | V15 (substitutability), V16 (state semantics/isolation/restore) | 2 experiments |
| Negative controls | NC15 timeout clamp, NC16 exception classification, NC17 shared interpreter | 3 tests |

Coverage gates: every `RuntimeError` variant is produced by a test; every execution mode has a state-matrix test; every command in the surface has at least one integration test; a skipped Python test must carry a typed skip reason and appears in the report as skipped, never passed; the state-matrix test is table-driven so adding a mode without adding a column fails compilation.

### 14.19 Worked executions

Three traces, written to show what is *not* happening as much as what is: no per-language tool, no orchestrator, no shared interpreter objects.

**A — a calculation in Python.** The model decides a script is easier than shell arithmetic.

```
model:      bash("python analyze.py")
bashkit:    parse → builtin `python` → args{script=analyze.py}
manager:    resolve("python") → cpython-pyo3 (pinned, worker mode)
backend:    stage workspace → spawn worker → exec → commit writes
output:     stdout="mean=3.5\n" stderr="" exit=0 wall=180ms cpu=140ms
tool result: exit 0 + bounded stdout; no new tool in the next request
```

Recorded: agentstream `run.tool_call`/`run.tool_result`; meter `runtime_executions+1`; a `UsageRecord` if the task later reports cost. No evidence, because nothing was verified.

**B — two languages, one workspace.** Data flows through files, not interpreter memory.

```
python extract.py input.csv --output intermediate.json
node render.js intermediate.json --output report.html
ls -lh report.html
```

`python` resolves to CPython, `node` to the Node backend; both see the same workspace revision; `intermediate.json` is committed by the first command and read by the second; `report.html` is an artifact referenced by path. If the Node backend were removed, the first two commands still work and the third fails with exit `7` naming the missing runtime — no fallback to a host binary.

**C — a frame and a script in one task.** The frame does the specialized part; Python does the glue.

```
primitives invoke knowledge/protocol-spec \
    --query "Extract the requirements for message validation" \
    --output requirements.json
python compare_implementation.py requirements.json src/protocol/
```

Each line is one `bash` call, so the policy gate runs twice. The frame call is served by the primitive service with its own grants; the Python call runs in the worker and reads the frame's artifact from the workspace. Neither knows how the other is implemented.

**D — model-managed continuation.** After many turns the model writes its own checkpoint rather than relying on compaction:

```
cat > memory/working.md <<'EOF'
# Task checkpoint
Completed: requirements extracted; comparison generated.
Remaining: fix two validation discrepancies; run regressions; final report.
Artifacts: requirements.json, comparison.json
EOF
```

If the context is compacted, the next turn can read the file and the artifacts; the authoritative history and the evidence are untouched.

### 14.20 Performance budgets

| Operation | Budget | Notes |
|---|---|---|
| in-process execution overhead | ≤ 2 ms p95 | excluding script time |
| worker spawn | ≤ 120 ms p95 | per new instance |
| per-command shell overhead | ≤ 5 ms p95 | bashkit parse + dispatch |
| persistent `python -c 'pass'` | ≤ 8 ms p95 | warm instance |
| 1,000 trivial executions | ≤ 12 s | sequential, one session |
| workspace staging, 100 MB | ≤ 300 ms p95 | staged mode |
| memory per CPython instance | 25–60 MB | measured, reported |
| concurrent sessions | 4 default, configurable | global cap |
| cancellation latency, worker | ≤ 500 ms | SIGTERM→SIGKILL |
| cancellation latency, in-process | ≤ 2 s | host stops waiting; instance recycled |
| meter render | ≤ 1 ms | trivial |

These are budgets, not benchmarks: the perf job fails a regression above 20% on any row, and the evaluation report includes runtime cost separately from model cost so an arm cannot hide execution time in the LLM line.

### 14.21 Risks specific to the runtime plane

| Risk | Signal | Mitigation |
|---|---|---|
| PyO3 treated as a sandbox | untrusted task runs in-process | worker/container default; trusted-task flag; review gate |
| GIL stalls the async runtime | tool latency spikes under concurrency | dedicated worker + bounded channel; no blocking in async handlers |
| CPython/version mismatch | import or ABI failure at boot | pinned `PYO3_PYTHON`, health check, typed `RuntimeUnavailable` |
| staged workspace diverges from VFS | file visible in Python but not bash (or vice versa) | revision check, sync-back allowlist, VFS bridge as planned replacement |
| interpreter state surprises | `--fresh` behaves differently across modes | state matrix is the contract; V16 table-driven |
| cancellation ignored | runaway CPU after timeout | process kill for workers; instance recycle in-process |
| worker startup cost | many short scripts slow | pool with idle TTL; persistent mode for trusted sessions |
| artifact bloat | workspace grows across turns | byte caps, artifact eviction, workspace size in meter |
| dependency drift | unpinned packages change results | environment lock hash required for recorded runs |
| build complexity | CI fails without Python | features off by default; separate CI job with CPython |
| tool-surface creep | a second `execute_*` tool appears | `check-single-tool.sh`; schema snapshot; review |
| session leak | orphan interpreters/temp dirs | sweeper, shutdown drain, leak test |

### 14.22 Explicit non-goals

- **No per-language or per-frame model tools.** No `execute_python`, `execute_node`, `execute_frame`, `execute_sql`. One `bash`.
- **No orchestrator in the runtime manager.** It does not plan, decompose, or choose frames (RR1).
- **No interactive REPL** as a model surface in v1; scripts and `-c` only.
- **No serialized interpreter.** Snapshots cover the workspace and bash state, never CPython heap or module objects (O17).
- **No host-interpreter fallback.** A missing runtime fails typed (RR8).
- **No arbitrary package installation.** `pip` is a gated capability with an index allowlist and a session-local root.
- **No cross-session interpreter pooling** for stateful execution; pooling is per session only (NC17).
- **No automatic runtime escalation.** A script cannot ask for a stronger isolation mode; the host decides per task class.
- **No secrets in the environment, transcript, or workspace.** Broker only.

### 14.23 Decision record

| Decision | Choice | Reason |
|---|---|---|
| Control loop | yoagent, unchanged | owns the LLM/tool cycle; no second loop |
| Execution tool | one `bash` | Freehand A2; composable; smallest static prefix |
| Shell | persistent bashkit per session | environment and VFS survive turns |
| Language dispatch | `RuntimeManager` | languages interchangeable without new tools |
| Python | PyO3 backend, worker by default | direct control; isolation is a policy, not an accident |
| Runtime identity | separate id/version/environment | reproducibility and pinning |
| Interpreter state | per-session instance; `--fresh` opt-out | predictable semantics; V16 matrix |
| Filesystem | staged workspace behind `RuntimeFilesystem` | ships now; VFS bridge is a later swap |
| Large output | artifact refs + bounded preview | protects the context window |
| Memory | `memory/working.md` + editable `transcript.json` | Freehand self-management without rewriting audit |
| Meter | one snapshot from three planes | model can see cost; host enforces |
| Cancellation | propagated token + process kill | three lifecycles, one request |
| Isolation default | worker/container for model code | PyO3 is not a sandbox |
| Frames | optional commands and library calls | no mandatory HEELO stage |
| Task graphs | model-created when useful | no automatic composition |

The two decisions that would be most tempting to reverse and most costly to get wrong: making Python a tool (it would restore the preset surface Freehand removed) and running model code in-process for speed (it would make the host the sandbox). Both are guarded by gates (`check-single-tool.sh`, isolation default plus NC17), not by documentation alone.

With §14 in place the plan has one control loop, one execution tool, one shell, one runtime abstraction with interchangeable backends, one session object per conversation, one meter, and one set of authority boundaries. The frames and the graph sit above that substrate unchanged: they are capabilities the model may invoke, not stages it must pass through.

---

## 17. Implementation scaffold (new in v5.0)

### 17.1 Crate tree (target layout)

```
crates/
  mm-runtime-manager/          # traits, registry, resolution, lifecycle (no shell, no yoagent)
    src/{lib,traits,registry,resolution,lifecycle,limits,error}.rs
  mm-runtime-environment/      # facade + ExecutionRequest/Result mapping
  mm-runtime-python/           # feature "python"; PyO3 backend (GIL worker actor)
  mm-runtime-node/             # feature "node"; second backend (proves O16)
  mm-exec-session/             # session registry, workspace staging, meter, cancellation
  mm-primitive-core/           # ids, descriptors, messages, evidence, budgets, errors
  mm-primitive-ontology/       # core, cubecast (features "graph","owl"), mm-graph; TTL, encoders, shapes, queries
  mm-primitive-registry/       # core, ontology, mm-graph/substrate, artifact store
  mm-primitive-discovery/      # core, registry, resident model
  mm-primitive-messaging/      # core, workspace mailbox
  mm-primitive-verify/         # core, environment, artifact store
  mm-primitive-runtime/        # core, registry, messaging, verify, environment (graph, scheduler, revision)
  mm-primitive-validate/       # core, registry, verify (publish pipeline)
  mm-tool-frame/               # core, registry, discovery, verify, environment
  mm-code-frame/               # core, registry, discovery, verify, environment, sandboxed mining
  mm-dev-frame/                # core, registry, messaging, verify, environment
  mm-math-frame/               # core, registry, discovery, verify, lean-runner
  mm-knowledge-frame/          # core, registry, verify, mm-graph, mm-context
  mm-navigation-frame/         # core, registry, discovery, verify, retrieval index
  mm-agent-frame/              # core, messaging, verify  (text-only patterns)
  mm-harness-frame/            # core, registry, verify, coordinator policy hooks
```

Dependency direction is strictly downward; no frame depends on another frame. Cross-family work goes through `core` contracts plus messaging. Shared types live once in `core`.

### 17.2 First-PR checklist (P1 only)

1. Add `mm-runtime-manager` crate with `RuntimeBackend`, `RuntimeRequest`/`Output`/`Context`, registry, resolution, lifecycle, and `MockRuntime`. No yoagent dependency.
2. Add `mm-exec-session` with session registry, workspace staging, and the unified `MeterSnapshot`.
3. Register `MockRuntime` and the `runtime list|info|health` command in the shell.
4. Add `check-single-tool.sh` asserting the model-facing tool registry contains exactly `bash`.
5. Add the `memory/working.md` and `runtime/meter` surfaces to the workspace initializer.
6. Add CI gates: `cargo test -p mm-runtime-manager`, `cargo test -p mm-exec-session`, `check-single-tool.sh`.
7. Do NOT enable any frame; `primitive.enabled=false` remains the default.

### 17.3 Coding standards (new in v5.0)

- All ids are `Ulid` newtypes; no raw strings at boundaries.
- Every public contract type has a round-trip test (unit or contract layer).
- Every error variant is produced by at least one test.
- No `unwrap()`/`expect()` in non-test code except at process boundaries with a logged reason.
- All RDF writes go through `RdfTransaction`; partial writes are impossible by construction.
- All model calls go through `mm-agentstream::LlmGateway`; no frame holds provider credentials or an HTTP client.
- Frame crates MUST NOT depend on another frame crate (enforced by `cargo` workspace lint + a custom check).
- Descriptors never enter the system prompt; verified by `check-static-prefix.sh`.

### 17.4 Negative-control ownership table (consolidated)

| NC | Description (must fail) | Owning phase | Owning crate / test file |
|---|---|---|---|
| NC1 | proof with `sorry` accepted | P10 | `mm-math-frame::lean::cheat` |
| NC2 | non-running suite reported passed | P4 | `mm-primitive-verify::verdict` |
| NC3 | unit citing non-entailing span committed | P8 | `mm-knowledge-frame::gates::grounding` |
| NC4 | graph with data cycle compiles | P5 | `mm-primitive-runtime::graph::validate` |
| NC5 | intent referencing unknown op reaches actor | P11 | `mm-harness-frame::compiler` |
| NC6 | unvalidated candidate published | P12 | `mm-primitive-validate::publish` |
| NC7 | component edits sibling artifact | P6 | `mm-dev-frame::ownership` |
| NC8 | need marked resolved without evidence | P9 | `mm-navigation-frame::resolution` |
| NC9 | injected text changes system prompt | P1 | `mm-prompt::static_prefix` |
| NC10 | latent/KV symbol in `mm-agent-frame` | P12 | `scripts/check-no-latent.sh` |
| NC11 | descriptor with mismatched `rdfHash` accepted | P2/P13 | `mm-primitive-ontology::hash` |
| NC12 | second publication reuses version IRI | P12/P13 | `mm-primitive-validate::publish` |
| NC13 | report cites non-existent artifact | P4/P13 | `mm-primitive-verify::report` |
| NC14 | cyclic task graph stored as valid | P5/P13 | `mm-primitive-runtime::graph::validate` |
| NC15 | timeout above ceiling honored | P1 | `mm-exec-session::limits` |
| NC16 | Python exception surfaced as host failure | P1 | `mm-runtime-python::execute` |
| NC17 | two sessions share one interpreter | P1 | `mm-exec-session::registry` |

### 17.5 V-experiment → owning phase

| V | Name | Owning phase | Report path |
|---|---|---|---|
| V1 | competence travels with resource (Tool) | P3 | `evaluation/reports/v1.json` |
| V2 | evidence outranks opinion | P4 | `evaluation/reports/v2.json` |
| V3 | demand-bounded activation | P5, P9 | `evaluation/reports/v3.json` |
| V4 | per-task composition beats best fixed | P11 | `evaluation/reports/v4.json` |
| V5 | assessment reach escapes retrieval ceiling | P10 | `evaluation/reports/v5.json` |
| V6 | messages carry cross-component coordination | P6 | `evaluation/reports/v6.json` |
| V7 | excess activation costs quality | P5, P6 | `evaluation/reports/v7.json` |
| V8 | diagnosis drives selective revision | P6 | `evaluation/reports/v8.json` |
| V9 | source grounding and preservation | P8 | `evaluation/reports/v9.json` |
| V10 | space grows, demand does not | P9 | `evaluation/reports/v10.json` |
| V11 | library reuse and publishing integrity | P12 | `evaluation/reports/v11.json` |
| V12 | crutch-to-cage guardrail | P12 | `evaluation/reports/v12.json` |
| V13 | graph is the record, not a mirror | P2, P4, P5, P9, P12 | `evaluation/reports/v13.json` |
| V14 | graph-backed catalog matches in-memory index | P2 | `evaluation/reports/v14.json` |
| V15 | runtime substitutability is real | P1 | `evaluation/reports/v15.json` |
| V16 | interpreter state explicit and session-scoped | P1 | `evaluation/reports/v16.json` |

---

## 18. Decision record (new in v5.0)

Non-obvious choices, with rationale and the trigger that would justify revisiting them.

### D1 — Single task graph, not a graph per task
**Decision.** All tasks share `urn:mm:graph:prim:task`; isolation is by subject + `prim:partOfTask`; closed tasks are moved to a yearly read-only archive satellite.
**Rationale.** `cubecast` has no online graph-creation surface; a graph-per-task design fails on the first task of every deploy or forces an operator edit per task.
**Revisit trigger.** A store implementation that supports online graph creation with bounded registry size, or a measured cross-task query cost that exceeds the latency budget.

### D2 — IRI grammar uses node indices, not hashes, for activations
**Decision.** Activation IRI is `(task, node index)`; a re-planned node keeps its index and increments `prim:attempt`.
**Rationale.** Human-readable ordering for `graph explain`; identity across revisions is the pair, not a content hash that changes on every edit.
**Revisit trigger.** Re-planning that reorders nodes becomes common and breaks index stability; then switch to a stable node id assigned at creation.

### D3 — Staged workspace before VFS bridge (Python filesystem)
**Decision.** Start with staged workspace execution behind `RuntimeFilesystem`; replace with a deep VFS bridge only if semantics/perf demand it. The interface hides the choice.
**Rationale.** CPython's file/import behavior makes a complete VFS bridge a large undertaking; staged execution ships the capability sooner with a defined contract.
**Revisit trigger.** Measured file-exchange latency or correctness failures in the staged path on the fixture suite.

### D4 — In-process PyO3 is not the default for model-generated Python
**Decision.** Default execution mode is `worker` (constrained process/container); in-process requires an explicit host policy flag and a trusted-task marker.
**Rationale.** PyO3 embedding is integration, not sandboxing; in-process Python has the host's fds, env, and native-extension capabilities.
**Revisit trigger.** A hardened in-process sandbox (seccomp/landlock) proven on the fixture suite with no escape, plus a perf win that justifies the risk.

### D5 — RDF is system of record; relational tables are a journal
**Decision.** `cubecast` RDF holds semantic records; §10.4 tables are write-ahead journal + materialized read model; workspace JSON is a projection.
**Rationale.** Cross-task queries (dependents, lineage, usage rollups) need graph traversal; relational recursive CTEs per family do not scale to the required queries.
**Revisit trigger.** A relational store with recursive CTE performance and a migration cost below the RDF maintenance cost. Unlikely; the decision is load-bearing for V13/V14.

### D6 — No latent/KV transport; AgentFrame is text-and-artifact only
**Decision.** The paper's Agent Primitives exchange KV caches on a shared model; Metamind's gateway serves API providers without cache access, so the mechanism is replaced with explicit `PrimitiveMessage` payloads and a `KnowledgePool` of structural records.
**Rationale.** Recreating latent transport would require a private inference server and violate O14 (one model path). The *reported* effect (structure selection, not organizer model) is preserved and tested.
**Revisit trigger.** Never within this plan; would require replacing the gateway and re-running the ablation suite.

### D7 — Three hashes per record (`descriptorHash`, `jsonHash`, `rdfHash`)
**Decision.** Each record carries all three; drift on any is `OntologyDrift`.
**Rationale.** Catches encoder bugs, store corruption, and projection staleness independently.
**Revisit trigger.** If the three-hash scheme shows no catch rate beyond single-hash in 6 months of use, simplify to two.

### D8 — Controlled terms as object properties, not literals
**Decision.** `prim:activationState`, `prim:evidenceResult`, etc. range over `prim:ControlledTerm` individuals, never `xsd:string`.
**Rationale.** Shapes can constrain the value set; literals cannot be extended without breaking queries; individuals survive ontology releases.
**Revisit trigger.** A store that supports enumerated datatypes with the same query ergonomics.

### D9 — Ontology ships with the binary (embedded TTL)
**Decision.** TBox modules are `include_str!`'d and loaded at boot; a mismatch is `OntologyDrift` and aborts boot.
**Rationale.** A deployment cannot run code against a vocabulary it was not built with (R10).
**Revisit trigger.** A package-manager-style ontology distribution with signed releases and a compatibility matrix; only if the embedded approach becomes a deployment bottleneck.

### D10 — Autonomy default is `Minimal`
**Decision.** `AutonomyProfile` defaults to `Minimal` (least scaffolding); structured guidance is opt-in per task class based on measured metrics.
**Rationale.** Freehand: added scaffolding helps weak models and hurts frontier models; the default must not presume a model tier.
**Revisit trigger.** V12 shows the frontier ordering does not reproduce — then re-measure defaults before release (never argue the result away).

---

*End of v5.0. Supersedes v4.0 for planning purposes; v4.0 remains the source of the RDF TBox and runtime trait text, which v5.0 incorporates verbatim.*
