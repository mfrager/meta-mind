# Right-Pane Split: Being Status + RDF/XML Inspector over Agentstream Logs

**Companion to:** `design/mind/cognitive_substrate1.md` (design), `design/mind/cognitive_substrate_plan.md` (build plan)
**Scope:** frontend-only reshaping of the existing right pane (today: full-height `AgentstreamPane`) into a vertically split inspector: top = Being status + RDF/XML, bottom = agentstream logs. Plus the minimal backend push surface needed to keep the top live.
**Non-goals:** no new substrate semantics; no raw SPARQL for the LLM; no remote bind; no changes to the turn/chat left pane; no replacement of the agentstream log behavior.

---

## 0. Where the UI stands today

| Piece | File | Current behavior |
|---|---|---|
| Two-pane shell | `frontend/src/components/shell/pane-layout.tsx` | Horizontal `Group`: left `chat` (`ChatPane`), right `logs` (`AgentstreamPane`). `react-resizable-panels` with `splitRatio`. |
| Workspace wiring | `frontend/src/components/workspace/workspace-page.tsx` | `logs={<AgentstreamPane />}` — the whole right pane is logs. |
| Right pane body | `frontend/src/components/agentstream/agentstream-pane.tsx` | Full-height `<section data-agentstream-dock data-logs-pane>`: header (connection, seq, filter, pause/copy/clear) + scrollable `LogRows`. No status, no graph view. |
| Live tail | `frontend/src/hooks/use-agentstream.ts`, `frontend/src/lib/api/agentstream.ts` | Snapshot `GET /api/agentstream/sessions/:id/events`, then SSE `GET .../stream?from=` (`lastSeq+1`), gap/`resync` refill. Store: `frontend/src/lib/store/agentstream.ts`. |
| Backend reads that already exist | `crates/mm-serve/src/routes/system.rs`, `.../routes/graph.rs`, `.../routes/context.rs` | `GET /api/system/status` (graph path, seeded, plugin counts, turns), `POST /api/graph/query` (scoped triple strings for one `urn:mm:graph:*`), `POST /api/context/assemble` (`rdf_xml` fragment). All behind the management gate + rate limit (`routes/mod.rs`). No per-session Being-status endpoint, no full-graph RDF/XML export, no push stream for either. |
| Graph source of truth | `crates/mm-graph` (`store.rs`, `rdf_xml.rs`, `names.rs`, `topic.rs`) | 8 named graphs (`identity`, `user`, `conversation`, `memory`, `goals`, `cognition`, `agent`, `capabilities`); `topic_label()`; fragment serializer `to_rdf_xml` (Being + Person + Topic + operation block, 64 KiB default cap). |
| SSE framing | `crates/mm-serve/src/sse.rs`, `routes/agentstream.rs` | `frame()` per persisted event + `resync`. No `being.status` / `graph.updated` frames yet. |

**Target layout (right pane only):**

```
┌──────────────────────────────┐
│ Right pane (`logs` Panel)    │
│ ┌──────────────────────────┐ │
│ │ TOP (new, ~45-55%)        │ │
│ │ (1) Being status table    │ │
│ │ (2) RDF/XML box +         │ │
│ │     XML Tree View         │ │
│ └──────────────────────────┘ │
│ ─── horizontal separator ─── │
│ ┌──────────────────────────┐ │
│ │ BOTTOM (existing)         │ │
│ │ AgentstreamPane (logs)    │ │
│ └──────────────────────────┘ │
└──────────────────────────────┘
```

Top itself is two stacked sections: a compact status table, then the RDF/XML container. Both live-update from the backend; logs keep their current behavior untouched.

---

## 1. What the top part shows

### 1.1 Section (1) — Being status for this session (compact table)

One dense key/value table, session-scoped, **relevant fields only** (~8 rows max). Everything else stays behind existing `GET /api/system/status` / CLI — not in this table.

| Row | Source | Notes |
|---|---|---|
| Being | `cfg.being.being_name` | Static per boot; still shown (1 row) so the pane is self-identifying. |
| Session | `sessionId` (short `xxxx…xxxx`) + `lastSeq` | From agentstream store; no full ULID dump. |
| Topic | `graph.topic_label()` / `<None>` | The live conversation topic, not the full conversation graph. |
| Turn / Run | derived from agentstream tail (`turn.started/completed/failed`, `run.*`, `state.updated`) | One row: `idle \| turn <short> running \| run <state>`. No per-pass breakdown (logs have that). |
| Graph | `is_seeded()` + total quads (sum over `all_graphs()`) | One row: `seeded · N quads`. Per-graph counts go in the RDF box subtitle, not here. |
| Memory / Goals | counts from `memory` + `goals` graphs (quads) | One row: `memory N · goals M`. Compact, no triple dump. |
| Plugins | `active/known` + `ABI vX` | From the same projection as `system/status`. No capability list (that is `system/capabilities`). |
| Updated | `revision` + `at` (ms) + `stale/live` dot | Tells the operator the push is working. |

