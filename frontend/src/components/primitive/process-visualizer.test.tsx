import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { ProcessVisualizer } from "@/components/primitive/process-visualizer.tsx";
import { TranscriptView } from "@/components/chat/transcript-view.tsx";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";
import { deriveTranscript } from "@/lib/transcript/reducer.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

let seq = 0;
function record(
  type: EventType,
  data: Record<string, unknown>,
  turnId: string | null = "t1",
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

const snapshot = () =>
  record("primitive.graph_snapshot", {
    graph: "g1",
    task: "task-1",
    revisionRound: 0,
    nodes: [
      {
        node: "a",
        primitive: "prim-plan",
        request: "plan the work",
        state: "scheduled",
        needId: "need:1",
        rationale: "first",
      },
      {
        node: "b",
        primitive: "prim-exec",
        request: "do the work",
        state: "proposed",
        needId: "need:2",
        rationale: "second",
      },
    ],
    edges: [{ from: "a", to: "b", channels: { result: true } }],
  });

const startedB = () =>
  record("primitive.node_started", {
    graph: "g1",
    node: "b",
    primitive: "prim-exec",
    request: "do the work",
    needId: "need:2",
    rationale: "second",
    attempt: 1,
  });

const finishedB = () =>
  record("primitive.node_finished", {
    graph: "g1",
    node: "b",
    status: "done",
    attempt: 1,
    summary: "did it",
    evidenceIds: [],
    elapsedMs: 1200,
  });

afterEach(() => {
  seq = 0;
  useAgentstreamStore.getState().begin(null);
});

function seed(records: Event[]) {
  useAgentstreamStore.setState({ sessionId: "s1", records });
}

describe("ProcessVisualizer placement", () => {
  it("renders exactly one full-width card between the user bubble and the reply", () => {
    const records = [
      record("run.started", { text: "hello" }),
      snapshot(),
      startedB(),
      finishedB(),
      record("llm.request", { pass: "agent-loop", attempt: 1, callId: "c1" }),
      record("run.completed", { termination: "model_stop", reply: "Hi" }),
    ];
    seed(records);
    const { container } = render(
      <TranscriptView items={deriveTranscript(records)} />,
    );

    const cards = container.querySelectorAll('[data-item="primitive-process"]');
    expect(cards).toHaveLength(1);
    const card = cards[0];
    if (!(card instanceof HTMLElement))
      throw new Error("expected a card element");
    // Full chat width: w-full like the assistant item, never the user
    // bubble's max-w-[80%] constraint.
    expect(card.className).toContain("w-full");
    expect(card.className).not.toContain("max-w-[80%]");
    expect(card.getAttribute("data-graph")).toBe("g1");

    // Order in the flow: user, process, passes, assistant.
    const order = [...container.querySelectorAll("[data-item]")].map(
      (element) => element.getAttribute("data-item")?.split(":")[0],
    );
    expect(order).toEqual(["user", "primitive-process", "passes", "assistant"]);

    // Header summarizes the run.
    const counts = container.querySelector("[data-counts]");
    expect(counts?.textContent).toContain("1 done");
    expect(counts?.textContent).toContain("2 steps");
  });

  it("renders nothing without primitive activity", () => {
    const records = [
      record("run.started", { text: "hello" }),
      record("run.completed", { termination: "model_stop", reply: "Hi" }),
    ];
    seed(records);
    const { container } = render(
      <TranscriptView items={deriveTranscript(records)} />,
    );
    expect(
      container.querySelector('[data-item="primitive-process"]'),
    ).toBeNull();
  });
});

describe("ProcessVisualizer states", () => {
  it("shows a skeleton while the graph has no nodes or edges yet", () => {
    seed([
      record("primitive.revision", { graph: "g9", round: 1, implicated: [] }),
    ]);
    render(<ProcessVisualizer turnId="t1" graphId="g9" />);
    expect(screen.getByText("Composing graph…")).toBeTruthy();
  });

  it("preserves rows behind a muted banner when the run is abandoned", () => {
    seed([
      record("primitive.graph_snapshot", {
        graph: "g1",
        revisionRound: 0,
        nodes: [
          { node: "a", primitive: "p", request: "w", state: "abandoned" },
        ],
        edges: [],
      }),
    ]);
    const { container } = render(
      <ProcessVisualizer turnId="t1" graphId="g1" />,
    );
    expect(container.querySelector("[data-abandoned]")).toBeTruthy();
    expect(container.querySelector('[data-row="a"]')).toBeTruthy();
  });

  it("surfaces policy-held steps as a structured note", () => {
    seed([
      record("internal.action", {
        component: "primitive.compose",
        action: "compose",
        ok: true,
        output: {
          routed: [],
          uncovered: [],
          denied: ["publish the page: held for approval"],
          assessmentCost: 0,
        },
      }),
      record("primitive.graph_snapshot", {
        graph: "g1",
        revisionRound: 0,
        nodes: [{ node: "a", primitive: "p", request: "w", state: "scheduled" }],
        edges: [],
      }),
    ]);
    const { container } = render(<ProcessVisualizer turnId="t1" graphId="g1" />);
    const note = container.querySelector("[data-denied]");
    expect(note?.textContent).toContain("1 step held by policy");
    expect(note?.textContent).toContain("held for approval");
  });

  it("flips the same DOM row in place when the finish event lands", () => {
    seed([record("run.started", { text: "hi" }), snapshot(), startedB()]);
    const { container } = render(
      <ProcessVisualizer turnId="t1" graphId="g1" />,
    );
    const row = container.querySelector('[data-row="b"]');
    expect(row?.textContent).toContain("Running");

    act(() => {
      seed([
        record("run.started", { text: "hi" }),
        snapshot(),
        startedB(),
        finishedB(),
      ]);
    });
    const same = container.querySelector('[data-row="b"]');
    expect(same).toBe(row);
    expect(same?.textContent).toContain("Done");
  });
});

describe("ProcessVisualizer selection", () => {
  it("syncs graph, table, and detail, and Esc clears", () => {
    seed([snapshot(), startedB()]);
    const { container } = render(
      <ProcessVisualizer turnId="t1" graphId="g1" />,
    );

    // Click the node in the graph: the table row highlights and the detail
    // shows the full request text.
    const graphNode = container.querySelector('[data-node="b"]');
    if (!(graphNode instanceof HTMLElement))
      throw new Error("expected a graph node");
    fireEvent.click(graphNode);
    expect(
      container.querySelector('[data-row="b"]')?.getAttribute("aria-selected"),
    ).toBe("true");
    expect(container.querySelector("[data-request-text]")?.textContent).toBe(
      "do the work",
    );

    // Click another row: the matching graph node highlights (single selection).
    const rowButtonA = container.querySelector('[data-row="a"] button');
    if (!(rowButtonA instanceof HTMLElement))
      throw new Error("expected a row button");
    fireEvent.click(rowButtonA);
    const graphNodeA = container.querySelector('[data-node="a"]');
    expect(graphNodeA?.getAttribute("aria-pressed")).toBe("true");
    expect(graphNode.getAttribute("aria-pressed")).toBe("false");
    expect(container.querySelector("[data-request-text]")?.textContent).toBe(
      "plan the work",
    );

    // Click the edge: edge detail shows the channels.
    const edge = container.querySelector('[data-edge="a→b"]');
    if (!(edge instanceof HTMLElement)) throw new Error("expected an edge");
    fireEvent.click(edge);
    expect(container.querySelector("[data-edge-detail]")).toBeTruthy();

    // Esc clears back to the hint.
    fireEvent.keyDown(document.body, { key: "Escape", bubbles: true });
    expect(
      screen.getByText("Select a node or edge for execution detail."),
    ).toBeTruthy();
  });

  it("collapses without unmounting the card", () => {
    seed([snapshot(), startedB()]);
    const { container } = render(
      <ProcessVisualizer turnId="t1" graphId="g1" />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: /collapse primitive run/i }),
    );
    expect(container.querySelector("[data-log-table]")).toBeNull();
    expect(
      container.querySelector('[data-item="primitive-process"]'),
    ).toBeTruthy();
    fireEvent.click(
      screen.getByRole("button", { name: /expand primitive run/i }),
    );
    expect(container.querySelector("[data-log-table]")).toBeTruthy();
  });
});
