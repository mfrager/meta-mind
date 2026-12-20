import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { TranscriptView } from "@/components/chat/transcript-view.tsx";
import { MISSING_BINDINGS_NOTE } from "@/lib/bindings/note.ts";
import type { TranscriptItem } from "@/lib/transcript/reducer.ts";

const card: TranscriptItem = { kind: "primitive-process", id: "t1", graphId: "g1" };

describe("saved views with missing data", () => {
  it("shows a plain note when the heelo bindings are gone", () => {
    render(<TranscriptView items={[card]} heeloLive={false} />);
    expect(screen.getByText(MISSING_BINDINGS_NOTE)).toBeTruthy();
  });

  it("mounts the visualizer while heelo bindings are live", () => {
    const { container } = render(<TranscriptView items={[card]} heeloLive={true} />);
    expect(container.querySelector('[data-item="primitive-process"]')).toBeTruthy();
    expect(container.querySelector("[data-missing-bindings]")).toBeNull();
  });
});
