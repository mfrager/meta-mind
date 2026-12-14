import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { ProcessVisualizer } from "@/components/primitive/process-visualizer.tsx";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

let seq = 3000;
function record(type: EventType, data: Record<string, unknown>): Event {
  seq += 1;
  return {
    v: 2,
    seq,
    id: `e${seq}`,
    sessionId: "s1",
    turnId: "t7",
    at: 1_700_000_000_000 + seq,
    type,
    source: "primitive.runtime",
    data,
  };
}

function seedDiamond() {
  useAgentstreamStore.setState({
    sessionId: "s1",
    records: [
      record("primitive.graph_snapshot", {
        graph: "g7",
        task: "task-7",
        revisionRound: 0,
        nodes: [
          {
            node: "a",
            primitive: "prim-plan",
            request: "plan it",
            state: "done",
          },
          {
            node: "b",
            primitive: "prim-exec",
            request: "build it",
            state: "running",
          },
        ],
        edges: [{ from: "a", to: "b", channels: { result: true } }],
      }),
    ],
  });
}

function card() {
  const { container } = render(<ProcessVisualizer turnId="t7" graphId="g7" />);
  const article = container.querySelector('[data-item="primitive-process"]');
  if (!(article instanceof HTMLElement)) throw new Error("expected a card");
  return { container, article };
}

function clickEdge(container: ParentNode) {
  const edge = container.querySelector('[data-edge="a→b"]');
  if (!(edge instanceof HTMLElement)) throw new Error("expected an edge");
  fireEvent.click(edge);
}

afterEach(() => {
  seq = 3000;
  useAgentstreamStore.getState().begin(null);
});

describe("Phase 7 selection sync", () => {
  it("edge selection highlights the edge plus both endpoint nodes", () => {
    seedDiamond();
    const { container } = card();
    clickEdge(container);

    // Edge chip is pressed and edge detail shows channels.
    expect(
      container
        .querySelector('[data-edge="a→b"]')
        ?.getAttribute("aria-pressed"),
    ).toBe("true");
    expect(
      container.querySelector("[data-edge-detail]")?.textContent,
    ).toContain("result");

    // Both endpoints are marked; the truly selected node semantics
    // (aria-pressed) stay reserved for node selection.
    expect(
      container.querySelector('[data-node="a"]')?.getAttribute("data-endpoint"),
    ).toBe("true");
    expect(
      container.querySelector('[data-node="b"]')?.getAttribute("data-endpoint"),
    ).toBe("true");
    expect(
      container.querySelector('[data-node="a"]')?.getAttribute("aria-pressed"),
    ).toBe("false");
  });

  it("edge selection shows a clearable filter chip and no row highlight", () => {
    seedDiamond();
    const { container } = card();
    clickEdge(container);

    const chip = container.querySelector("[data-edge-filter]");
    expect(chip?.textContent).toContain("a");
    expect(chip?.textContent).toContain("b");
    expect(chip?.textContent).toContain("result");
    expect(
      container.querySelector('[data-row="a"]')?.getAttribute("aria-selected"),
    ).toBe("false");
    expect(
      container.querySelector('[data-row="b"]')?.getAttribute("aria-selected"),
    ).toBe("false");

    // Clearing the chip drops back to the hint.
    const clear = [...container.querySelectorAll("button")].find(
      (button) =>
        button.textContent === "Clear" &&
        button.closest("[data-edge-filter]") === null &&
        chip?.parentElement?.contains(button),
    );
    if (!(clear instanceof HTMLElement)) throw new Error("expected clear");
    fireEvent.click(clear);
    expect(
      screen.getByText("Select a node or edge for execution detail."),
    ).toBeTruthy();
  });

  it("clicking an endpoint row switches to node selection", () => {
    seedDiamond();
    const { container } = card();
    clickEdge(container);

    const rowButton = container.querySelector('[data-row="b"] button');
    if (!(rowButton instanceof HTMLElement))
      throw new Error("expected a row button");
    fireEvent.click(rowButton);

    // Node selection: graph node pressed, table row highlighted,
    // edge filter chip gone, node detail visible.
    expect(
      container.querySelector('[data-node="b"]')?.getAttribute("aria-pressed"),
    ).toBe("true");
    expect(
      container.querySelector('[data-row="b"]')?.getAttribute("aria-selected"),
    ).toBe("true");
    expect(container.querySelector("[data-edge-filter]")).toBeNull();
    expect(container.querySelector("[data-request-text]")?.textContent).toBe(
      "build it",
    );
  });

  it("encodes the selection on the card and clears it with Esc", () => {
    seedDiamond();
    const { container, article } = card();
    expect(article.getAttribute("data-selection")).toBeNull();

    // Node selection deep-link.
    const node = container.querySelector('[data-node="a"]');
    if (!(node instanceof HTMLElement)) throw new Error("expected a node");
    fireEvent.click(node);
    expect(article.getAttribute("data-selection")).toBe("node:a");

    // Edge selection deep-link.
    const edge = container.querySelector('[data-edge="a→b"]');
    if (!(edge instanceof HTMLElement)) throw new Error("expected an edge");
    fireEvent.click(edge);
    expect(article.getAttribute("data-selection")).toBe("edge:a→b");

    fireEvent.keyDown(document.body, { key: "Escape", bubbles: true });
    expect(article.getAttribute("data-selection")).toBeNull();
  });
});
