import { Group, Panel, Separator } from "react-resizable-panels";

import { useLayoutStore } from "@/lib/store/layout.ts";
import { PLACEHOLDER_BEING_STATUS, type BeingStatus } from "./being-status.ts";
import { BeingStatusTable } from "./being-status-table.tsx";
import { RdfXmlBox, SAMPLE_RDF_XML } from "./rdf-xml-box.tsx";

/**
 * Top half of the right inspector: (1) Being status table over
 * (2) RDF/XML box. Phase 3 passes the live `truncated` flag and a retry
 * callback for malformed snapshots through to the box.
 */
export function InspectorTop({
  sessionId,
  status,
  xml,
  graphRev,
  truncated,
  onRetryGraph,
  selectedGraph = null,
  graphs = [],
  onSelectGraph,
}: {
  sessionId: string | null;
  status?: BeingStatus | null;
  xml?: string;
  graphRev?: number;
  truncated?: boolean;
  onRetryGraph?: () => void;
  selectedGraph?: string | null;
  graphs?: Array<{ graph: string; quads: number }>;
  onSelectGraph?: (graph: string) => void;
}) {
  const topSplit = useLayoutStore((s) => s.inspectorTopSplit);
  const setTopSplit = useLayoutStore((s) => s.setInspectorTopSplit);

  const resolvedStatus = status ?? (sessionId ? { ...PLACEHOLDER_BEING_STATUS, sessionId } : null);
  const resolvedXml = xml ?? SAMPLE_RDF_XML;
  const resolvedRev = graphRev ?? 0;

  return (
    <div data-inspector-top className="flex h-full min-h-0 flex-col">
      <Group
        orientation="vertical"
        id="inspector-top"
        className="h-full min-h-0"
        onLayoutChanged={(layout) => {
          const next = layout["being-status"];
          if (typeof next === "number") setTopSplit(next);
        }}
      >
        <Panel id="being-status" defaultSize={`${topSplit}%`} minSize="22%">
          <div data-inspector-section="status" className="h-full min-h-0 overflow-auto">
            <h2 className="text-muted-foreground px-2 pt-1 font-mono text-xs">Being status</h2>
            <BeingStatusTable status={resolvedStatus} sessionId={sessionId} />
          </div>
        </Panel>
        <Separator
          className="pane-separator h-2 shrink-0 cursor-row-resize"
          aria-label="Resize status and RDF/XML"
        />
        <Panel id="rdf-xml" defaultSize={`${100 - topSplit}%`} minSize="30%">
          <div data-inspector-section="rdf-xml" className="h-full min-h-0 overflow-hidden">
            <RdfXmlBox
              xml={resolvedXml}
              rev={resolvedRev}
              truncated={truncated}
              onRetry={onRetryGraph}
              selectedGraph={selectedGraph}
              graphs={graphs}
              onSelectGraph={onSelectGraph}
            />
          </div>
        </Panel>
      </Group>
    </div>
  );
}
