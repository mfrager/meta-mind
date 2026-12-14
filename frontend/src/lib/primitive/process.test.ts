import { describe, expect, it } from "vitest";

import { foldPrimitiveProcesses } from "@/lib/primitive/process.ts";
import { deriveTranscript, itemKey } from "@/lib/transcript/reducer.ts";
import { EVENT_TYPES } from "@/lib/transcript/model.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

function record(
  seq: number,
  type: EventType,
  data: Record<string, unknown>,
  turnId: string | null = "t1",
): Event {
  return {
    v: 2,
    seq,
    id: `e${seq}`,
    sessionId: "s1",
    turnId,
    at: 1_700_000_000_000 + seq,
    type,
    source: "primitive.runtime",
    data,
  };
}

const started = (seq: number, node: string, attempt = 1) =>
  record(seq, "primitive.node_started", {
    graph: "g1",
    node,
    primitive: "prim-echo",
    request: `work ${node}`,
    needId: "need:1",
    rationale: "echo covers it",
    attempt,
  });

const finished = (seq: number, node: string, status = "done", attempt = 1) =>
  record(seq, "primitive.node_finished", {
    graph: "g1",
    node,
    status,
    attempt,
    summary: `${status} ${node}`,
    evidenceIds: [],
    usage: { inputTokens: 10, outputTokens: 5, costMicros: 7 },
    elapsedMs: 12,
  });

describe("foldPrimitiveProcesses", () => {
  it("inserts a row on start and completes the same row on finish", () => {
    const views = foldPrimitiveProcesses([started(1, "n1"), finished(2, "n1")]);
    expect(views).toHaveLength(1);
    expect(views[0]?.graphId).toBe("g1");
    expect(views[0]?.turnId).toBe("t1");
    expect(views[0]?.nodes).toHaveLength(1);
    expect(views[0]?.nodes[0]).toMatchObject({
      node: "n1",
      primitive: "prim-echo",
      request: "work n1",
      attempt: 1,
      status: "done",
      summary: "done n1",
      elapsedMs: 12,
      tokensIn: 10,
      tokensOut: 5,
    });
    expect(views[0]?.nodes[0]?.startedAt).toBeLessThan(views[0]?.nodes[0]?.finishedAt ?? 0);
  });

  it("re-arms the same row on retry with a bumped attempt", () => {
    const views = foldPrimitiveProcesses([
      started(1, "n1", 1),
      finished(2, "n1", "failed", 1),
      started(3, "n1", 2),
    ]);
    expect(views[0]?.nodes).toHaveLength(1);
    expect(views[0]?.nodes[0]).toMatchObject({ attempt: 2, status: "running" });
    expect(views[0]?.nodes[0]?.finishedAt).toBeUndefined();
    const done = foldPrimitiveProcesses([
      started(1, "n1", 1),
      finished(2, "n1", "failed", 1),
      started(3, "n1", 2),
      finished(4, "n1", "done", 2),
    ]);
    expect(done[0]?.nodes).toHaveLength(1);
    expect(done[0]?.nodes[0]).toMatchObject({ attempt: 2, status: "done" });
  });

  it("folds a snapshot, counts edge traffic, and applies revision", () => {
    const views = foldPrimitiveProcesses([
      record(1, "primitive.graph_snapshot", {
        graph: "g1",
        task: "task-1",
        revisionRound: 0,
        nodes: [
          { node: "a", primitive: "p", request: "root", state: "proposed", needId: "n:r", rationale: "why" },
          { node: "b", primitive: "p", request: "leaf", state: "scheduled", needId: "n:l", rationale: "why" },
        ],
        edges: [{ from: "a", to: "b", channels: { result: true } }],
      }),
      record(2, "primitive.edge_traffic", {
        graph: "g1",
        from: "a",
        to: "b",
        channels: { result: true },
        kind: "result",
        messageId: "m1",
        bytes: 9,
      }),
      record(3, "primitive.revision", { graph: "g1", round: 1, implicated: ["b"], guidance: ["Replan"] }),
    ]);
    expect(views[0]?.taskId).toBe("task-1");
    expect(views[0]?.revisionRound).toBe(1);
    expect(views[0]?.implicated).toEqual(["b"]);
    expect(views[0]?.nodes.map((node) => node.node)).toEqual(["a", "b"]);
    expect(views[0]?.edges).toHaveLength(1);
    expect(views[0]?.edges[0]).toMatchObject({ from: "a", to: "b", messageCount: 1 });
  });

  it("folds traffic without a graph edge into the node row, never a fake edge", () => {
    // Phase 2 (finding 9): traffic for a non-snapshot pair (e.g. the seq-13
    // self-loop on an empty edge set) must not invent a graph edge. The
    // count lands on the receiving row; judged bytes arrive via node_finished.
    const views = foldPrimitiveProcesses([
      record(1, "primitive.graph_snapshot", {
        graph: "g1",
        task: "task-1",
        revisionRound: 0,
        nodes: [
          { node: "a", primitive: "p", request: "root", state: "proposed", needId: "n:r", rationale: "why" },
          { node: "b", primitive: "p", request: "leaf", state: "scheduled", needId: "n:l", rationale: "why" },
        ],
        edges: [],
      }),
      record(2, "primitive.edge_traffic", {
        graph: "g1",
        from: "a",
        to: "b",
        channels: {},
        kind: "requirement",
        messageId: "m1",
        bytes: 9,
      }),
    ]);
    expect(views[0]?.edges).toEqual([]);
    const recipient = views[0]?.nodes.find((node) => node.node === "b");
    expect(recipient?.unlinkedTraffic).toBe(1);
    const sender = views[0]?.nodes.find((node) => node.node === "a");
    expect(sender?.unlinkedTraffic).toBe(0);
  });

  it("stores directed payloads on finish so the viewer sees the judged bytes", () => {
    // Phase 1 (finding 8): seq-12 shape — paragraph summary plus a 3-bullet
    // message payload. The row must expose both, with hasMessages set so the
    // viewer knows the summary is a projection of a larger artifact.
    const bullets = "- kickoff\n- review\n- ship";
    const views = foldPrimitiveProcesses([
      started(1, "n1"),
      record(2, "primitive.node_finished", {
        graph: "g1",
        node: "n1",
        status: "done",
        attempt: 1,
        summary: "Timeline condensed.",
        messages: [{ id: "m1", kind: "result", to: "prim-x", payload: bullets }],
        messageCount: 1,
        evidenceIds: [],
        usage: { inputTokens: 10, outputTokens: 5, costMicros: 7 },
        elapsedMs: 12,
      }),
    ]);
    const row = views[0]?.nodes[0];
    expect(row?.summary).toBe("Timeline condensed.");
    expect(row?.hasMessages).toBe(true);
    expect(row?.messageCount).toBe(1);
    expect(row?.messages).toHaveLength(1);
    expect(row?.messages[0]?.payload).toContain("kickoff");
  });

  it("ignores duplicate seqs so replay and reconnect duplicate nothing", () => {
    const events = [started(1, "n1"), finished(2, "n1")];
    const once = foldPrimitiveProcesses(events);
    expect(foldPrimitiveProcesses([...events, ...events])).toEqual(once);
  });

  it("attaches compose denials to the turn's views", () => {
    const views = foldPrimitiveProcesses([
      record(1, "internal.action", {
        component: "primitive.compose",
        action: "compose",
        ok: true,
        output: {
          routed: ["plan the launch (via plan)"],
          uncovered: [],
          denied: ["email blocked-contact now: suppressed term `blocked-contact` (consent gate)"],
          assessmentCost: 1,
        },
      }),
      record(2, "primitive.graph_snapshot", {
        graph: "g1",
        revisionRound: 0,
        nodes: [
          { node: "a", primitive: "p", request: "plan the launch", state: "scheduled" },
        ],
        edges: [],
      }),
    ]);
    expect(views).toHaveLength(1);
    expect(views[0]?.denied).toHaveLength(1);
    expect(views[0]?.denied[0]).toContain("blocked-contact");
  });

  it("ignores internal.action rows from other components", () => {
    const views = foldPrimitiveProcesses([
      record(1, "internal.action", { component: "something.else", output: { denied: ["x"] } }),
      record(2, "primitive.graph_snapshot", { graph: "g1", nodes: [], edges: [] }),
    ]);
    expect(views[0]?.denied).toEqual([]);
  });
});

