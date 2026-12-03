/**
 * Compact per-session Being status table (Phase 1: props-only, no fetching).
 *
 * Shows only relevant fields (§1.1 of the inspector split plan, ~8 pairs).
 * Two K/V pairs share each visual row so the table stays compact.
 * Live push wiring arrives in Phase 2 (`use-being-status.ts` + `lib/store/being.ts`);
 * this component stays a pure view over `BeingStatus | null`.
 */

import { Fragment } from "react";

import type { BeingStatus } from "./being-status.ts";

function shortId(id: string): string {
  if (id.length <= 12) return id;
  return `${id.slice(0, 4)}…${id.slice(-4)}`;
}

export function BeingStatusTable({
  status,
  sessionId,
}: {
  status: BeingStatus | null;
  sessionId: string | null;
}) {
  if (!sessionId || !status) {
    return (
      <p data-being-status-empty className="text-muted-foreground p-2 font-mono text-xs">
        No session — status appears on first turn.
      </p>
    );
  }

  const pairs: Array<[string, string]> = [
    ["Being", status.being.name],
    ["Session", `${shortId(status.sessionId)} · seq ${status.lastSeq}`],
    ["Topic", status.topic ?? "<None>"],
    ["Turn / Run", `${status.turn.state} / ${status.run.state}`],
    ["Graph", `${status.graph.seeded ? "seeded" : "unseeded"} · ${status.graph.quads} quads`],
    ["Memory / Goals", `memory ${status.memory.quads} · goals ${status.goals.quads}`],
    [
      "Plugins",
      `${status.plugins.active}/${status.plugins.known} · ABI v${status.plugins.abiVersion}`,
    ],
    ["Updated", `rev ${status.revision}`],
  ];

  const rows: Array<Array<[string, string]>> = [];
  for (let i = 0; i < pairs.length; i += 2) {
    rows.push(pairs.slice(i, i + 2));
  }

  return (
    <table data-being-status-table className="w-full border-collapse font-mono text-xs">
      <tbody>
        {rows.map((cells, rowIndex) => (
          <tr key={rowIndex} className="border-border border-b last:border-b-0">
            {cells.map(([label, value]) => (
              <Fragment key={label}>
                <th
                  scope="row"
                  className="text-muted-foreground w-28 shrink-0 px-2 py-1 text-left font-normal"
                >
                  {label}
                </th>
                <td className="text-foreground truncate px-2 py-1" title={value}>
                  {value}
                </td>
              </Fragment>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
