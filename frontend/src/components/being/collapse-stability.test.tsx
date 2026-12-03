import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { RdfXmlBox } from "@/components/being/rdf-xml-box.tsx";
import { XmlTreeView } from "@/components/ui/xml-tree-view/index.ts";

const XML_A = `<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:mm="urn:mm:">
  <mm:Being rdf:about="urn:mm:being:self">
    <mm:name>Metamind</mm:name>
  </mm:Being>
  <mm:MemoryContext>
    <mm:purpose>episodic recall</mm:purpose>
    <mm:memoryType>episodic</mm:memoryType>
  </mm:MemoryContext>
</rdf:RDF>`;

// M ⊃ N: same nodes plus one new sibling block.
const XML_B = `<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:mm="urn:mm:">
  <mm:Being rdf:about="urn:mm:being:self">
    <mm:name>Metamind</mm:name>
  </mm:Being>
  <mm:MemoryContext>
    <mm:purpose>episodic recall</mm:purpose>
    <mm:memoryType>episodic</mm:memoryType>
  </mm:MemoryContext>
  <mm:GoalsContext>
    <mm:goal>ship phase 3</mm:goal>
  </mm:GoalsContext>
</rdf:RDF>`;

function deepXml(depth: number): string {
  let open = "";
  let close = "";
  for (let i = 0; i < depth; i++) {
    open += `<mm:L${i}>`;
    close = `</mm:L${i}>${close}`;
  }
  return `<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:mm="urn:mm:">${open}<mm:leaf>x</mm:leaf>${close}</rdf:RDF>`;
}

describe("collapse stability (§4 contract)", () => {
  it("keeps the open node open and the new sibling collapsed on transparent update", () => {
    const { rerender } = render(<RdfXmlBox xml={XML_A} rev={1} />);
    const memoryRow = screen.getByLabelText("mm:MemoryContext");
    expect(memoryRow.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(memoryRow);
    expect(screen.getByLabelText("mm:MemoryContext").getAttribute("aria-expanded")).toBe("true");

    rerender(<RdfXmlBox xml={XML_B} rev={2} />);

    // N still open …
    expect(screen.getByLabelText("mm:MemoryContext").getAttribute("aria-expanded")).toBe("true");
    // … new sibling collapsed by default (no auto-expand).
    expect(screen.getByLabelText("mm:GoalsContext").getAttribute("aria-expanded")).toBe("false");
    // Rev follows the push (tracked on the section, header shows Triples only).
    expect(screen.getByLabelText("RDF/XML inspector").getAttribute("data-rev")).toBe("2");
  });

  it("preserves the contained scroll position across updates", () => {
    const { rerender } = render(<RdfXmlBox xml={XML_A} rev={1} />);
    const tree = screen.getByRole("tree");
    (tree as HTMLElement).scrollTop = 87;
    rerender(<RdfXmlBox xml={XML_B} rev={2} />);
    expect((screen.getByRole("tree") as HTMLElement).scrollTop).toBe(87);
  });

  it("isolates search: filtering never overwrites the wrapper expansion", () => {
    const onExpandedChange = vi.fn();
    // Wrapper owns one open node.
    const expanded = new Set(["rdf:RDF", "rdf:RDF/mm:Being"]);
    render(
      <XmlTreeView
        data={XML_A}
        expanded={expanded}
        onExpandedChange={onExpandedChange}
      />,
    );
    expect(screen.getByLabelText("mm:Being").getAttribute("aria-expanded")).toBe("true");

    const filter = screen.getByLabelText("Filter XML tree");
    fireEvent.change(filter, { target: { value: "MemoryContext" } });
    // Search-driven expand-all is ephemeral: the wrapper set is untouched.
    expect(onExpandedChange).not.toHaveBeenCalled();

    fireEvent.change(filter, { target: { value: "" } });
    // Clearing restores the wrapper's expansion, not defaults.
    expect(screen.getByLabelText("mm:Being").getAttribute("aria-expanded")).toBe("true");
    expect(onExpandedChange).not.toHaveBeenCalled();
  });

  it("shows a malformed-XML error box with rev and Retry", () => {
    const onRetry = vi.fn();
    render(<RdfXmlBox xml="<rdf:RDF><oops>" rev={9} onRetry={onRetry} />);
    expect(screen.getAllByText(/rev 9/).length).toBeGreaterThanOrEqual(1);
    fireEvent.click(screen.getByRole("button", { name: "Retry RDF/XML load" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("notes depth clipping instead of silently dropping levels", () => {
    render(<XmlTreeView data={deepXml(8)} maxDepth={2} showToolbar />);
    expect(screen.getByText(/depth-clipped at 2/)).toBeTruthy();
  });
});
