import * as React from "react";

import { ChevronDown, ChevronRight } from "lucide-react";

import { XmlTreeView } from "@/components/ui/xml-tree-view/index.ts";
import { parseXml, pathKey, walkExpandable, type XmlNode } from "@/components/ui/xml-tree-view/types.ts";

/**
 * Container box for the current main-graph RDF/XML (§1.2 of the plan).
 *
 * Phase 3: implements the §4 collapse-stability contract. The wrapper owns
 * `expanded: Set<string>` above `data` — path-keyed, reconciled (not reset)
 * on `xml` change, first-mount-only `expandDepth`, new nodes collapsed by
 * default, search isolated inside the viewer. `rev` equality skips re-parse.
 */

export const SAMPLE_RDF_XML = `<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:mm="urn:mm:">
  <rdf:Description rdf:about="urn:mm:being:self">
    <mm:name>Metamind</mm:name>
    <mm:identityStatus>active</mm:identityStatus>
  </rdf:Description>
</rdf:RDF>`;

const INITIAL_EXPAND_DEPTH = 1;
const TREE_MAX_DEPTH = 100;

function initialExpanded(xml: string): Set<string> {
  const { root } = parseXml(xml);
  const next = new Set<string>();
  if (!root) return next;
  walkExpandable(root, [root.name], 0, TREE_MAX_DEPTH, (path) => {
    if (path.length <= INITIAL_EXPAND_DEPTH) next.add(pathKey(path));
  });
  return next;
}

function shortGraphName(iri: string | null | undefined): string {
  if (!iri) return "graph";
  const prefix = "urn:mm:graph:";
  return iri.startsWith(prefix) ? iri.slice(prefix.length) : iri;
}