Explicitly **excluded** from the table: full config, data-dir paths, capability lists, triple dumps, prompt text, per-event rows. If it is already in the logs or in `system/status`, it does not repeat here.

Visual: plain `<table>` / definition list, `font-mono text-xs`, same header idiom as `AgentstreamPane` (title + live dot + revision). Empty session (`sessionId == null`) shows `No session — status appears on first turn`, same copy pattern as the logs empty state.

### 1.2 Section (2) — Current RDF/XML of the main RDF graph (container box)

A bordered container box with:

- Header: `RDF/XML` + graph label (`main` — see §2.1 for definition) + `rev <n>` + `N elements` + toolbar (search, expand-all, collapse-all — inherited from the viewer) + copy button.
- Body: **UIPKGE — XML Tree View** (`xml-tree-view`, registry `uday-a/uipkge-registry`), collapsible per-node, color-coded tags/attributes, contained scroll, live search/filter.
- Footer (1 line): `truncated · cap X KiB` when the byte cap trips, else `full snapshot`.

The viewer gets a **raw XML string** (`data: string`), parses with `DOMParser`, renders `XmlNode` tree. We do **not** fork it; we wrap it (see §4 for the collapse-stability contract, which is the only subtle part of this doc).

Error states: empty graph → `Empty XML` placeholder (viewer already handles); malformed → error box with `rev` + `Retry` (re-fetch); oversized → truncated snapshot + footer note, never a blank pane.

### 1.3 Substrate tool decoders (bottom pane readability)

Today `frontend/src/lib/transcript/tool-decoders.ts` decodes exactly one tool (`bash`); the six substrate tools (`context`, `invoke`, `graph`, `topic.refresh`, `agent`, `system` — frozen in `crates/mm-substrate/src/tools.rs`) fall back to raw JSON boxes in the expanded `run.tool_call` / `run.tool_result` row (`ToolPairRow` in `agentstream-pane.tsx`). Once the top shows live Being/graph state, the bottom must show *why* it changed — i.e. each substrate call decoded into the same `DecodedSection[]` (`{id, label, text, tone?}`) shape the bash decoder uses. Backend log is untouched: decoders only reshape the expanded row; unknown tools / undecodable payloads keep the raw boxes.

Wire shape reminder (from `router.rs` + `model.ts`): `run.tool_call.detail = {name, args}`; `run.tool_result.detail = {tool, output, is_error?, denied?, reason?}` where `output` is the model-visible `ToolResult.content` text (usually pretty JSON). `decodeToolCall(call, result?)` looks up `detail.name ?? detail.tool` in the decoder map, so all six decoders key on the frozen `TOOL_NAMES` exactly (`topic.refresh` with the dot, not `topic_refresh`).

| Tool | Input sections (`decodeInput` over `args`) | Output sections (`decodeOutput` over `output` JSON) |
|---|---|---|
| `context` | `area`, `operation`, plus `purpose` (from `input.purpose \| query \| text \| goal`, same precedence as `router::input_text`), and only-when-present `memory type`, `goal`, `related` (one per line) | `rdf_xml`: element count + truncated preview (first ~2 KiB, `… +N chars` suffix); on assembly error the router payload is `{"error": …}` → single `error` section with `tone: "error"` |
| `invoke` | `capability` (e.g. `memory.store`), `input` (pretty JSON of `args.input`, `{}` when absent; truncate at ~2 KiB) | result pretty JSON truncated the same way; timeout / `unknown capability` errors → `error` section `tone: "error"` |
| `graph` | `operation` (`read`/`write`), `graph` (short label, e.g. `memory` for `urn:mm:graph:memory`, plus full IRI in the text), and for writes `triples` (one `subject predicate object` line each, cap ~10 lines + `+N more`) | read → `quads` (`N quads · truncated` when `truncated: true`) + `triples` (one per line, cap ~20); write → `inserted` (`N quads into <graph>`); typed errors (`unknown graph`, `unknown operation`, missing `data.triples`) → `error` `tone: "error"` |
| `topic.refresh` | no sections (empty args by design — `topic_refresh_takes_no_arguments` test); decoder returns `[]` so the row shows the `derived — no arguments` hint rather than an empty box | `topic` (`previous → current`, or `current (unchanged)` when equal); LLM-derive failure → `error` `tone: "error"` |
| `agent` | `operation` + per-operation fields only: `create` → `purpose`, `engine`, `budget` (when non-default); `inspect/submit/steer/interrupt` → `session` (short id); `steer` → `directive`; `submit` → `input` pretty JSON | session JSON → `state` + `purpose` + `engine/budget` line + `directives/submissions` counts; typed refusal (e.g. steering an interrupted session) → `error` `tone: "error"` |
| `system` | `operation` (`capabilities \| module-status \| lifecycle`) + `module` when present | `capabilities` → `N capabilities` + one `capability (owner)` line each (cap ~20 + `+N more`); `module-status` → one `id: state` line each; `lifecycle` denial (`system lifecycle denied…`) → `error` `tone: "error"` |