describe("primitive-process transcript placement", () => {
  it("splices one card per graph between the user bubble and the passes", () => {
    const items = deriveTranscript([
      record(1, "run.started", { text: "hello" }),
      record(2, "llm.request", { pass: "agent-loop", attempt: 1, callId: "c1" }),
      record(3, "primitive.node_started", {
        graph: "g1",
        node: "n1",
        primitive: "p",
        request: "work",
        attempt: 1,
      }),
      record(4, "primitive.node_finished", { graph: "g1", node: "n1", status: "done", attempt: 1 }),
      record(5, "run.completed", { termination: "model_stop", reply: "Hi" }),
    ]);
    expect(items.map((item) => item.kind)).toEqual([
      "user",
      "primitive-process",
      "passes",
      "assistant",
    ]);
    const card = items[1];
    if (card?.kind !== "primitive-process") throw new Error("expected a process card");
    expect(card.id).toBe("t1");
    expect(card.graphId).toBe("g1");
    expect(itemKey(card)).toBe("primitive-process:t1:g1");
  });

  it("renders nothing extra for turns without primitive activity", () => {
    const items = deriveTranscript([
      record(1, "run.started", { text: "hello" }),
      record(2, "run.completed", { termination: "model_stop", reply: "Hi" }),
    ]);
    expect(items.some((item) => item.kind === "primitive-process")).toBe(false);
  });

  it("keeps one stable card per graph across replayed pages", () => {
    const events = [
      record(1, "run.started", { text: "hello" }),
      record(2, "primitive.node_started", { graph: "g1", node: "n1", request: "w", attempt: 1 }),
    ];
    const once = deriveTranscript(events);
    const twice = deriveTranscript([...events, ...events]);
    expect(twice).toEqual(once);
    expect(twice.filter((item) => item.kind === "primitive-process")).toHaveLength(1);
  });
});

describe("live stream subscription", () => {
  it("listens to the primitive event names on SSE", () => {
    for (const type of [
      "primitive.graph_snapshot",
      "primitive.node_started",
      "primitive.node_finished",
      "primitive.edge_traffic",
      "primitive.revision",
    ]) {
      expect(EVENT_TYPES).toContain(type);
    }
  });
});
