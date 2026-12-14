import { useState } from "react";

import type { PrimitiveSelection } from "@/components/primitive/selection.ts";
import {
  STATUS_META,
  formatElapsed,
  shortId,
} from "@/components/primitive/status.ts";
import type { PrimitiveProcessView } from "@/lib/primitive/process.ts";

/**
 * Shared detail footer: node metadata (incl. the full `request` text),
 * edge detail, or a hint when nothing is selected. One renderer, three
 * modes — selection never navigates away from the chat flow.
 */
export function SelectionDetail({
  view,
  selection,
  onClear,
}: {
  view: PrimitiveProcessView;
  selection: PrimitiveSelection;
  onClear: () => void;
}) {
  return (
    <div data-selection-detail className="border-border border-t px-2 py-1.5">
      {selection?.kind === "node" ? (
        <NodeDetail view={view} nodeId={selection.id} onClear={onClear} />
      ) : selection?.kind === "edge" ? (
        <EdgeDetail
          view={view}
          from={selection.from}
          to={selection.to}
          onClear={onClear}
        />
      ) : (
        <p className="text-muted-foreground text-xs">
          Select a node or edge for execution detail.
        </p>
      )}
    </div>
  );
}

function NodeDetail({
  view,
  nodeId,
  onClear,
}: {
  view: PrimitiveProcessView;
  nodeId: string;
  onClear: () => void;
}) {
  const node = view.nodes.find((entry) => entry.node === nodeId);
  if (!node) {
    return (
      <p className="text-muted-foreground text-xs">
        Node {shortId(nodeId)} is no longer in this graph.{" "}
        <button type="button" className="underline" onClick={onClear}>
          Clear
        </button>
      </p>
    );
  }
  const meta = STATUS_META[node.status];
  const inbound = view.edges.filter((edge) => edge.to === nodeId);
  const outbound = view.edges.filter((edge) => edge.from === nodeId);
  const elapsed =
    node.elapsedMs ??
    (node.startedAt !== undefined && node.finishedAt !== undefined
      ? node.finishedAt - node.startedAt
      : undefined);

  return (
    <div data-node-detail={nodeId} className="text-xs">
      <div className="flex flex-wrap items-center gap-2">
        <p className="font-mono font-medium">
          {node.primitive || shortId(node.node)}{" "}
          <span className="text-muted-foreground">{shortId(node.node)}</span>
        </p>
        <span className={`rounded-pill border px-1.5 py-px ${meta.pill}`}>
          {meta.label}
        </span>
        {view.implicated.includes(nodeId) ? (
          <span className="rounded-pill border border-purple-300 bg-purple-50 px-1.5 py-px text-purple-800">
            Implicated · round {view.revisionRound}
          </span>
        ) : null}
        <CopyButton
          label={`Copy node ${shortId(nodeId)} id`}
          text={node.node}
        />
        <button
          type="button"
          onClick={onClear}
          className="text-muted-foreground ml-auto underline"
        >
          Clear
        </button>
      </div>
      <dl className="mt-1 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5">
        {node.primitive ? (
          <>
            <dt className="text-muted-foreground font-mono">primitive</dt>
            <dd className="font-mono break-all">{node.primitive}</dd>
          </>
        ) : null}
        {node.family ? (
          <>
            <dt className="text-muted-foreground font-mono">family</dt>
            <dd className="font-mono">{node.family}</dd>
          </>
        ) : null}
        {node.needId ? (
          <>
            <dt className="text-muted-foreground font-mono">need</dt>
            <dd className="font-mono break-all">{node.needId}</dd>
          </>
        ) : null}
        <dt className="text-muted-foreground font-mono">routing</dt>
        <dd className="font-mono">#{node.routingIndex}</dd>
        <dt className="text-muted-foreground font-mono">attempt</dt>
        <dd className="font-mono">{node.attempt}</dd>
        {elapsed !== undefined ? (
          <>
            <dt className="text-muted-foreground font-mono">elapsed</dt>
            <dd className="font-mono">{formatElapsed(elapsed)}</dd>
          </>
        ) : null}
        {node.summary ||
        node.status === "failed" ||
        node.status === "timeout" ||
        node.status === "abandoned" ? (
          <>
            <dt className="text-muted-foreground font-mono">
              {node.status === "done" ? "summary" : "error"}
            </dt>
            <dd className="break-words">
              {node.summary ?? `No detail recorded (${meta.label}).`}
            </dd>
          </>
        ) : null}
        {node.evidenceIds.length > 0 ? (
          <>
            <dt className="text-muted-foreground font-mono">evidence</dt>
            <dd className="font-mono break-all">
              {node.evidenceIds.join(", ")}
            </dd>
          </>
        ) : null}
        {node.tokensIn !== undefined || node.tokensOut !== undefined ? (
          <>
            <dt className="text-muted-foreground font-mono">tokens</dt>
            <dd className="font-mono">
              {node.tokensIn ?? 0} in · {node.tokensOut ?? 0} out
              {node.costMicros !== undefined
                ? ` · ${node.costMicros} µ$`
                : null}
            </dd>
          </>
        ) : null}
        <dt className="text-muted-foreground font-mono">edges</dt>
        <dd className="font-mono">
          {inbound.length === 0 && outbound.length === 0
            ? "—"
            : `in ${inbound.map((edge) => shortId(edge.from)).join(", ") || "—"} · out ${outbound.map((edge) => shortId(edge.to)).join(", ") || "—"}`}
        </dd>
      </dl>
      {node.rationale ? (
        <p className="text-muted-foreground mt-1 whitespace-pre-wrap break-words">
          {node.rationale}
        </p>
      ) : null}
      <div className="mt-1">
        <div className="flex items-center gap-2">
          <p className="text-muted-foreground font-mono">request</p>
          <CopyButton label="Copy request text" text={node.request} />
        </div>
        <pre
          data-request-text
          className="border-border mt-0.5 max-h-40 overflow-auto rounded-xs border p-1.5 whitespace-pre-wrap break-words"
        >
          {node.request || "—"}
        </pre>
      </div>
    </div>
  );
}

