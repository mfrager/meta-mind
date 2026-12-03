/**
 * Inspector `BeingStatus` shape (wire type) plus a Phase 1 placeholder.
 * Lives outside the component file so `react-refresh/only-export-components`
 * stays quiet. Phase 2 feeds it from `use-being-status.ts`.
 */
export type { BeingStatus } from "@/lib/wire/being.ts";
import type { BeingStatus } from "@/lib/wire/being.ts";

export const PLACEHOLDER_BEING_STATUS: BeingStatus = {
  sessionId: "pending",
  revision: 0,
  at: Date.now(),
  being: { name: "Metamind" },
  topic: null,
  turn: { state: "idle", turnId: null },
  run: { state: "idle" },
  graph: { seeded: true, quads: 0, perGraph: {} },
  memory: { quads: 0 },
  goals: { quads: 0 },
  plugins: { active: 0, known: 0, abiVersion: 1 },
  lastSeq: 0,
  graphRev: 0,
};
