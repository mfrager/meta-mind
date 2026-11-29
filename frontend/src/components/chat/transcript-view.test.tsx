import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { TranscriptView } from "@/components/chat/transcript-view.tsx";
import type { TranscriptItem } from "@/lib/transcript/reducer.ts";

const reply: TranscriptItem = {
  kind: "assistant",
  id: "t1",
  verified: false,
  text: "# Plan\n\nShip the **bold** thing and `run this`.\n\n- first step\n- second step\n\n<script>alert(1)</script>\n\n<img src=\"x\" onerror=\"alert(1)\">",
};

const thinking: TranscriptItem = {
  kind: "passes",
  id: "t1",
  passes: [
    {
      pass: "process",
      attempt: 1,
      model: null,
      status: "completed",
      text: "",
      streaming: false,
      reasoning: "weigh **options** literally",
      reasoningStreaming: false,
    },
  ],
};

describe("TranscriptView assistant reply", () => {
  it("renders markdown for the main reply only", async () => {
    const { container } = render(<TranscriptView items={[reply]} />);

    // Streamdown parses blocks after mount; wait for the first one.
    await screen.findByRole("heading", { name: "Plan" });
    expect(container.querySelector('[data-streamdown="strong"]')).toBeTruthy();
    expect(container.querySelector("code")).toBeTruthy();
    expect(screen.getByText("first step")).toBeTruthy();
  });

  it("neutralizes embedded raw HTML from model output", async () => {
    const { container } = render(<TranscriptView items={[reply]} />);

    await screen.findByRole("heading", { name: "Plan" });
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
  });

  it("leaves the thinking stream as plain text", () => {
    render(<TranscriptView items={[thinking]} />);

    // The asterisks survive verbatim: reasoning is never markdown-parsed.
    expect(screen.getByText("weigh **options** literally")).toBeTruthy();
  });
});
