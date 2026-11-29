import { useMemo, useRef, useState } from "react";

import { Button } from "@/components/ui/actions.tsx";
import { CallViewer } from "@/components/agentstream/CallViewer.tsx";
import {
  filterRecords,
  groupRecords,
  useAgentstreamStore,
  type Connection,
  type DockFilter,
} from "@/lib/store/agentstream.ts";
import {
  callIdOf,
  clock,
  copyText,
  dataOf,
  isErrorEvent,
  isPromptEvent,
  passOf,
  recordSummary,
} from "@/lib/transcript/model.ts";
import { promptView, type PromptView } from "@/lib/transcript/prompt.ts";
import type { Event } from "@/lib/wire/agentstream.ts";

const FILTERS: Array<{ id: DockFilter; label: string }> = [
  { id: "all", label: "All" },
  { id: "turns", label: "Turns" },
  { id: "passes", label: "Passes" },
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
export function AgentstreamPane() {
  const records = useAgentstreamStore((state) => state.records);
  const deltas = useAgentstreamStore((state) => state.deltas);
  const lastSeq = useAgentstreamStore((state) => state.lastSeq);
  const connection = useAgentstreamStore((state) => state.connection);
  const error = useAgentstreamStore((state) => state.error);
  const paused = useAgentstreamStore((state) => state.paused);
  const pending = useAgentstreamStore((state) => state.pending.length);
  const filter = useAgentstreamStore((state) => state.filter);
  const setFilter = useAgentstreamStore((state) => state.setFilter);
  const setPaused = useAgentstreamStore((state) => state.setPaused);
  const clear = useAgentstreamStore((state) => state.clear);

  const [expanded, setExpanded] = useState<ReadonlySet<number>>(() => new Set());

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
      <header className="border-border flex h-10 shrink-0 items-center gap-2 border-b px-3">
        <h2 className="text-sm font-medium">Agentstream</h2>
        <ConnectionLabel connection={connection} error={error} />
        <span className="text-muted-foreground font-mono text-xs">
          Seq {lastSeq} · {filtered.length} rows
        </span>
        <div className="ml-auto flex items-center gap-1">
          {paused ? <span className="text-small text-amber-700">{pending} Paused</span> : null}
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
          <Button type="button" variant="outline" onClick={() => setPaused(!paused)}>
            {paused ? "Resume" : "Pause"}
          </Button>
          <Button type="button" variant="outline" onClick={() => void navigator.clipboard?.writeText(copyText(filtered))}>
            Copy
          </Button>
          <Button type="button" variant="outline" disabled={records.length === 0} onClick={clear}>
            Clear
          </Button>
        </div>
      </header>

      <LogRows
        groups={groups}
        records={records}
        deltas={deltas}
        expanded={expanded}
        onToggle={toggle}
      />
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
    <div ref={viewport} data-dock-rows className="pane-scroll min-h-0 flex-1 overflow-auto px-2 py-1">
      {groups.length === 0 ? (
        <p className="text-muted-foreground p-2 text-xs">No records yet.</p>
      ) : (
        groups.map((turn) => (
          <div key={turn.turnId} data-dock-turn={turn.turnId} className="border-border mb-1 border-b pb-1">
            <p className="text-muted-foreground font-mono text-xs">
              {turn.turnId === "session" ? "Session" : `Turn ${turn.turnId.slice(0, 10)}`}
            </p>
            {turn.rows.map((event) => (
              <RecordRow
                key={event.seq}
                event={event}
                records={records}
                deltas={deltas}
                open={expanded.has(event.seq)}
                onToggle={() => onToggle(event.seq)}
              />
            ))}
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
}: {
  event: Event;
  records: Event[];
  deltas: Record<string, string>;
  open: boolean;
  onToggle: () => void;
}) {
  const callId = callIdOf(event);
  const streamed = callId ? deltas[callId] : undefined;
  const hasResponse = callId ? records.some((entry) => entry.type === "llm.response" && callIdOf(entry) === callId) : false;
  const error = isErrorEvent(event);
  const isRequest = event.type === "llm.request";
  const prompt = isPromptEvent(event) ? promptView(event, records) : null;

  return (
    <div data-dock-row={event.seq} data-event-type={event.type}>
      <button
        type="button"
        className="hover:bg-muted flex w-full items-start gap-2 rounded-xs px-1 py-0.5 text-left font-mono text-xs"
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
          <div className="ml-8">
            <CallViewer request={event} records={records} />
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
