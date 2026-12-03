import { useCallback, useState } from "react";
import { Group, Panel, Separator } from "react-resizable-panels";

import { AgentstreamPane } from "@/components/agentstream/agentstream-pane.tsx";
import { useBeingStatus } from "@/hooks/use-being-status.ts";
import { useGraphXml } from "@/hooks/use-graph-xml.ts";
import { fetchGraphExport } from "@/lib/api/being.ts";
import { useBeingStore } from "@/lib/store/being.ts";
import { useLayoutStore } from "@/lib/store/layout.ts";
import { PLACEHOLDER_BEING_STATUS } from "./being-status.ts";
import { BeingStatusTable } from "./being-status-table.tsx";
import { RdfXmlBox, SAMPLE_RDF_XML } from "./rdf-xml-box.tsx";

/**
 * Right-pane inspector: three bordered sections — Being status (25%) over
 * RDF/XML (25%) over the unchanged agentstream logs (50%).
 *
 * Live hooks feed status and RDF/XML from the push streams; `PaneLayout`
 * still sees one `logs` node, so the chat/logs split is untouched. On narrow
 * viewports both inspector sections collapse behind a disclosure so the logs
 * stay usable full-width.
 */
export function RightInspector({ sessionId }: { sessionId: string | null }) {
  const statusSplit = useLayoutStore((s) => s.inspectorStatusSplit);
  const logsSplit = useLayoutStore((s) => s.inspectorLogsSplit);
  const setStatusSplit = useLayoutStore((s) => s.setInspectorStatusSplit);
  const setLogsSplit = useLayoutStore((s) => s.setInspectorLogsSplit);
  const [topOpen, setTopOpen] = useState(true);
  useBeingStatus(sessionId);
  useGraphXml();
  const status = useBeingStore((s) => s.status);
  const xml = useBeingStore((s) => s.xml);
  const graphRev = useBeingStore((s) => s.graphRev);
  const truncated = useBeingStore((s) => s.truncated);
  const selectedGraph = useBeingStore((s) => s.selectedGraph);
  const availableGraphs = useBeingStore((s) => s.availableGraphs);

  const selectGraph = useCallback((graph: string) => {
    useBeingStore.getState().setSelectedGraph(graph || null);
  }, []);

  const retryGraph = useCallback(() => {
    void fetchGraphExport(useBeingStore.getState().selectedGraph)
      .then((graph) => useBeingStore.getState().applyGraph(graph))
      .catch((error: unknown) => {
        useBeingStore
          .getState()
          .setConnection("error", error instanceof Error ? error.message : "Graph reload failed.");
      });
  }, []);

  const resolvedStatus = status ?? (sessionId ? { ...PLACEHOLDER_BEING_STATUS, sessionId } : null);
  const resolvedXml = xml ?? SAMPLE_RDF_XML;
  const resolvedRev = graphRev ?? 0;
  const rdfSplit = Math.max(0, 100 - statusSplit - logsSplit);

  return (
    <div data-right-inspector className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center px-2 py-1 md:hidden">
        <button
          type="button"
          aria-expanded={topOpen}
          aria-label={topOpen ? "Collapse inspector sections" : "Expand inspector sections"}
          aria-controls="inspector-status-panel inspector-rdf-panel"
          className="border-input bg-background h-6 rounded-md border px-1.5 font-mono text-xs"
          onClick={() => setTopOpen((v) => !v)}
        >
          {topOpen ? "Hide inspector" : "Show inspector"}
        </button>
      </div>
      {!topOpen ? (
        <div data-inspector-pane="logs" className="h-full min-h-0 flex-1 overflow-hidden md:hidden">
          <AgentstreamPane />
        </div>
      ) : null}
      <div className={`min-h-0 flex-1 ${topOpen ? "" : "hidden md:block"}`}>
        <Group
          orientation="vertical"
          id="right-inspector"
          data-split="vertical"
          className="h-full min-h-0"
          onLayoutChanged={(layout) => {
            const nextStatus = layout["being-status"];
            if (typeof nextStatus === "number") setStatusSplit(nextStatus);
            const nextLogs = layout["inspector-logs"];
            if (typeof nextLogs === "number") setLogsSplit(nextLogs);
          }}
        >
          <Panel id="being-status" defaultSize={`${statusSplit}%`} minSize="15%">
            <div
              id="inspector-status-panel"
              data-inspector-pane="status"
              className="flex h-full min-h-0 flex-col overflow-hidden"
            >
              <header className="border-border bg-muted flex h-10 shrink-0 items-center gap-2 border-b px-3">
                <h2 className="text-sm font-medium">Being status</h2>
              </header>
              <div className="min-h-0 flex-1 overflow-auto">
                <BeingStatusTable status={resolvedStatus} sessionId={sessionId} />
              </div>
            </div>
          </Panel>
          <Separator
            className="pane-separator h-2 shrink-0 cursor-row-resize"
            aria-label="Resize status and RDF/XML"
          />
          <Panel id="rdf-xml" defaultSize={`${rdfSplit}%`} minSize="15%">
            <div
              id="inspector-rdf-panel"
              data-inspector-pane="rdf-xml"
              className="border-border h-full min-h-0 overflow-hidden border-t"
            >
              <RdfXmlBox
                xml={resolvedXml}
                rev={resolvedRev}
                truncated={truncated}
                onRetry={retryGraph}
                selectedGraph={selectedGraph}
                graphs={availableGraphs}
                onSelectGraph={selectGraph}
              />
            </div>
          </Panel>
          <Separator
            className="pane-separator h-2 shrink-0 cursor-row-resize"
            aria-label="Resize RDF/XML and logs"
          />
          <Panel id="inspector-logs" defaultSize={`${logsSplit}%`} minSize="20%">
            <div data-inspector-pane="logs" className="border-border h-full min-h-0 overflow-hidden border-t">
              <AgentstreamPane />
            </div>
          </Panel>
        </Group>
      </div>
    </div>
  );
}
