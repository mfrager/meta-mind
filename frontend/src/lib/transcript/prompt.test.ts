import { describe, expect, it } from "vitest";

import { promptView } from "@/lib/transcript/prompt.ts";
import type { Event } from "@/lib/wire/agentstream.ts";

function record(seq: number, type: string, data: Record<string, unknown>): Event {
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
  } as unknown as Event;
}

const REQUEST = record(20, "llm.request", {
  callId: "c1",
  pass: "interpret",
  promptInstanceId: "cm.interpret.v1@abc",
  promptHash: "abc123hash",
  messages: [
    { role: "system", content: "You are Metamind. FULL SYSTEM PROMPT." },
    { role: "user", content: "Please set the topic to incident" },
  ],
});

describe("promptView", () => {
  it("shows the full inline prompt text without truncation", () => {
    const prompt = record(1, "llm.prompt", {
      pass: "interpret",
      text: "line one\nline two\nline three",
    });

    const view = promptView(prompt, [prompt, REQUEST]);
    expect(view.byReference).toBe(false);
    expect(view.text).toBe("line one\nline two\nline three");
  });

  it("resolves a reference-loaded prompt from the matching request and says so", () => {
    const prompt = record(10, "prompt.rendered", {
      pass: "interpret",
      strategy: "cm.interpret.v1",
      instanceId: "cm.interpret.v1@abc",
      hash: "abc123hash",
      messageCount: 2,
    });

    const view = promptView(prompt, [prompt, REQUEST]);
    expect(view.byReference).toBe(true);
    expect(view.reference).toBe("cm.interpret.v1@abc · abc123hash");
    expect(view.text).toContain("You are Metamind. FULL SYSTEM PROMPT.");
    expect(view.text).toContain("Please set the topic to incident");
    expect(view.messageCount).toBe(2);
  });

  it("recognises an llm.prompt row that logs only a reference", () => {
    const prompt = record(10, "llm.prompt", { pass: "interpret", promptRef: "cm.interpret.v1@abc" });

    const view = promptView(prompt, [prompt, REQUEST]);
    expect(view.byReference).toBe(true);
    expect(view.text).toContain("You are Metamind. FULL SYSTEM PROMPT.");
  });
});
