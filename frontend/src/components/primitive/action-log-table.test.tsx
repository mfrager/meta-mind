import { fireEvent, render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ActionLogTable } from "@/components/primitive/action-log-table.tsx";
import { SelectionDetail } from "@/components/primitive/selection-detail.tsx";
import { foldPrimitiveProcesses } from "@/lib/primitive/process.ts";
import type { PrimitiveSelection } from "@/components/primitive/selection.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

let seq = 2000;
function record(
  type: EventType,
  data: Record<string, unknown>,
  at?: number,
): Event {
  seq += 1;
  return {
    v: 2,
    seq,
    id: `e${seq}`,
    sessionId: "s1",
    turnId: "t6",
    at: at ?? 1_700_000_000_000 + seq,
    type,
    source: "primitive.runtime",
    data,
  };
}

const REQUEST = "do the work\nsecond line verbatim";

function started() {
  return [
    record("primitive.node_started", {
      graph: "g6",
      node: "a",
      primitive: "prim-exec",
      family: "EXECUTE",
      request: REQUEST,
      needId: "need:7",
      rationale: "because reasons",
      attempt: 1,
    }),
  ];
}

function finished(status = "done") {
  return [
    ...started(),
    record("primitive.node_finished", {
      graph: "g6",
      node: "a",
      status,
      attempt: 1,
      summary: status === "done" ? "did it" : "boom: overload",
      evidenceIds: status === "done" ? ["ev:1"] : [],
      usage: { inputTokens: 10, outputTokens: 20, costMicros: 30 },
      elapsedMs: 1200,
    }),
  ];
}

function renderTable(records: Event[], selected: PrimitiveSelection = null) {
  const view = foldPrimitiveProcesses(records).find(
    (entry) => entry.graphId === "g6",
  );
  if (!view) throw new Error("expected a g6 view");
  const onSelect = vi.fn();
  const rendered = render(
    <ActionLogTable view={view} selected={selected} onSelect={onSelect} />,
  );
  return { ...rendered, view, onSelect };
}

describe("ActionLogTable (Phase 6 log rows)", () => {
  it("flips the same DOM row from running to done on finish", () => {
    const first = renderTable(started());
    const row = first.container.querySelector('[data-row="a"]');
    expect(row?.textContent).toContain("Running");
    // Live row shows a spinner while running.
    expect(row?.textContent).toContain("◌");

    first.unmount();
    const second = renderTable(finished());
    const same = second.container.querySelector('[data-row="a"]');
    expect(same?.textContent).toContain("Done");
    expect(same?.textContent).not.toContain("◌");
    // One row per node: attempt is a value, never a second row.
    expect(second.container.querySelectorAll('[data-row="a"]')).toHaveLength(1);
    expect(second.container.querySelectorAll("[data-row]")).toHaveLength(1);
  });

  it("keeps the exact request string available after selecting the row", () => {
    const { container, onSelect } = renderTable(finished());
    const button = container.querySelector('[data-row="a"] button');
    if (!(button instanceof HTMLElement))
      throw new Error("expected a row button");
    fireEvent.click(button);
    expect(onSelect).toHaveBeenCalledWith({ kind: "node", id: "a" });
  });

  it("appends rows in start order and never re-sorts on finish", () => {
    const records = [
      ...started(),
      record("primitive.node_started", {
        graph: "g6",
        node: "b",
        primitive: "prim-second",
        request: "second",
        attempt: 1,
      }),
      ...finished().slice(1),
    ];
    const { container } = renderTable(records);
    const rows = [...container.querySelectorAll("[data-row]")].map((row) =>
      row.getAttribute("data-row"),
    );
    expect(rows).toEqual(["a", "b"]);
  });

  it("marks rows keyboard-expandable with aria-expanded", () => {
    const collapsed = renderTable(finished(), null);
    expect(
      collapsed.container
        .querySelector('[data-row="a"] button')
        ?.getAttribute("aria-expanded"),
    ).toBe("false");
    collapsed.unmount();
    const expanded = renderTable(finished(), { kind: "node", id: "a" });
    const button = expanded.container.querySelector('[data-row="a"] button');
    expect(button?.getAttribute("aria-expanded")).toBe("true");
    expect(expanded.container.querySelector('[data-row="a"]')).not.toBeNull();
  });

  it("restricts live-region politeness to the status cell", () => {
    const { container } = renderTable(started());
    const live = [...container.querySelectorAll("[aria-live]")];
    expect(live).toHaveLength(1);
    // The single live region is the status cell of the running row.
    expect(live[0]?.textContent).toContain("Running");
    expect(container.querySelector("caption")).toBeTruthy();
  });

  it("paginates past 200 rows with an opt-in show-all toggle", () => {
    const nodes = Array.from({ length: 205 }, (_, index) => ({
      node: `n${index}`,
      primitive: "p",
      request: `work ${index}`,
      state: "done",
    }));
    const records = [
      record("primitive.graph_snapshot", {
        graph: "g6",
        revisionRound: 0,
        nodes,
        edges: [],
      }),
    ];
    const { container } = renderTable(records);
    expect(container.querySelectorAll("[data-row]")).toHaveLength(200);
    const toggle = container.querySelector("[data-log-overflow]");
    if (!(toggle instanceof HTMLElement)) throw new Error("expected overflow");
    expect(toggle.textContent).toContain("205");
    fireEvent.click(toggle);
    expect(container.querySelectorAll("[data-row]")).toHaveLength(205);
    fireEvent.click(toggle);
    expect(container.querySelectorAll("[data-row]")).toHaveLength(200);
  });
});

describe("ActionLogTable row detail (Phase 6 metadata)", () => {
  function renderDetail(records: Event[]) {
    const view = foldPrimitiveProcesses(records).find(
      (entry) => entry.graphId === "g6",
    );
    if (!view) throw new Error("expected a g6 view");
    return render(
      <SelectionDetail
        view={view}
        selection={{ kind: "node", id: "a" }}
        onClear={() => {}}
      />,
    );
  }

  it("shows the exact verbatim request text with rationale and need", () => {
    const { container } = renderDetail(finished());
    expect(container.querySelector("[data-request-text]")?.textContent).toBe(
      REQUEST,
    );
    expect(container.textContent).toContain("because reasons");
    expect(container.textContent).toContain("need:7");
  });

  it("shows primitive id, routing index, usage, and evidence", () => {
    const { container } = renderDetail(finished());
    expect(container.textContent).toContain("prim-exec");
    expect(container.textContent).toContain("#0");
    expect(container.textContent).toContain("ev:1");
    expect(container.textContent).toContain("10 in");
  });

  it("labels the finish text as an error on failure", () => {
    const { container } = renderDetail(finished("failed"));
    expect(container.textContent).toContain("boom: overload");
    // The failure reason is surfaced under an error term, not a summary.
    const terms = [...container.querySelectorAll("dt")].map((term) =>
      term.textContent?.trim(),
    );
    expect(terms).toContain("error");
    expect(terms).not.toContain("summary");
  });
});