Shared rules for all six: (a) still decode input when output is missing/pending or unstructured (`Tool call denied: policy` → input sections + `output: []`, same as the bash pending test); (b) never throw on malformed JSON — return `[]` and let the row fall back to raw boxes; (c) truncate long text with a `kept/total` note in the stewardship style of the bash `truncated` section; (d) summaries stay in `model.ts` (`toolPairSummary` already prints `tool <status> <name>` — no change needed, decoders only affect the expanded view).

---

## 2. Backend: what needs to exist

### 2.1 The two payloads

**A. `BeingStatus` (per session).** New projection, not a new store. It joins data the server already has:

```json
{
  "sessionId": "01…",
  "revision": 42,
  "at": 1764115200320,
  "being": { "name": "Metamind" },
  "topic": "Being Substrate architecture",
  "turn": { "state": "idle", "turnId": null },
  "run": { "state": "idle" },
  "graph": { "seeded": true, "quads": 128, "perGraph": {"urn:mm:graph:memory": 12} },
  "memory": { "quads": 12 },
  "goals": { "quads": 3 },
  "plugins": { "active": 5, "known": 8, "abiVersion": 1 },
  "lastSeq": 137
}
```

- `revision` is a per-session monotonic counter, bumped on every status-affecting change (turn lifecycle, `state.updated`, topic write, plugin enable/disable, graph write). Clients use it for cheap equality (`rev` unchanged → skip render).
- `perGraph` counts only (8 integers), never triples — the triple strings stay in `graph/query`.

**B. Main-graph RDF/XML.** "Main" = the union the operator inspects: all 8 `urn:mm:graph:*` graphs serialized as **one `rdf:RDF` document** ( Being + Person + Topic blocks first, then one block per non-empty subsystem graph, in `all_graphs()` order). Reuses `mm-graph::rdf_xml::escape_xml` idiom and the `max_fragment_bytes` cap pattern (separate, larger cap for the inspector, e.g. 256 KiB, config `graph.inspector_max_bytes`; oversized → deterministic truncation by graph order + `truncated: true`).

New backend surface (all behind the existing management gate + rate limit, same as `graph/query`):

| Method + path | Purpose |
|---|---|
| `GET /api/being/status?sessionId=<ulid>` | Current `BeingStatus` snapshot (`revision`, `at`). |
| `GET /api/being/status/stream?sessionId=<ulid>&from=<rev>` | SSE push of `BeingStatus` frames (event `being.status`, `id: <rev>`). |
| `GET /api/graph/export?format=rdf-xml` | Current main-graph RDF/XML snapshot (`{ rev, at, xml, truncated, bytes }`). `rev` = graph write counter. |
| `GET /api/graph/stream?from=<rev>` | SSE push of graph snapshots/diffs (event `graph.updated`). Payload is the full `xml` when under a small threshold, else `{ rev, at, truncated }` + client refetches `export`. |

Why SSE (not polling, not websocket): the codebase already does SSE for the agentstream (`sse.rs`, `EventSource` in `use-agentstream.ts`); reusing the framing, `Last-Event-ID`/`from`, reconnect backoff, and management middleware keeps the change small and loopback-only posture unchanged.

### 2.2 The push process (backend)

One per-process broadcaster, two topics:

```
graph write / topic write / turn lifecycle / plugin change
        │
        ▼
StatusProjector (+ GraphRevision) ──► broadcast channel (tokio::broadcast)
        │                                       ├─► /api/being/status/stream (per-session filter)
        │                                       └─► /api/graph/stream (global rev)
```

