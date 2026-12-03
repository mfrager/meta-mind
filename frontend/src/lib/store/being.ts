import { create } from "zustand";

import type { BeingStatus, GraphExport, GraphListEntry } from "@/lib/wire/being.ts";

/** SSE connection state for the inspector top (mirrors the agentstream dock). */
export type BeingConnection = "idle" | "connecting" | "live" | "reconnecting" | "error";

export type BeingState = {
  sessionId: string | null;
  status: BeingStatus | null;
  statusRev: number;
  xml: string | null;
  graphRev: number;
  truncated: boolean;
  graphBytes: number;
  selectedGraph: string | null;
  availableGraphs: GraphListEntry[];
  graphIri: string | null;
  connection: BeingConnection;
  error: string | null;
  begin: (sessionId: string | null) => void;
  applyStatus: (status: BeingStatus) => void;
  applyGraph: (graph: GraphExport) => void;
  applyGraphList: (graphs: GraphListEntry[]) => void;
  setSelectedGraph: (graph: string | null) => void;
  setConnection: (connection: BeingConnection, error?: string | null) => void;
};

export const useBeingStore = create<BeingState>((set) => ({
  sessionId: null,
  status: null,
  statusRev: 0,
  xml: null,
  graphRev: 0,
  truncated: false,
  graphBytes: 0,
  selectedGraph: null,
  availableGraphs: [],
  graphIri: null,
  connection: "idle",
  error: null,
  begin: (sessionId) =>
    set((state) => {
      if (state.sessionId === sessionId) return state;
      return {
        sessionId,
        status: null,
        statusRev: 0,
        connection: sessionId ? "connecting" : "idle",
        error: null,
      };
    }),
  applyStatus: (status) =>
    set((state) => {
      // Cheap equality: `rev` unchanged → skip render (Phase 2 §2.2).
      if (status.revision === state.statusRev && state.status !== null) return state;
      return { status, statusRev: status.revision };
    }),
  applyGraph: (graph) =>
    set((state) => {
      const iri = graph.graph ?? null;
      // Per-graph snapshots: same rev but different graph still applies.
      if (graph.rev === state.graphRev && state.xml !== null && iri === state.graphIri)
        return state;
      return {
        xml: graph.xml,
        graphRev: graph.rev,
        truncated: graph.truncated,
        graphBytes: graph.bytes,
        graphIri: iri,
      };
    }),
  applyGraphList: (graphs) =>
    set((state) => {
      const selected =
        state.selectedGraph && graphs.some((entry) => entry.graph === state.selectedGraph)
          ? state.selectedGraph
          : (graphs[0]?.graph ?? state.selectedGraph);
      // Selecting a new graph invalidates the current XML so the hook refetches.
      if (selected !== state.selectedGraph) {
        return { availableGraphs: graphs, selectedGraph: selected, xml: null, graphIri: null };
      }
      return { availableGraphs: graphs, selectedGraph: selected };
    }),
  setSelectedGraph: (graph) =>
    set((state) => {
      if (graph === state.selectedGraph) return state;
      return { selectedGraph: graph, xml: null, graphIri: null };
    }),
  setConnection: (connection, error = null) => set({ connection, error }),
}));
