import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { PLACEHOLDER_BEING_STATUS, type BeingStatus } from "@/components/being/being-status.ts";
import { BeingStatusTable } from "@/components/being/being-status-table.tsx";
import { InspectorTop } from "@/components/being/inspector-top.tsx";
import { RdfXmlBox, SAMPLE_RDF_XML } from "@/components/being/rdf-xml-box.tsx";
import { RightInspector } from "@/components/being/right-inspector.tsx";
import { useLayoutStore } from "@/lib/store/layout.ts";
import { XmlTreeView } from "@/components/ui/xml-tree-view/index.ts";

const STATUS: BeingStatus = {
  ...PLACEHOLDER_BEING_STATUS,
  sessionId: "01JC9W4T7Q9K5S2V8M3N6P1R0X",
  revision: 42,
  being: { name: "Metamind" },
  topic: "Being Substrate architecture",
  turn: { state: "idle", turnId: null },
  run: { state: "idle" },
  graph: { seeded: true, quads: 128, perGraph: {} },
  memory: { quads: 12 },
  goals: { quads: 3 },
  plugins: { active: 5, known: 8, abiVersion: 1 },
  lastSeq: 137,
  graphRev: 7,
};

describe("BeingStatusTable", () => {
  it("shows the empty state without a session", () => {
    render(<BeingStatusTable status={null} sessionId={null} />);
    expect(screen.getByText(/No session/)).toBeTruthy();
  });

  it("renders eight pairs across four two-column rows", () => {
    const { container } = render(<BeingStatusTable status={STATUS} sessionId={STATUS.sessionId} />);
    const rows = container.querySelectorAll("[data-being-status-table] tbody tr");
    expect(rows.length).toBe(4);
    const headers = container.querySelectorAll("[data-being-status-table] tbody th");
    expect(headers.length).toBe(8);
    expect(screen.getByText("Metamind")).toBeTruthy();
    expect(screen.getByText("Being Substrate architecture")).toBeTruthy();
    expect(screen.getByText(/rev 42/)).toBeTruthy();
  });
});

describe("XmlTreeView", () => {
  it("renders the RDF tree and toggles a node", () => {
    render(<XmlTreeView data={SAMPLE_RDF_XML} />);
    expect(screen.getByRole("tree")).toBeTruthy();
    // Root element renders with its tag name.
    expect(screen.getAllByText("rdf:RDF").length).toBeGreaterThan(0);

    const toggle = screen.getByLabelText("rdf:Description");
    const before = toggle.getAttribute("aria-expanded");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).not.toBe(before);
  });

  it("expands and collapses everything from the toolbar", () => {
    render(<XmlTreeView data={SAMPLE_RDF_XML} />);
    fireEvent.click(screen.getByRole("button", { name: "Expand all" }));
    fireEvent.click(screen.getByRole("button", { name: "Collapse all" }));
    expect(screen.getByRole("tree")).toBeTruthy();
  });
});

describe("RdfXmlBox", () => {
  it("renders the header rev and toggles the raw view switch", () => {
    render(
      <RdfXmlBox
        xml={SAMPLE_RDF_XML}
        rev={7}
        selectedGraph="urn:mm:graph:identity"
        graphs={[{ graph: "urn:mm:graph:identity", quads: 2 }]}
      />,
    );
    expect(screen.getByText("2 Triples")).toBeTruthy();
    const viewSwitch = screen.getByRole("switch", { name: "Raw XML view" });
    expect(viewSwitch.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(viewSwitch);
    expect(viewSwitch.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(/rdf:Description/, { selector: "pre" })).toBeTruthy();
    fireEvent.click(viewSwitch);
    expect(screen.getByRole("tree")).toBeTruthy();
  });
});

describe("RdfXmlBox", () => {
  it("offers a graph popup in the top row next to the Filter input", () => {
    const onSelect = vi.fn();
    render(
      <RdfXmlBox
        xml={SAMPLE_RDF_XML}
        rev={7}
        selectedGraph="urn:mm:graph:identity"
        graphs={[
          { graph: "urn:mm:graph:identity", quads: 2 },
          { graph: "urn:mm:graph:user", quads: 2 },
        ]}
        onSelectGraph={onSelect}
      />,
    );
    const picker = screen.getByLabelText("Graph");
    expect(picker).toBeTruthy();
    // Short names only, no counts or full IRIs in the visible labels.
    expect(screen.getByRole("option", { name: "identity" })).toBeTruthy();
    expect(screen.queryByText("identity · 2")).toBeNull();
    // Filter input lives in the same box (XmlTreeView toolbar).
    expect(screen.getByPlaceholderText("Filter")).toBeTruthy();
    // Triple view: no reified Statement wrappers.
    expect(screen.queryByText("mm:Statement")).toBeNull();
    fireEvent.change(picker, { target: { value: "urn:mm:graph:user" } });
    expect(onSelect).toHaveBeenCalledWith("urn:mm:graph:user");
  });
});

describe("InspectorTop", () => {
  it("stacks status over the RDF/XML box", () => {
    render(<InspectorTop sessionId={STATUS.sessionId} status={STATUS} xml={SAMPLE_RDF_XML} />);
    expect(screen.getByText("Being Status")).toBeTruthy();
    expect(screen.getByLabelText("RDF/XML inspector")).toBeTruthy();
  });
});

describe("RightInspector", () => {
  it("splits status over RDF/XML over logs with a single divider between", () => {
    const { container } = render(<RightInspector sessionId={STATUS.sessionId} />);
    expect(screen.getByText("Being Status")).toBeTruthy();
    expect(screen.getByLabelText("RDF/XML inspector")).toBeTruthy();
    expect(screen.getByText("Agentstream")).toBeTruthy();
    expect(container.querySelector('[data-inspector-pane="status"]')).toBeTruthy();
    const rdf = container.querySelector('[data-inspector-pane="rdf-xml"]');
    const logs = container.querySelector('[data-inspector-pane="logs"]');
    // Single-divider contract: panes carry no top border of their own;
    // the only dividers are the 1px separators between panels.
    expect(rdf?.className).not.toMatch(/border-t/);
    expect(logs?.className).not.toMatch(/border-t/);
    const separators = container.querySelectorAll('[role="separator"]');
    expect(separators.length).toBe(2);
    for (const separator of separators) {
      expect((separator as HTMLElement).className).toMatch(/h-px/);
      expect((separator as HTMLElement).className).not.toMatch(/h-2/);
    }
  });

  it("gives every section a darker header bar", () => {
    const { container } = render(<RightInspector sessionId={STATUS.sessionId} />);
    const darkHeaders = [...container.querySelectorAll("header")].filter((h) =>
      h.classList.contains("bg-muted"),
    );
    expect(darkHeaders.length).toBe(3);
  });

  it("defaults to 25 / 25 / 50", () => {
    render(<RightInspector sessionId={STATUS.sessionId} />);
    expect(useLayoutStore.getState().inspectorStatusSplit).toBe(25);
    expect(useLayoutStore.getState().inspectorLogsSplit).toBe(50);
  });
});
