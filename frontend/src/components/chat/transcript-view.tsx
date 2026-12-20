import { lazy, Suspense, useEffect, useRef, useState } from "react";

import { ProcessVisualizer } from "@/components/primitive/process-visualizer.tsx";
import { MissingBindingsNote } from "@/components/primitive/missing-bindings-note.tsx";
import { useBindings } from "@/hooks/use-bindings.ts";
import type { PassView, TranscriptItem } from "@/lib/transcript/reducer.ts";
import { itemKey } from "@/lib/transcript/reducer.ts";

// Split out of the entry bundle: the reply upgrades from plain text to
// formatted markdown as soon as this chunk arrives.
const ReplyMarkdown = lazy(
  () => import("@/components/chat/reply-markdown.tsx"),
);

/**
 * The transcript is a view of the event stream: user bubbles come from
 * `run.started`, call progress from `llm.*`, the assistant bubble from
 * `run.completed{reply}`, and failures from `run.failed`/`run.cancelled`.
 *
 * `pending` holds optimistic user bubbles: text the operator just sent that
 * the stream has not echoed back yet. They render identically to confirmed
 * user bubbles, right-aligned; the pane drops each one as soon as the
 * transcript shows the same text.
 */
export function TranscriptView({
  items,
  pending = [],
  heeloLive,
}: {
  items: TranscriptItem[];
  pending?: { key: number; text: string }[];
  /** Test hook: `true` mounts the visualizer, `false` mounts the plain note. Absent = read live bindings. */
  heeloLive?: boolean;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  // Core parts mount always. The visualizer set mounts only when the
  // `heelo` bindings are live. Until bindings load, show the old view so
  // the pane never flashes. Saved views with missing data show a note.
  const live = useBindings(heeloLive === undefined);
  const showPrimitive = heeloLive ?? (live.loaded ? live.hasPrimitive : true);

  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    element.scrollTop = element.scrollHeight;
  }, [items, pending]);

  return (
    <div
      ref={scroller}
      role="log"
      aria-label="Transcript"
      data-transcript
      className="h-full overflow-auto p-3"
    >
      {items.length === 0 ? (
        <p className="text-muted-foreground text-sm">
          Ask Metamind anything. Every step appears in the log below.
        </p>
      ) : null}
      <div className="space-y-3">
        {items.map((item) => (
          <Item key={itemKey(item)} item={item} showPrimitive={showPrimitive} />
        ))}
        {pending.map((entry) => (
          <div key={`pending:${entry.key}`} className="flex justify-end">
            <p
              data-item={`user-pending:${entry.text}`}
              className="user-bubble max-w-[80%] rounded-bubble rounded-br-xs px-3 py-1.5 text-sm whitespace-pre-wrap break-words"
            >
              {entry.text}
            </p>
          </div>
        ))}
      </div>
    </div>
  );
}

function Item({ item, showPrimitive }: { item: TranscriptItem; showPrimitive: boolean }) {
  if (item.kind === "user") {
    return (
      <div className="flex justify-end">
        <p
          data-item={`user:${item.text}`}
          className="user-bubble max-w-[80%] rounded-bubble rounded-br-xs px-3 py-1.5 text-sm whitespace-pre-wrap break-words"
        >
          {item.text}
        </p>
      </div>
    );
  }
  if (item.kind === "passes") {
    return (
      <article
        data-item="passes"
        className="border-border space-y-1 rounded-md border p-2"
      >
        {item.passes.map((pass, index) => (
          <PassRow key={`${pass.pass}:${pass.attempt}:${pass.callId ?? index}`} pass={pass} />
        ))}
      </article>
    );
  }
  if (item.kind === "primitive-process") {
    if (!showPrimitive) return <MissingBindingsNote />;
    return <ProcessVisualizer turnId={item.id} graphId={item.graphId} />;
  }
  if (item.kind === "assistant") {
    // Main reply only: Streamdown renders the markdown. The thinking stream
    // (PassRow below) stays plain text on purpose.
    return (
      <div data-item={`assistant:${item.text}`} className="min-w-0">
        <div className="markdown-body text-sm">
          <Suspense
            fallback={
              <p className="text-sm whitespace-pre-wrap">{item.text}</p>
            }
          >
            <ReplyMarkdown text={item.text} />
          </Suspense>
        </div>
        {item.verified ? (
          <span className="mt-1 inline-block rounded-pill border border-emerald-300 bg-emerald-50 px-2 py-0.5 text-xs text-emerald-800">
            Verified
          </span>
        ) : null}
      </div>
    );
  }
  return (
    <p data-item={`error:${item.message}`} className="text-sm text-red-700">
      {item.message}
      {item.detail ? ` (${item.detail})` : ""}
    </p>
  );
}

function PassRow({ pass }: { pass: PassView }) {
  const [expanded, setExpanded] = useState(false);
  const reasoning = pass.reasoning.trim();
  // The final reply lives only in the assistant bubble below; the pass row
  // shows live text while streaming and the reasoning stream otherwise.
  // Thinking renders first: reasoning precedes the streamed answer, so the
  // live text belongs below the Thinking box, not above it.
  const showLiveText = pass.streaming && pass.text.trim().length > 0;
  return (
    <>
      <div data-pass={`${pass.pass}:${pass.attempt}`} className="text-sm">
        <p className="text-muted-foreground flex items-center gap-2 text-xs">
          <span className="font-mono uppercase">{pass.pass}</span>
          <span className="capitalize">{pass.status}</span>
          {pass.model ? <span className="font-mono">{pass.model}</span> : null}
          {pass.attempt > 1 ? <span>Attempt {pass.attempt}</span> : null}
          {pass.durationMs !== undefined ? (
            <span>{pass.durationMs} ms</span>
          ) : null}
        </p>
        {pass.retryReason ? (
          <p className="text-xs text-amber-700">Retry: {pass.retryReason}</p>
        ) : null}
      </div>
      {reasoning ? (
        <div
          data-reasoning
          className="bg-muted/60 mt-1 rounded-xs border border-dashed p-1.5"
        >
          <button
            type="button"
            className="text-muted-foreground flex items-center gap-1 font-mono text-xs"
            aria-expanded={expanded}
            onClick={() => setExpanded((current) => !current)}
          >
            <span aria-hidden>{expanded ? "▾" : "▸"}</span>
            <span>Thinking</span>
            {pass.reasoningStreaming ? <span aria-hidden>▌</span> : null}
          </button>
          <p
            data-reasoning-text
            className={`text-muted-foreground mt-0.5 text-xs whitespace-pre-wrap break-words ${expanded ? "" : "line-clamp-3 overflow-hidden"}`}
          >
            {reasoning}
          </p>
        </div>
      ) : null}
      {showLiveText ? (
        <p className="text-sm whitespace-pre-wrap">
          {pass.text}
          <span aria-hidden>▌</span>
        </p>
      ) : null}
    </>
  );
}
