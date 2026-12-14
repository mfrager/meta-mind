import type { Event } from "@/lib/wire/agentstream.ts";
import { dataOf, list, num, str } from "@/lib/transcript/model.ts";

/** Lifecycle states a node row can hold. Mirrors the backend wire strings. */
export type PrimitiveNodeStatus =
  | "proposed"
  | "scheduled"
  | "running"
  | "done"
  | "failed"
  | "timeout"
  | "abandoned";

const NODE_STATUSES: readonly string[] = [
  "proposed",
  "scheduled",
  "running",
  "done",
  "failed",
  "timeout",
  "abandoned",
];

function asNodeStatus(value: unknown): PrimitiveNodeStatus | undefined {
  return typeof value === "string" && (NODE_STATUSES as readonly string[]).includes(value)
    ? (value as PrimitiveNodeStatus)
    : undefined;
}

/** One directed message behind a node summary. Phase 1 (finding 8): the viewer
 *  stores the same judged bytes VERIFY saw — summary plus payloads — so the
 *  detail panel is not limited to the paragraph. */
export type PrimitiveMessageView = {
  id: string;
  kind: string;
  to: string;
  payload: string;
};

/** One processing step. The row identity is the node id: `node_finished`
 *  mutates this same view, never a second row. Phase 1: `messages` carries the
 *  directed payloads; `hasMessages` marks rows where the summary is a
 *  projection of a larger judged artifact (summary + payloads). */
export type PrimitiveNodeView = {
  node: string;
  primitive: string;
  family: string | null;
  request: string;
  rationale: string;
  needId: string;
  routingIndex: number;
  attempt: number;
  status: PrimitiveNodeStatus;
  startedAt?: number;
  finishedAt?: number;
  elapsedMs?: number;
  summary?: string;
  messages: PrimitiveMessageView[];
  hasMessages: boolean;
  messageCount: number;
  evidenceIds: string[];
  tokensIn?: number;
  tokensOut?: number;
  costMicros?: number;
  /** Traffic to this node with no graph edge behind it (Phase 2 §2.5):
   *  counted on the row, never rendered as topology. The judged bytes
   *  behind the count arrive via `node_finished.messages`. */
  unlinkedTraffic: number;
};

/** One dataflow edge. `messageCount` grows with `primitive.edge_traffic`. */
export type PrimitiveEdgeView = {
  from: string;
  to: string;
  channels: { result: boolean; requirement: boolean; context: boolean; warning: boolean };
  messageCount: number;
  lastTrafficAt?: number;
};

/** One execution graph: the `①` graph and `②` log read the same view. */
export type PrimitiveProcessView = {
  graphId: string;
  turnId: string;
  taskId: string | null;
  revisionRound: number;
  nodes: PrimitiveNodeView[];
  edges: PrimitiveEdgeView[];
  implicated: string[];
  /** Policy-held steps (`need: reason`) from the compose routing summary. */
  denied: string[];
};

function channelsOf(value: unknown): PrimitiveEdgeView["channels"] {
  const channels =
    value && typeof value === "object" && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : {};
  return {
    result: channels.result === true,
    requirement: channels.requirement === true,
    context: channels.context === true,
    warning: channels.warning === true,
  };
}

function messageViews(value: unknown): PrimitiveMessageView[] {
  return list(value)
    .filter((entry): entry is Record<string, unknown> => !!entry && typeof entry === "object" && !Array.isArray(entry))
    .map((entry) => ({
      id: str(entry.id) ?? "",
      kind: str(entry.kind) ?? "",
      to: str(entry.to) ?? "",
      payload: str(entry.payload) ?? "",
    }))
    .filter((entry) => entry.payload !== "" || entry.id !== "");
}

function stringList(value: unknown): string[] {
  return list(value).filter((entry): entry is string => typeof entry === "string");
}

