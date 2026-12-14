import { memo, useEffect, useState } from "react";

import {
  isNodeSelected,
  type PrimitiveSelection,
} from "@/components/primitive/selection.ts";
import { nodeTitle } from "@/components/primitive/node-title.ts";
import {
  STATUS_META,
  formatElapsed,
  shortId,
} from "@/components/primitive/status.ts";
import type {
  PrimitiveNodeView,
  PrimitiveProcessView,
} from "@/lib/primitive/process.ts";

/** Rows render in start order and never re-sort live: the fold yields
 *  first-seen order, so "it appears when it starts" reads chronologically.
 *  Past ~200 rows we paginate (never virtualize away the selected row) and
 *  never auto-follow — reading a detail panel must not be yanked away by
 *  new arrivals. */
const ROW_PAGE = 200;
/** Ticks once a second while any row is running, so live elapsed never lies. */
function useLiveNow(running: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [running]);
  return now;
}

/**
 * Part ②: one row per node, in start order. Row identity is the node id —
 * `node_finished` flips the same DOM row in place, never a second row.
 */
export function ActionLogTable({
  view,
  selected,
  onSelect,
}: {
  view: PrimitiveProcessView;
  selected: PrimitiveSelection;
  onSelect: (selection: PrimitiveSelection) => void;
}) {
  const anyRunning = view.nodes.some((node) => node.status === "running");
  const now = useLiveNow(anyRunning);
  const [showAll, setShowAll] = useState(false);
  const overflow = view.nodes.length - ROW_PAGE;
  const visible =
    !showAll && overflow > 0 ? view.nodes.slice(0, ROW_PAGE) : view.nodes;
  const edgeSelection = selected?.kind === "edge" ? selected : null;
  const selectedEdge = edgeSelection
    ? view.edges.find(
        (edge) =>
          edge.from === edgeSelection.from && edge.to === edgeSelection.to,
      )
    : undefined;

  return (
    <div className="overflow-x-auto">
      {edgeSelection ? (
        <div className="flex items-center gap-2 px-2 py-1 text-[11px]">
          <span
            data-edge-filter={`${edgeSelection.from}→${edgeSelection.to}`}
            className="rounded-pill border border-blue-500 bg-blue-50 px-2 py-px font-mono text-blue-900"
          >
            edge {shortId(edgeSelection.from)} → {shortId(edgeSelection.to)}
            {selectedEdge
              ? ` · ${edgeChannelNames(selectedEdge.channels)}`
              : ""}
          </span>
          <button
            type="button"
            onClick={() => onSelect(null)}
            className="text-muted-foreground font-mono underline"
          >
            Clear
          </button>
        </div>
      ) : null}
      <table data-log-table className="w-full border-collapse text-xs">
        <caption className="text-muted-foreground px-2 py-1 text-left">
          Action log · graph {shortId(view.graphId)} · {view.nodes.length}{" "}
          {view.nodes.length === 1 ? "step" : "steps"}
        </caption>
        <thead>
          <tr className="text-muted-foreground border-border border-y text-left">
            <th scope="col" className="px-2 py-1 font-medium">
              Step
            </th>
            <th scope="col" className="px-2 py-1 font-medium">
              Family
            </th>
            <th scope="col" className="px-2 py-1 font-medium">
              Status
            </th>
            <th scope="col" className="px-2 py-1 font-medium">
              Attempt
            </th>
            <th scope="col" className="px-2 py-1 font-medium">
              Elapsed
            </th>
            <th scope="col" className="px-2 py-1 font-medium">
              Evidence
            </th>
          </tr>
        </thead>
        <tbody>
          {visible.map((node) => (
            <LogRow
              key={node.node}
              node={node}
              now={now}
              selected={isNodeSelected(selected, node.node)}
              onSelect={() =>
                onSelect(
                  isNodeSelected(selected, node.node)
                    ? null
                    : { kind: "node", id: node.node },
                )
              }
            />
          ))}
        </tbody>
        {overflow > 0 ? (
          <tfoot>
            <tr>
              <td colSpan={6} className="px-2 py-1">
                <button
                  type="button"
                  data-log-overflow
                  aria-expanded={showAll}
                  onClick={() => setShowAll((current) => !current)}
                  className="text-muted-foreground font-mono text-[11px] underline"
                >
                  {showAll
                    ? `Show fewer (${ROW_PAGE} of ${view.nodes.length})`
                    : `Show all ${view.nodes.length} steps (${ROW_PAGE} shown)`}
                </button>
              </td>
            </tr>
          </tfoot>
        ) : null}
      </table>
    </div>
  );
}

