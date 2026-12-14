> **Archived history (Freehand Phase 3):** retained read-only. Every turn runs the loop with the `bash`-only spec; no new `primitive.*` turn-path work.

# HEELO Primitive Action Visualizer — 8-Phase Backend + Frontend Plan

**Location:** `design/primitive/` (this file)
**Goal:** Track and visualize live HEELO primitive actions in the frontend chat flow.
**Papers / code grounding:** `primitive_design1.md` (§7 task graph `Π_t=(A_t,E_t)`, §8 directed messaging, §11 VERIFY), `primitive_design2.md` (8 `*Frame` families, common `PrimitiveRequest/PrimitiveOutput/PrimitiveMessage` boundary), `primitive_implementation_plan.md` (COMPOSE/EXECUTE/VERIFY/VALIDATE as services; `mm-primitive-runtime::{GraphStore, Scheduler, RevisionManager}`), `crates/mm-primitive-core/src/graph.rs` (`TaskGraph{nodes: BTreeMap<NodeId,Activation>, edges: Vec<Dependency>}`, `Activation{node, primitive, request, state, need_id, rationale, attempt}`, `ActivationState{Proposed,Scheduled,Running,Done,Abandoned}`, `Dependency{from,to,channels: ChannelSet{result,requirement,context,warning}}`), `crates/mm-primitive-runtime/src/schedule.rs` (`Scheduler::run_round/run_to_completion`, `NodeContext`, `set_state(Running)→Done`), `frontend/src/components/chat/{chat-pane.tsx, transcript-view.tsx}`, `frontend/src/lib/transcript/reducer.ts` (`deriveTranscript`), `frontend/src/lib/wire/agentstream.ts` (`Event`, `EventType`), `frontend/src/components/agentstream/agentstream-pane.tsx` (existing inspector precedent).

## Product definition (what we are building)

A **`ProcessVisualizer`** container that appears **inline in the left chat flow**, mixed in with user / assistant / passes items, **full-width (minus normal chat margins)**. One container, two stacked parts:

```
┌─ ProcessVisualizer (full chat width, one bordered card) ─┐
│ ① ActionGraphVisualizer (top)                            │
│    Edge/Node React graph of the constructed dataflow     │
│    graph Π_t. Nodes + edges are clickable → detail view. │
├──────────────────────────────────────────────────────────┤
│ ② ActionLogTable (bottom)                                │
│    One row per processing step. Row appears on start,    │
│    same row flips to completed when done. Clickable rows │
│    show metadata incl. request text.                      │
└──────────────────────────────────────────────────────────┘
```

### UX contract (normative)

1. **Placement:** a new `TranscriptItem` kind (e.g. `kind: "primitive-process"`) rendered by `TranscriptView` inside the existing `space-y-3` flow in `transcript-view.tsx`, so it inherits chat scroll, margins, and ordering. Full width = no `max-w-[80%]` bubble constraint (unlike `user-bubble`); use `min-w-0 w-full` like the assistant item, inside one bordered container.
2. **Part ① — Action graph visualizer:**
   - Renders nodes = `Activation`s, edges = `Dependency`s of the live `TaskGraph`.
   - Custom Edge/Node React components (not raw SVG dump): node shows primitive family/name + state color/dot; edge shows channel glyphs (`result | requirement | context | warning`).
   - **Clickable nodes and clickable edges** → a detail popover/panel showing that element's execution-graph data (see § Phase 5).
3. **Part ② — Action log table:**
   - One row per node/processing step. **Row is inserted when the node starts (`Running`) and the *same row* updates in place to `Done/Failed/Abandoned` when it finishes** — never append a second row for completion.
   - Row shows: step name / primitive id, family, status pill, attempt, elapsed, revision round.
   - **Row selection shows relevant metadata for that operation, including the full `request` text** (the localized NL request `Activation.request`), plus rationale, need_id, evidence refs, usage.
