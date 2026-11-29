import { describe, expect, it } from "vitest";

import { deriveTranscript } from "@/lib/transcript/reducer.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

function record(seq: number, type: EventType, data: Record<string, unknown>, turnId = "t1"): Event {
  return {
    v: 2,
    seq,
    id: `e${seq}`,
    sessionId: "s1",
    turnId,
    at: 1_700_000_000_000 + seq,
    type,
    source: "test",
    data,
  };
}

describe("deriveTranscript", () => {
  it("derives the user bubble, call progress, and assistant bubble from records", () => {
    const items = deriveTranscript([
      record(1, "run.started", { text: "hello", loop: "yoagent", backend: "bashkit" }),
      record(2, "llm.request", { pass: "agent-loop", attempt: 1, callId: "c1" }),
      record(3, "llm.response", { callId: "c1", text: "fast path", model: "small" }),
      record(4, "run.completed", { termination: "model_stop", reply: "Hi there", durationMs: 12 }),
    ]);

    expect(items[0]).toEqual({ kind: "user", id: "t1", text: "hello" });
    expect(items[1]).toMatchObject({ kind: "passes", id: "t1" });
    if (items[1]?.kind === "passes") {
      expect(items[1].passes[0]).toMatchObject({
        pass: "agent-loop",
        text: "fast path",
        status: "running",
        model: "small",
      });
    }
    expect(items[2]).toEqual({ kind: "assistant", id: "t1", text: "Hi there", verified: false });
  });

  it("ignores a duplicate seq", () => {
    const events = [
      record(1, "run.started", { text: "hello" }),
      record(2, "run.completed", { termination: "model_stop", reply: "Hi" }),
    ];
    const once = deriveTranscript(events);
    const twice = deriveTranscript([...events, ...events]);
    expect(twice).toEqual(once);
  });

  it("shows the live delta text for an open call", () => {
    const items = deriveTranscript(
      [
        record(1, "run.started", { text: "hello" }),
        record(2, "llm.request", { pass: "agent-loop", attempt: 1, callId: "c9" }),
      ],
      { c9: "streaming now" },
    );
    const passes = items.find((item) => item.kind === "passes");
    expect(passes?.kind === "passes" ? passes.passes[0]?.text : undefined).toBe("streaming now");
    expect(passes?.kind === "passes" ? passes.passes[0]?.streaming : undefined).toBe(true);
  });

  it("renders a failed run as an error item instead of a silent success", () => {
    const items = deriveTranscript([
      record(1, "run.started", { text: "do it" }),
      record(2, "run.failed", { error: "budget exhausted", termination: "budget_exhausted" }),
    ]);
    expect(items.at(-1)).toEqual({
      kind: "error",
      id: "t1",
      message: "budget exhausted",
      detail: "budget_exhausted",
    });
  });

  it("renders a cancelled run as an error item", () => {
    const items = deriveTranscript([
      record(1, "run.started", { text: "do it" }),
      record(2, "run.cancelled", { termination: "cancelled" }),
    ]);
    expect(items.at(-1)).toEqual({
      kind: "error",
      id: "t1",
      message: "The run cancelled.",
      detail: "cancelled",
    });
  });
});
