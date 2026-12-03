import { useEffect } from "react";

import { beingStatusStreamUrl, fetchBeingStatus } from "@/lib/api/being.ts";
import { useBeingStore } from "@/lib/store/being.ts";
import type { BeingStatus } from "@/lib/wire/being.ts";

const RECONNECT_BASE_MS = 250;
const RECONNECT_MAX_MS = 8_000;
const POLL_FALLBACK_MS = 5_000;

/**
 * Live Being status for one session: snapshot, then `being.status` SSE from
 * `rev + 1`. Reconnects with backoff; on SSE error falls back to polling
 * `status` every 5 s (no polling while the stream is healthy).
 */
export function useBeingStatus(sessionId: string | null, enabled = true) {
  useEffect(() => {
    useBeingStore.getState().begin(sessionId);
    if (!sessionId || !enabled) return;

    let disposed = false;
    let source: EventSource | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let poller: ReturnType<typeof setInterval> | null = null;
    let retry = 0;

    const close = () => {
      source?.close();
      source = null;
    };

    const stopPolling = () => {
      if (poller) clearInterval(poller);
      poller = null;
    };

    const snapshot = async () => {
      try {
        const status = await fetchBeingStatus(sessionId);
        if (!disposed) useBeingStore.getState().applyStatus(status);
      } catch (error: unknown) {
        if (!disposed) {
          useBeingStore
            .getState()
            .setConnection("error", error instanceof Error ? error.message : "Status load failed.");
        }
      }
    };

    const startPolling = () => {
      stopPolling();
      poller = setInterval(() => {
        if (!disposed) void snapshot();
      }, POLL_FALLBACK_MS);
    };

    const open = () => {
      if (disposed) return;
      const state = useBeingStore.getState();
      state.setConnection(retry > 0 ? "reconnecting" : "connecting");
      const next = new EventSource(beingStatusStreamUrl(sessionId, state.statusRev + 1));
      source = next;

      next.onopen = () => {
        retry = 0;
        stopPolling();
        useBeingStore.getState().setConnection("live");
      };

      next.addEventListener("being.status", (message) => {
        try {
          const status = JSON.parse((message as MessageEvent<string>).data) as BeingStatus;
          if (typeof status.revision === "number") {
            useBeingStore.getState().applyStatus(status);
          }
        } catch {
          // Malformed frame: left to the next reconnect.
        }
      });

      next.onerror = () => {
        close();
        if (disposed) return;
        useBeingStore.getState().setConnection("reconnecting");
        startPolling();
        retry += 1;
        const delay = Math.min(RECONNECT_MAX_MS, RECONNECT_BASE_MS * 2 ** Math.min(retry, 5));
        timer = setTimeout(() => {
          if (!disposed) {
            void snapshot().finally(() => open());
          }
        }, delay);
      };
    };

    void snapshot().then(() => {
      if (!disposed) open();
    });

    return () => {
      disposed = true;
      close();
      stopPolling();
      if (timer) clearTimeout(timer);
    };
  }, [sessionId, enabled]);
}
