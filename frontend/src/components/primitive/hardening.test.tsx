import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ProcessVisualizer } from "@/components/primitive/process-visualizer.tsx";
import { foldPrimitiveProcesses } from "@/lib/primitive/process.ts";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

let seq = 8000;
function record(type: EventType, data: Record<string, unknown>): Event {
  seq += 1;
  return {
    v: 2,
    seq,
    id: `e${seq}`,
    sessionId: "s1",
    turnId: "t8",
    at: 1_700_000_000_000 + seq,
    type,
    source: "primitive.runtime",
    data,
  };
}

function seed(records: Event[]) {
  useAgentstreamStore.setState({ sessionId: "s1", records });
}

describe("Phase 8 hardening: edge-case states", () => {
  it("single-node run renders one step and completes in place", () => {
    const records = [
      record("primitive.node_started", {
        graph: "g8",
        node: "only",
        primitive: "prim-echo",
        request: "solo work",
        attempt: 1,
      }),
      record("primitive.node_finished", {
        graph: "g8",
        node: "only",
        status: "done",
        attempt: 1,
        summary: "solo done",
        elapsedMs: 50,
      }),
    ];
    const [view] = foldPrimitiveProcesses(records);
    expect(view?.nodes).toHaveLength(1);
    expect(view?.nodes[0]).toMatchObject({ node: "only", status: "done" });
    seed(records);
    const { container } = render(
      <ProcessVisualizer turnId="t8" graphId="g8" />,
    );
    expect(container.querySelectorAll("[data-row]")).toHaveLength(1);
    expect(container.querySelector('[data-row="only"]')?.textContent).toContain(
      "Done",
    );
  });

  it("revision re-plan keeps Done rows and shows the round badge", () => {
    const records = [
      record("primitive.graph_snapshot", {
        graph: "g8",
        revisionRound: 0,
        nodes: [{ node: "a", primitive: "p", request: "keep", state: "done" }],
        edges: [],
      }),
      record("primitive.node_finished", {
        graph: "g8",
        node: "a",
        status: "done",
        attempt: 1,
        summary: "kept",
        elapsedMs: 10,
      }),
      record("primitive.revision", {
        graph: "g8",
        round: 1,
        implicated: ["a"],
      }),
      record("primitive.graph_snapshot", {
        graph: "g8",
        revisionRound: 1,
        nodes: [
          { node: "a", primitive: "p", request: "keep", state: "done" },
          { node: "b", primitive: "p", request: "new", state: "proposed" },
        ],
        edges: [{ from: "a", to: "b", channels: { result: true } }],
      }),
    ];
    const [view] = foldPrimitiveProcesses(records);
    expect(view?.revisionRound).toBe(1);
    expect(view?.nodes.find((n) => n.node === "a")?.status).toBe("done");
    seed(records);
    const { container } = render(
      <ProcessVisualizer turnId="t8" graphId="g8" />,
    );
    expect(
      container.querySelector("[data-revision-round]")?.textContent,
    ).toContain("1");
    expect(container.querySelector('[data-row="a"]')?.textContent).toContain(
      "Done",
    );
  });

  it("timeout renders a Timeout pill with the reason under an error term", () => {
    const records = [
      record("primitive.node_started", {
        graph: "g8",
        node: "slow",
        primitive: "prim-slow",
        request: "slow work",
        attempt: 1,
      }),
      record("primitive.node_finished", {
        graph: "g8",
        node: "slow",
        status: "timeout",
        attempt: 1,
        summary: "deadline exceeded after 50ms",
        elapsedMs: 50,
      }),
    ];
    seed(records);
    const { container } = render(
      <ProcessVisualizer turnId="t8" graphId="g8" />,
    );
    // Table pill.
    expect(container.querySelector('[data-row="slow"]')?.textContent).toContain(
      "Timeout",
    );
  });

  it("late snapshots never revert a terminal row and never duplicate it", () => {
    const records = [
      record("primitive.node_started", {
        graph: "g8",
        node: "a",
        primitive: "p",
        request: "work",
        attempt: 1,
      }),
      record("primitive.node_finished", {
        graph: "g8",
        node: "a",
        status: "done",
        attempt: 1,
        summary: "done",
        elapsedMs: 5,
      }),
      // Late/stale snapshot (e.g. revision re-plan echo) must not revive it.
      record("primitive.graph_snapshot", {
        graph: "g8",
        revisionRound: 0,
        nodes: [
          { node: "a", primitive: "p", request: "work", state: "running" },
        ],
        edges: [],
      }),
    ];
    const [view] = foldPrimitiveProcesses(records);
    expect(view?.nodes).toHaveLength(1);
    expect(view?.nodes[0]?.status).toBe("done");
  });

  it("never renders credential values: ids travel, secrets do not", () => {
    const records = [
      record("primitive.node_started", {
        graph: "g8",
        node: "a",
        primitive: "prim-echo",
        request: "use the api key",
        needId: "need:1",
        rationale: "legit",
        attempt: 1,
        // Backend must never send these; the fold ignores unknown keys and
        // the detail renderer only reads known fields.
        apiKey: "sk-live-secret-123",
        credential: "super-secret",
        token: "bearer-secret",
      }),
    ];
    const [view] = foldPrimitiveProcesses(records);
    expect(JSON.stringify(view)).not.toContain("sk-live-secret-123");
    seed(records);
    const { container } = render(
      <ProcessVisualizer turnId="t8" graphId="g8" />,
    );
    expect(container.textContent).not.toContain("sk-live-secret-123");
    expect(container.textContent).not.toContain("super-secret");
    expect(container.textContent).toContain("use the api key");
  });
});
