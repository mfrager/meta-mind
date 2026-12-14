import { describe, expect, it } from "vitest";

import { decodeToolCall, decoderFor, isShellCliCommand } from "@/lib/transcript/tool-decoders.ts";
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

const toolCall = (seq: number, name: string, args: unknown) =>
  record(seq, "run.tool_call", {
    runId: "r1",
    toolCallId: "tc1",
    modelRequestId: "m1",
    detail: { name, args },
  });

const toolResult = (seq: number, tool: string, output: string) =>
  record(seq, "run.tool_result", {
    runId: "r1",
    toolCallId: "tc1",
    modelRequestId: "m1",
    detail: { tool, output, is_error: false },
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

  it("decodes a context call and its RDF/XML result", () => {
    const decoded = decodeToolCall(
      toolCall(2, "context", {
        area: "memory",
        operation: "store",
        input: { purpose: "Store a decision", memory_type: "episodic" },
      }),
      toolResult(4, "context", JSON.stringify({ rdf_xml: "<rdf:RDF><mm:Being></mm:Being></rdf:RDF>" })),
    );
    expect(decoded?.tool).toBe("context");
    expect(decoded?.input.map((section) => section.id)).toEqual(["area", "operation", "purpose", "memory-type"]);
    expect(decoded?.output[0]?.label).toBe("rdf_xml");
    expect(decoded?.output[0]?.text).toContain("elements");
  });

  it("decodes an invoke call and surfaces typed errors", () => {
    const ok = decodeToolCall(
      toolCall(2, "invoke", { capability: "memory.store", input: { text: "hi" } }),
      toolResult(4, "invoke", JSON.stringify({ stored: true })),
    );
    expect(ok?.input[0]).toMatchObject({ id: "capability", text: "memory.store" });
    expect(ok?.output[0]?.label).toBe("result");

    const failed = decodeToolCall(
      toolCall(2, "invoke", { capability: "memory.nope", input: {} }),
      toolResult(4, "invoke", JSON.stringify({ error: "unknown capability `memory.nope`" })),
    );
    expect(failed?.output[0]).toMatchObject({ tone: "error" });
  });

  it("decodes a graph read and caps write triples", () => {
    const read = decodeToolCall(
      toolCall(2, "graph", { operation: "read", graph: "urn:mm:graph:memory" }),
      toolResult(
        4,
        "graph",
        JSON.stringify({ graph: "urn:mm:graph:memory", quads: 2, triples: ["a b c", "d e f"], truncated: false }),
      ),
    );
    expect(read?.input[1]?.text).toContain("urn:mm:graph:memory");
    expect(read?.output.map((section) => section.id)).toEqual(["quads", "triples"]);

    const triples = Array.from({ length: 50 }, (_, index) => ({
      subject: `urn:mm:memory:${index}`,
      predicate: "urn:mm:label",
      object: `memory ${index}`,
    }));
    const write = decodeToolCall(toolCall(2, "graph", { operation: "write", graph: "urn:mm:graph:memory", data: { triples } }));
    expect(write?.input.find((section) => section.id === "triples")?.text).toContain("+40 more");
  });

  it("decodes topic.refresh with an unchanged hint", () => {
    const changed = decodeToolCall(
      toolCall(2, "topic.refresh", {}),
      toolResult(4, "topic.refresh", JSON.stringify({ topic: "B", previous: "A" })),
    );
    expect(changed?.output[0]?.text).toBe("A → B");
    const unchanged = decodeToolCall(
      toolCall(2, "topic.refresh", {}),
      toolResult(4, "topic.refresh", JSON.stringify({ topic: "A", previous: "A" })),
    );
    expect(unchanged?.output[0]?.text).toContain("unchanged");
  });

  it("decodes agent create/inspect and typed refusals", () => {
    const created = decodeToolCall(
      toolCall(2, "agent", { operation: "create", purpose: "Analyze", engine: "bashkit" }),
      toolResult(
        4,
        "agent",
        JSON.stringify({ session: "session-1", purpose: "Analyze", engine: "bashkit", budget: "default", state: "running", directives: [], submissions: [] }),
      ),
    );
    expect(created?.output[0]).toMatchObject({ id: "state", text: "running" });
    const refused = decodeToolCall(
      toolCall(2, "agent", { operation: "steer", session: "session-1", input: { directive: "left" } }),
      toolResult(4, "agent", JSON.stringify({ error: "cannot steer an interrupted session" })),
    );
    expect(refused?.output[0]).toMatchObject({ tone: "error" });
  });

  it("decodes system capabilities and module-status", () => {
    const capabilities = decodeToolCall(
      toolCall(2, "system", { operation: "capabilities" }),
      toolResult(
        4,
        "system",
        JSON.stringify({ capabilities: [{ capability: "memory.store", owner: "memory" }] }),
      ),
    );
    expect(capabilities?.output[0]?.text).toContain("1 capabilities");
    const denied = decodeToolCall(
      toolCall(2, "system", { operation: "lifecycle" }),
      toolResult(4, "system", JSON.stringify({ error: "system lifecycle denied for the llm role" })),
    );
    expect(denied?.output[0]).toMatchObject({ tone: "error" });
  });

  it("still decodes substrate input when the call is denied", () => {
    const decoded = decodeToolCall(
      toolCall(2, "context", { area: "memory", operation: "store", input: { purpose: "hi" } }),
      toolResult(4, "context", "Tool call denied: policy"),
    );
    expect(decoded?.input[0]).toMatchObject({ id: "area" });
    expect(decoded?.output).toEqual([]);
  });

  it("returns undefined for malformed substrate output", () => {
    const decoded = decodeToolCall(
      toolCall(2, "topic.refresh", {}),
      toolResult(4, "topic.refresh", "not-json{"),
    );
    expect(decoded).toBeUndefined();
  });

  it("truncates oversized context RDF/XML with a kept/total hint", () => {
    const big = `<rdf:RDF>${"<mm:Statement>data</mm:Statement>".repeat(400)}</rdf:RDF>`;
    const decoded = decodeToolCall(
      toolCall(2, "context", { area: "memory", operation: "recall", input: { query: "hi" } }),
      toolResult(4, "context", JSON.stringify({ rdf_xml: big })),
    );
    expect(decoded?.output[0]?.text).toContain("+");
    expect(decoded?.output[0]?.text).toContain("chars");
  });

  it("caps graph read triples at twenty lines", () => {
    const triples = Array.from({ length: 50 }, (_, index) => `s${index} p${index} o${index}`);
    const decoded = decodeToolCall(
      toolCall(2, "graph", { operation: "read", graph: "urn:mm:graph:memory" }),
      toolResult(4, "graph", JSON.stringify({ graph: "urn:mm:graph:memory", quads: 50, triples })),
    );
    expect(decoded?.output.find((section) => section.id === "triples")?.text).toContain("+30 more");
  });

  it("caps system capabilities at twenty lines", () => {
    const capabilities = Array.from({ length: 25 }, (_, index) => ({
      capability: `cap.${index}`,
      owner: "memory",
    }));
    const decoded = decodeToolCall(
      toolCall(2, "system", { operation: "capabilities" }),
      toolResult(4, "system", JSON.stringify({ capabilities })),
    );
    expect(decoded?.output[0]?.text).toContain("25 capabilities");
    expect(decoded?.output[0]?.text).toContain("+5 more");
  });

  it("surfaces invoke timeouts as error sections", () => {
    const decoded = decodeToolCall(
      toolCall(2, "invoke", { capability: "memory.store", input: {} }),
      toolResult(4, "invoke", "timed out after 5000ms"),
    );
    expect(decoded?.output[0]).toMatchObject({ tone: "error" });
  });

  it("falls back to input sections for malformed graph output", () => {
    const decoded = decodeToolCall(
      toolCall(2, "graph", { operation: "read", graph: "urn:mm:graph:memory" }),
      toolResult(4, "graph", "[[broken"),
    );
    expect(decoded?.input.map((section) => section.id)).toEqual(["operation", "graph"]);
    expect(decoded?.output).toEqual([]);
  });

  it("detects the shell CLI spellings", () => {
    expect(isShellCliCommand("being invoke '{}'")).toBe(true);
    expect(isShellCliCommand("playbook consult 'hi'")).toBe(true);
    expect(isShellCliCommand("harness status")).toBe(true);
    expect(isShellCliCommand("ls -la")).toBe(false);
    expect(isShellCliCommand("echo hi")).toBe(false);
  });

  it("decodes playbook consult output through bash", () => {
    const decoded = decodeToolCall(
      bashCall(2, { command: "playbook consult 'summarize the timeline'" }),
      bashResult(
        4,
        JSON.stringify({ request: "summarize", count: 2, entries: [{ name: "plan" }, { name: "summarize" }] }),
      ),
    );
    expect(decoded?.tool).toBe("bash");
    expect(decoded?.input.map((section) => section.id)).toEqual(["command", "shell-cli"]);
    expect(decoded?.output[0]?.id).toBe("entries");
    expect(decoded?.output[0]?.text).toContain("summarize");
  });

  it("decodes harness status output through bash", () => {
    const decoded = decodeToolCall(
      bashCall(2, { command: "harness status" }),
      bashResult(4, JSON.stringify({ surface: "bash", clis: ["being", "playbook", "harness"] })),
    );
    expect(decoded?.output[0]?.id).toBe("harness");
    expect(decoded?.output[0]?.text).toContain("bash");
  });

  it("decodes being output and propose verdicts through bash", () => {
    const being = decodeToolCall(
      bashCall(2, { command: "being invoke '{\"capability\": \"memory.store\"}'" }),
      bashResult(4, JSON.stringify({ stored: true })),
    );
    expect(being?.output[0]?.label).toBe("being invoke");
    const propose = decodeToolCall(
      bashCall(2, { command: "playbook propose 'did work' --confirm" }),
      bashResult(4, JSON.stringify({ verdict: "pass", published: true })),
    );
    expect(propose?.output[0]?.text).toContain("pass");
  });

  it("surfaces CLI refusals as error sections", () => {
    const decoded = decodeToolCall(
      bashCall(2, { command: "playbook propose 'did work'" }),
      bashResult(4, "playbook propose publishes to the shared library and requires --confirm"),
    );
    expect(decoded?.output[0]).toMatchObject({ tone: "error" });
  });
});
