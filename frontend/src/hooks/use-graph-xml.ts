import { useEffect } from "react";

import { fetchGraphExport, fetchGraphList, graphStreamUrl } from "@/lib/api/being.ts";
import { useBeingStore } from "@/lib/store/being.ts";
import type { GraphExport } from "@/lib/wire/being.ts";

const RECONNECT_BASE_MS = 250;
const RECONNECT_MAX_MS = 8_000;

type GraphNotice = {
  rev: number;
  at?: number;
  truncated?: boolean;
  xml?: string;
  bytes?: number;
  graph?: string | null;
};

/**
 * Per-graph triple snapshots: inventory, then the selected graph's triples,
 * then a `graph.updated` SSE stream scoped to that graph (`?graph=<iri>`).
 * Switching graphs refetches and reopens the stream. `rev` equality skips
 * re-parse.
 */
export function useGraphXml(enabled = true) {
  const selectedGraph = useBeingStore((s) => s.selectedGraph);

  useEffect(() => {
    if (!enabled) return;

    let disposed = false;
    let source: EventSource | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let retry = 0;

    const close = () => {
      source?.close();
      source = null;
    };

    const snapshot = async () => {
      try {
        const list = await fetchGraphList().catch(() => null);
        if (disposed) return;
        if (list) useBeingStore.getState().applyGraphList(list.graphs);
        const selected = useBeingStore.getState().selectedGraph;
        const graph = await fetchGraphExport(selected);
        if (!disposed) useBeingStore.getState().applyGraph(graph);
      } catch (error: unknown) {
        if (!disposed) {
          useBeingStore
            .getState()
            .setConnection("error", error instanceof Error ? error.message : "Graph load failed.");
        }
      }
    };

    const open = () => {
      if (disposed) return;
      const { graphRev, selectedGraph: current } = useBeingStore.getState();
      const next = new EventSource(graphStreamUrl(graphRev + 1, current));
      source = next;

      next.onopen = () => {
        retry = 0;
        useBeingStore.getState().setConnection("live");
      };

      next.addEventListener("graph.updated", (message) => {
        let notice: GraphNotice;
        try {
          notice = JSON.parse((message as MessageEvent<string>).data) as GraphNotice;
        } catch {
          return;
        }
        if (typeof notice.rev !== "number") return;
        const selected = useBeingStore.getState().selectedGraph;
        // Ignore frames for a previously selected graph after a switch.
        if (notice.graph && selected && notice.graph !== selected) return;
        if (typeof notice.xml === "string") {
          useBeingStore.getState().applyGraph(notice as GraphExport);
          return;
        }
        // Notice-only frame (oversized): refetch only when `rev` advanced.
        const currentRev = useBeingStore.getState().graphRev;
        if (notice.rev > currentRev) void snapshot();
      });

      next.onerror = () => {
        close();
        if (disposed) return;
        retry += 1;
        const delay = Math.min(RECONNECT_MAX_MS, RECONNECT_BASE_MS * 2 ** Math.min(retry, 5));
        timer = setTimeout(() => {
          if (!disposed) {
            void snapshot().finally(() => open());
          }
        }, delay);
      };
    };

    void snapshot().then(() => {
      if (!disposed) open();
    });

    return () => {
      disposed = true;
      close();
      if (timer) clearTimeout(timer);
    };
  }, [enabled, selectedGraph]);
}
