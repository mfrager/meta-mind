import { create } from "zustand";
import { persist } from "zustand/middleware";

/** Which content panes are visible. Mirrors agentgui's PaneLayout. */
export type PaneLayout = "chat" | "two" | "logs";

export const LAYOUT_DEFAULT_SPLIT = 38;
export const INSPECTOR_DEFAULT_SPLIT = 48;
export const INSPECTOR_TOP_DEFAULT_SPLIT = 34;
/** Right-pane 3-section defaults: status 25 / RDF-XML 25 / logs 50. */
export const INSPECTOR_STATUS_DEFAULT_SPLIT = 25;
export const INSPECTOR_LOGS_DEFAULT_SPLIT = 50;

function clampSplit(ratio: number): number {
  if (!Number.isFinite(ratio)) return LAYOUT_DEFAULT_SPLIT;
  return Math.min(74, Math.max(26, Math.round(ratio)));
}

function clampInspectorSplit(ratio: number, fallback: number): number {
  if (!Number.isFinite(ratio)) return fallback;
  return Math.min(80, Math.max(20, Math.round(ratio)));
}

type LayoutState = {
  paneLayout: PaneLayout;
  splitRatio: number;
  sidebarCollapsed: boolean;
  inspectorSplit: number;
  inspectorTopSplit: number;
  inspectorStatusSplit: number;
  inspectorLogsSplit: number;
  setPaneLayout: (layout: PaneLayout) => void;
  setSplitRatio: (ratio: number) => void;
  toggleSidebar: () => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  setInspectorSplit: (ratio: number) => void;
  setInspectorTopSplit: (ratio: number) => void;
  setInspectorStatusSplit: (ratio: number) => void;
  setInspectorLogsSplit: (ratio: number) => void;
};

export const useLayoutStore = create<LayoutState>()(
  persist(
    (set) => ({
      paneLayout: "two",
      splitRatio: LAYOUT_DEFAULT_SPLIT,
      sidebarCollapsed: false,
      inspectorSplit: INSPECTOR_DEFAULT_SPLIT,
      inspectorTopSplit: INSPECTOR_TOP_DEFAULT_SPLIT,
      inspectorStatusSplit: INSPECTOR_STATUS_DEFAULT_SPLIT,
      inspectorLogsSplit: INSPECTOR_LOGS_DEFAULT_SPLIT,
      setPaneLayout: (paneLayout) => set({ paneLayout }),
      setSplitRatio: (splitRatio) => set({ splitRatio: clampSplit(splitRatio) }),
      toggleSidebar: () => set((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })),
      setSidebarCollapsed: (sidebarCollapsed) => set({ sidebarCollapsed }),
      setInspectorSplit: (inspectorSplit) =>
        set({ inspectorSplit: clampInspectorSplit(inspectorSplit, INSPECTOR_DEFAULT_SPLIT) }),
      setInspectorTopSplit: (inspectorTopSplit) =>
        set({ inspectorTopSplit: clampInspectorSplit(inspectorTopSplit, INSPECTOR_TOP_DEFAULT_SPLIT) }),
      setInspectorStatusSplit: (inspectorStatusSplit) =>
        set({
          inspectorStatusSplit: clampInspectorSplit(
            inspectorStatusSplit,
            INSPECTOR_STATUS_DEFAULT_SPLIT,
          ),
        }),
      setInspectorLogsSplit: (inspectorLogsSplit) =>
        set({
          inspectorLogsSplit: clampInspectorSplit(inspectorLogsSplit, INSPECTOR_LOGS_DEFAULT_SPLIT),
        }),
    }),
    {
      name: "mm-layout-v1",
      partialize: (state) => ({
        paneLayout: state.paneLayout,
        splitRatio: state.splitRatio,
        sidebarCollapsed: state.sidebarCollapsed,
        inspectorSplit: state.inspectorSplit,
        inspectorTopSplit: state.inspectorTopSplit,
        inspectorStatusSplit: state.inspectorStatusSplit,
        inspectorLogsSplit: state.inspectorLogsSplit,
      }),
    },
  ),
);
