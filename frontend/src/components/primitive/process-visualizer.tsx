import { useEffect, useMemo, useState } from "react";

import { ActionGraphVisualizer } from "@/components/primitive/action-graph-visualizer.tsx";
import { ActionLogTable } from "@/components/primitive/action-log-table.tsx";
import { SelectionDetail } from "@/components/primitive/selection-detail.tsx";
import type { PrimitiveSelection } from "@/components/primitive/selection.ts";
import { formatElapsed, shortId } from "@/components/primitive/status.ts";
import { foldPrimitiveProcesses } from "@/lib/primitive/process.ts";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";

/**
 * The Phase 4 container: one bordered card, full chat width, mixing the
 * ① action graph (top) and the ② action log (bottom) with a shared
 * selection footer. Rendered inline in the left chat flow by
 * `TranscriptView` — it inherits chat scroll, margins, and ordering.
 *
 * Both parts read the same folded view, so live events update graph and
 * table together with no remount: React keys stay stable, selection
 * survives, and the transcript's bottom-pin effect covers growth.
 */
export function ProcessVisualizer({
  turnId,
  graphId,
}: {
  turnId: string;
  graphId: string;
}) {
  const records = useAgentstreamStore((state) => state.records);
  const view = useMemo(
    () =>
      foldPrimitiveProcesses(
        records.filter((event) => (event.turnId ?? "session") === turnId),
      ).find((entry) => entry.graphId === graphId),
    [records, turnId, graphId],
  );
  const [selected, setSelected] = useState<PrimitiveSelection>(null);
  const [open, setOpen] = useState(true);
  // Cheap deep-link target: e2e and future URL-hash links can address one
  // step via [data-selection] without touching component state.

  const selectionKey = selected
    ? selected.kind === "node"
      ? `node:${selected.id}`
      : `edge:${selected.from}→${selected.to}`
    : undefined;

  useEffect(() => {
    if (!selected) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelected(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected]);

  if (!view || (view.nodes.length === 0 && view.edges.length === 0)) {
    return (
      <article
        data-item="primitive-process"
        data-graph={graphId}
        aria-label="Primitive run"
        className="border-border w-full min-w-0 overflow-hidden rounded-md border"
      >
        <p
          data-skeleton
          className="text-muted-foreground animate-pulse px-3 py-2 text-xs"
        >
          Composing graph…
        </p>
      </article>
    );
  }

  const running = view.nodes.filter((node) => node.status === "running").length;
  const done = view.nodes.filter((node) => node.status === "done").length;
  const failed = view.nodes.filter(
    (node) => node.status === "failed" || node.status === "timeout",
  ).length;
  const abandoned =
    view.nodes.length > 0 &&
    view.nodes.every((node) => node.status === "abandoned");
  const starts = view.nodes
    .map((node) => node.startedAt)
    .filter((at) => at !== undefined);
  const ends = view.nodes
    .map((node) => node.finishedAt ?? node.startedAt)
    .filter((at) => at !== undefined);
  const elapsed =
    starts.length > 0 && ends.length > 0
      ? Math.max(...ends) - Math.min(...starts)
      : undefined;

  return (
    <article
      data-item="primitive-process"
      data-graph={graphId}
      data-selection={selectionKey}
      aria-label={`Primitive run ${shortId(graphId)}`}
      className="border-border w-full min-w-0 overflow-hidden rounded-md border"
    >
      <header className="bg-muted/60 flex flex-wrap items-center gap-x-2 gap-y-0.5 px-2 py-1.5">
        <button
          type="button"
          aria-expanded={open}
          aria-label={open ? "Collapse primitive run" : "Expand primitive run"}
          onClick={() => setOpen((current) => !current)}
          className="text-muted-foreground font-mono text-xs"
        >
          <span aria-hidden>{open ? "▾" : "▸"}</span>
        </button>
        <p className="min-w-0 flex-1 truncate font-mono text-xs font-medium">
          primitive · {shortId(graphId)}
        </p>
        {view.revisionRound > 0 ? (
          <span
            data-revision-round={view.revisionRound}
            className="rounded-pill border border-purple-300 bg-purple-50 px-1.5 py-px font-mono text-[11px] text-purple-800"
          >
            rev {view.revisionRound}
          </span>
        ) : null}
        <p data-counts className="text-muted-foreground font-mono text-[11px]">
          {running > 0 ? `${running} running · ` : ""}
          {done} done{failed > 0 ? ` · ${failed} failed` : ""} ·{" "}
          {view.nodes.length} {view.nodes.length === 1 ? "step" : "steps"}
        </p>
        {elapsed !== undefined ? (
          <p
            data-elapsed
            className="text-muted-foreground font-mono text-[11px]"
          >
            {formatElapsed(elapsed)}
          </p>
        ) : null}
      </header>
      {view.denied.length > 0 ? (
        <p
          data-denied
          className="border-border border-t bg-amber-50 px-2 py-1 text-xs text-amber-900"
        >
          {view.denied.length} {view.denied.length === 1 ? "step" : "steps"} held by
          policy: {view.denied.join(" · ")}
        </p>
      ) : null}
      {abandoned ? (
        <p
          data-abandoned
          className="border-border border-t bg-gray-50 px-2 py-1 text-xs text-gray-600"
        >
          This run was abandoned — the rows below are preserved as-is.
        </p>
      ) : null}
      {open ? (
        <>
          <div className="border-border border-t">
            <ActionGraphVisualizer
              view={view}
              selected={selected}
              onSelect={setSelected}
            />
          </div>
          <div className="border-border border-t">
            <ActionLogTable
              view={view}
              selected={selected}
              onSelect={setSelected}
            />
          </div>
          <SelectionDetail
            view={view}
            selection={selected}
            onClear={() => setSelected(null)}
          />
        </>
      ) : null}
    </article>
  );
}
