import { cn } from "@/lib/utils.ts";
import { useLayoutStore, type PaneLayout } from "@/lib/store/layout.ts";

const OPTIONS: Array<{ id: PaneLayout; label: string; hint: string }> = [
  { id: "chat", label: "Chat only", hint: "" },
  { id: "two", label: "Both panes", hint: "⌘\\" },
  { id: "logs", label: "Logs only", hint: "⌘J" },
];

/** Breadcrumb + one/two-pane switch, mirroring agentgui's TopBar. */
export function TopBar({
  sessionTitle,
  onNew,
  onOpenSessions,
}: {
  sessionTitle: string;
  onNew: () => void;
  onOpenSessions: () => void;
}) {
  const paneLayout = useLayoutStore((state) => state.paneLayout);
  const setPaneLayout = useLayoutStore((state) => state.setPaneLayout);

  return (
    <header data-topbar className="flex h-11 shrink-0 items-center gap-2 px-3">
      <button
        type="button"
        aria-label="Open navigation"
        className="hover:bg-muted grid size-7 place-items-center rounded-md lg:hidden"
        onClick={onOpenSessions}
      >
        ☰
      </button>
      <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-1.5">
        <span className="text-muted-foreground text-sm">Metamind</span>
        <span aria-hidden className="text-muted-foreground">
          /
        </span>
        <span className="min-w-0 max-w-64 truncate text-sm font-medium">{sessionTitle}</span>
      </nav>
      <div className="flex-1" />
      <div
        role="group"
        aria-label="Pane layout"
        className="border-border bg-card flex items-center gap-0.5 rounded-md border p-0.5"
      >
        {OPTIONS.map((option) => {
          const active = paneLayout === option.id;
          return (
            <button
              key={option.id}
              type="button"
              aria-label={option.label}
              aria-pressed={active}
              title={option.hint ? `${option.label} · ${option.hint}` : option.label}
              onClick={() => setPaneLayout(option.id)}
              className={cn(
                "rounded px-2 py-1 text-xs",
                active ? "bg-azure-100 text-foreground" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {option.id === "chat" ? "Chat" : option.id === "logs" ? "Logs" : "Both"}
            </button>
          );
        })}
      </div>
      <button
        type="button"
        aria-label="New session"
        title="New session (⌘N)"
        className="border-border text-small hover:bg-muted h-7 rounded-md border px-2"
        onClick={onNew}
      >
        New
      </button>
    </header>
  );
}
