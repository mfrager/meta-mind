import { create } from "zustand";

import type { Event } from "@/lib/wire/agentstream.ts";
import { callIdOf, dataOf, isErrorEvent, isPromptEvent, passOf } from "@/lib/transcript/model.ts";

/** The dock's filter set. */
export type DockFilter = "all" | "turns" | "runs" | "calls" | "tools" | "verification" | "internals" | "errors";

/** The SSE connection state. */
export type Connection = "idle" | "connecting" | "live" | "reconnecting" | "error";

/** The ring size for persisted rows. `lastSeq` is never rewound by the bound. */
export const MAX_RECORDS = 2000;

/** The most paused records buffered before old ones are dropped. */
const MAX_PENDING = 2000;

/** The most streamed characters kept for one call. */
const MAX_DELTA_CHARS = 200_000;

export type AgentstreamState = {
  sessionId: string | null;
  records: Event[];
  deltas: Record<string, string>;
  reasoningDeltas: Record<string, string>;
  lastSeq: number;
  connection: Connection;
  error: string | null;
  paused: boolean;
  pending: Event[];
  filter: DockFilter;
  begin: (sessionId: string | null) => void;
  ingest: (incoming: Event[]) => void;
  setConnection: (connection: Connection, error?: string | null) => void;
  setFilter: (filter: DockFilter) => void;
  setPaused: (paused: boolean) => void;
  clear: () => void;
};

export const useAgentstreamStore = create<AgentstreamState>((set) => ({
  sessionId: null,
  records: [],
  deltas: {},
  reasoningDeltas: {},
  lastSeq: 0,
  connection: "idle",
  error: null,
  paused: false,
  pending: [],
  filter: "all",
  begin: (sessionId) =>
    set({
      sessionId,
      records: [],
      deltas: {},
      reasoningDeltas: {},
      lastSeq: 0,
      connection: sessionId ? "connecting" : "idle",
      error: null,
      paused: false,
      pending: [],
    }),
  ingest: (incoming) =>
    set((state) => {
      let records = state.records;
      let lastSeq = state.lastSeq;
      let pending = state.pending;
      let deltas = state.deltas;
      let reasoningDeltas = state.reasoningDeltas;
      let changed = false;

      for (const event of incoming) {
        if (state.sessionId && event.sessionId !== state.sessionId) continue;
        if (event.type === "llm.delta") {
          if (state.paused) continue;
          const callId = callIdOf(event);
          if (!callId) continue;
          const data = dataOf(event);
          const text = typeof data.text === "string" ? (data.text as string) : "";
          const reasoning = typeof data.reasoning === "string" ? (data.reasoning as string) : "";
          if (!text && !reasoning) continue;
          if (reasoning) {
            const nextReasoning = `${reasoningDeltas[callId] ?? ""}${reasoning}`;
            reasoningDeltas = {
              ...reasoningDeltas,
              [callId]:
                nextReasoning.length > MAX_DELTA_CHARS
                  ? nextReasoning.slice(-MAX_DELTA_CHARS)
                  : nextReasoning,
            };
            changed = true;
          }
          if (text) {
            const next = `${deltas[callId] ?? ""}${text}`;
            deltas = { ...deltas, [callId]: next.length > MAX_DELTA_CHARS ? next.slice(-MAX_DELTA_CHARS) : next };
            changed = true;
          }
          continue;
        }
        if (event.seq <= lastSeq) continue;
        lastSeq = event.seq;
        changed = true;
        if (state.paused) {
          pending = [...pending, event].slice(-MAX_PENDING);
        } else {
          records = [...records, event].slice(-MAX_RECORDS);
        }
      }

      return changed ? { records, lastSeq, pending, deltas, reasoningDeltas } : state;
    }),
  setConnection: (connection, error = null) => set({ connection, error }),
  setFilter: (filter) => set({ filter }),
  setPaused: (paused) =>
    set((state) => {
      if (paused) return { paused: true };
      const records = [...state.records, ...state.pending].slice(-MAX_RECORDS);
      return { paused: false, pending: [], records };
    }),
  clear: () => set({ records: [], deltas: {}, reasoningDeltas: {}, pending: [] }),
}));

/** Selected records for the dock. */
export function filterRecords(records: Event[], filter: DockFilter): Event[] {
  if (filter === "all") return records;
  return records.filter((event) => matchesFilter(event, filter));
}

export function matchesFilter(event: Event, filter: DockFilter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "turns":
      return (
        event.type === "session.started" ||
        event.type === "session.ended" ||
        event.type === "turn.started" ||
        event.type === "turn.completed" ||
        event.type === "turn.failed" ||
        event.type === "user.message" ||
        event.type === "agent.message"
      );
    case "runs":
      return event.type.startsWith("run.");
    case "calls":
      return event.type.startsWith("llm.") || event.type.startsWith("pass.");
    case "tools":
      return event.type.startsWith("tool.");
    case "verification":
      return event.type.startsWith("verification.");
    case "internals":
      return event.type.startsWith("internal.") || isPromptEvent(event) || event.type === "state.updated";
    case "errors":
      return isErrorEvent(event);
    default:
      return true;
  }
}

export type TurnGroup = { turnId: string; rows: Event[] };

/**
 * Group rows by turn, preserving first-seen turn order. A turn's rows stay in
 * one list ordered by seq; runs are not broken out into subgroups.
 */
export function groupRecords(records: Event[]): TurnGroup[] {
  const turns = new Map<string, Event[]>();
  for (const event of records) {
    const turnId = event.turnId ?? "session";
    const rows = turns.get(turnId);
    if (rows) rows.push(event);
    else turns.set(turnId, [event]);
  }
  return [...turns.entries()].map(([turnId, rows]) => ({
    turnId,
    rows: [...rows].sort((a, b) => a.seq - b.seq),
  }));
}

/** Every record written under one model call, keyed by its call id. */
export function callRecords(records: Event[], callId: string): Event[] {
  return records.filter((event) => callIdOf(event) === callId);
}

/** Tool rows for the same pass attempt and round as a model request. */
export function requestToolRecords(records: Event[], request: Event): Event[] {
  const data = dataOf(request);
  const pass = passOf(request);
  const attempt = typeof data.attempt === "number" ? data.attempt : undefined;
  const round = typeof data.round === "number" ? data.round : undefined;
  return records.filter((event) => {
    if (event.turnId !== request.turnId) return false;
    if (event.type !== "tool.call" && event.type !== "tool.result") return false;
    const tool = dataOf(event);
    if (passOf(event) !== pass) return false;
    if (attempt !== undefined && tool.attempt !== attempt) return false;
    if (round !== undefined && tool.round !== round) return false;
    return true;
  });
}
