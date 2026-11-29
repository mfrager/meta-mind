import { useEffect, useRef, useState } from "react";

import type { PassView, TranscriptItem } from "@/lib/transcript/reducer.ts";

/**
 * The transcript is a view of the event stream: user bubbles come from
 * `turn.started`, pass progress from `pass.*`/`llm.*`, the assistant bubble from
 * `agent.message`, and failures from `turn.failed`.
 */
export function TranscriptView({ items }: { items: TranscriptItem[] }) {
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    element.scrollTop = element.scrollHeight;
  }, [items]);

  return (
    <div
      ref={scroller}
      role="log"
      aria-label="Transcript"
      data-transcript
      className="h-full overflow-auto p-3"
    >
      {items.length === 0 ? (
        <p className="text-muted-foreground text-sm">Ask Metamind anything. Every step appears in the log below.</p>
      ) : null}
      <div className="space-y-3">
        {items.map((item) => (
          <Item key={`${item.kind}:${item.id}`} item={item} />
        ))}
      </div>
    </div>
  );
}

function Item({ item }: { item: TranscriptItem }) {
  if (item.kind === "user") {
    return (
      <p data-item={`user:${item.text}`} className="text-sm font-medium">
        {item.text}
      </p>
    );
  }
  if (item.kind === "passes") {
    return (
      <article data-item="passes" className="border-border space-y-1 rounded-md border p-2">
        {item.passes.map((pass) => (
          <PassRow key={`${pass.pass}:${pass.attempt}`} pass={pass} />
        ))}
      </article>
    );
  }
  if (item.kind === "assistant") {
    return (
      <div data-item={`assistant:${item.text}`}>
        <p className="text-sm whitespace-pre-wrap">{item.text}</p>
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
  const showLiveText = pass.streaming && pass.text.trim().length > 0;
  return (
    <>
      <div data-pass={`${pass.pass}:${pass.attempt}`} className="text-sm">
        <p className="text-muted-foreground flex items-center gap-2 text-xs">
          <span className="font-mono uppercase">{pass.pass}</span>
          <span className="capitalize">{pass.status}</span>
          {pass.model ? <span className="font-mono">{pass.model}</span> : null}
          {pass.attempt > 1 ? <span>Attempt {pass.attempt}</span> : null}
          {pass.durationMs !== undefined ? <span>{pass.durationMs} ms</span> : null}
        </p>
        {showLiveText ? (
          <p className="whitespace-pre-wrap">
            {pass.text}
            <span aria-hidden>▌</span>
          </p>
        ) : null}
        {pass.retryReason ? <p className="text-xs text-amber-700">Retry: {pass.retryReason}</p> : null}
      </div>
      {reasoning ? (
        <div data-reasoning className="bg-muted/60 mt-1 rounded-xs border border-dashed p-1.5">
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
    </>
  );
}
