import { fireEvent, render } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";

import { AgentstreamPane } from "./agentstream-pane.tsx";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";
import type { Event } from "@/lib/wire/agentstream.ts";

function makeEvent(seq: number, turnId: string | null): Event {
  return {
    v: 1,
    seq,
    id: `evt-${seq}`,
    sessionId: "sess-1",
    turnId,
    at: 1700000000000 + seq,
    type: "agent.message",
    source: "test",
    data: {},
  };
}

beforeEach(() => {
  useAgentstreamStore.setState({ records: [], deltas: {}, filter: "all", lastSeq: 0 });
});

describe("AgentstreamPane dividers and striping", () => {
  it("lets Session/Turn dividers span the full container width", () => {
    useAgentstreamStore.setState({
      records: [makeEvent(1, null), makeEvent(2, "turn-1"), makeEvent(3, "turn-1")],
    });
    const { container } = render(<AgentstreamPane />);
    const scroller = container.querySelector("[data-dock-rows]");
    expect(scroller).toBeTruthy();
    // No horizontal padding on the scroller: divider borders reach both edges.
    expect(scroller!.classList.contains("px-2")).toBe(false);
    const turns = [...container.querySelectorAll("[data-dock-turn]")];
    expect(turns.length).toBe(2);
    for (const turn of turns) {
      expect(turn.parentElement).toBe(scroller);
    }
  });

  it("stretches rows edge to edge with no trailing gap on the last group", () => {
    useAgentstreamStore.setState({
      records: [makeEvent(1, null), makeEvent(2, "turn-1"), makeEvent(3, "turn-1")],
    });
    const { container } = render(<AgentstreamPane />);
    // Rows are direct children of the turn group: no inset wrapper.
    for (const row of container.querySelectorAll("[data-dock-row]")) {
      expect(row.parentElement?.hasAttribute("data-dock-turn")).toBe(true);
    }
    const turns = [...container.querySelectorAll("[data-dock-turn]")];
    const last = turns[turns.length - 1];
    expect(last.classList.contains("last:mb-0")).toBe(true);
    expect(last.classList.contains("last:pb-0")).toBe(true);
  });

  it("alternates content-row backgrounds", () => {
    useAgentstreamStore.setState({
      records: [makeEvent(1, "turn-1"), makeEvent(2, "turn-1"), makeEvent(3, "turn-1")],
    });
    const { container } = render(<AgentstreamPane />);
    const rows = [...container.querySelectorAll('[data-dock-turn="turn-1"] [data-dock-row]')];
    expect(rows.length).toBe(3);
    expect(rows[0].classList.contains("bg-muted")).toBe(false);
    expect(rows[1].classList.contains("bg-muted")).toBe(true);
    expect(rows[2].classList.contains("bg-muted")).toBe(false);
  });

  it("expands the request viewer flush with the row, without indentation", () => {
    const request: Event = {
      ...makeEvent(1, "turn-1"),
      type: "llm.request",
      data: { callId: "c1", messages: [{ role: "user", content: "hi" }] },
    };
    useAgentstreamStore.setState({ records: [request] });
    const { container } = render(<AgentstreamPane />);
    fireEvent.click(container.querySelector("[data-dock-row] button")!);
    const viewer = container.querySelector("[data-call-viewer]")!;
    expect(viewer.parentElement!.className.includes("ml-8")).toBe(false);
  });
});
