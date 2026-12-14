import type { Event } from "@/lib/wire/agentstream.ts";
import { callIdOf, dataOf, num, str, usageOf } from "@/lib/transcript/model.ts";

export type PassStatus = "running" | "completed" | "failed" | "retried";

export type PassView = {
  pass: string;
  attempt: number;
  callId?: string | null;
  model: string | null;
  status: PassStatus;
  text: string;
  streaming: boolean;
  reasoning: string;
  reasoningStreaming: boolean;
  durationMs?: number;
  tokensIn?: number;
  tokensOut?: number;
  retryReason?: string;
};

export type TranscriptItem =
  | { kind: "user"; id: string; text: string }
  | { kind: "passes"; id: string; passes: PassView[] }
  | { kind: "primitive-process"; id: string; graphId: string }
  | { kind: "assistant"; id: string; text: string; verified: boolean }
  | { kind: "error"; id: string; message: string; detail?: string };

/**
 * Project persisted records plus live deltas into the transcript.
 *
 * A duplicate `seq` is ignored, so replaying a page or reconnecting cannot
 * duplicate an item. The user bubble comes from `run.started`; call progress
 * from `llm.*`; the assistant item from `run.completed{reply}`, never before
 * the run succeeds.
 */
export function deriveTranscript(
  records: Event[],
  deltas: Record<string, string> = {},
  reasoningDeltas: Record<string, string> = {},
): TranscriptItem[] {
  const seen = new Set<number>();
  const items: TranscriptItem[] = [];
  const passesByTurn = new Map<string, PassView[]>();
  const callPass = new Map<string, PassView>();
  // Graph ids with primitive activity, per turn in first-seen order. The
  // row folding itself lives in `lib/primitive/process.ts`; the transcript
  // only needs presence + placement.
  const primitiveGraphs = new Map<string, string[]>();

  const upsertPass = (turnId: string, pass: string, attempt: number, callId?: string | null): PassView => {
    let list = passesByTurn.get(turnId);
    if (!list) {
      list = [];
      passesByTurn.set(turnId, list);
      items.push({ kind: "passes", id: turnId, passes: list });
    }
    // One row per model call: a shared pass+attempt (e.g. several resident
    // calls in one primitive round) must not collapse into one row showing
    // only the first request's data. Prefer the call id when present;
    // fall back to pass+attempt for records without one.
    let view = callId
      ? list.find((entry) => entry.callId === callId)
      : list.find((entry) => entry.pass === pass && entry.attempt === attempt && entry.callId == null);
    if (!view) {
      view = {
        pass,
        attempt,
        callId: callId ?? null,
        model: null,
        status: "running",
        text: "",
        streaming: false,
        reasoning: "",
        reasoningStreaming: false,
      };
      list.push(view);
    }
    return view;
  };

  for (const event of records) {
    if (event.seq > 0) {
      if (seen.has(event.seq)) continue;
      seen.add(event.seq);
    }
    const data = dataOf(event);
    const turnId = event.turnId ?? "session";

    switch (event.type) {
      case "turn.started": {
        // Emitted by the background task before the run, so a new turn
        // opens with user text before `run.started` lands.
        const text = str(data.text) ?? str(data.userInput) ?? "";
        if (!items.some((item) => item.kind === "user" && item.id === turnId)) {
          items.push({ kind: "user", id: turnId, text });
        }
        break;
      }
      case "run.started": {
        const text = str(data.text) ?? "";
        if (!items.some((item) => item.kind === "user" && item.id === turnId)) {
          items.push({ kind: "user", id: turnId, text });
        }
        break;
      }
      case "user.message": {
        const text = str(data.text) ?? "";
        if (!items.some((item) => item.kind === "user" && item.id === turnId)) {
          items.push({ kind: "user", id: turnId, text });
        }
        break;
      }
      case "llm.request": {
        const pass = str(data.pass) ?? "call";
        const view = upsertPass(turnId, pass, num(data.attempt) ?? 1, callIdOf(event));
        view.model = event.model ?? str(data.model) ?? view.model;
        view.status = "running";
        const callId = callIdOf(event);
        if (callId) callPass.set(callId, view);
        const streamed = callId ? deltas[callId] : undefined;
        if (streamed) {
          view.text = streamed;
          view.streaming = true;
        }
        const streamedReasoning = callId ? reasoningDeltas[callId] : undefined;
        if (streamedReasoning) {
          view.reasoning = streamedReasoning;
          view.reasoningStreaming = true;
        }
        break;
      }
      case "llm.delta": {
        const callId = callIdOf(event);
        const view = callId ? callPass.get(callId) : undefined;
        if (view) {
          const reasoning = str(data.reasoning);
          if (reasoning !== undefined) {
            view.reasoning = reasoningDeltas[callId ?? ""] ?? `${view.reasoning}${reasoning}`;
            view.reasoningStreaming = true;
          }
          const text = str(data.text);
          if (text !== undefined) {
            view.text = deltas[callId ?? ""] ?? `${view.text}${text}`;
            view.streaming = true;
          } else if (reasoning !== undefined) {
            view.reasoningStreaming = true;
          }
        }
        break;
      }
      case "llm.response": {
        const callId = callIdOf(event);
        const view = callId ? callPass.get(callId) : undefined;
        if (view) {
          const text = str(data.text);
          if (text !== undefined && text.length > 0) view.text = text;
          const reasoning = str(data.reasoningText) ?? str(data.reasoning_text);
          if (reasoning !== undefined && reasoning.length > 0) view.reasoning = reasoning;
          view.streaming = false;
          view.reasoningStreaming = false;
          const usage = usageOf(event);
          if (usage) {
            view.tokensIn = usage.tokensIn;
            view.tokensOut = usage.tokensOut;
          }
          view.model = str(data.model) ?? event.model ?? view.model;
        }
        break;
      }
      case "llm.error": {
        const callId = callIdOf(event);
        const view = callId ? callPass.get(callId) : undefined;
        if (view) {
          view.status = "failed";
          view.streaming = false;
        }
        break;
      }
      case "agent.message": {
        const text = str(data.text) ?? "";
        if (!items.some((item) => item.kind === "assistant" && item.id === turnId)) {
          items.push({ kind: "assistant", id: turnId, text, verified: data.verified === true });
        }
        break;
      }
      case "run.completed": {
        const existing = items.find((item) => item.kind === "assistant" && item.id === turnId);
        if (existing && existing.kind === "assistant") {
          if (!existing.text) existing.text = str(data.reply) ?? "";
        } else {
          items.push({
            kind: "assistant",
            id: turnId,
            text: str(data.reply) ?? "",
            verified: false,
          });
        }
        break;
      }
      case "run.failed":
      case "run.cancelled": {
        if (!items.some((item) => item.kind === "error" && item.id === turnId)) {
          items.push({
            kind: "error",
            id: turnId,
            message: str(data.error) ?? `The run ${str(data.termination) ?? "failed"}.`,
            detail: str(data.termination),
          });
        }
        break;
      }
      case "primitive.graph_snapshot":
      case "primitive.node_started":
      case "primitive.node_finished":
      case "primitive.edge_traffic":
      case "primitive.revision": {
        const graphId = str(data.graph);
        if (graphId !== undefined) {
          let graphs = primitiveGraphs.get(turnId);
          if (!graphs) {
            graphs = [];
            primitiveGraphs.set(turnId, graphs);
          }
          if (!graphs.includes(graphId)) graphs.push(graphId);
        }
        break;
      }
      default:
        break;
    }
  }

  // One visualizer card per turn + graph, spliced right after the turn's
  // user bubble so it reads as the work behind the answer: user, process,
  // passes, assistant. The `seq` dedupe above keeps replay/reconnect from
  // duplicating a card.
  for (const [turnId, graphIds] of primitiveGraphs) {
    const cards: TranscriptItem[] = graphIds.map((graphId) => ({
      kind: "primitive-process",
      id: turnId,
      graphId,
    }));
    const userIndex = items.findIndex((item) => item.kind === "user" && item.id === turnId);
    if (userIndex >= 0) {
      items.splice(userIndex + 1, 0, ...cards);
    } else {
      const firstTurnIndex = items.findIndex((item) => item.id === turnId);
      if (firstTurnIndex >= 0) items.splice(firstTurnIndex, 0, ...cards);
      else items.push(...cards);
    }
  }

  return items;
}

/** Only the items a transcript should render. */
export function visibleItems(items: TranscriptItem[]): TranscriptItem[] {
  return items.filter((item) => item.kind !== "passes" || item.passes.length > 0);
}

/** A stable key for a transcript item. The process card needs its graph id:
 *  one turn can run more than one graph, and every card must keep its React
 *  state across streaming updates. */
export function itemKey(item: TranscriptItem): string {
  return item.kind === "primitive-process"
    ? `${item.kind}:${item.id}:${item.graphId}`
    : `${item.kind}:${item.id}`;
}
