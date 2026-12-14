import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { CallViewer, ResponseViewer } from "@/components/agentstream/CallViewer.tsx";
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
    source: "test",
    data,
  };
}

const request = record(10, "llm.request", {
  callId: "c1",
  pass: "process",
  attempt: 2,
  round: 1,
  provider: "mock",
  purpose: "converse",
  model: "small",
  messageCount: 3,
  toolCount: 2,
  messages: [
    { role: "system", content: "You are Metamind. FULL SYSTEM PROMPT." },
    {
      role: "assistant",
      content: "working",
      tool_calls: [{ id: "tc1", name: "conversation.set_topic", arguments: '{"topic":"incident"}' }],
    },
    { role: "tool", content: "staged", name: "conversation.set_topic", tool_call_id: "tc1" },
  ],
  tools: [
    {
      name: "conversation.set_topic",
      description: "Set the conversation topic.",
      parameters: { type: "object", properties: { topic: { type: "string" } }, required: ["topic"] },
    },
    { name: "conversation.set_depth", description: "Set the depth.", parameters: { type: "object" } },
  ],
});

const records: Event[] = [
  record(9, "prompt.rendered", {
    pass: "process",
    strategy: "cm.process.v1",
    hash: "abc123hash",
    variables: { user_input: "hello" },
    messageCount: 3,
  }),
  request,
  record(11, "llm.response", {
    callId: "c1",
    status: "ok",
    model: "small",
    text: "final pass text",
    reasoningText: "considering the topic",
    toolCalls: [{ id: "tc1", name: "conversation.set_topic", arguments: '{"topic":"incident"}' }],
    usage: { tokensIn: 12, tokensOut: 7 },
    latencyMs: 42,
    finishReason: "stop",
  }),
  record(12, "tool.call", {
    callId: "tc1",
    name: "conversation.set_topic",
    arguments: '{"topic":"incident"}',
    pass: "process",
    attempt: 2,
    round: 1,
  }),
  record(13, "tool.result", {
    callId: "tc1",
    name: "conversation.set_topic",
    ok: true,
    output: "staged",
    pass: "process",
    attempt: 2,
    round: 1,
  }),
  record(14, "state.updated", { revision: 3, before: { topic: null }, after: { topic: "incident" } }),
  record(15, "verification.result", {
    label: "topic",
    backend: "llm_judge",
    pass: true,
    reasoning: "matches the request",
  }),
  record(16, "internal.action", { pass: "process", component: "pipeline", action: "state.stage", ok: true }),
];

describe("CallViewer", () => {
  it("renders every prompt message up front with a basic header and no tabs", () => {
    render(<CallViewer request={request} />);

    expect(screen.getByText("Prompt")).toBeTruthy();
    expect(screen.getByText(/FULL SYSTEM PROMPT/)).toBeTruthy();
    expect(screen.getByText("working")).toBeTruthy();
    expect(screen.getByText("staged")).toBeTruthy();
    expect(screen.getByText(/"topic":"incident"/)).toBeTruthy();
    // The request viewer is prompt-only: no tab chrome and no copy button.
    expect(screen.queryByRole("tab")).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy JSON" })).toBeNull();
  });

  it("gives the top heading a contrasted accent background", () => {
    const { container } = render(<CallViewer request={request} />);
    const heading = container.querySelector("[data-call-viewer] > div")!;
    expect(heading.textContent).toContain("Prompt");
    expect(heading.className.includes("bg-azure-100")).toBe(true);
  });

  it("gives each message a headed box with its number and uppercase role", () => {
    const { container } = render(<CallViewer request={request} />);
    const systemBox = container.querySelector('[data-message-role="system"]')!;
    expect(systemBox.textContent).toContain("1");
    expect(systemBox.textContent).toContain("SYSTEM");
    const heading = systemBox.querySelector("p")!;
    expect(heading.className.includes("bg-accent")).toBe(true);
    expect(heading.className.includes("bg-accent/")).toBe(false);
  });

  it("renders the viewer flush and square with no side borders", () => {
    const { container } = render(<CallViewer request={request} />);
    const viewer = container.querySelector("[data-call-viewer]")!;
    expect(viewer.className.includes("rounded")).toBe(false);
    expect(viewer.className.includes("border-y")).toBe(true);
    const systemBox = container.querySelector('[data-message-role="system"]')!;
    expect(systemBox.className.includes("rounded")).toBe(false);
  });

  it("gives text content boxes a white background", () => {
    const { container } = render(<CallViewer request={request} />);
    const systemBox = container.querySelector('[data-message-role="system"]')!;
    expect(systemBox.className.includes("bg-white")).toBe(true);
  });
});

describe("ResponseViewer", () => {
  it("renders the matching response text, usage, and thinking on white", () => {
    const { container } = render(<ResponseViewer request={request} records={records} />);

    expect(screen.getByText("final pass text")).toBeTruthy();
    expect(screen.getByText(/finish=stop/)).toBeTruthy();
    expect(screen.getByText(/tokens 12\/7/)).toBeTruthy();
    expect(screen.getByText("considering the topic")).toBeTruthy();
    expect(screen.queryByRole("tab")).toBeNull();
    expect(container.querySelector("[data-viewer-content]")!.textContent).toBe("final pass text");
    const contentBox = container.querySelector('[data-response-section="content"]')!;
    expect(contentBox.className.includes("bg-white")).toBe(true);
    const contentHeading = contentBox.querySelector("p")!;
    expect(contentHeading.className.includes("bg-accent")).toBe(true);
    expect(contentHeading.textContent).toContain("1");
    expect(contentHeading.querySelector(".uppercase")!.textContent).toBe("content");
    const thinkingBox = container.querySelector('[data-response-section="thinking"]')!;
    expect(thinkingBox.className.includes("bg-white")).toBe(true);
    expect(thinkingBox.textContent).toContain("considering the topic");
    const thinkingHeading = thinkingBox.querySelector("p")!;
    expect(thinkingHeading.className.includes("bg-accent")).toBe(true);
    expect(thinkingHeading.querySelector(".uppercase")!.textContent).toBe("thinking");
  });
});