type MutableView = Omit<PrimitiveProcessView, "nodes" | "edges"> & {
  order: string[];
  nodes: Map<string, PrimitiveNodeView>;
  edges: Map<string, PrimitiveEdgeView>;
};

function edgeKey(from: string, to: string): string {
  return `${from}→${to}`;
}

function ensureView(
  views: Map<string, MutableView>,
  order: string[],
  graphId: string,
  turnId: string,
): MutableView {
  let view = views.get(graphId);
  if (!view) {
    view = {
      graphId,
      turnId,
      taskId: null,
      revisionRound: 0,
      order: [],
      nodes: new Map(),
      edges: new Map(),
      implicated: [],
      denied: [],
    };
    views.set(graphId, view);
    order.push(graphId);
  }
  return view;
}

function applySnapshotNode(view: MutableView, entry: unknown): void {
  if (!entry || typeof entry !== "object" || Array.isArray(entry)) return;
  const data = entry as Record<string, unknown>;
  const node = str(data.node);
  if (!node) return;
  const incoming = asNodeStatus(data.state);
  const existing = view.nodes.get(node);
  if (!existing) {
    view.nodes.set(node, {
      node,
      primitive: str(data.primitive) ?? "",
      family: str(data.family) ?? null,
      request: str(data.request) ?? "",
      rationale: str(data.rationale) ?? "",
      needId: str(data.needId) ?? "",
      routingIndex: num(data.routingIndex) ?? 0,
      attempt: num(data.attempt) ?? 0,
      status: incoming ?? "proposed",
      messages: [],
      hasMessages: false,
      messageCount: 0,
      evidenceIds: [],
      unlinkedTraffic: 0,
    });
    view.order.push(node);
    return;
  }
  existing.primitive = str(data.primitive) ?? existing.primitive;
  existing.request = str(data.request) ?? existing.request;
  existing.rationale = str(data.rationale) ?? existing.rationale;
  existing.needId = str(data.needId) ?? existing.needId;
  existing.routingIndex = num(data.routingIndex) ?? existing.routingIndex;
  existing.attempt = Math.max(existing.attempt, num(data.attempt) ?? 0);
  // Live events are fresher than a snapshot: only a snapshot may move a
  // not-yet-running row (e.g. a revision re-plan resetting it to scheduled).
  if ((existing.status === "proposed" || existing.status === "scheduled") && incoming) {
    existing.status = incoming;
  }
}

/**
 * Fold agentstream records into one process view per graph.
 *
 * A duplicate `seq` is ignored, so replaying a page or reconnecting cannot
 * duplicate a row — the same guarantee `deriveTranscript` gives the chat.
 * Row identity is the node id: `node_started` inserts (or re-arms on retry)
 * and `node_finished` mutates that same row.
 */
