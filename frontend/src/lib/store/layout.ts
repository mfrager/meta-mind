import { create } from "zustand";
import { persist } from "zustand/middleware";

/** Which content panes are visible. Mirrors agentgui's PaneLayout. */
export type PaneLayout = "chat" | "two" | "logs";

export const LAYOUT_DEFAULT_SPLIT = 38;

function clampSplit(ratio: number): number {
  if (!Number.isFinite(ratio)) return LAYOUT_DEFAULT_SPLIT;
  return Math.min(74, Math.max(26, Math.round(ratio)));
}

type LayoutState = {
  paneLayout: PaneLayout;
  splitRatio: number;
  sidebarCollapsed: boolean;
  setPaneLayout: (layout: PaneLayout) => void;
  setSplitRatio: (ratio: number) => void;
  toggleSidebar: () => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
};

export const useLayoutStore = create<LayoutState>()(
  persist(
    (set) => ({
      paneLayout: "two",
      splitRatio: LAYOUT_DEFAULT_SPLIT,
      sidebarCollapsed: false,
      setPaneLayout: (paneLayout) => set({ paneLayout }),
      setSplitRatio: (splitRatio) => set({ splitRatio: clampSplit(splitRatio) }),
      toggleSidebar: () => set((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })),
      setSidebarCollapsed: (sidebarCollapsed) => set({ sidebarCollapsed }),
    }),
    {
      name: "mm-layout-v1",
      partialize: (state) => ({
        paneLayout: state.paneLayout,
        splitRatio: state.splitRatio,
        sidebarCollapsed: state.sidebarCollapsed,
      }),
    },
  ),
);
