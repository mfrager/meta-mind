import { fetchJson, withQuery } from "@/lib/api/client.ts";
import type { BeingStatus, GraphExport, GraphList } from "@/lib/wire/being.ts";

/** Current per-session Being status snapshot. */
export function fetchBeingStatus(sessionId: string): Promise<BeingStatus> {
  return fetchJson<BeingStatus>(withQuery("/api/being/status", { sessionId }));
}

/** Per-graph RDF/XML triple snapshot (`graph` omitted = legacy union). */
export function fetchGraphExport(graph?: string | null): Promise<GraphExport> {
  return fetchJson<GraphExport>(
    withQuery("/api/graph/export", { format: "rdf-xml", graph: graph ?? undefined }),
  );
}

/** Named-graph inventory for the inspector picker. */
export function fetchGraphList(): Promise<GraphList> {
  return fetchJson<GraphList>("/api/graph/list");
}

/** SSE URL for Being status frames (`event: being.status`, `id: <rev>`). */
export function beingStatusStreamUrl(sessionId: string, from: number): string {
  return withQuery("/api/being/status/stream", { sessionId, from });
}

/** SSE URL for graph frames (`event: graph.updated`, `id: <rev>`). */
export function graphStreamUrl(from: number, graph?: string | null): string {
  return withQuery("/api/graph/stream", { from, graph: graph ?? undefined });
}
