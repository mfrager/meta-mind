# Metamind console

One workspace over the retained routes: session picker, transcript, composer,
and the Agentstream dock. There is no second chat shell and no separate chat
SSE. Everything the UI shows comes from the agentstream.

## Transport

- `lib/api/turns.ts` — `startTurn({ sessionId, text })` posts `/api/turns` and
  receives `202 { sessionId, turnId, seq }`.
- `lib/api/agentstream.ts` — session list, event snapshot, SSE URL, health.
- `hooks/use-agentstream.ts` — initial snapshot, `EventSource` from
  `lastSeq + 1`, dedupe by `seq`, reconnect with backoff, and a snapshot refill
  when the live stream jumps a cursor or sends `resync`.
- `lib/store/agentstream.ts` — bounded persisted rows, `lastSeq`, live deltas by
  call id, connection state, filters, pause/clear, and Turn → Pass grouping.

A persisted record is a log row. A live `llm.delta` updates the open call row
without adding one.

## Transcript and dock

`lib/transcript/reducer.ts` derives the transcript from events:
`turn.started` → user item, `pass.*`/`llm.*` → pass progress with streamed text,
`agent.message` → assistant item, `turn.completed` → verified, `turn.failed` →
error item. A duplicate `seq` is a no-op.

`components/agentstream/AgentstreamDock.tsx` groups rows Turn → Pass → Call,
filters (all/turns/passes/calls/tools/verification/internals/errors), pauses,
clears, collapses, resizes by drag or keyboard, and copies the visible rows as
text.

`components/agentstream/CallViewer.tsx` expands one `llm.request` with a basic
header (model, purpose, message count) plus the prompt messages as a series
of white boxes in one scrollable container — prompt only, no tabs. Expanding
an `llm.response` row shows the matching response in headed white boxes
(Content, Thinking when present, Tool calls) in the same flush style. Both
viewers sit edge to edge with the row (no indent, square corners, hairline
top/bottom separators only) so no side borders double up.

It reads `record.data` directly; nothing is reconstructed or re-truncated.

## Right-pane inspector (Being status + RDF/XML)

`components/being/right-inspector.tsx` splits the right pane into three
bordered sections: Being status (25%) over RDF/XML (25%) over the unchanged
`AgentstreamPane` logs (50%). The compact `being-status-table.tsx` and
`rdf-xml-box.tsx` render directly in the top two sections (`inspector-top.tsx`
keeps the legacy two-pane stack); split ratios persist in
`lib/store/layout.ts` (`inspectorStatusSplit`, `inspectorLogsSplit`).

- `lib/api/being.ts` — `fetchBeingStatus`, `fetchGraphExport`, stream URLs.
- `hooks/use-being-status.ts` — snapshot, then `being.status` SSE from
  `rev + 1`, reconnect backoff, 5 s polling fallback on SSE error.
- `hooks/use-graph-xml.ts` — snapshot, then `graph.updated` SSE; notice-only
  frames (oversized graphs) refetch `export`. `rev` equality skips re-parse.
- `lib/store/being.ts` — status/graph slices with `rev` guards.
- `lib/transcript/tool-decoders.ts` — decoded `bash` plus the six substrate
  tools (`context`, `invoke`, `graph`, `topic.refresh`, `agent`, `system`,
  `playbook`);
  unknown tools keep the raw boxes.

### XML Tree View provenance

The tree is the UIPKGE `xml-tree-view`, vendored (not an npm dep) under
`components/ui/xml-tree-view/`:

- Registry: `uipkge.dev/r/react/xml-tree-view.json`
- Mirror: `registry.directory/uday-a/uipkge-registry/xml-tree-view`
- Repo: `uday-a/uipkge-registry`

Only shared dep is `lucide-react` (already present). The wrapper
(`rdf-xml-box.tsx`) owns the controlled `expanded` set above `data` per the
§4 collapse-stability contract in
`design/mind/substrate_inspector_split_plan.md`: stable `pathKey` keys,
reconcile (never reset) on `xml` change, first-mount-only `expandDepth`,
new nodes collapsed by default, search isolated to an ephemeral overlay,
`maxDepth` clipping noted, and `Home`/`End` keyboard support alongside the
inherited arrows/Enter.

## Primitive action visualizer (HEELO `primitive.*`)

A turn with primitive activity renders one full-width `primitive-process`
card between the user bubble and the assistant reply (`TranscriptView` +
`deriveTranscript` + `foldPrimitiveProcesses`). The card holds the ① action
graph (`@xyflow/react`, deterministic layered layout, clickable nodes/edges)
over the ② action log (one row per node, same DOM row flips
`running → terminal` on `node_finished`, in-place detail with the full
`request` text). Graph and table share one selection; Esc clears.

- Fold: `src/lib/primitive/process.ts` (dedupe by `seq`, row identity =
  node id, late snapshots never revert terminal rows).
- UI: `src/components/primitive/{process-visualizer,action-graph-visualizer,action-log-table,selection-detail}.tsx`.
- Perf: node/edge components memoized, log rows memoize across the 1 Hz
  elapsed ticker (terminal rows skip), 200-row pagination, bundle checked by
  `npm run build` (`scripts/bundle-budget.mjs`, 250 KiB gzip limit).
- Tests: `process.test.ts`, `process-visualizer.test.tsx`,
  `action-graph-visualizer.test.tsx`, `action-log-table.test.tsx`,
  `selection-sync.test.tsx`, `hardening.test.tsx`; e2e
  `e2e/primitive-process.spec.ts` replays the mock SSE stream,
  `e2e/primitive-real.spec.ts` runs the same card flow against a real
  `mm-serve` with `[primitive]` enabled.

### When the card appears (flag + trigger)

The card only renders for turns that ran the primitive path:

- `[primitive] enabled = true` in `config/server.toml` (default `true`:
  primitive-eligible turns take the graph path; `false` restores the regular loop).
- The turn took the graph path: `POST /api/turns {mode: "primitive"}` or
  a `/primitive …` prefix. `mode: "off"` (config) or `mode: "direct"`
  (per turn) forces the regular loop, where the model reaches the same
  library through the playbook tool instead.
- Policy-held steps never execute: suppressed terms are denied, approval
  terms are held (v1 has no approver), and the card lists them in a
  `data-denied` note; the same reasons join the terminal reply.

The playbook tool (`consult`/`inspect`/`propose`) is how the model reaches
the library: a descriptive prompt fragment (no catalog dump) ships with the
tool whenever `[primitive]` is enabled without `mode = "off"`, and the
model itself decides when to call it. `propose` runs the same independent
validation as `POST /api/primitive/candidates` and requires `confirm:true`.

### Phase 3: validation, library states, top-down layout

- Publishing is a separate backend step, not a UI action:
  `POST /api/primitive/candidates` proposes via ultra and publishes only
  on a passing independent-validation report. The graph stays a read
  projection (no editing).
- Compose telemetry carries `library: {provisional, validated}`: the nine
  seed entries are provisional bootstrap data (executable, not citable as
  validated reusables); entries admitted through validation report
  `validated`.
- The execution-plan graph lays out top-down (root at top, dependents
  below); node selection syncs with the action log, edge selection shows
  channel detail (`action-graph-visualizer.test.tsx`).

## Run and test

```bash
npm ci
npm run dev        # 0.0.0.0:8900, proxies /api to 127.0.0.1:8899
npm run typecheck
npm test
npm run build
npm run test:e2e   # Playwright against e2e/mock-server.mjs
```

The Playwright smoke test starts a deterministic mock server, sends one action
turn, and checks the transcript, the full process prompt, all four offered tool
schemas, the judge result, and the same rows after reload.