export function foldPrimitiveProcesses(records: Event[]): PrimitiveProcessView[] {
  const seen = new Set<number>();
  const views = new Map<string, MutableView>();
  const graphOrder: string[] = [];
  // Compose routing summaries (`internal.action` without a graph id) stash
  // policy denials per turn; attached to every view of the turn below.
  const pendingDenied = new Map<string, string[]>();

  for (const event of records) {
    if (event.seq > 0) {
      if (seen.has(event.seq)) continue;
      seen.add(event.seq);
    }
    const data = dataOf(event);
    const turnId = event.turnId ?? "session";

    switch (event.type) {
      case "primitive.graph_snapshot": {
        const graphId = str(data.graph);
        if (!graphId) break;
        const view = ensureView(views, graphOrder, graphId, turnId);
        view.taskId = str(data.task) ?? view.taskId;
        view.revisionRound = num(data.revisionRound) ?? view.revisionRound;
        for (const entry of list(data.nodes)) applySnapshotNode(view, entry);
        // A snapshot carries the whole edge set; preserve live counters.
        const next = new Map<string, PrimitiveEdgeView>();
        for (const entry of list(data.edges)) {
          if (!entry || typeof entry !== "object" || Array.isArray(entry)) continue;
          const edge = entry as Record<string, unknown>;
          const from = str(edge.from);
          const to = str(edge.to);
          if (!from || !to) continue;
          const key = edgeKey(from, to);
          next.set(key, {
            from,
            to,
            channels: channelsOf(edge.channels),
            messageCount: view.edges.get(key)?.messageCount ?? 0,
            lastTrafficAt: view.edges.get(key)?.lastTrafficAt,
          });
        }
        view.edges = next;
        break;
      }
      case "primitive.node_started": {
        const graphId = str(data.graph);
        const node = str(data.node);
        if (!graphId || !node) break;
        const view = ensureView(views, graphOrder, graphId, turnId);
        const attempt = num(data.attempt) ?? 0;
        const existing = view.nodes.get(node);
        if (!existing) {
          view.nodes.set(node, {
            node,
            primitive: str(data.primitive) ?? "",
            family: str(data.family) ?? null,
            request: str(data.request) ?? "",
            rationale: str(data.rationale) ?? "",
            needId: str(data.needId) ?? "",
            routingIndex: 0,
            attempt,
            status: "running",
            startedAt: event.at,
            messages: [],
            hasMessages: false,
            messageCount: 0,
            evidenceIds: [],
            unlinkedTraffic: 0,
          });
          view.order.push(node);
        } else {
          // Same row, re-armed: a retry or revision re-run, never a new row.
          existing.primitive = str(data.primitive) ?? existing.primitive;
          const family = str(data.family);
          if (family !== undefined) existing.family = family;
          existing.request = str(data.request) ?? existing.request;
          existing.rationale = str(data.rationale) ?? existing.rationale;
          existing.needId = str(data.needId) ?? existing.needId;
          existing.attempt = attempt;
          existing.status = "running";
          existing.startedAt = event.at;
          existing.finishedAt = undefined;
          existing.elapsedMs = undefined;
          existing.summary = undefined;
          existing.messages = [];
          existing.hasMessages = false;
          existing.messageCount = 0;
          existing.evidenceIds = [];
          existing.unlinkedTraffic = 0;
        }
        break;
      }
      case "primitive.node_finished": {
        const graphId = str(data.graph);
        const node = str(data.node);
        if (!graphId || !node) break;
        const view = ensureView(views, graphOrder, graphId, turnId);
        const status = asNodeStatus(data.status) ?? "failed";
        const existing = view.nodes.get(node);
        const usage =
          data.usage && typeof data.usage === "object" && !Array.isArray(data.usage)
            ? (data.usage as Record<string, unknown>)
            : {};
        if (!existing) {
          // Defensive stub: a missed start still yields a terminal row.
          const msgs = messageViews(data.messages);
          view.nodes.set(node, {
            node,
            primitive: "",
            family: null,
            request: "",
            rationale: "",
            needId: "",
            routingIndex: 0,
            attempt: num(data.attempt) ?? 0,
            status,
            finishedAt: event.at,
            elapsedMs: num(data.elapsedMs),
            summary: str(data.summary),
            messages: msgs,
            hasMessages: (num(data.messageCount) ?? msgs.length) > 0 || msgs.length > 0,
            messageCount: num(data.messageCount) ?? msgs.length,
            evidenceIds: stringList(data.evidenceIds),
            unlinkedTraffic: 0,
            tokensIn: num(usage.inputTokens),
            tokensOut: num(usage.outputTokens),
            costMicros: num(usage.costMicros),
          });
          view.order.push(node);
        } else {
          existing.status = status;
          existing.attempt = num(data.attempt) ?? existing.attempt;
          existing.finishedAt = event.at;
          const elapsed = num(data.elapsedMs);
          if (elapsed !== undefined) existing.elapsedMs = elapsed;
          const summary = str(data.summary);
          if (summary !== undefined) existing.summary = summary;
          const msgs = messageViews(data.messages);
          existing.messages = msgs;
          existing.messageCount = num(data.messageCount) ?? msgs.length;
          existing.hasMessages = existing.messageCount > 0 || msgs.length > 0;
          existing.evidenceIds = stringList(data.evidenceIds);
          const tokensIn = num(usage.inputTokens);
          const tokensOut = num(usage.outputTokens);
          const costMicros = num(usage.costMicros);
          if (tokensIn !== undefined) existing.tokensIn = tokensIn;
          if (tokensOut !== undefined) existing.tokensOut = tokensOut;
          if (costMicros !== undefined) existing.costMicros = costMicros;
        }
        break;
      }
      case "primitive.edge_traffic": {
        const graphId = str(data.graph);
        const from = str(data.from);
        const to = str(data.to);
        if (!graphId || !from || !to) break;
        const view = ensureView(views, graphOrder, graphId, turnId);
        const key = edgeKey(from, to);
        const existing = view.edges.get(key);
        if (existing) {
          existing.messageCount += 1;
          existing.lastTrafficAt = event.at;
          break;
        }
        // Phase 2 §2.5: traffic without a graph edge never invents an
        // edge view. The count folds into the receiving node's row — its
        // detail already carries the judged payloads from node_finished —
        // so a traffic count can never present as graph topology.
        const row = view.nodes.get(to);
        if (row) row.unlinkedTraffic += 1;
        break;
      }
      case "internal.action": {
        // The compose routing summary carries policy denials. It has no
        // graph id, so stash per turn and attach to every view below.
        const action = data as Record<string, unknown>;
        if (str(action.component) !== "primitive.compose") break;
        const output =
          action.output && typeof action.output === "object" && !Array.isArray(action.output)
            ? (action.output as Record<string, unknown>)
            : {};
        const denied = stringList(output.denied);
        if (denied.length > 0) pendingDenied.set(turnId, denied);
        break;
      }
      case "primitive.revision": {
        const graphId = str(data.graph);
        if (!graphId) break;
        const view = ensureView(views, graphOrder, graphId, turnId);
        const round = num(data.round);
        if (round !== undefined) view.revisionRound = round;
        view.implicated = stringList(data.implicated);
        break;
      }
      default:
        break;
    }
  }

  return graphOrder.map((graphId) => {
    const view = views.get(graphId);
    if (!view) throw new Error(`missing process view for graph ${graphId}`);
    // Execution order, top to bottom: rows follow the order work actually
    // started, not the order COMPOSE listed them. Unstarted rows keep
    // snapshot order at the bottom so pending work reads after running work.
    const orderIndex = new Map(view.order.map((node, index) => [node, index] as const));
    const ordered = [...view.order].sort((a, b) => {
      const rowA = view.nodes.get(a);
      const rowB = view.nodes.get(b);
      const startedA = rowA?.startedAt ?? Number.POSITIVE_INFINITY;
      const startedB = rowB?.startedAt ?? Number.POSITIVE_INFINITY;
      if (startedA !== startedB) return startedA - startedB;
      return (orderIndex.get(a) ?? 0) - (orderIndex.get(b) ?? 0);
    });
    return {
      graphId: view.graphId,
      turnId: view.turnId,
      taskId: view.taskId,
      revisionRound: view.revisionRound,
      nodes: ordered.map((node) => {
        const row = view.nodes.get(node);
        if (!row) throw new Error(`missing node row for ${node}`);
        return row;
      }),
      edges: [...view.edges.values()],
      implicated: view.implicated,
      denied: pendingDenied.get(view.turnId) ?? view.denied,
    };
  });
}

/** Group folded process views by turn, preserving first-seen graph order. */
export function processesByTurn(views: PrimitiveProcessView[]): Map<string, PrimitiveProcessView[]> {
  const grouped = new Map<string, PrimitiveProcessView[]>();
  for (const view of views) {
    const rows = grouped.get(view.turnId);
    if (rows) rows.push(view);
    else grouped.set(view.turnId, [view]);
  }
  return grouped;
}