function EdgeDetail({
  view,
  from,
  to,
  onClear,
}: {
  view: PrimitiveProcessView;
  from: string;
  to: string;
  onClear: () => void;
}) {
  const edge = view.edges.find(
    (entry) => entry.from === from && entry.to === to,
  );
  if (!edge) {
    return (
      <p className="text-muted-foreground text-xs">
        That edge is no longer in this graph.{" "}
        <button type="button" className="underline" onClick={onClear}>
          Clear
        </button>
      </p>
    );
  }
  const channels = Object.entries(edge.channels)
    .filter(([, on]) => on)
    .map(([name]) => name);
  return (
    <div data-edge-detail={`${from}→${to}`} className="text-xs">
      <div className="flex flex-wrap items-center gap-2">
        <p className="font-mono font-medium">
          {shortId(from)} → {shortId(to)}
        </p>
        <CopyButton label="Copy edge endpoints" text={`${from} → ${to}`} />
        <button
          type="button"
          onClick={onClear}
          className="text-muted-foreground ml-auto underline"
        >
          Clear
        </button>
      </div>
      <dl className="mt-1 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5">
        <dt className="text-muted-foreground font-mono">channels</dt>
        <dd className="font-mono">
          {channels.length > 0 ? channels.join(" · ") : "—"}
        </dd>
        <dt className="text-muted-foreground font-mono">messages</dt>
        <dd className="font-mono">{edge.messageCount}</dd>
        {edge.lastTrafficAt !== undefined ? (
          <>
            <dt className="text-muted-foreground font-mono">last traffic</dt>
            <dd className="font-mono">
              {new Date(edge.lastTrafficAt).toLocaleTimeString("en-GB", {
                hour12: false,
              })}
            </dd>
          </>
        ) : null}
      </dl>
    </div>
  );
}

function CopyButton({ label, text }: { label: string; text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      aria-label={label}
      onClick={() => {
        // Best effort: clipboard access is unavailable in some contexts.
        try {
          void navigator.clipboard?.writeText(text);
        } catch {
          // The text stays visible above; copying is a convenience.
        }
        setCopied(true);
      }}
      className="text-muted-foreground rounded-xs border border-transparent px-1 font-mono text-[11px] underline"
    >
      {copied ? "Copied" : "Copy"}
    </button>
  );
}
