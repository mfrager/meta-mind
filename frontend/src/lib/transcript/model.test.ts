import { describe, expect, it } from "vitest";

import {
  coalesceToolRows,
  toolPairState,
  toolPairSummary,
  toolResultDataWithoutOutput,
  toolResultLogOf,
  toolResultOutputOf,
} from "@/lib/transcript/model.ts";
import type { Event, EventType } from "@/lib/wire/agentstream.ts";

function record(seq: number, type: EventType, data: Record<string, unknown>): Event {
  return {
    v: 2,
    seq,
    id: `e${seq}`,
    sessionId: "s1",
    turnId: "t1",
    at: 1_700_000_000_000 + seq,
    type,
    source: "agent.runtime",
    data,
  };
}

const call = (seq: number, toolCallId: string, name = "bash") =>
  record(seq, "run.tool_call", {
    runId: "r1",
    toolCallId,
    modelRequestId: "m1",
    detail: { name, args: { command: "ls" } },
  });

const result = (seq: number, toolCallId: string, output = '{"stdout":"x"}') =>
  record(seq, "run.tool_result", {
    runId: "r1",
    toolCallId,
    modelRequestId: "m1",
    detail: { tool: "bash", output, is_error: false },
  });

describe("coalesceToolRows", () => {
  it("folds a call and its result into one pair row in order", () => {
    const rows = coalesceToolRows([
      record(1, "run.started", { text: "hi" }),
      call(2, "tc1"),
      record(3, "llm.response", { callId: "c1", text: "working" }),
      result(4, "tc1"),
      record(5, "run.completed", { termination: "model_stop" }),
    ]);

    expect(rows.map((row) => (row.kind === "event" ? row.event.seq : `pair:${row.call.seq}`))).toEqual([
      1,
      "pair:2",
      3,
      5,
    ]);
    const pair = rows[1];
    if (pair?.kind !== "toolPair") throw new Error("expected a tool pair");
    expect(pair.result?.seq).toBe(4);
  });

  it("keeps a call without a result as a pending pair and a lone result as its own row", () => {
    const rows = coalesceToolRows([call(2, "tc1"), result(3, "tc9")]);

    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ kind: "toolPair" });
    if (rows[0]?.kind !== "toolPair") throw new Error("expected a tool pair");
    expect(rows[0].result).toBeUndefined();
    expect(rows[1]).toMatchObject({ kind: "event" });
  });

  it("never merges different call ids", () => {
    const rows = coalesceToolRows([call(2, "tc1"), call(3, "tc2"), result(4, "tc2")]);

    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ kind: "toolPair" });
    const first = rows[0];
    if (first?.kind !== "toolPair") throw new Error("expected a tool pair");
    expect(first.result).toBeUndefined();
    const second = rows[1];
    if (second?.kind !== "toolPair") throw new Error("expected a tool pair");
    expect(second.result?.seq).toBe(4);
  });
});

describe("toolPairSummary", () => {
  it("shows the call name, outcome, and the model-visible output", () => {
    expect(toolPairSummary(call(2, "tc1"), result(4, "tc1", "[tool error] boom"))).toContain("bash");
    expect(toolPairSummary(call(2, "tc1"), result(4, "tc1", "[tool error] boom"))).toContain("boom");
  });

  it("marks a pending call as running", () => {
    expect(toolPairSummary(call(2, "tc1"))).toContain("running");
  });
});

describe("toolPairState", () => {
  it("tracks running, ok, failed, and denied", () => {
    expect(toolPairState(undefined)).toBe("running");
    expect(toolPairState(result(4, "tc1", "done"))).toBe("ok");
    expect(
      toolPairState(
        record(4, "run.tool_result", {
          runId: "r1",
          toolCallId: "tc1",
          detail: { tool: "bash", output: "[tool error] boom", is_error: true },
        }),
      ),
    ).toBe("failed");
    expect(
      toolPairState(
        record(4, "run.tool_result", {
          runId: "r1",
          toolCallId: "tc1",
          detail: { tool: "bash", reason: "policy", output: "denied" },
        }),
      ),
    ).toBe("denied");
  });
});

describe("toolResultDataWithoutOutput", () => {
  it("lifts the output out of the details data without mutating the event", () => {
    const event = result(4, "tc1", "hello output");

    expect(toolResultOutputOf(event)).toBe("hello output");
    const shown = toolResultDataWithoutOutput(event);
    expect(shown).toEqual({
      runId: "r1",
      toolCallId: "tc1",
      modelRequestId: "m1",
      detail: { tool: "bash", is_error: false },
    });
    // The stored backend record is untouched.
    expect((event.data as { detail: { output?: string } }).detail.output).toBe("hello output");
  });

  it("renders no output box when there is no output", () => {
    const event = record(4, "run.tool_result", {
      runId: "r1",
      toolCallId: "tc1",
      detail: { tool: "bash", is_error: false },
    });

    expect(toolResultOutputOf(event)).toBeUndefined();
    expect(toolResultDataWithoutOutput(event)).toEqual(event.data);
  });

  it("lifts the tool log into its own box and out of the details JSON", () => {
    const event = record(4, "run.tool_result", {
      runId: "r1",
      toolCallId: "tc1",
      detail: { tool: "topic.refresh", output: '{}', is_error: false, log: "previous topic: <None>\ntail: 3 messages" },
    });

    expect(toolResultLogOf(event)).toBe("previous topic: <None>\ntail: 3 messages");
    expect(toolResultDataWithoutOutput(event)).toEqual({
      runId: "r1",
      toolCallId: "tc1",
      detail: { tool: "topic.refresh", is_error: false },
    });
  });
});