- **Triggers:** `GraphEngine` write paths (seed, `set_topic_label`, future tool writes), `RunCoordinator` turn/run transitions (the same places that journal `turn.*`/`run.*`/`state.updated`), plugin registry enable/disable/reload.
- **Coalescing:** debounce ~100–250 ms; concurrent writes collapse to one `revision` bump. Status frames are tiny JSON; graph frames reuse the threshold rule above so a big graph never floods SSE.
- **Ordering:** `revision`/`rev` monotonic per topic; reconnects pass `from=` and get either replay (small window) or a `resync`-style snapshot (same pattern as agentstream `resync`). No `id: 0` for live-only deltas (same rule as `sse.rs::frame`).
- **Session scoping:** graph stream is global (one main graph per server); status stream filters by `sessionId` server-side; a client subscribed to session A never receives session B frames (same isolation rule as the legacy `status/stream` tests in `archive/legacy`).
- **Fallback:** if SSE errors, the frontend falls back to polling `status` (5 s) and `export` (only when `rev` advanced — checked via a cheap `HEAD`/`GET ...?rev-only=1` or the status frame's embedded `graphRev`). Polling is a fallback, not the primary path.

---

## 3. The 3-phase integration plan

> Phases are sequential; each phase's acceptance gates the next. Sizes assume one engineer with both trees checked out.

### Phase 1 — Split pane + viewer shell (no live backend yet)

**Goal:** the right pane looks like the target with static/placeholder data; logs untouched.

1. Install the viewer (UIPKGE registry, vendored into the tree — not an npm dep, consistent with the registry model):
   ```bash
   npx shadcn@latest add uipkge.dev/r/react/xml-tree-view.json
   # installs to frontend/src/components/ui/xml-tree-view/{XmlTreeView,XmlTreeNode,types,index}.tsx
   ```
   Verify: `lucide-react` already in `frontend/package.json` (only extra dep the component needs); `cn` path matches `@/lib/utils`.
2. New files (all under `frontend/src/components/being/`):
   - `being-status-table.tsx` — compact table (§1.1), props-only (`data: BeingStatus | null`), no fetching.
   - `rdf-xml-box.tsx` — container box + `XmlTreeView` wrapper with the collapse-stability hook (§4). Props: `xml: string`, `rev: number`.
   - `inspector-top.tsx` — stacks (1) + (2) with a `react-resizable-panels` vertical `Group` (top sections resizable against each other, min heights, persisted sizes).
   - `right-inspector.tsx` — vertical split: top (`inspector-top`) / bottom (`AgentstreamPane`), horizontal separator, persisted ratio in `useLayoutStore` (new `inspectorRatio`, same pattern as `splitRatio`).
3. Rewire `workspace-page.tsx`: `logs={<RightInspector sessionId={sessionId} />}` instead of `logs={<AgentstreamPane />}`. `PaneLayout` itself is unchanged (still `chat | logs`).
4. Wire placeholder data: `BeingStatus` fixture + the existing `crates/mm-agentstream/tests/fixtures/v3/unknown_context.rdf.xml` sample so the tree renders. Loading/empty/error shells per §1.
5. Tests: component render tests (table shows 8 rows; box renders tree; collapse toggle works); no backend tests yet.

**Acceptance:** right pane shows top (status table + collapsible XML tree) over bottom (identical logs, filters/pause/copy still work); resizing both axes persists across reload; no new network calls yet.

### Phase 2 — Live backend push + frontend wiring

**Goal:** the top refreshes itself from the server; no manual reload.

Backend (`crates/mm-serve`, `crates/mm-graph`):

1. `mm-graph`: add `export_rdf_xml()` (union over `all_graphs()`, Being/Person/Topic first, byte cap + `truncated` flag) + a `Revision` counter (`AtomicU64`, bumped on seed/topic/write).
2. `mm-serve::state`: add `StatusProjector` (builds `BeingStatus` from `store` + `graph` + `plugins` + `metrics`) + `broadcast::Sender` for the two topics; hook triggers (§2.2).
3. New routes (`routes/being.rs`, extend `routes/graph.rs`): the four endpoints in §2.1, with ts-rs DTOs so `frontend/src/lib/wire/*.ts` regenerates (`Event`-style generated types — never hand-edit).
4. Tests: `export` round-trips through `has_required_blocks`; `status` reflects seed/topic/plugin counts; SSE stream delivers a frame on topic write; session isolation (B gets nothing for A); oversized graph sets `truncated`.

Frontend:

1. `lib/api/being.ts`: `fetchBeingStatus(sessionId)`, `fetchGraphExport()`, `beingStatusStreamUrl(...)`, `graphStreamUrl(...)`.
2. `hooks/use-being-status.ts` + `hooks/use-graph-xml.ts`: same shape as `use-agentstream.ts` — snapshot, then `EventSource` from `rev+1`, gap refill, reconnect backoff (`250 ms → 8 s`), `resync` handling, `begin(sessionId)` reset on session switch. `use-graph-xml` skips re-parse when `rev` unchanged.
3. `lib/store/being.ts` (+ graph slice): `{ status, statusRev, xml, graphRev, connection, error }`; `RightInspector` subscribes; `AgentstreamPane` keeps its own store (no shared mutations).
4. Substrate tool decoders (§1.3): extend `lib/transcript/tool-decoders.ts` — one `ToolDecoder` per frozen tool (`context`, `invoke`, `graph`, `topic.refresh`, `agent`, `system`), registered in the existing `decoders` map next to `bash`; no change to `decodeToolCall` dispatch or `ToolPairRow` rendering (decoded sections render automatically, raw boxes remain the fallback). Extend `lib/transcript/tool-decoders.test.ts` with one test per tool (call+result happy path using the `router.rs` payload shapes above) plus pending-call and typed-error cases mirroring the existing bash tests. `decoderFor("context")` etc. must resolve; `decoderFor("read")` stays `undefined`.
5. Polling fallback (§2.2) behind the SSE `onerror` path only.

**Acceptance:** editing the topic / completing a turn / writing memory visibly updates the table and the XML box within ~1 s with no user action and no log-pane flicker; disconnect/reconnect resumes from `rev`; session B never shows session A's status; each of the six substrate tools expands to structured sections in the logs (no raw-only rows for known tools).

### Phase 3 — Collapse stability, polish, hardening

**Goal:** transparent server updates never disturb the operator's tree exploration.

1. Implement the collapse-preservation contract in §4 (path-keyed `expanded` set, reconcile-on-update, first-mount-only `expandDepth`, new-node-collapsed default, search-safe). This is the exit criterion for the whole doc — demo it explicitly (expand `mm:MemoryContext`, trigger a background write to `goals`, show the node stays open).
2. Perf: `React.memo` on tree rows (already the viewer's shape), `useMemo(parseXml(data))` keyed by `xml` string, skip render when `rev` unchanged, cap tree at `maxDepth` with a "depth-clipped" note, virtualize only if the real graph exceeds ~5k elements (measure first — do not pre-virtualize).
3. Polish: persisted split ratios, keyboard nav (viewer already handles arrows/Home/End), aria `role="tree"` labels, dark-mode tag colors (inherited), mobile: top collapses behind a disclosure when the logs pane is full-width.
4. Tests: backend — oversized export, truncation determinism (same graph → same XML), revision monotonicity; frontend — collapse-preservation regression test (expand node → push new XML with an added sibling → assert same node still open + new sibling collapsed); SSE reconnect test (mirror `use-agentstream` gap test); decoder edge cases — malformed `output` JSON falls back to raw boxes, oversized payloads truncate with `kept/total` note, `graph` write with 50 triples caps the section list, `topic.refresh` with identical previous/current renders `unchanged`.
5. Docs: update `infodocs/operator-guide.md` (new endpoints), `frontend/README.md` (viewer provenance + UIPKGE link), regenerate wire types.

**Acceptance:** 5-minute soak with live turns: zero collapse resets, zero log-pane regressions, no console errors, bundle budget (`scripts/bundle-budget.mjs`) still green.

---

## 4. Collapse-stability contract (normative)

The stock `XmlTreeView` keeps `expanded: Set<string>` internally and resets it on search; on a `data` change it would re-derive defaults and lose the operator's place. The wrapper (`rdf-xml-box.tsx`) **must** externalize and preserve expansion:

1. **Stable keys, not indexes.** Expansion keys are `pathKey(path)` from the viewer's `types.ts` — the element path (`tag[ordinal]` segments, root-label-prefixed), which already incorporates `rdf:about` via attributes in the rendered row. Never key by child index alone: an inserted sibling must not shift existing keys.
2. **Lift state above `data`.** The wrapper owns `expanded: Set<string>` (in a `useRef`+`useState` pair or a tiny zustand slice). `XmlTreeView` becomes effectively controlled: pass `expandDepth` **only on first mount** (e.g. `expandDepth={1}` initial), then drive open/close through the wrapper's `isExpanded`/`toggle` (fork the two props out of the vendored component — vendored means we may patch, upstream stays pinned).
3. **Reconcile, don't reset, on `xml` change.**
   ```ts
   // on new parsed root (rev changed):
   setExpanded(prev => {
     const live = new Set<string>();
     walkExpandable(newRoot, [], 0, maxDepth, p => live.add(pathKey(p)));
     return new Set([...prev].filter(k => live.has(k))); // keep open ∩ still-exists
   });
   // new nodes: absent from `prev` → collapsed by default. No auto-expand.
   ```
4. **Skip no-op updates.** If `graphRev`/`revision` is unchanged, do not re-set `data` (string equality would also work, but `rev` is cheaper). A re-parse with identical XML must not touch `expanded`.
5. **Search isolation.** The viewer's search-driven expand-all writes to a separate ephemeral set; clearing search restores the wrapper's `expanded` (do not overwrite it). Copy/scroll position is preserved (contained scroll div keeps `scrollTop` across renders — assert in the regression test).
6. **provider/hook rule.** Any future per-module `context.provide` override that changes element names must go through the same `walkExpandable` reconciliation — renamed subtrees collapse (unavoidable), everything else stays.

The Phase 3 regression test encodes exactly this: *expand N, receive M (M ⊃ N plus one new sibling), assert N open, new sibling closed, scrollTop unchanged.*

---

## 5. Risks and explicit decisions

| Risk / question | Decision |
|---|---|
| "Main graph" is ambiguous (8 named graphs, LLM only ever sees narrow fragments). | Inspector "main" = union snapshot for the operator only; the LLM path (`context/assemble`, tool reads) is unchanged and stays narrow. The doc's §2.1 order + cap make the union deterministic. |
| Full-graph XML could be large. | Byte cap + `truncated` + SSE-threshold rule (§2.2); counts in the table, triples only in the tree; no virtualization until measured. |
| Yet another polling loop. | SSE-first, polling only on SSE failure; `rev` equality short-circuits all renders. |
| Viewer `expandDepth` resetting the tree on every push. | §4 makes first-mount-only depth + externalized `expanded` a normative requirement, with a regression test. |
| Session leakage in the status stream. | Server-side `sessionId` filter + isolation test (mirrors the legacy `status/stream` session test). |
| Scope creep (capabilities list, SPARQL box, editing XML). | Deferred to `future.md`: this doc ships read-only status + tree. No `graph/update`, no in-tree editing, no SPARQL console. |

---

## 6. File map (proposed)

```
frontend/src/components/being/being-status-table.tsx   # (1) compact table (Phase 1)
frontend/src/components/being/rdf-xml-box.tsx          # (2) box + controlled XmlTreeView (Phase 1, §4 in Phase 3)
frontend/src/components/being/inspector-top.tsx        # top stack (Phase 1)
frontend/src/components/being/right-inspector.tsx      # top/bottom vertical split (Phase 1)
frontend/src/components/ui/xml-tree-view/*             # UIPKGE vendored (Phase 1)
frontend/src/lib/api/being.ts                          # fetchers + stream URLs (Phase 2)
frontend/src/hooks/use-being-status.ts                 # SSE hook (Phase 2)
frontend/src/hooks/use-graph-xml.ts                    # SSE hook + rev guard (Phase 2)
frontend/src/lib/store/being.ts                        # status + graph slices (Phase 2)
frontend/src/lib/transcript/tool-decoders.ts           # + 6 substrate decoders (Phase 2, §1.3)
frontend/src/lib/transcript/tool-decoders.test.ts      # + 6 tool tests + edge cases (Phase 2/3)
crates/mm-serve/src/routes/being.rs                    # status snapshot + stream (Phase 2)
crates/mm-serve/src/routes/graph.rs                    # + export + stream (Phase 2)
crates/mm-serve/src/sse.rs                             # + being.status / graph.updated frames (Phase 2)
crates/mm-graph/src/export.rs                          # union RDF/XML + cap (Phase 2)
```

**Install provenance:** UIPKGE `xml-tree-view` — `uipkge.dev/r/react/xml-tree-view.json` (mirror: `registry.directory/uday-a/uipkge-registry/xml-tree-view`), repo `uday-a/uipkge-registry`. Vendored under `components/ui/xml-tree-view/`; only shared dep is `lucide-react` (already present). Color/search/toolbar idioms follow the existing pane styling (`text-xs`, `font-mono`, `border-border`).