4. **Selection sync:** selecting a node in ① highlights the corresponding row in ② and vice versa. Selecting an edge shows edge detail (channels, from/to, messages carried).
5. **Live:** both parts update from the same event stream without full remount (no scroll jump, no lost selection).

### Non-goals

- No graph editing (add/remove nodes) in v1 — visualization only. Model-controlled editing stays in `primitive_design1.md` §7.2.
- No new agent loop; visualizer is a read projection over `GraphStore` + `Scheduler` + `MessageBus` events.
- No latent KV-cache visualization (per `primitive_design1.md` §8.3, text transport first).

---

## Phase 1 — Backend event contract (the source of truth)

**Deliverable:** versioned `primitive.*` agentstream events emitted by `mm-primitive-runtime` + `mm-primitive-messaging`.

1.1 Add event types to the retained core (extend `EventType` in the `ts-rs`-generated `frontend/src/lib/wire/agentstream.ts` via the Rust source that generates it — do not hand-edit the generated file):
- `primitive.graph_snapshot` — full `TaskGraph` (graph id, task/turn id, `nodes[]`, `edges[]`, `revision_round`). Emitted on compose, revision re-plan (`Π_{t+1}`), abandon.
- `primitive.node_started` — `{ graph, node, primitive, family, request, need_id, rationale, attempt, at }`. Emitted synchronously with `GraphStore::set_state(Running)` + `bump_attempt` in `Scheduler::run_round`.
- `primitive.node_finished` — `{ graph, node, status: done|failed|timeout|abandoned, summary?, evidence_ids[], usage?, elapsed_ms }`. Emitted with `set_state(Done|…)` in `run_round` / `run_to_completion`.
- `primitive.edge_traffic` (optional v1, recommended) — `{ graph, from, to, channels, kind: result|requirement|context|warning, bytes?, message_id? }` when `MessageBus::send` routes along a graph edge. Lets edges light up live.
- `primitive.revision` — `{ graph, round, implicated[], guidance }` from `RevisionManager` (maps to `φ_t=(e_t,I_t,u_t)`).

1.2 Payload rules:
- Every event carries `graph`, `node`/`from`/`to` as ULID strings matching `NodeId`/`PrimitiveId`, plus `turnId` so the frontend can attach the visualizer to the correct chat turn.
- `request` text travels on `node_started` (and in `graph_snapshot` activations) — never truncated server-side; truncation is a display concern.
- Monotonic `seq` per session (existing agentstream invariant); `node_finished` must reference the same `node` id as its `node_started` so the frontend can do an in-place row update.

**Acceptance:** Rust unit test: drive `GraphStore + Scheduler` with a fixture `NodeExecutor` over a 3-node diamond graph; assert the emitted event sequence is `snapshot → started(A) → finished(A) → started(B),started(C) → finished(B),finished(C) → started(D) → finished(D)` with matching node ids and `attempt` increments.

## Phase 2 — Persistence + live transport

**Deliverable:** primitive events flow through the same pipe as everything else — persisted, replayable, SSE-live.

2.1 Persist `primitive.*` in the agentstream event log (same `seq` ordering as `run.*`/`llm.*`) so reload/reconnect replays the graph + log without re-execution.
2.2 Expose them on the existing SSE/page endpoints (`EventPage`, live deltas) — no parallel websocket. Reuse the `useAgentstreamStore` records path that `ChatPane` already subscribes to.
2.3 Backfill rule: on page load the client takes the **latest `graph_snapshot` + all `node_started/finished`** for the turn and folds them (Phase 3); late `snapshot`s (revision rounds) merge by node id, preserving per-node history.
2.4 Budget: cap snapshot size via existing `GraphConfig.max_nodes`; snapshots carry compact activations (no full resource bytes — descriptors only, per `primitive_design1.md` §5.1 / §6.3). Large payloads (evidence bodies, artifacts) stay behind `ArtifactRef`/id links.

