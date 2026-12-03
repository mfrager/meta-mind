# MetaMind Design — Implementation Summary

This directory snapshots the current implementation intent across `design/` as of 2026-12-03.

Source of truth remains the individual design docs; this is an index/summary only.

## 1. Core invariant

> LLM proposes; control plane structures; DecisionCore decides bounded questions; symbolic proves; deterministic enforces; environment observes; memory preserves; meta-analysis improves.

Production is written only by promotion.

## 2. Twelve-phase build plan

Parent: `design/planning/implementation_plan1.md`
Index: `design/planning/PHASE_INDEX.md`
Extended specs: `design/planning/full/phase_01_*` … `phase_12_*`

| Phase | Objective | Migration | Primary crates |
|---|---|---|---|
| 1 Foundation | IDs/time, SQLite + Oxigraph stores, append-only eventlog, `mm-log`, `mm-cli doctor/logs verify` | `0001_kernel.sql` | `mm-core, mm-log, mm-store-sqlite, mm-store-graph, mm-eventlog, mm-cli` |
| 2 Code metadata | Stable URIs, symbol/reference edges, `codex scan\|verify`, provenance | `0002_codex.sql` | `mm-codex` |
| 3 LLM substrate | Provider abstraction, structured output, caching/routing, accounting | `0003_llm.sql` | `mm-llm` |
| 4 Being substrate | Identity invariants, budgets, personality/state, `being verify` | `0004_being.sql` | `mm-being` |
| 5 Memory | Episodic/semantic/entity graph, summaries, retrieval, `/memory` graph | `0005_memory.sql` | `mm-memory` |
| 6 Epistemic | Claims/evidence/contradiction, PROV-O, dependency edges, Outcome type | `0006_epistemic.sql` | `mm-epistemic` |
| 7 Library | Techniques, policies, `ActivationCondition`, fitness recording | `0007_library.sql` | `mm-library` |
| 8 Metacog controller | Program `OpGraph` compilation, `Refine/Search` ops, allocation | `0008_metacog.sql` | `mm-metacog` |
| 9 Decision/firewall | Bounded DecisionCore + sanity firewall + comparison integrity | `0009_decision_firewall.sql` | `mm-decision, mm-firewall` |
| 10 Tools/execution | Capability-bounded sandbox, MCP interface, rollback, audit | `0010_tools.sql` | `mm-tools` |
| 11 Self-engineering | Prediction ledger, mistake→test compiler, change sets, promotion gate, Pi authoring | `0011_self_engineering.sql` | `mm-metaanalysis, mm-mistakes, mm-selfeng, mm-pi` |
| 12 Autonomy | Closed loop, self-model divergence, debt/GC, design writer, hot-load | `0012_loop.sql` | `mm-runtime` |

Shared conventions:

- Codename `Metamind (mm)`, crate prefix `mm-`, async tokio, `#![forbid(unsafe_code)]`, zero warnings.
- IDs: lowercase Crockford ULIDs, IRIs `https://metamind.dev/data/{ulid}`. Stable path-derived URIs for modules/files/design anchors/phases.
- Stores: SQLite WAL via `sqlx` for tabular; Oxigraph 0.5 `rocksdb-pkg-config` behind single-writer actor for RDF; append-only event log with deterministic replay.
- Named graphs: `/being, /memory, /epistemic, /library, /world, /provenance, /code`.
- Modules: nexus-style `plugin.toml` with stable `uri`, version, owning phase, capability + tests, `manual/module.md`.
- Logging: `mm-log` structured records, `<area>.<action>` codes, immutable gapless audit, `mm-cli logs verify` in every phase gate.
- Endpoints from env only, no hard-coded URLs. LLM via `mm-llm`; code edits via Pi RPC.

## 3. Console UI — `design/planning/ui/00-11`

Two-pane operator console: `crates/mm-serve` (axum) + `frontend/` (React 19 + Vite + TS, Tailwind v4, shadcn `base-nova`).

- Left pane: Focus Document registry — docs, charts, logs, tables, diffs, proofs — viewer/editor modes, live status, versioning, provenance, export.
- Right pane: rich chat transcript with typed blocks, turn lifecycle rails, tool/operation cards.
- Design law `02_design_system.md`: semantic 10-hue color, 1px borders/tinted surfaces, radius 2px surfaces / 4px controls / 8px bubbles / pills only for chips, Geist + Geist Mono, 120–240ms motion.
- Tree editors (10 domain editors), mind-map viewer (radial tidy + React Flow), 70+ component library, SSE `?from=seq` resume, `ts-rs` wire types.

## 4. Controller chat — `design/planning/chat/00-05`

Chat is the only way to act; other pane is being state or one focused document. Operator talks to being in being voice; model proposes typed tool calls into kernel; middleware admits/runs/records; focus protocol moves docs to left pane. `mm-cli` remains headless operator.

## 5. Conversation engine — `design/conversation/*`, `conversation_engine_design.md`, `three_pass_*.md`

Hierarchical SM engine:

- `mm-sm` core: SmInstance/SmEvent/SmState/SmAction/SmGuard, orthogonal regions, history.
- Session SM with regions: Turn, Proactive, Voice, Memory, Preferences, Plugins, Improvement.
- Turn SM: Planning → Routing → SpeculativeWarm → Executing → Streaming → ToolCalling → WaitingConfirm → Finalizing.
- TurnPlanner deterministic, multi-LLM routing, speculative KV pre-warm, 3-tier voice with barge-in, proactive WASM plugins, Bayesian preference learning, structured compression, hill-climbing report/dashboard generators, synthetic YAML tests.

## 6. RDF backend + unified memory + integration

- `rdf_backend_integration.md`: single FS root, Cubecast Oxigraph+RocksDB, new `mm-data` crate, 9-step init, agentstream RDF logs, users/projects/apps/datasets homes, unified `config.toml`, 10-phase cutover.
- `unified_memory_system.md`: 4-tier Episodic → Compressed Segments → Project → User, single compression pipeline, SM-driven transitions, cubecast named graphs.
- `state_machine_rdf.md`: OWL ontology for SM definitions/runtime/PROV-O events, SPARQL patterns, Graphviz export.
- `integration_plan.md`: 7-phase build Foundation → mm-sm → mm-data → mm-cme core → Planner/Executor/Routing/Voice → Memory/Prefs/Plugins → Observability/Improvement → mm-serve integration, dual-run + canary to `v2.0.0-cme`.

## 7. Mind theory sources

`digital_mind_design1.md` + `congitive_elements1-4`, `thought_systems1-2`, `conceptual_frames1`, `sanity_layer1`, `meta_analysis1-2`, `bootstrap_process1-2`, `companion_loop*`, `personality_simulator*`, `state_structure1.md`:

Five strata (Being/Cognition/Library/LLM/Verification), contextual personality manifold, affect as control vars, probabilistic user model, multi-dimensional relationships, goal graph, policy genome, frame competition, sanity/bad-idea taxonomy, supposition firewall, 10 memory classes, 3 self-engineering budgets, bootstrap kernel.

## 8. Status

Per `planning/ui/INDEX.md`, `planning/chat/INDEX.md`, `planning/full/INDEX.md`: designs complete, build-gated per-phase pass gates (`mm-cli logs verify`, replay determinism, SHACL validation). No `crates/` changes authorized until a phase is started.
