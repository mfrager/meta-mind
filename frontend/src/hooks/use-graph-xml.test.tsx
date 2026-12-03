import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useGraphXml } from "@/hooks/use-graph-xml.ts";
import { useBeingStore } from "@/lib/store/being.ts";

const XML_1 = `<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:mm=\"urn:mm:\"><rdf:Description rdf:about=\"urn:mm:being:self\"><mm:name>A</mm:name></rdf:Description></rdf:RDF>`;
const XML_2 = `<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:mm=\"urn:mm:\"><rdf:Description rdf:about=\"urn:mm:being:self\"><mm:name>B</mm:name></rdf:Description></rdf:RDF>`;
const GRAPH = "urn:mm:graph:identity";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  readonly url: string;
  closed = false;
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  private listeners = new Map<string, Set<(event: MessageEvent) => void>>();

  constructor(url: string | URL) {
    this.url = String(url);
    FakeEventSource.instances.push(this);
  }

  addEventListener(type: string, listener: EventListener) {
    const set = this.listeners.get(type) ?? new Set();
    set.add(listener as (event: MessageEvent) => void);
    this.listeners.set(type, set);
  }

  close() {
    this.closed = true;
  }

  open() {
    this.onopen?.();
  }

  fail() {
    this.onerror?.();
  }

  emit(type: string, payload: unknown) {
    const message = new MessageEvent(type, { data: JSON.stringify(payload) });
    for (const listener of this.listeners.get(type) ?? []) listener(message);
  }
}

function mockFetch(exportImpl: (url: string, calls: number) => unknown) {
  let calls = 0;
  const fn = vi.fn(async (url: string) => {
    if (String(url).includes("/api/graph/list")) {
      return {
        ok: true,
        status: 200,
        json: async () => ({
          rev: 1,
          graphs: [
            { graph: GRAPH, quads: 2 },
            { graph: "urn:mm:graph:user", quads: 2 },
          ],
        }),
      };
    }
    calls += 1;
    return {
      ok: true,
      status: 200,
      json: async () => exportImpl(String(url), calls),
    };
  });
  vi.stubGlobal("fetch", fn);
  return {
    get calls() {
      return calls;
    },
  };
}

beforeEach(() => {
  FakeEventSource.instances = [];
  useBeingStore.setState({
    sessionId: null,
    status: null,
    statusRev: 0,
    xml: null,
    graphRev: 0,
    truncated: false,
    graphBytes: 0,
    selectedGraph: null,
    availableGraphs: [],
    graphIri: null,
    connection: "idle",
    error: null,
  });
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("useGraphXml", () => {
  it("snapshots, applies inline frames, and refetches on notice-only frames", async () => {
    const handle = mockFetch((_url, calls) => {
      // Initial mount may snapshot twice (null -> first graph); keep rev stable.
      const rev = calls <= 2 ? 1 : 3;
      const xml = calls <= 2 ? XML_1 : XML_2;
      return { rev, at: 1, xml, truncated: false, bytes: xml.length, graph: GRAPH };
    });
    const { unmount } = renderHook(() => useGraphXml());

    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    await waitFor(() => expect(useBeingStore.getState().graphRev).toBe(1));
    expect(FakeEventSource.instances[0]?.url).toContain("from=2");
    expect(FakeEventSource.instances[0]?.url).toContain(encodeURIComponent(GRAPH));
    expect(useBeingStore.getState().selectedGraph).toBe(GRAPH);
    const baseline = handle.calls;

    // Inline frame advances without a refetch.
    act(() => {
      FakeEventSource.instances[0]?.emit("graph.updated", {
        rev: 2,
        at: 2,
        xml: XML_2,
        truncated: false,
        bytes: 10,
        graph: GRAPH,
      });
    });
    await waitFor(() => expect(useBeingStore.getState().graphRev).toBe(2));
    expect(handle.calls).toBe(baseline);

    // Notice-only frame (oversized) refetches export when rev advances.
    act(() => {
      FakeEventSource.instances[0]?.emit("graph.updated", { rev: 3, at: 3, truncated: true });
    });
    await waitFor(() => expect(useBeingStore.getState().graphRev).toBe(3));
    expect(handle.calls).toBe(baseline + 1);
    expect(useBeingStore.getState().xml).toBe(XML_2);
    unmount();
  });

  it("reconnects from the last applied rev without refetching the snapshot twice", async () => {
    mockFetch(() => ({ rev: 4, at: 1, xml: XML_1, truncated: false, bytes: XML_1.length, graph: GRAPH }));
    const { unmount } = renderHook(() => useGraphXml());

    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    await waitFor(() => expect(useBeingStore.getState().graphRev).toBe(4));

    act(() => FakeEventSource.instances[0]?.fail());
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(2), { timeout: 3_000 });
    expect(FakeEventSource.instances[1]?.url).toContain("from=5");
    unmount();
  });

  it("switching graphs refetches that graph's triples", async () => {
    mockFetch((url) => {
      const picked = new URL(url, "http://localhost").searchParams.get("graph") ?? GRAPH;
      const xml =
        picked === "urn:mm:graph:user"
          ? XML_2.replace("urn:mm:being:self", "urn:mm:person:user")
          : XML_1;
      return { rev: 1, at: 1, xml, truncated: false, bytes: xml.length, graph: picked };
    });
    const { unmount } = renderHook(() => useGraphXml());
    await waitFor(() => expect(useBeingStore.getState().graphRev).toBe(1));

    act(() => {
      useBeingStore.getState().setSelectedGraph("urn:mm:graph:user");
    });
    await waitFor(() =>
      expect(useBeingStore.getState().xml).toContain("urn:mm:person:user"),
    );
    unmount();
  });
});
