import { useMemo, useRef, useState } from "react";

import { CallViewer, ResponseViewer } from "@/components/agentstream/CallViewer.tsx";
import {
  filterRecords,
  groupRecords,
  useAgentstreamStore,
  type Connection,
  type DockFilter,
} from "@/lib/store/agentstream.ts";
import { Ban, Check, ChevronDown, ChevronRight, Loader2, X } from "lucide-react";
import { decodeToolCall, type DecodedSection } from "@/lib/transcript/tool-decoders.ts";
import {
  callIdOf,
  clock,
  coalesceToolRows,
  dataOf,
  isErrorEvent,
  isPromptEvent,
  passOf,
  recordSummary,
  str,
  toolPairState,
  toolPairSummary,
  toolResultDataWithoutOutput,
  toolResultLogOf,
  toolResultOutputOf,
  type ToolCallState,
} from "@/lib/transcript/model.ts";
import { promptView, type PromptView } from "@/lib/transcript/prompt.ts";
import type { Event } from "@/lib/wire/agentstream.ts";

const FILTERS: Array<{ id: DockFilter; label: string }> = [
  { id: "all", label: "All" },
  { id: "turns", label: "Turns" },
  { id: "runs", label: "Runs" },
  { id: "calls", label: "Calls" },
  { id: "tools", label: "Tools" },
  { id: "verification", label: "Verification" },
  { id: "internals", label: "Internals" },
  { id: "errors", label: "Errors" },
];

/**
 * Right pane: the full agentstream log. Same rows/filters as the old bottom
 * dock, but filling the pane height the way agentgui's workspace pane does.
 */
export function AgentstreamPane({
  collapsed: collapsedProp,
  onToggleCollapsed,
}: {
  collapsed?: boolean;
  onToggleCollapsed?: () => void;
} = {}) {
  const records = useAgentstreamStore((state) => state.records);
  const deltas = useAgentstreamStore((state) => state.deltas);
  const lastSeq = useAgentstreamStore((state) => state.lastSeq);
  const connection = useAgentstreamStore((state) => state.connection);
  const error = useAgentstreamStore((state) => state.error);
  const filter = useAgentstreamStore((state) => state.filter);
  const setFilter = useAgentstreamStore((state) => state.setFilter);

  const [expanded, setExpanded] = useState<ReadonlySet<number>>(() => new Set());
  const [internalCollapsed, setInternalCollapsed] = useState(false);
  const collapsed = collapsedProp ?? internalCollapsed;
  const toggleCollapsed = onToggleCollapsed ?? (() => setInternalCollapsed((v) => !v));

  const filtered = useMemo(() => filterRecords(records, filter), [records, filter]);
  const groups = useMemo(() => groupRecords(filtered), [filtered]);

  const toggle = (seq: number) =>
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(seq)) next.delete(seq);
      else next.add(seq);
      return next;
    });

  return (
    <section data-agentstream-dock data-logs-pane aria-label="Agentstream logs" className="flex h-full min-h-0 flex-col">
      <header className="border-border bg-muted flex h-10 shrink-0 items-center gap-2 border-b px-3">
        <button
          type="button"
          aria-label={collapsed ? "Expand Agentstream section" : "Collapse Agentstream section"}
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
        <h2 className="text-sm font-medium">Agentstream</h2>
        <ConnectionLabel connection={connection} error={error} />
        <span
          title={`Seq ${lastSeq} · ${filtered.length} rows`}
          aria-label={`${filtered.length} rows`}
          className="inline-flex min-w-6 items-center justify-center rounded-pill border border-blue-300 bg-blue-100 px-2 py-0.5 font-mono text-xs font-medium text-blue-800"
        >
          {filtered.length}
        </span>
        <div className="ml-auto flex items-center gap-1">
          <select
            aria-label="Log filter"
            className="border-input bg-background text-small h-6 rounded-md border px-1"
            value={filter}
            onChange={(event) => setFilter(event.target.value as DockFilter)}
          >
            {FILTERS.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))}
          </select>
        </div>
      </header>

      {collapsed ? null : (
        <LogRows
          groups={groups}
          records={records}
          deltas={deltas}
          expanded={expanded}
          onToggle={toggle}
        />
      )}
    </section>
  );
}

