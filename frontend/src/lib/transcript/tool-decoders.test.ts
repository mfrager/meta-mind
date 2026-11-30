import { describe, expect, it } from "vitest";

import { decodeToolCall, decoderFor } from "@/lib/transcript/tool-decoders.ts";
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

const bashCall = (seq: number, args: unknown) =>
  record(seq, "run.tool_call", {
    runId: "r1",
    toolCallId: "tc1",
    modelRequestId: "m1",
    detail: { name: "bash", args },
  });

const bashResult = (seq: number, output: string) =>
  record(seq, "run.tool_result", {
    runId: "r1",
    toolCallId: "tc1",
    modelRequestId: "m1",
    detail: { tool: "bash", output, is_error: false },
  });

const payload = {
  stdout: "hello\n",
  stderr: "",
  exit_status: 0,
  truncated: { truncated: false, bytes_kept: 7, bytes_total: 7 },
};

describe("decodeToolCall", () => {
  it("returns undefined for tools without a decoder", () => {
    expect(decoderFor("read")).toBeUndefined();
    const call = record(2, "run.tool_call", {
      detail: { name: "read", args: { path: "/tmp/x" } },
    });
    expect(decodeToolCall(call)).toBeUndefined();
  });

  it("decodes the bash command input and stdout output", () => {
    const decoded = decodeToolCall(
      bashCall(2, { command: "ls -la", cwd: "/tmp" }),
      bashResult(4, JSON.stringify(payload, null, 2)),
    );

    expect(decoded?.tool).toBe("bash");
    expect(decoded?.input).toEqual([
      { id: "command", label: "command", text: "ls -la" },
      { id: "cwd", label: "working directory", text: "/tmp" },
    ]);
    expect(decoded?.output.map((section) => section.label)).toEqual(["stdout", "exit status"]);
    expect(decoded?.output[0]?.text).toBe("hello\n");
  });

  it("shows stderr and the exit status on failure output with an error suffix", () => {
    const output = `${JSON.stringify({ ...payload, stdout: "", stderr: "boom", exit_status: 1 }, null, 2)}\nerror: boom`;
    const decoded = decodeToolCall(bashCall(2, "echo hi"), bashResult(4, output));

    expect(decoded?.output.map((section) => section.label)).toEqual([
      "stdout",
      "stderr",
      "exit status",
    ]);
    expect(decoded?.output[1]).toMatchObject({ text: "boom", tone: "error" });
    expect(decoded?.output[0]?.text).toBe("(no output)");
  });

  it("still decodes input when the output is not structured", () => {
    const decoded = decodeToolCall(
      bashCall(2, { command: "ls" }),
      bashResult(4, "Tool call denied: policy"),
    );

    expect(decoded?.input).toEqual([{ id: "command", label: "command", text: "ls" }]);
    expect(decoded?.output).toEqual([]);
  });

  it("decodes input while the call is still running", () => {
    const decoded = decodeToolCall(bashCall(2, { command: "sleep 5" }));

    expect(decoded?.input).toEqual([{ id: "command", label: "command", text: "sleep 5" }]);
    expect(decoded?.output).toEqual([]);
  });
});
