import { useMemo, useRef, useState } from "react";

import { Composer } from "@/components/chat/composer.tsx";
import { TranscriptView } from "@/components/chat/transcript-view.tsx";
import { startTurn } from "@/lib/api/turns.ts";
import { useAgentstreamStore } from "@/lib/store/agentstream.ts";
import { deriveTranscript } from "@/lib/transcript/reducer.ts";

export function ChatPane({
  sessionId,
  title,
  onStarted,
}: {
  sessionId: string | null;
  title: string;
  onStarted: (sessionId: string, text: string) => void;
}) {
  const records = useAgentstreamStore((state) => state.records);
  const deltas = useAgentstreamStore((state) => state.deltas);
  const reasoningDeltas = useAgentstreamStore((state) => state.reasoningDeltas);
  const items = useMemo(
    () => deriveTranscript(records, deltas, reasoningDeltas),
    [records, deltas, reasoningDeltas],
  );
  const [sending, setSending] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  // Optimistic user bubbles: each send appears instantly on the right and is
  // retired once the event stream echoes the same text back as a user item.
  const [pending, setPending] = useState<{ key: number; text: string }[]>([]);
  const pendingKey = useRef(0);

  const send = async (text: string) => {
    const key = pendingKey.current++;
    setPending((current) => [...current, { key, text }]);
    setSending(true);
    setNotice(null);
    try {
      const accepted = await startTurn({ sessionId, text });
      onStarted(accepted.sessionId, text);
    } catch (error) {
      setPending((current) => current.filter((entry) => entry.key !== key));
      setNotice(error instanceof Error ? error.message : "The turn could not start.");
    } finally {
      setSending(false);
    }
  };

  const visiblePending = useMemo(() => {
    const remaining = [...pending];
    for (const item of items) {
      if (item.kind !== "user") continue;
      const index = remaining.findIndex((entry) => entry.text === item.text);
      if (index >= 0) remaining.splice(index, 1);
    }
    return remaining;
  }, [pending, items]);

  return (
    <section className="flex h-full min-h-0 flex-col" data-chat-pane>
      <header className="border-border flex h-10 shrink-0 items-center gap-2 border-b px-3">
        <h1 className="min-w-0 flex-1 truncate text-sm font-medium">{title}</h1>
        <span className="text-muted-foreground font-mono text-xs">{sessionId ? sessionId.slice(0, 12) : "new"}</span>
      </header>
      {notice ? (
        <p role="status" className="text-small px-3 py-1 text-red-700">
          {notice}
        </p>
      ) : null}
      <div className="min-h-0 flex-1 overflow-hidden">
        <TranscriptView items={items} pending={visiblePending} />
      </div>
      <Composer onSend={(text) => void send(text)} disabled={sending} />
    </section>
  );
}