function edgeChannelNames(channels: {
  result: boolean;
  requirement: boolean;
  context: boolean;
  warning: boolean;
}): string {
  const names = Object.entries(channels)
    .filter(([, on]) => on)
    .map(([name]) => name);
  return names.length > 0 ? names.join(" · ") : "no channels";
}

function LogRowInner({
  node,
  now,
  selected,
  onSelect,
}: {
  node: PrimitiveNodeView;
  now: number;
  selected: boolean;
  onSelect: () => void;
}) {
  const meta = STATUS_META[node.status];
  const title = nodeTitle(node);
  const elapsed =
    node.elapsedMs ??
    (node.startedAt !== undefined
      ? (node.finishedAt ?? now) - node.startedAt
      : undefined);
  return (
    <tr
      data-row={node.node}
      aria-selected={selected}
      onClick={onSelect}
      className={`border-border cursor-pointer border-b last:border-b-0 ${
        selected ? "bg-blue-50" : "hover:bg-muted/60"
      }`}
    >
      <td className="px-2 py-1">
        <button
          type="button"
          aria-label={`${title} · ${meta.label}`}
          aria-expanded={selected}
          title={node.request || node.rationale || undefined}
          onClick={(event) => {
            // The row click already selects; the button keeps keyboard
            // parity without double-toggling.
            event.stopPropagation();
            onSelect();
          }}
          className="flex min-w-0 items-center gap-1.5 text-left"
        >
          <span
            aria-hidden
            className="text-muted-foreground inline-block w-3 shrink-0 font-mono text-[10px]"
          >
            {selected ? "▾" : "▸"}
          </span>
          <span
            aria-hidden
            className={`size-2 shrink-0 rounded-pill ${meta.dot} ${meta.pulse ? "motion-safe:animate-pulse" : ""}`}
          />
          <span className="min-w-0 truncate font-medium">{title}</span>
        </button>
      </td>
      <td className="text-muted-foreground px-2 py-1 font-mono">
        {node.family ?? "—"}
      </td>
      <td className="px-2 py-1" aria-live="polite">
        <span
          className={`inline-flex items-center gap-1 rounded-pill border px-1.5 py-px ${meta.pill}`}
        >
          {node.status === "running" ? (
            <span aria-hidden className="motion-safe:animate-spin">
              ◌
            </span>
          ) : null}
          {meta.label}
        </span>
      </td>
      <td className="px-2 py-1 font-mono">{node.attempt}</td>
      <td className="text-muted-foreground px-2 py-1 font-mono">
        {elapsed === undefined ? "—" : formatElapsed(elapsed)}
      </td>
      <td className="px-2 py-1 font-mono">{node.evidenceIds.length}</td>
    </tr>
  );
}

/**
 * Phase 8 perf: the 1 Hz `now` tick re-renders the table. Terminal rows have
 * a fixed `elapsedMs`, so they skip re-render when only `now` changed.
 * Running rows still tick. `view` identity is stable across ticks (parent
 * memoizes the fold on `records`), so a reference check on `node` catches
 * fold updates.
 */
const LogRow = memo(LogRowInner, (prev, next) => {
  if (prev.selected !== next.selected) return false;
  if (prev.onSelect !== next.onSelect) return false;
  if (prev.node !== next.node) return false;
  const terminal = (status: string): boolean =>
    status === "done" ||
    status === "failed" ||
    status === "timeout" ||
    status === "abandoned";
  if (terminal(next.node.status) && terminal(prev.node.status)) return true;
  return prev.now === next.now;
});
