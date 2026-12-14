import { memo, useCallback, useMemo } from "react";
import {
  Background,
  BaseEdge,
  Controls,
  Handle,
  Position,
  ReactFlow,
  getBezierPath,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeProps,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";

import {
  isEdgeEndpoint,
  isEdgeSelected,
  isNodeSelected,
  type PrimitiveSelection,
} from "@/components/primitive/selection.ts";
import { layoutGraphPositions } from "@/components/primitive/graph-layout.ts";
import { nodeTitle } from "@/components/primitive/node-title.ts";
import { STATUS_META, shortId } from "@/components/primitive/status.ts";
import type {
  PrimitiveEdgeView,
  PrimitiveNodeView,
  PrimitiveProcessView,
} from "@/lib/primitive/process.ts";

type PrimitiveNodeData = {
  row: PrimitiveNodeView;
  selected: boolean;
  endpoint: boolean;
  implicated: boolean;
  revisionRound: number;
  flash: boolean;
  onSelect: (selection: PrimitiveSelection) => void;
} & Record<string, unknown>;

type PrimitiveEdgeData = {
  edge: PrimitiveEdgeView;
  selected: boolean;
  live: boolean;
  onSelect: (selection: PrimitiveSelection) => void;
} & Record<string, unknown>;

type PrimitiveFlowNode = Node<PrimitiveNodeData, "primitive">;
type PrimitiveFlowEdge = Edge<PrimitiveEdgeData, "primitiveEdge">;

const PrimitiveNode = memo(function PrimitiveNode({
  data,
}: NodeProps<PrimitiveFlowNode>) {
  const {
    row,
    selected,
    endpoint,
    implicated,
    revisionRound,
    flash,
    onSelect,
  } = data;
  const meta = STATUS_META[row.status];
  const active = selected;
  const title = nodeTitle(row);
  const subtitle = row.primitive || meta.label;
  return (
    <div
      className={`rounded-md border bg-card text-card-foreground shadow-sm transition-shadow ${
        active
          ? "border-blue-500 ring-2 ring-blue-200 dark:ring-blue-800"
          : endpoint
            ? "border-blue-300 ring-1 ring-blue-100 dark:border-blue-700 dark:ring-blue-900"
            : flash
              ? "border-emerald-400 ring-2 ring-emerald-200 dark:ring-emerald-800"
              : "border-border"
      }`}
    >
      <Handle
        type="target"
        position={Position.Top}
        style={{ opacity: 0.6 }}
        isConnectable={false}
      />
      <button
        type="button"
        data-node={row.node}
        data-endpoint={endpoint ? "true" : undefined}
        data-flash={flash ? "true" : undefined}
        aria-pressed={active}
        aria-label={`${title} · ${meta.label}`}
        title={row.request || row.rationale || undefined}
        onClick={(event) => {
          event.stopPropagation();
          onSelect(active ? null : { kind: "node", id: row.node });
        }}
        className="block min-w-36 max-w-44 cursor-pointer px-2 py-1.5 text-left text-xs"
      >
        <span className="flex items-center gap-1.5">
          <span
            aria-hidden
            className={`size-2 shrink-0 rounded-pill ${meta.dot} ${meta.pulse ? "motion-safe:animate-pulse" : ""}`}
          />
          <span className="min-w-0 flex-1 truncate font-medium">{title}</span>
          {implicated ? (
            <span
              data-implicated={row.node}
              title={`Implicated by revision round ${revisionRound}`}
              className="shrink-0 rounded-pill border border-purple-300 bg-purple-50 px-1 font-mono text-[10px] text-purple-800"
            >
              φ{revisionRound}
            </span>
          ) : null}
        </span>
        <span className="text-muted-foreground mt-0.5 block truncate font-mono text-[11px]">
          {subtitle}
        </span>
      </button>
      <Handle
        type="source"
        position={Position.Bottom}
        style={{ opacity: 0.6 }}
        isConnectable={false}
      />
    </div>
  );
});

function edgeStroke(edge: PrimitiveEdgeView): {
  dash: string | undefined;
  width: number;
} {
  if (edge.channels.requirement) return { dash: "6 4", width: 1.5 };
  if (edge.channels.context || edge.channels.warning)
    return { dash: "2 4", width: 1.5 };
  return { dash: undefined, width: 1 + Math.min(3, edge.messageCount) };
}

const PrimitiveEdge = memo(function PrimitiveEdge({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  data,
}: EdgeProps<PrimitiveFlowEdge>) {
  const [path] = getBezierPath({
    sourceX,
    sourceY,
    sourcePosition,
    targetX,
    targetY,
    targetPosition,
  });
  const edge = data?.edge;
  if (!edge) return null;
  const selected = data?.selected ?? false;
  const onSelect = data?.onSelect;
  const { dash, width } = edgeStroke(edge);
  return (
    <>
      <BaseEdge
        id={id}
        path={path}
        style={{
          stroke: selected
            ? "#3b82f6"
            : edge.channels.warning
              ? "#f59e0b"
              : "#64748b",
          strokeWidth: selected ? width + 1 : width,
          strokeDasharray: dash,
        }}
      />
      {/* Wide invisible hit path so edge clicks land reliably. Keyboard
          users get the edge chip list below the canvas (same data-edge). */}
      <path
        d={path}
        fill="none"
        stroke="transparent"
        strokeWidth={18}
        data-edge-hit={`${edge.from}→${edge.to}`}
        style={{ cursor: "pointer", pointerEvents: "stroke" }}
        onClick={(event) => {
          event.stopPropagation();
          onSelect?.(
            selected ? null : { kind: "edge", from: edge.from, to: edge.to },
          );
        }}
      />
    </>
  );
});

/**
 * Part ①: the dataflow graph `Π_t` as an interactive node/edge canvas on
 * `@xyflow/react` (already vendored — no new dependency).
 *
 * Props contract is unchanged from Phase 4: the container passes the same
 * folded `view` plus shared `selected`/`onSelect`, so graph and table stay
 * one instrument. Positions come from deterministic layered layout (depth
 * = longest predecessor chain), so live updates never move settled nodes.
 */
export function ActionGraphVisualizer({
  view,
  selected,
  onSelect,
}: {
  view: PrimitiveProcessView;
  selected: PrimitiveSelection;
  onSelect: (selection: PrimitiveSelection) => void;
}) {
  const positions = useMemo(() => layoutGraphPositions(view), [view]);
  const running = useMemo(
    () =>
      new Set(
        view.nodes.filter((n) => n.status === "running").map((n) => n.node),
      ),
    [view],
  );
  const now = Date.now();

  const nodes: PrimitiveFlowNode[] = useMemo(
    () =>
      view.nodes.map((row) => {
        const at = positions.get(row.node) ?? { x: 0, y: 0 };
        const flash =
          (row.status === "done" || row.status === "failed") &&
          row.finishedAt !== undefined &&
          now - row.finishedAt < 8000;
        return {
          id: row.node,
          type: "primitive",
          position: at,
          data: {
            row,
            selected: isNodeSelected(selected, row.node),
            endpoint:
              !isNodeSelected(selected, row.node) &&
              isEdgeEndpoint(selected, row.node),
            implicated: view.implicated.includes(row.node),
            revisionRound: view.revisionRound,
            flash,
            onSelect,
          },
        };
      }),
    // `now` is a render-time snapshot: flash is a transient affordance, not
    // state — the next event (or remount) recomputes it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [view, positions, selected, onSelect],
  );

  const edges: PrimitiveFlowEdge[] = useMemo(
    () =>
      view.edges.map((edge) => ({
        id: `${edge.from}→${edge.to}`,
        source: edge.from,
        target: edge.to,
        type: "primitiveEdge",
        animated: running.has(edge.from) || running.has(edge.to),
        data: {
          edge,
          selected: isEdgeSelected(selected, edge.from, edge.to),
          live: running.has(edge.from) || running.has(edge.to),
          onSelect,
        },
      })),
    [view.edges, running, selected, onSelect],
  );

  const nodeTypes = useMemo(() => ({ primitive: PrimitiveNode }), []);
  const edgeTypes = useMemo(() => ({ primitiveEdge: PrimitiveEdge }), []);

  const onNodeClick = useCallback(
    (_event: React.MouseEvent, node: PrimitiveFlowNode) => {
      onSelect(
        isNodeSelected(selected, node.id)
          ? null
          : { kind: "node", id: node.id },
      );
    },
    [selected, onSelect],
  );

  const onEdgeClick = useCallback(
    (_event: React.MouseEvent, edge: PrimitiveFlowEdge) => {
      onSelect(
        isEdgeSelected(selected, edge.source, edge.target)
          ? null
          : { kind: "edge", from: edge.source, to: edge.target },
      );
    },
    [selected, onSelect],
  );

  return (
    <div data-graph-pane className="p-2">
      <div
        data-graph-canvas
        className="h-[300px] w-full overflow-hidden rounded-sm border border-border/60 bg-muted/40 dark:bg-muted/10"
      >
        <ReactFlow
          nodes={nodes}
          edges={edges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          onNodeClick={onNodeClick}
          onEdgeClick={onEdgeClick}
          fitView
          fitViewOptions={{ padding: 0.2, maxZoom: 1.25 }}
          nodesDraggable={false}
          nodesConnectable={false}
          elementsSelectable={false}
          minZoom={0.4}
          maxZoom={1.5}
          proOptions={{ hideAttribution: true }}
          aria-label="Primitive action graph"
        >
          <Background gap={16} />
          <Controls showInteractive={false} position="bottom-right" />
        </ReactFlow>
      </div>
      {view.edges.length > 0 ? (
        <ul aria-label="Edges" className="mt-1.5 flex flex-wrap gap-1">
          {view.edges.map((edge) => {
            const active = isEdgeSelected(selected, edge.from, edge.to);
            const live = running.has(edge.from) || running.has(edge.to);
            return (
              <li key={`${edge.from}→${edge.to}`}>
                <button
                  type="button"
                  data-edge={`${edge.from}→${edge.to}`}
                  data-live={live ? "true" : undefined}
                  aria-pressed={active}
                  aria-label={`Edge ${shortId(edge.from)} to ${shortId(edge.to)}${live ? " · live" : ""}`}
                  onClick={() =>
                    onSelect(
                      active
                        ? null
                        : { kind: "edge", from: edge.from, to: edge.to },
                    )
                  }
                  className={`rounded-pill border px-2 py-0.5 font-mono text-[11px] ${
                    active
                      ? "border-blue-500 bg-blue-50 text-blue-900 ring-2 ring-blue-200 dark:border-blue-600 dark:bg-blue-950 dark:text-blue-100 dark:ring-blue-800"
                      : "border-border bg-card text-muted-foreground hover:border-muted-foreground/40"
                  } ${live ? "motion-safe:animate-pulse" : ""}`}
                >
                  {shortId(edge.from)} {channelGlyphs(edge.channels)}{" "}
                  {shortId(edge.to)}
                  {edge.messageCount > 0 ? (
                    <span> · {edge.messageCount}</span>
                  ) : null}
                </button>
              </li>
            );
          })}
        </ul>
      ) : null}
      <p className="text-muted-foreground mt-1.5 text-[11px]">
        <span aria-hidden>●</span> proposed <span aria-hidden>●</span> scheduled{" "}
        <span aria-hidden>●</span> running <span aria-hidden>●</span> done{" "}
        <span aria-hidden>●</span> failed <span aria-hidden>—</span> result{" "}
        <span aria-hidden>┄</span> requirement <span aria-hidden>···</span>{" "}
        context/warning
      </p>
    </div>
  );
}

function channelGlyphs(channels: {
  result: boolean;
  requirement: boolean;
  context: boolean;
  warning: boolean;
}): string {
  const glyphs: string[] = [];
  if (channels.result) glyphs.push("—");
  if (channels.requirement) glyphs.push("┄");
  if (channels.context) glyphs.push("···");
  if (channels.warning) glyphs.push("!");
  return glyphs.length > 0 ? glyphs.join("") : "→";
}
