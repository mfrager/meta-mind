import { renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { useBindings } from "@/hooks/use-bindings.ts";

const LIVE = {
  bindings: ["tools.execute", "graph.query"],
  components: ["components/chat/chat-pane.tsx", "components/primitive/process-visualizer.tsx"],
  events: ["primitive.*"],
  hasPrimitive: true,
  heeloLive: true,
  harnessRev: 7,
  vfsBindings: ["vfs.provider.memory", "vfs.layer.crm"],
};

function mockBindings(payload: unknown) {
  return vi.fn(async () => ({
    ok: true,
    status: 200,
    json: async () => payload,
  }));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("useBindings", () => {
  it("exposes hasPrimitive plus the component list from /api/bindings", async () => {
    const fetch = mockBindings(LIVE);
    vi.stubGlobal("fetch", fetch);
    const { result } = renderHook(() => useBindings());

    await waitFor(() => expect(result.current.loaded).toBe(true));
    expect(fetch).toHaveBeenCalledWith("/api/bindings", expect.anything());
    expect(result.current.hasPrimitive).toBe(true);
    expect(result.current.components).toContain(
      "components/primitive/process-visualizer.tsx",
    );
    expect(result.current.events).toContain("primitive.*");
    expect(result.current.error).toBeNull();
  });

  it("stays false on primitive when core runs alone", async () => {
    vi.stubGlobal(
      "fetch",
      mockBindings({ bindings: [], components: [], events: [], hasPrimitive: false }),
    );
    const { result } = renderHook(() => useBindings());

    await waitFor(() => expect(result.current.loaded).toBe(true));
    expect(result.current.hasPrimitive).toBe(false);
  });
});