export const RdfXmlBox = React.memo(function RdfXmlBox({
  xml,
  rev,
  truncated = false,
  malformedRev,
  onRetry,
  selectedGraph = null,
  graphs = [],
  onSelectGraph,
  collapsed: collapsedProp,
  onToggleCollapsed,
}: {
  xml: string;
  rev: number;
  truncated?: boolean;
  /** Revision to display when the XML failed to parse (error box). */
  malformedRev?: number;
  /** Re-fetch callback for the malformed-XML error box. */
  onRetry?: () => void;
  /** Currently selected graph IRI (per-graph triple view). */
  selectedGraph?: string | null;
  /** Picker entries (`graph` IRI + quad count). */
  graphs?: Array<{ graph: string; quads: number }>;
  /** Called when the operator picks another graph. */
  onSelectGraph?: (graph: string) => void;
  /** Controlled section-collapse (RightInspector). Uncontrolled when omitted. */
  collapsed?: boolean;
  /** Toggle handler for controlled section-collapse. */
  onToggleCollapsed?: () => void;
}) {
  const [showSource, setShowSource] = React.useState(false);
  const [internalCollapsed, setInternalCollapsed] = React.useState(false);
  const collapsed = collapsedProp ?? internalCollapsed;
  const toggleCollapsed = onToggleCollapsed ?? (() => setInternalCollapsed((v) => !v));
  const [expanded, setExpanded] = React.useState<Set<string>>(() => initialExpanded(xml));
  const scrollRef = React.useRef<HTMLDivElement | null>(null);
  const expandedRef = React.useRef(expanded);
  expandedRef.current = expanded;

  // Memoized parse: identical `xml` never re-parses; `rev` equality in the
  // store already skips re-setting `data` (§4.4).
  const parsed = React.useMemo(() => parseXml(xml), [xml]);
  const root = parsed.root;
  const parseError = parsed.error;

  // Reconcile, don't reset, on `xml` change (§4.3): keep open ∩ still-exists.
  // New nodes are absent from `prev` → collapsed by default. No auto-expand.
  const xmlKey = root?.name ?? "";
  const childSignature = React.useMemo(() => {
    if (!root) return "";
    const keys = new Set<string>();
    walkExpandable(root, [root.name], 0, TREE_MAX_DEPTH, (path) => {
      keys.add(pathKey(path));
    });
    return [...keys].sort().join("|");
  }, [root]);
  const reconcileKey = `${xmlKey}::${childSignature}`;
  const rootRef = React.useRef(root);
  rootRef.current = root;
  const firstMount = React.useRef(true);
  React.useEffect(() => {
    if (firstMount.current) {
      firstMount.current = false;
      return;
    }
    const current = rootRef.current;
    if (!current) return;
    const live = new Set<string>();
    walkExpandable(current, [current.name], 0, TREE_MAX_DEPTH, (path) => {
      live.add(pathKey(path));
    });
    const prev = expandedRef.current;
    let changed = false;
    for (const key of prev) {
      if (!live.has(key)) {
        changed = true;
        break;
      }
    }
    if (!changed) return;
    expandedRef.current = new Set([...prev].filter((k) => live.has(k)));
    setExpanded(expandedRef.current);
  }, [reconcileKey]); // reconciles against the live tree via refs

  // Preserve contained scroll position across transparent updates (§4.5):
  // nothing inside the content area remounts (no `key={xml}`), so the
  // innermost scrollers keep their own `scrollTop`; this restores the
  // outer container as well after a reconcile that would otherwise jump.
  React.useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const top = el.scrollTop;
    if (top === 0) return;
    const frame = requestAnimationFrame(() => {
      if (scrollRef.current) scrollRef.current.scrollTop = top;
    });
    return () => cancelAnimationFrame(frame);
  }, [reconcileKey]);

  const handleExpandedChange = React.useCallback((next: Set<string>) => {
    expandedRef.current = next;
    setExpanded(next);
  }, []);

  // Triples in the selected graph, not XML elements. The picker inventory
  // (`graphs[].quads`) is authoritative; the XML walk is only a fallback for
  // boxes rendered without it (tests, empty inventory).
  const tripleCount = React.useMemo(() => {
    if (selectedGraph) {
      const entry = graphs.find((g) => g.graph === selectedGraph);
      if (entry) return entry.quads;
    }
    if (!root) return 0;
    let n = 0;
    const stack: Array<{ node: XmlNode; parent: string | null }> = [{ node: root, parent: null }];
    while (stack.length > 0) {
      const { node, parent } = stack.pop()!;
      if (node.type === "element") {
        // Union export: one reified Statement per quad.
        if (node.name === "mm:Statement") {
          n += 1;
          continue;
        }
        // Per-graph export: one predicate child per triple. Resource
        // containers (`rdf:RDF` children like `rdf:Description` /
        // `mm:Being`) are subjects, not triples.
        if (parent !== null && parent !== "rdf:RDF" && node.name.startsWith("mm:")) {
          const hasElementChild = node.children.some((c) => c.type === "element");
          if (!hasElementChild) n += 1;
        }
      }
      for (const child of node.children) stack.push({ node: child, parent: node.name });
    }
    return n;
  }, [root, graphs, selectedGraph]);

  return (
    <section
      data-rdf-xml-box
      data-rev={rev}
      aria-label="RDF/XML inspector"
      className="flex h-full min-h-0 flex-col"
    >
      <header className="border-border bg-muted flex h-10 shrink-0 items-center gap-2 border-b px-3">
        <button
          type="button"
          aria-label={collapsed ? "Expand RDF/XML section" : "Collapse RDF/XML section"}
          aria-expanded={!collapsed}
          title={collapsed ? "Expand section" : "Collapse section"}
          onClick={toggleCollapsed}
          className="text-muted-foreground hover:text-foreground inline-flex size-5 shrink-0 items-center justify-center rounded-xs"
        >
          {collapsed ? (
            <ChevronRight className="size-4" aria-hidden />
          ) : (
            <ChevronDown className="size-4" aria-hidden />
          )}
        </button>
        <h3 className="text-sm font-medium">RDF/XML</h3>
        <label className="flex items-center gap-1 font-mono text-xs">
          <span className="text-muted-foreground">Graph</span>
          <select
            aria-label="Graph"
            value={selectedGraph ?? ""}
            disabled={!onSelectGraph || graphs.length === 0}
            onChange={(event) => onSelectGraph?.(event.target.value)}
            className="border-input bg-background h-6 max-w-44 rounded-md border px-1 font-mono text-xs"
          >
            {graphs.length === 0 ? (
              <option value="">{shortGraphName(selectedGraph)}</option>
            ) : (
              graphs.map((entry) => (
                <option key={entry.graph} value={entry.graph}>
                  {shortGraphName(entry.graph)}
                </option>
              ))
            )}
          </select>
        </label>
        <span className="text-muted-foreground font-mono text-xs">
          {tripleCount} {tripleCount === 1 ? "Triple" : "Triples"}
        </span>
        {truncated ? (
          <span className="text-muted-foreground font-mono text-xs">truncated · cap exceeded</span>
        ) : null}
        <div className="ml-auto flex items-center gap-1">
          <span aria-hidden="true" className="text-muted-foreground font-mono text-xs">
            {showSource ? "Raw" : "Tree"}
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={showSource}
            aria-label="Raw XML view"
            title={showSource ? "Show collapsible tree" : "Show raw XML text"}
            className="border-input bg-background flex h-6 w-11 items-center rounded-full border px-0.5"
            onClick={() => setShowSource((v) => !v)}
          >
            <span
              aria-hidden="true"
              className={`bg-muted-foreground block h-4 w-4 rounded-full transition-transform ${showSource ? "translate-x-5" : "translate-x-0"}`}
            />
          </button>
        </div>
      </header>
      {collapsed ? null : (
      <div className="min-h-0 flex-1 overflow-hidden p-2" ref={scrollRef} data-rdf-xml-scroll>
        {parseError || !root ? (
          <p
            role="alert"
            data-rdf-xml-error
            className="text-muted-foreground border-border rounded-md border p-3 font-mono text-xs"
          >
            Malformed RDF/XML at rev {malformedRev ?? rev}: {parseError ?? "Empty XML"}{" "}
            {onRetry ? (
              <button
                type="button"
                aria-label="Retry RDF/XML load"
                className="border-input bg-background ml-1 h-6 rounded-md border px-1.5 font-mono text-xs"
                onClick={onRetry}
              >
                Retry
              </button>
            ) : null}
          </p>
        ) : showSource ? (
          <pre
            data-rdf-xml-source
            className="border-border max-h-full overflow-y-auto rounded-md border p-2 font-mono text-xs whitespace-pre-wrap break-words"
          >
            {xml}
          </pre>
        ) : (
          <XmlTreeView
            data={xml}
            expandDepth={INITIAL_EXPAND_DEPTH}
            maxDepth={TREE_MAX_DEPTH}
            expanded={expanded}
            onExpandedChange={handleExpandedChange}
            showSearch
            showToolbar
            className="h-full"
          />
        )}
      </div>
      )}
    </section>
  );
});
