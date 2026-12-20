import { fetchJson } from "@/lib/api/client.ts";

/** Live plugin binding set. The UI mounts linked parts from this set. */
export type BindingSet = {
  bindings: string[];
  components: string[];
  events: string[];
  hasPrimitive: boolean;
  heeloLive: boolean;
  harnessRev: number;
  vfsBindings: string[];
};

/** Fetch the live binding set. Core parts mount always; `primitive.*` parts mount only when `hasPrimitive` is true. */
export function fetchBindings(): Promise<BindingSet> {
  return fetchJson<BindingSet>("/api/bindings");
}
