import { useCallback, useEffect, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";

import { RightInspector } from "@/components/being/right-inspector.tsx";
import { ChatPane } from "@/components/chat/chat-pane.tsx";
import { AppSidebar } from "@/components/shell/app-sidebar.tsx";
import { PaneLayout } from "@/components/shell/pane-layout.tsx";
import { TopBar } from "@/components/shell/top-bar.tsx";
import { useAgentstream } from "@/hooks/use-agentstream.ts";
import { fetchSessions } from "@/lib/api/agentstream.ts";
import { useLayoutStore } from "@/lib/store/layout.ts";
import type { SessionIndexRecord } from "@/lib/wire/agentstream.ts";

/**
 * App shell: left menu, then a content section with one or two panes.
 * Chat lives in the left pane, agentstream logs in the right pane.
 */
export function WorkspacePage() {
  const params = useParams();
  const navigate = useNavigate();
  const sessionId = params.sessionId ?? null;
  const [sessions, setSessions] = useState<SessionIndexRecord[]>([]);
  const [titles, setTitles] = useState<Record<string, string>>({});
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);

  const sidebarCollapsed = useLayoutStore((state) => state.sidebarCollapsed);
  const toggleSidebar = useLayoutStore((state) => state.toggleSidebar);

  useAgentstream(sessionId);

  const refresh = useCallback(async () => {
    try {
      const list = await fetchSessions();
      setSessions(list.sessions);
      setError(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "The session list could not load.");
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // A fresh server has no sessions; the first composer send creates one. When
  // sessions exist, the bare route opens the most recent one.
  useEffect(() => {
    if (creating || sessionId || sessions.length === 0) return;
    navigate(`/chat/${sessions[0]?.sessionId ?? ""}`, { replace: true });
  }, [creating, sessionId, sessions, navigate]);

  // Agentgui-style shortcuts: ⌘B sidebar, ⌘\ split, ⌘J logs focus, ⌘N new.
  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey)) return;
      const store = useLayoutStore.getState();
      switch (event.key.toLowerCase()) {
        case "b":
          event.preventDefault();
          store.toggleSidebar();
          break;
        case "\\":
          event.preventDefault();
          store.setPaneLayout(store.paneLayout === "two" ? "chat" : "two");
          break;
        case "j":
          event.preventDefault();
          store.setPaneLayout(store.paneLayout === "logs" ? "two" : "logs");
          break;
        case "n":
          event.preventDefault();
          setCreating(true);
          navigate("/");
          break;
        case "k":
          event.preventDefault();
          document.querySelector<HTMLTextAreaElement>("#composer")?.focus();
          break;
        default:
          break;
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [navigate]);

  const newSession = useCallback(() => {
    setCreating(true);
    setMobileNavOpen(false);
    navigate("/");
  }, [navigate]);

  const selectSession = useCallback(
    (next: string | null) => {
      setCreating(false);
      setMobileNavOpen(false);
      if (next) navigate(`/chat/${next}`);
      else {
        setCreating(true);
        navigate("/");
      }
    },
    [navigate],
  );

  const title =
    (sessionId ? titles[sessionId] : undefined) ??
    sessions.find((session) => session.sessionId === sessionId)?.title ??
    (sessionId ? `Session ${sessionId.slice(0, 8)}` : "New session");

  return (
    <div className="bg-background flex h-dvh w-full overflow-hidden" data-workspace>
      <div className="hidden lg:flex lg:min-h-0 lg:shrink-0">
        <AppSidebar
          sessions={sessions}
          titles={titles}
          activeId={sessionId}
          collapsed={sidebarCollapsed}
          onToggle={toggleSidebar}
          onSelect={selectSession}
          onNew={newSession}
        />
      </div>

      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar sessionTitle={title} onNew={newSession} onOpenSessions={() => setMobileNavOpen(true)} />
        {error ? <p className="text-small px-3 pb-1 text-red-700">{error}</p> : null}
        <main className="min-h-0 flex-1 px-2 pb-2 lg:px-3 lg:pb-3">
          <PaneLayout
            chat={
              <ChatPane
                sessionId={sessionId}
                title={title}
                onStarted={(id, text) => {
                  setCreating(false);
                  setTitles((current) => ({ ...current, [id]: text.slice(0, 60) }));
                  setSessions((current) =>
                    current.some((session) => session.sessionId === id)
                      ? current
                      : [
                          {
                            sessionId: id,
                            userId: "operator",
                            title: null,
                            createdAt: Date.now(),
                            lastSeq: 0,
                            updatedAt: Date.now(),
                          },
                          ...current,
                        ],
                  );
                  navigate(`/chat/${id}`);
                  void refresh();
                }}
              />
            }
            logs={<RightInspector sessionId={sessionId} />}
          />
        </main>
      </div>

      {mobileNavOpen ? (
        <div className="fixed inset-0 z-50 lg:hidden">
          <button
            type="button"
            aria-label="Close navigation"
            className="mm-overlay"
            onClick={() => setMobileNavOpen(false)}
          />
          <div className="bg-sidebar absolute inset-y-0 left-0 w-72 shadow-elev-2" data-sidebar-sheet>
            <AppSidebar
              sessions={sessions}
              titles={titles}
              activeId={sessionId}
              collapsed={false}
              onToggle={() => setMobileNavOpen(false)}
              onSelect={selectSession}
              onNew={newSession}
            />
          </div>
        </div>
      ) : null}
    </div>
  );
}
