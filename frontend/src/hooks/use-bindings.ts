import { useEffect, useState } from "react";

import { fetchBindings } from "@/lib/api/bindings.ts";

export type BindingsState = {
  /** Raw contract ids, e.g. `tools.execute`. */
  bindings: string[];
  /** Linked UI parts the server says are live. */
  components: string[];
  /** Live event names, e.g. `primitive.*` when `heelo` is on. */
  events: string[];
  /** True when `primitive.*` events are live. */
  hasPrimitive: boolean;
  /** True once the first fetch settles (good or bad). */
  loaded: boolean;
  /** Fetch failure, if any. */
  error: string | null;
};

const EMPTY: BindingsState = {
  bindings: [],
  components: [],
  events: [],
  hasPrimitive: false,
  loaded: false,
  error: null,
};

/**
 * Live binding set from `GET /api/bindings`.
 * Core parts mount always. Primitive parts mount only when
 * `hasPrimitive` is true. Saved views with missing data show a plain
 * note instead of the missing part.
 */
export function useBindings(enabled = true): BindingsState {
  const [state, setState] = useState<BindingsState>(EMPTY);

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    fetchBindings()
      .then((set) => {
        if (!alive) return;
        setState({
          bindings: set.bindings,
          components: set.components,
          events: set.events,
          hasPrimitive: set.hasPrimitive,
          loaded: true,
          error: null,
        });
      })
      .catch((cause: unknown) => {
        if (!alive) return;
        setState({
          ...EMPTY,
          loaded: true,
          error: cause instanceof Error ? cause.message : "Bindings load failed.",
        });
      });
    return () => {
      alive = false;
    };
  }, [enabled]);

  return state;
}
