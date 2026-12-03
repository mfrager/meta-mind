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

`components/agentstream/CallViewer.tsx` expands one `llm.request` with four
tabs:

- **Prompt** — every message with role and complete content, assistant tool
  calls, and tool results.
- **Tools** — every offered tool's name, description, and complete
  `parameters` JSON, plus which tools the response called.
- **Response** — full text, finish reason, usage, latency, attempt.
- **Internals** — `prompt.rendered` variables/hash, `state.updated` before and
  after, `verification.result`, and `internal.action`.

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
  tools (`context`, `invoke`, `graph`, `topic.refresh`, `agent`, `system`);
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