function LogRows({
  groups,
  records,
  deltas,
  expanded,
  onToggle,
}: {
  groups: ReturnType<typeof groupRecords>;
  records: Event[];
  deltas: Record<string, string>;
  expanded: ReadonlySet<number>;
  onToggle: (seq: number) => void;
}) {
  const viewport = useRef<HTMLDivElement>(null);

  return (
    <div ref={viewport} data-dock-rows className="pane-scroll min-h-0 flex-1 overflow-auto py-1">
      {groups.length === 0 ? (
        <p className="text-muted-foreground p-2 text-xs">No records yet.</p>
      ) : (
        groups.map((turn) => (
          <div key={turn.turnId} data-dock-turn={turn.turnId} className="border-border mb-1 border-b pb-1 last:mb-0 last:pb-0">
            <p className="text-muted-foreground px-2 font-mono text-xs">
              {turn.turnId === "session" ? "Session" : `Turn ${turn.turnId.slice(0, 10)}`}
            </p>
            <>
              {coalesceToolRows(turn.rows).map((row, index) =>
                row.kind === "event" ? (
                  <RecordRow
                    key={row.event.seq}
                    event={row.event}
                    records={records}
                    deltas={deltas}
                    open={expanded.has(row.event.seq)}
                    onToggle={() => onToggle(row.event.seq)}
                    striped={index % 2 === 1}
                  />
                ) : (
                  <ToolPairRow
                    key={`tool:${row.call.seq}`}
                    call={row.call}
                    result={row.result}
                    open={expanded.has(row.call.seq)}
                    onToggle={() => onToggle(row.call.seq)}
                    striped={index % 2 === 1}
                  />
                ),
              )}
            </>
          </div>
        ))
      )}
    </div>
  );
}

function ConnectionLabel({ connection, error }: { connection: Connection; error: string | null }) {
  const label =
    connection === "live"
      ? "Live"
      : connection === "reconnecting"
        ? "Reconnecting"
        : connection === "connecting"
          ? "Connecting"
          : connection === "error"
            ? (error ?? "Error")
            : "Idle";
  const tone =
    connection === "live"
      ? "bg-emerald-500"
      : connection === "reconnecting" || connection === "connecting"
        ? "bg-amber-500"
        : connection === "error"
          ? "bg-red-500"
          : "bg-muted-foreground/50";
  return (
    <span data-connection={connection} className="text-muted-foreground inline-flex items-center gap-1 text-xs">
      <span aria-hidden className={`size-1.5 rounded-pill ${tone}`} />
      <span className="max-w-40 truncate">{label}</span>
    </span>
  );
}

/**
 * The full prompt for a prompt row, shown only after expanding the row. The
 * text is never truncated; a scroll bound keeps one long prompt from
 * swallowing the log, and a reference-loaded prompt says so above its text.
 */
function PromptText({ prompt }: { prompt: PromptView }) {
  return (
    <div
      data-prompt-view
      data-prompt-source={prompt.byReference ? "reference" : "inline"}
      className="border-border ml-8 mt-0.5 rounded-xs border"
    >
      <p className="text-muted-foreground border-border flex flex-wrap items-center gap-2 border-b px-2 py-0.5 font-mono text-xs">
        <span>
          {prompt.byReference ? "loaded by reference" : "inline prompt"}
        </span>
        {prompt.reference ? (
          <span data-prompt-ref={prompt.reference} className="text-foreground truncate">
            {prompt.reference}
          </span>
        ) : null}
        {prompt.messageCount > 0 ? <span>{prompt.messageCount} messages</span> : null}
      </p>
      <pre
        data-prompt-text
        className="max-h-96 overflow-auto px-2 py-1 font-mono text-xs whitespace-pre-wrap break-words"
      >
        {prompt.text || "No prompt text in this record."}
      </pre>
    </div>
  );
}

