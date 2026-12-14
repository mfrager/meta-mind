import type { PrimitiveNodeStatus } from "@/lib/primitive/process.ts";

/** Display metadata per lifecycle state: dot color, pill tone, human label. */
export const STATUS_META: Record<
  PrimitiveNodeStatus,
  { label: string; dot: string; pill: string; pulse: boolean }
> = {
  proposed: {
    label: "Proposed",
    dot: "bg-gray-400",
    pill: "border-gray-300 bg-gray-50 text-gray-700",
    pulse: false,
  },
  scheduled: {
    label: "Scheduled",
    dot: "bg-blue-500",
    pill: "border-blue-300 bg-blue-50 text-blue-800",
    pulse: false,
  },
  running: {
    label: "Running",
    dot: "bg-amber-500",
    pill: "border-amber-300 bg-amber-50 text-amber-800",
    pulse: true,
  },
  done: {
    label: "Done",
    dot: "bg-emerald-500",
    pill: "border-emerald-300 bg-emerald-50 text-emerald-800",
    pulse: false,
  },
  failed: {
    label: "Failed",
    dot: "bg-red-500",
    pill: "border-red-300 bg-red-50 text-red-800",
    pulse: false,
  },
  timeout: {
    label: "Timeout",
    dot: "bg-amber-600",
    pill: "border-amber-300 bg-amber-50 text-amber-800",
    pulse: false,
  },
  abandoned: {
    label: "Abandoned",
    dot: "bg-gray-400",
    pill: "border-gray-300 bg-gray-50 text-gray-500 line-through",
    pulse: false,
  },
};

/** Compact elapsed text: `340 ms`, `1.2 s`, `3 m 04 s`. */
export function formatElapsed(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "—";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  const minutes = Math.floor(seconds / 60);
  const rest = Math.floor(seconds % 60);
  return `${minutes} m ${String(rest).padStart(2, "0")} s`;
}

/** Shorten a long id for headers, keeping it recognizable. */
export function shortId(id: string, length = 8): string {
  return id.length > length ? id.slice(0, length) : id;
}
