import type { PrimitiveProcessView } from "@/lib/primitive/process.ts";

export const GRAPH_X_GAP = 200;
export const GRAPH_Y_GAP = 118;

/** Depth = longest data-predecessor chain. Cycle-safe: nodes already on the
 *  current path contribute no further depth (message-only loops). */
export function layoutGraphDepths(
  view: PrimitiveProcessView,
): Map<string, number> {
  const ids = new Set(view.nodes.map((node) => node.node));
  const incoming = new Map<string, string[]>();
  for (const edge of view.edges) {
    const list = incoming.get(edge.to);
    if (list) list.push(edge.from);
    else incoming.set(edge.to, [edge.from]);
  }
  const depths = new Map<string, number>();
  const depthOf = (id: string, visiting: Set<string>): number => {
    const cached = depths.get(id);
    if (cached !== undefined && !visiting.has(id)) return cached;
    if (visiting.has(id)) return 0;
    visiting.add(id);
    let depth = 0;
    for (const parent of incoming.get(id) ?? []) {
      if (ids.has(parent))
        depth = Math.max(depth, depthOf(parent, visiting) + 1);
    }
    visiting.delete(id);
    depths.set(id, depth);
    return depth;
  };
  for (const node of view.nodes) depthOf(node.node, new Set());
  return depths;
}

/**
 * Deterministic layered positions, top-down: y from depth (root at the
 * top, dependents below), x from start order inside the depth rank.
 * The fold already yields first-seen order, so the graph and the log
 * table agree and nodes never dance between live updates.
 */
export function layoutGraphPositions(
  view: PrimitiveProcessView,
): Map<string, { x: number; y: number }> {
  const depths = layoutGraphDepths(view);
  const perDepth = new Map<number, number>();
  const positions = new Map<string, { x: number; y: number }>();
  for (const node of view.nodes) {
    const depth = depths.get(node.node) ?? 0;
    const row = perDepth.get(depth) ?? 0;
    perDepth.set(depth, row + 1);
    positions.set(node.node, { x: row * GRAPH_X_GAP, y: depth * GRAPH_Y_GAP });
  }
  return positions;
}