function RecordRow({
  event,
  records,
  deltas,
  open,
  onToggle,
  striped = false,
}: {
  event: Event;
  records: Event[];
  deltas: Record<string, string>;
  open: boolean;
  onToggle: () => void;
  striped?: boolean;
}) {
  const callId = callIdOf(event);
  const streamed = callId ? deltas[callId] : undefined;
  const hasResponse = callId ? records.some((entry) => entry.type === "llm.response" && callIdOf(entry) === callId) : false;
  const error = isErrorEvent(event);
  const isRequest = event.type === "llm.request";
  const isResponse = event.type === "llm.response";
  const prompt = isPromptEvent(event) ? promptView(event, records) : null;
  // An `llm.response` row expands into the matching response for its
  // `llm.request` (found by callId in the same turn, falling back to any
  // turn since callIds are ULIDs and globally unique).
  const responseRequest = isResponse
    ? (() => {
        const id = callIdOf(event);
        if (!id) return undefined;
        const sameTurn = records.filter((entry) => entry.turnId === event.turnId);
        return (
          sameTurn.find((entry) => entry.type === "llm.request" && callIdOf(entry) === id) ??
          records.find((entry) => entry.type === "llm.request" && callIdOf(entry) === id)
        );
      })()
    : undefined;

  return (
    <div data-dock-row={event.seq} data-event-type={event.type} className={striped ? "bg-muted" : undefined}>
      <button
        type="button"
        className="hover:bg-muted flex w-full items-start gap-2 px-3 py-0.5 text-left font-mono text-xs"
        aria-expanded={open}
        onClick={onToggle}
      >
        <span className="text-muted-foreground w-8 shrink-0 text-right">{event.seq}</span>
        <span className="text-muted-foreground w-16 shrink-0">{clock(event.at)}</span>
        <span className={`w-40 shrink-0 ${error ? "text-red-700" : ""}`}>{event.type}</span>
        <span className="min-w-0 flex-1 truncate">{recordSummary(event)}</span>
        {passOf(event) ? <span className="text-muted-foreground">{passOf(event)}</span> : null}
      </button>
      {isRequest && streamed && !hasResponse ? (
        <pre className="text-muted-foreground ml-10 max-h-20 overflow-hidden whitespace-pre-wrap break-words font-mono text-xs">
          {streamed}
        </pre>
      ) : null}
      {open ? (
        isRequest ? (
                      <CallViewer request={event} />
        ) : isResponse && responseRequest ? (
          <ResponseViewer request={responseRequest} records={records} />
        ) : event.type === "run.tool_result" ? (
          <div className="ml-8">
            <ToolResultExpanded event={event} />
          </div>
        ) : (
          <>
            {prompt ? <PromptText prompt={prompt} /> : null}
            <pre className="border-border ml-8 max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
              {JSON.stringify(dataOf(event), null, 2)}
            </pre>
          </>
        )
      ) : null}
    </div>
  );
}

/**
 * The expanded `run.tool_result`: details JSON with the `output` key removed,
 * plus the output itself in a separate box below.
 */
function ToolResultExpanded({ event }: { event: Event }) {
  const output = toolResultOutputOf(event);
  const log = toolResultLogOf(event);
  return (
    <div className="space-y-1">
      <pre className="border-border max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
        {JSON.stringify(toolResultDataWithoutOutput(event), null, 2)}
      </pre>
      {output ? (
        <>
          <p className="text-muted-foreground font-mono text-xs">run.tool_result output</p>
          <pre className="border-border max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
            {output}
          </pre>
        </>
      ) : null}
      {log ? (
        <>
          <p className="text-muted-foreground font-mono text-xs">run.tool_result log</p>
          <pre data-tool-log className="border-border max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
            {log}
          </pre>
        </>
      ) : null}
    </div>
  );
}

/** A small icon for the current state of a coalesced tool call. */
function ToolStateIcon({ state }: { state: ToolCallState }) {
  return (
    <span title={state} className="inline-flex" role="img" aria-label={`tool ${state}`}>
      {state === "ok" ? (
        <Check className="size-3.5 text-emerald-600" aria-hidden />
      ) : state === "failed" ? (
        <X className="size-3.5 text-red-700" aria-hidden />
      ) : state === "denied" ? (
        <Ban className="size-3.5 text-amber-600" aria-hidden />
      ) : (
        <Loader2 className="text-muted-foreground size-3.5 motion-safe:animate-spin" aria-hidden />
      )}
    </span>
  );
}

