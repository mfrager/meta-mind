import { cn } from "@/lib/utils.ts";
import type { SessionIndexRecord } from "@/lib/wire/agentstream.ts";

function shortId(sessionId: string): string {
  return sessionId.length > 10 ? `${sessionId.slice(0, 8)}…` : sessionId;
}

function labelFor(session: SessionIndexRecord, titles: Record<string, string>): string {
  return session.title ?? titles[session.sessionId] ?? `Session ${shortId(session.sessionId)}`;
}

/**
 * Left menu. Sessions are the only nav section Metamind needs today; the
 * shape mirrors agentgui's AppSidebar (expanded list + collapsed icon rail).
 */
export function AppSidebar({
  sessions,
  titles,
  activeId,
  collapsed,
  onToggle,
  onSelect,
  onNew,
}: {
  sessions: SessionIndexRecord[];
  titles: Record<string, string>;
  activeId: string | null;
  collapsed: boolean;
  onToggle: () => void;
  onSelect: (sessionId: string | null) => void;
  onNew: () => void;
}) {
  if (collapsed) {
    return (
      <aside
        data-sidebar-panel="collapsed"
        aria-label="Sessions"
        className="bg-sidebar flex w-14 shrink-0 flex-col items-center gap-1 border-r py-3"
      >
        <button
          type="button"
          aria-label="Expand sidebar"
          title="Expand sidebar (⌘B)"
          className="border-border text-small hover:bg-muted mb-1 grid size-8 place-items-center rounded-md border"
          onClick={onToggle}
        >
          →
        </button>
        <button
          type="button"
          data-new-session
          aria-label="New session"
          title="New session"
          className="border-border text-small hover:bg-muted grid size-8 place-items-center rounded-md border"
          onClick={onNew}
        >
          +
        </button>
        <div className="bg-border my-1 h-px w-8" />
        <div className="flex min-h-0 flex-1 flex-col items-center gap-1 overflow-auto" role="listbox" aria-label="Sessions">
          <button
            type="button"
            aria-label="New session"
            title="New session"
            aria-selected={activeId === null}
            role="option"
            onClick={() => onSelect(null)}
            className={cn(
              "grid size-8 place-items-center rounded-md font-mono text-xs",
              activeId === null ? "bg-azure-100 border-azure-500 border" : "hover:bg-muted text-muted-foreground",
            )}
          >
            ✎
          </button>
          {sessions.map((session) => (
            <button
              key={session.sessionId}
              type="button"
              role="option"
              aria-selected={session.sessionId === activeId}
              title={labelFor(session, titles)}
              aria-label={labelFor(session, titles)}
              onClick={() => onSelect(session.sessionId)}
              className={cn(
                "grid size-8 place-items-center rounded-md font-mono text-xs",
                session.sessionId === activeId
                  ? "bg-azure-100 border-azure-500 border"
                  : "hover:bg-muted text-muted-foreground",
              )}
            >
              {labelFor(session, titles).slice(0, 1).toUpperCase()}
            </button>
          ))}
        </div>
      </aside>
    );
  }

  return (
    <aside
      data-sidebar-panel="expanded"
      aria-label="Sessions"
      className="bg-sidebar flex w-60 shrink-0 flex-col border-r"
    >
      <div className="flex items-center gap-2 px-3 py-3">
        <span className="grid size-7 place-items-center rounded-md bg-azure-500 text-sm text-white">✦</span>
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-semibold">Metamind</p>
          <p className="text-muted-foreground truncate font-mono text-xs">agentstream · local</p>
        </div>
        <button
          type="button"
          aria-label="Collapse sidebar"
          title="Collapse sidebar (⌘B)"
          className="hover:bg-muted grid size-7 place-items-center rounded-md text-sm"
          onClick={onToggle}
        >
          ←
        </button>
      </div>

      <div className="px-2">
        <button
          type="button"
          data-new-session
          className="border-border text-small hover:bg-muted flex h-8 w-full items-center justify-center gap-1 rounded-md border"
          onClick={onNew}
        >
          + New session
        </button>
      </div>

      <p className="text-muted-foreground px-3 pt-3 pb-1 text-xs font-semibold tracking-wide uppercase">Sessions</p>
      <div
        data-session-picker
        role="listbox"
        aria-label="Sessions"
        tabIndex={0}
        className="min-h-0 flex-1 overflow-auto px-2 pb-2"
      >
        <button
          type="button"
          role="option"
          aria-selected={activeId === null}
          onClick={() => onSelect(null)}
          className={cn(
            "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm",
            activeId === null ? "bg-azure-100 border-azure-500 border" : "hover:bg-muted",
          )}
        >
          <span className="min-w-0 flex-1 truncate">New session</span>
        </button>
        {sessions.map((session) => {
          const active = session.sessionId === activeId;
          return (
            <button
              key={session.sessionId}
              type="button"
              role="option"
              aria-selected={active}
              data-session-id={session.sessionId}
              onClick={() => onSelect(session.sessionId)}
              className={cn(
                "mt-0.5 flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm",
                active ? "bg-azure-100 border-azure-500 border" : "hover:bg-muted border border-transparent",
              )}
            >
              <span className="min-w-0 flex-1 truncate">{labelFor(session, titles)}</span>
              <span className="text-muted-foreground font-mono text-xs">{shortId(session.sessionId)}</span>
            </button>
          );
        })}
        {sessions.length === 0 ? (
          <p className="text-muted-foreground px-2 py-2 text-xs">No sessions yet. Send the first message.</p>
        ) : null}
      </div>
    </aside>
  );
}
