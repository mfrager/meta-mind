/** Selection shared by the graph (①) and the log table (②): one instrument. */
export type PrimitiveSelection =
  | { kind: "node"; id: string }
  | { kind: "edge"; from: string; to: string }
  | null;

/** Stable key for an edge, matching the fold's internal key. */
export function edgeKeyOf(from: string, to: string): string {
  return `${from}→${to}`;
}

export function isNodeSelected(
  selection: PrimitiveSelection,
  id: string,
): boolean {
  return selection?.kind === "node" && selection.id === id;
}

export function isEdgeSelected(
  selection: PrimitiveSelection,
  from: string,
  to: string,
): boolean {
  return (
    selection?.kind === "edge" && selection.from === from && selection.to === to
  );
}

/** True when an edge selection touches this node as either endpoint. */
export function isEdgeEndpoint(
  selection: PrimitiveSelection,
  id: string,
): boolean {
  return (
    selection?.kind === "edge" && (selection.from === id || selection.to === id)
  );
}
