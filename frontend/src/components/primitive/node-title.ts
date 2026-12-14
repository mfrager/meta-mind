import type { PrimitiveNodeView } from "@/lib/primitive/process.ts";

export const NODE_TITLE_LIMIT = 64;

/** Shared node title: the text request info, left-truncated when long.
 *  Node ids are never shown; the full text lives in the detail panel
 *  (`data-request-text`). Fallback order matches the graph view.
 */
export function nodeTitle(
  row: Pick<PrimitiveNodeView, "request" | "rationale" | "needId" | "primitive">,
): string {
  const raw = (row.request || row.rationale || row.needId || row.primitive || "")
    .replace(/\s+/g, " ")
    .trim();
  if (!raw) return "step";
  return raw.length > NODE_TITLE_LIMIT ? `${raw.slice(0, NODE_TITLE_LIMIT).trimEnd()}…` : raw;
}
