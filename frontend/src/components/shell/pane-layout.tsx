import type { ReactNode } from "react";
import { Group, Panel, Separator } from "react-resizable-panels";

import { useLayoutStore } from "@/lib/store/layout.ts";
import { cn } from "@/lib/utils.ts";

/**
 * One or two content panes beside the left menu, like agentgui's PaneLayout:
 * chat on the left, agentstream logs on the right.
 */
export function PaneLayout({ chat, logs }: { chat: ReactNode; logs: ReactNode }) {
  const paneLayout = useLayoutStore((state) => state.paneLayout);
  const splitRatio = useLayoutStore((state) => state.splitRatio);
  const setSplitRatio = useLayoutStore((state) => state.setSplitRatio);

  const showChat = paneLayout !== "logs";
  const showLogs = paneLayout !== "chat";

  if (paneLayout !== "two" || !showChat || !showLogs) {
    return (
      <div className="flex h-full min-h-0">
        <div
          data-pane-body
          className={cn("bg-card min-w-0 flex-1 overflow-hidden rounded-md border", paneLayout === "chat" && "chat-panel")}
        >
          {paneLayout === "chat" ? chat : logs}
        </div>
      </div>
    );
  }

  return (
    <Group
      orientation="horizontal"
      id="metamind-panes"
      data-split="horizontal"
      className="h-full min-h-0"
      onLayoutChanged={(layout) => {
        const next = layout["chat"];
        if (typeof next === "number") setSplitRatio(next);
      }}
    >
      <Panel id="chat" defaultSize={`${splitRatio}%`} minSize="26%">
        <div data-pane-body data-side-pane="chat" className="bg-card chat-panel h-full overflow-hidden rounded-md border">
          {chat}
        </div>
      </Panel>
      <Separator
        className="pane-separator w-2 shrink-0 cursor-col-resize"
        aria-label="Resize chat and logs"
      />
      <Panel id="logs" defaultSize={`${100 - splitRatio}%`} minSize="26%">
        <div data-pane-body data-side-pane="logs" className="bg-card h-full overflow-hidden rounded-md border">
          {logs}
        </div>
      </Panel>
    </Group>
  );
}