/** One structured box from a tool decoder (e.g. the bash command or stdout). */
function DecodedSectionView({ section }: { section: DecodedSection }) {
  return (
    <div>
      <p className={`font-mono text-xs ${section.tone === "error" ? "text-red-700" : "text-muted-foreground"}`}>
        {section.label}
      </p>
      <pre className="border-border max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
        {section.text}
      </pre>
    </div>
  );
}

/** A raw data box, collapsed by default inside the expanded row. */
function RawDataBox({ label, text }: { label: string; text: string }) {
  return (
    <details>
      <summary className="text-muted-foreground cursor-pointer font-mono text-xs">{label}</summary>
      <pre className="border-border max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
        {text}
      </pre>
    </details>
  );
}

/**
 * One UI line for a `run.tool_call` plus its `run.tool_result`. The backend
 * log keeps both events; only this row merges them. Expanding the row shows
 * both payloads in order.
 */
function ToolPairRow({
  call,
  result,
  open,
  onToggle,
  striped = false,
}: {
  call: Event;
  result?: Event;
  open: boolean;
  onToggle: () => void;
  striped?: boolean;
}) {
  const state = toolPairState(result);
  const decoded = decodeToolCall(call, result);
  return (
    <div
      data-dock-row={call.seq}
      data-event-type="run.tool_call"
      data-tool-call-id={str(dataOf(call).toolCallId) ?? (result ? str(dataOf(result).toolCallId) : undefined) ?? ""}
      data-tool-result-seq={result?.seq}
      data-tool-state={state}
      className={striped ? "bg-muted" : undefined}
    >
      <button
        type="button"
        className="hover:bg-muted flex w-full items-start gap-2 px-3 py-0.5 text-left font-mono text-xs"
        aria-expanded={open}
        onClick={onToggle}
      >
        <span className="text-muted-foreground w-8 shrink-0 text-right">{call.seq}</span>
        <span className="text-muted-foreground w-16 shrink-0">{clock(call.at)}</span>
        <span className="inline-flex w-40 shrink-0 items-center gap-1">
          run.tool_call <ToolStateIcon state={state} />
        </span>
        <span className="min-w-0 flex-1 truncate">{toolPairSummary(call, result)}</span>
      </button>
      {open ? (
        <div className="ml-8 space-y-1">
          {decoded ? (
            <>
              {decoded.input.map((section) => (
                <DecodedSectionView key={section.id} section={section} />
              ))}
              {decoded.output.map((section) => (
                <DecodedSectionView key={section.id} section={section} />
              ))}
              <RawDataBox
                label={`run.tool_call payload · seq ${call.seq}`}
                text={JSON.stringify(dataOf(call), null, 2)}
              />
              {result ? (
                <>
                  <RawDataBox
                    label={`run.tool_result details · seq ${result.seq}`}
                    text={JSON.stringify(toolResultDataWithoutOutput(result), null, 2)}
                  />
                  {toolResultOutputOf(result) ? (
                    <RawDataBox label="raw output" text={toolResultOutputOf(result) ?? ""} />
                  ) : null}
                  {toolResultLogOf(result) ? (
                    <RawDataBox label="tool log" text={toolResultLogOf(result) ?? ""} />
                  ) : null}
                </>
              ) : (
                <p className="text-muted-foreground font-mono text-xs">waiting for run.tool_result…</p>
              )}
            </>
          ) : (
            <>
              <p className="text-muted-foreground font-mono text-xs">run.tool_call · seq {call.seq}</p>
              <pre className="border-border max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-xs border p-2 font-mono text-xs">
                {JSON.stringify(dataOf(call), null, 2)}
              </pre>
              {result ? (
                <>
                  <p className="text-muted-foreground font-mono text-xs">
                    run.tool_result · seq {result.seq}
                  </p>
                  <ToolResultExpanded event={result} />
                </>
              ) : (
                <p className="text-muted-foreground font-mono text-xs">
                  waiting for run.tool_result…
                </p>
              )}
            </>
          )}
        </div>
      ) : null}
    </div>
  );
}
