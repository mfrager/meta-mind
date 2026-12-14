import { fireEvent, render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ActionGraphVisualizer } from "@/components/primitive/action-graph-visualizer.tsx";
import {
  layoutGraphDepths,
  layoutGraphPositions,
} from "@/components/primitive/graph-layout.ts";
import { ProcessVisualizer } from "@/components/primitive/process-visualizer.tsx";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";
import { foldPrimitiveProcesses } from "@/lib/primitive/process.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

let seq = 1000;
function record(
  type: EventType,
  data: Record<string, unknown>,
  turnId: string | null = "t5",
): Event {
  seq += 1;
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

/** 4-node diamond fixture: A fans out to B/C, both join into D. */
function diamondRunning() {
  return [
    record("primitive.graph_snapshot", {
      graph: "g5",
      task: "task-5",
      revisionRound: 0,
      nodes: [
        {
          node: "a",
          primitive: "prim-plan",
          request: "plan the work",
          state: "scheduled",
          needId: "need:1",
        },
        {
          node: "b",
          primitive: "prim-exec-b",
          request: "do branch b",
          state: "proposed",
          needId: "need:2",
        },
        {
          node: "c",
          primitive: "prim-exec-c",
          request: "do branch c",
          state: "proposed",
          needId: "need:3",
        },
        {
          node: "d",
          primitive: "prim-join",
          request: "join results",
          state: "proposed",
          needId: "need:4",
        },
      ],
      edges: [
        { from: "a", to: "b", channels: { result: true } },
        { from: "a", to: "c", channels: { requirement: true } },
        { from: "b", to: "d", channels: { result: true } },
        { from: "c", to: "d", channels: { context: true } },
      ],
    }),
    record("primitive.node_started", {
      graph: "g5",
      node: "a",
      primitive: "prim-plan",
      request: "plan the work",
      needId: "need:1",
      attempt: 1,
    }),
  ];
}

function foldTurn(records: Event[]) {
  const views = foldPrimitiveProcesses(records);
  const view = views.find((entry) => entry.graphId === "g5");
  if (!view) throw new Error("expected a g5 view");
  return view;
}

describe("ActionGraphVisualizer (Phase 5 canvas)", () => {
  it("lays out the diamond top-down in deterministic layered ranks", () => {
    const view = foldTurn(diamondRunning());
    const depths = layoutGraphDepths(view);
    expect(depths.get("a")).toBe(0);
    expect(depths.get("b")).toBe(1);
    expect(depths.get("c")).toBe(1);
    expect(depths.get("d")).toBe(2);

    const positions = layoutGraphPositions(view);
    // y grows with depth (root at top); B and C share a rank but spread
    // horizontally.
    expect(positions.get("a")?.y).toBeLessThan(positions.get("b")?.y ?? 0);
    expect(positions.get("b")?.y).toBe(positions.get("c")?.y);
    expect(positions.get("b")?.x).not.toBe(positions.get("c")?.x);
    expect(positions.get("d")?.y).toBeGreaterThan(positions.get("b")?.y ?? 0);
  });

  it("keeps node positions stable when a status flips running → done", () => {
    const started = diamondRunning();
    const before = layoutGraphPositions(foldTurn(started));
    const finished = [
      ...started,
      record("primitive.node_finished", {
        graph: "g5",
        node: "a",
        status: "done",
        attempt: 1,
        summary: "planned",
        evidenceIds: [],
        elapsedMs: 900,
      }),
      record("primitive.node_started", {
        graph: "g5",
        node: "b",
        primitive: "prim-exec-b",
        request: "do branch b",
        needId: "need:2",
        attempt: 1,
      }),
    ];
    const after = layoutGraphPositions(foldTurn(finished));
    expect([...after.entries()]).toEqual([...before.entries()]);
  });

  it("renders canvas nodes with status color and keyboard-focusable buttons", () => {
    const view = foldTurn(diamondRunning());
    const { container } = render(
      <ActionGraphVisualizer view={view} selected={null} onSelect={() => {}} />,
    );
    expect(container.querySelector("[data-graph-canvas]")).toBeTruthy();
    const nodeA = container.querySelector('[data-node="a"]');
    if (!(nodeA instanceof HTMLElement)) throw new Error("expected node a");
    expect(nodeA.tagName).toBe("BUTTON");
    // A is running: amber pulse dot + Running label.
    expect(nodeA.getAttribute("aria-label")).toContain("Running");
    expect(nodeA.innerHTML).toContain("bg-amber-500");
    // D is still proposed: gray dot.
    const nodeD = container.querySelector('[data-node="d"]');
    expect(nodeD?.innerHTML).toContain("bg-gray-400");
  });

  it("clicking a node selects it and shows its request text in the detail", () => {
    useAgentstreamStore.setState({
      sessionId: "s1",
      records: diamondRunning(),
    });
    const { container } = render(
      <ProcessVisualizer turnId="t5" graphId="g5" />,
    );
    const nodeB = container.querySelector('[data-node="b"]');
    if (!(nodeB instanceof HTMLElement)) throw new Error("expected node b");
    fireEvent.click(nodeB);
    expect(container.querySelector("[data-request-text]")?.textContent).toBe(
      "do branch b",
    );
    expect(nodeB.getAttribute("aria-pressed")).toBe("true");
  });

  it("clicking an edge selects it and shows channels in the detail", () => {
    useAgentstreamStore.setState({
      sessionId: "s1",
      records: diamondRunning(),
    });
    const { container } = render(
      <ProcessVisualizer turnId="t5" graphId="g5" />,
    );
    const edge = container.querySelector('[data-edge="a→c"]');
    if (!(edge instanceof HTMLElement)) throw new Error("expected edge a→c");
    fireEvent.click(edge);
    const detail = container.querySelector("[data-edge-detail]");
    expect(detail).toBeTruthy();
    expect(detail?.textContent).toContain("requirement");
  });

  it("marks edges live while either endpoint is running", () => {
    const view = foldTurn(diamondRunning());
    const { container } = render(
      <ActionGraphVisualizer view={view} selected={null} onSelect={() => {}} />,
    );
    // a→b touches running node a → live pulse.
    expect(
      container.querySelector('[data-edge="a→b"]')?.getAttribute("data-live"),
    ).toBe("true");
    // c→d touches no running node → not live.
    expect(
      container.querySelector('[data-edge="c→d"]')?.getAttribute("data-live"),
    ).toBeNull();
  });
});