**Acceptance:** reload mid-run → graph + table reconstruct identically; disconnect/reconnect → no duplicate rows (dedupe on `(graph,node,attempt)` + `seq` idempotence like `deriveTranscript`'s `seen` set).

## Phase 3 — Frontend store + transcript projection

**Deliverable:** a `primitive-process` transcript item derived from records, coexisting with user/assistant/passes items.

3.1 New frontend state: `usePrimitiveProcessStore` (or extend `useAgentstreamStore` selectors): `graphsByTurn: Map<turnId, { snapshot: TaskGraphView, nodes: Map<NodeId, NodeView>, edges: EdgeView[], selected: NodeId|EdgeKey|null }>`.
   - `NodeView = { node, primitive, family, request, rationale, need_id, attempt, status: proposed|scheduled|running|done|failed|timeout|abandoned, startedAt, finishedAt, elapsedMs, evidenceIds, usage, summary }`.
   - `EdgeView = { from, to, channels, lastTrafficAt, messageCount }`.
3.2 Extend `deriveTranscript` in `frontend/src/lib/transcript/reducer.ts` with a new `TranscriptItem`: `{ kind: "primitive-process"; id: turnId; graphId }`. Emit it when a turn has any `primitive.*` record — positioned after the turn's `user` item and before/above the streaming `passes` + final `assistant` items, so the visualizer reads as "the work behind this answer."
3.3 Reducer folding rules (the critical invariant for §②):
   - `graph_snapshot` → upsert nodes/edges.
   - `node_started` → **insert-or-update row keyed by `node`**: create `NodeView{status: running}` if absent; if present (retry/revision), bump `attempt` and reset to `running` **on the same key**, never a new row.
   - `node_finished` → **mutate the same `NodeView`** to terminal status; fill `elapsedMs/summary/evidence/usage`.
   - `edge_traffic` → bump `EdgeView.messageCount`, set `lastTrafficAt`.
   - `revision` → mark implicated nodes (badge) + bump displayed `revision_round`.
3.4 Keep `visibleItems`/`itemKey` stable: key = `primitive-process:{turnId}:{graphId}` so React preserves the container across streaming updates (no remount → no scroll jump, selection survives).

**Acceptance:** unit tests in `reducer.test.ts` style: started→finished on same node yields one row with `running→done`; retry yields same row with `attempt: 2`; snapshot+replay yields identical view.

## Phase 4 — `ProcessVisualizer` container + chat-flow placement

**Deliverable:** the one container specified in the request, wired into the left chat pane.

4.1 New component `frontend/src/components/primitive/process-visualizer.tsx`:
   ```tsx
   <article data-item="primitive-process" className="w-full min-w-0 rounded-md border p-0 overflow-hidden">
     <header>…primitive run summary: graph id, revision round, counts (running/done/failed), elapsed…</header>
     <ActionGraphVisualizer … />   {/* ① top */}
     <ActionLogTable … />          {/* ② bottom */}
     <SelectionDetail … />         {/* shared detail for node/edge/row selection */}
   </article>
   ```
4.2 Render it from `TranscriptView`'s `Item()` switch (new branch for `kind === "primitive-process"`), full width: **do not** apply `max-w-[80%]`; container is `w-full` inside the existing `space-y-3` column with the pane's `p-3` margins — i.e. "full width except normal margins" for free.
4.3 Collapsible but default-open while running; auto-scroll behavior: container grows in place; `TranscriptView`'s existing bottom-pin effect covers live growth. Cap graph canvas height (`max-h-[320px]` + internal scroll/pan) so a large graph never pushes the log off-screen.
4.4 Loading/empty/error states: `snapshot` not yet arrived → skeleton with "Composing graph…"; abandoned graph → muted banner preserving rows.

**Acceptance:** e2e/story: a turn with primitive events shows exactly one visualizer card between the user bubble and the assistant reply, spanning the chat width; without primitive events nothing renders (no layout shift).

## Phase 5 — Part ① `ActionGraphVisualizer` (Edge/Node React graph)

**Deliverable:** the dataflow graph `Π_t` as an interactive node/edge canvas.

5.1 Stack: build on the project's existing React graph capability if present; otherwise add a small dependency (e.g. `@xyflow/react`) — **verify it is not already vendored before adding**. Nodes and edges are custom React components:
   - `PrimitiveNode`: dot/color by `ActivationState` (proposed gray, scheduled blue, running pulse/amber, done green, failed red, abandoned gray-strike), label = primitive name/family, sublabel = short need/request prefix. `aria-button`, keyboard-focusable, `data-node={nodeId}`.
   - `PrimitiveEdge`: stroke style by channel — solid for `result`, dashed for `requirement`, dotted for `context`/`warning`; thickness/count badge from `messageCount`; animated dash while either endpoint is `running`. `data-edge={from→to}`.
5.2 Layout: deterministic layered layout from topological levels (reuse `Scheduler`'s level notion: depth = longest data-predecessor chain; message-only edges exempt from cycle detection per `TaskGraph::has_data_cycle`). No force-simulation jitter between renders — node positions stable across live updates so the graph doesn't dance. Pan/zoom + fit-view controls; Duplicated/small graphs (<30 nodes) fit without scroll.
5.3 **Click behavior (required):** clicking a node selects it and opens the shared detail panel with: primitive id + family, full localized `request` text, `rationale`, `need_id`, `attempt`, state + timestamps, inbound/outbound edges, predecessor results summary, evidence links, usage. Clicking an edge selects it and shows: `from→to`, `channels` set, message count + last-traffic time, and (when `edge_traffic` payloads carry ids) the last message summaries.
5.4 Live affordances: running nodes pulse; just-finished nodes flash; implicated-by-revision nodes get a badge (`φ_t` round). Legend row for state colors + channel line styles.

**Acceptance:** component tests: render 4-node diamond from a fixture snapshot; click node → detail shows its `request` text; click edge → detail shows channels; status change re-renders node color without moving positions.

## Phase 6 — Part ② `ActionLogTable` (in-place status rows)

**Deliverable:** the append-then-update action log.

6.1 Component `frontend/src/components/primitive/action-log-table.tsx`: semantic `<table>` (Status/Time columns sortable by start order, not re-sorted live — new rows append at bottom in start order so **"it appears when it starts"** reads chronologically).
   - Columns: `Step (primitive name + short node id) | Family | Status pill | Attempt | Elapsed | Evidence #`.
   - Row identity: `key = nodeId` (plus attempt shown as a value, not a key) — this is what guarantees **same-row update** from `running → completed`.
   - Live row: `running` rows show spinner + elapsed ticker; terminal rows show final pill (`Done green / Failed red / Timeout amber / Abandoned gray`) + total elapsed.
6.2 **Row detail (required metadata incl. request text):** expanding/selecting a row (click anywhere on the row, plus an explicit expander for a11y) reveals: full `request` text (verbatim, `whitespace-pre-wrap`), `rationale`, `need_id` + routing index, primitive id + version, attempt history, input bindings/provenance (when the backend includes `ArgumentProvenance`), result `summary`, evidence ids with links, usage (tokens/cost), and error/timeout text on failure.
6.3 Virtualize or paginate past ~200 rows (revision-heavy runs); keep auto-follow optional and off by default so reading a detail panel isn't yanked away by new rows.
6.4 Accessibility: table with `<caption>`, `aria-live="polite"` only on the status cell (not the whole table), row buttons keyboard-operable.

**Acceptance:** streaming test: dispatch `node_started(A)` → row A appears `running`; dispatch `node_finished(A, done)` → **same DOM row** flips to `Done` (assert by `data-row={nodeId}`); detail expansion shows the exact `request` string sent on `node_started`.

## Phase 7 — Selection sync + detail panel

**Deliverable:** graph ↔ table behave as one instrument.

7.1 Single `selected: { kind: "node", id } | { kind: "edge", from, to } | null` per visualizer instance, lifted to `ProcessVisualizer` and passed to both parts. Node click in ① highlights row in ② (`aria-selected`, ring); row click in ② highlights node in ①. Edge selection highlights the edge + both endpoint nodes; the table shows a slim "edge filter" chip (clearable) rather than a row highlight.
7.2 Detail panel placement: a footer region inside the same container (below the table), so selection never navigates away from the chat flow. Shows node detail (Phase 5.3) or edge detail or row metadata (Phase 6.2) — one renderer, three modes, with copy-buttons for `request` text and node/edge ids.
7.3 Deep-linking (cheap): selection encoded in `data-*` attributes (`data-node`, `data-edge`, `data-row`) so e2e tests and future URL-hash links can target a step.

**Acceptance:** click node in graph → table row highlights + detail shows request text; click that row → graph node highlights; click edge → edge detail shows channels; Esc clears selection.

## Phase 8 — Hardening, perf, tests, rollout

**Deliverable:** shippable, tested, budgeted.

8.1 Performance: memoize node/edge components; apply snapshot diffs (only changed nodes re-render); throttle elapsed tickers to 1Hz; canvas/pan stays 60fps at 100 nodes / 150 edges (measure with the repo's bundle/perf tooling — cf. `frontend/scripts/bundle-budget.mjs`).
8.2 States & edge cases: empty graph, single-node run, revision re-plan (round badge + preserved `Done` rows from earlier rounds), timeout/deadlock (`ScheduleError::Deadlock/RoundBound` → failed rows with reason), abandoned graph, redacted/secret payloads (never render credential values — ids only).
8.3 Tests:
   - Rust: event-emission order test (Phase 1), snapshot merge/validation tests alongside `crates/mm-primitive-runtime/tests/validator.rs`.
   - Frontend: reducer folding tests, `ActionGraphVisualizer` click/detail tests, `ActionLogTable` same-row-update test, `TranscriptView` placement test (visualizer between user and assistant items, full width).
   - E2E: mock SSE stream (`frontend/e2e/mock-server.mjs` pattern) replays started→finished; assert one card, row flips in place, detail shows request text.
8.4 Rollout: behind existing session/turn plumbing (no new routes); feature renders only when `primitive.*` events exist → zero risk to non-primitive turns. Docs: short README section + update `design/DESIGN_INDEX.md` pointer.

### Phase exit checklist (program done ⇔ all true)

- [ ] Live run shows ① graph + ② table in one full-width chat card.
- [ ] Nodes *and* edges clickable with execution-graph detail.
- [ ] Table rows appear on start, complete in place, and expose request-text metadata.
- [ ] Reload/reconnect reproduces the view; no duplicate rows.
- [ ] Tests green (Rust + frontend unit + e2e mock-stream); bundle budget unbroken.

## Appendix — Key file touchpoints

| Layer | File | Change |
|---|---|---|
| Backend emit | `crates/mm-primitive-runtime/src/schedule.rs`, `graph.rs`, `revision.rs`; `crates/mm-primitive-messaging/src/bus.rs` | emit `primitive.*` at `set_state` transitions + bus sends |
| Event schema | Rust agentstream event source generating `frontend/src/lib/wire/agentstream.ts` | add `primitive.*` to `EventType` + payload structs |
| Frontend store | `frontend/src/lib/store/agentstream.ts` + new `frontend/src/lib/primitive/process.ts` | `graphsByTurn` fold |
| Transcript | `frontend/src/lib/transcript/reducer.ts`, `transcript-view.tsx`, `chat-pane.tsx` (no logic change, inherits store) | new `primitive-process` item + render branch |
| UI (new) | `frontend/src/components/primitive/process-visualizer.tsx`, `action-graph-visualizer.tsx`, `action-log-table.tsx`, `selection-detail.tsx` (+ `.test.tsx` each) | the container + ① + ② + detail |
| Tests/e2e | `frontend/e2e/mock-server.mjs`, new `frontend/e2e/primitive-process.spec.ts` | replay script + assertions |
