import type { Event, EventType } from "@/lib/wire/agentstream.ts";

/** The persisted event names, duplicated from the generated union for runtime use. */
const KNOWN_EVENT_TYPES = [
  "session.started",
  "session.ended",
  "turn.started",
  "turn.completed",
  "turn.failed",
  "pass.started",
  "pass.completed",
  "pass.failed",
  "pass.retry",
  "prompt.rendered",
  "llm.request",
  "llm.delta",
  "llm.response",
  "llm.error",
  "tool.call",
  "tool.result",
  "state.updated",
  "verification.registered",
  "verification.result",
  "internal.action",
  "internal.error",
  "agent.message",
  "user.message",
  "run.started",
  "run.tool_call",
  "run.tool_result",
  "run.completed",
  "run.failed",
  "run.cancelled",
  "primitive.graph_snapshot",
  "primitive.node_started",
  "primitive.node_finished",
  "primitive.edge_traffic",
  "primitive.revision",
] as const satisfies readonly EventType[];

/**
 * Prompt rows. `prompt.rendered` is the current name; `llm.prompt` is the
 * prompt event the log also renders, and the stream is subscribed to both.
 */
export const PROMPT_EVENT_TYPES = ["prompt.rendered", "llm.prompt"] as const;

/** Wire names the stream may carry, including ones newer than the union. */
export const EVENT_TYPES: readonly string[] = [...new Set<string>([...KNOWN_EVENT_TYPES, ...PROMPT_EVENT_TYPES])];

/** Whether a record carries prompt text or a prompt reference. */
export function isPromptEvent(event: Event): boolean {
  return (PROMPT_EVENT_TYPES as readonly string[]).includes(event.type);
}

export type JsonObject = Record<string, unknown>;

/** The payload as an object. Every event this core writes has an object payload. */
export function dataOf(event: Event): JsonObject {
  return event.data && typeof event.data === "object" && !Array.isArray(event.data)
    ? (event.data as JsonObject)
    : {};
}

export function str(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

export function num(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

export function bool(value: unknown): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

export function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

export function object(value: unknown): JsonObject {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as JsonObject) : {};
}

export function passOf(event: Event): string | undefined {
  return str(dataOf(event).pass);
}

export function callIdOf(event: Event): string | undefined {
  return str(dataOf(event).callId);
}

export function usageOf(event: Event): { tokensIn: number; tokensOut: number } | undefined {
  const usage = object(dataOf(event).usage);
  const tokensIn = num(usage.tokensIn);
  const tokensOut = num(usage.tokensOut);
  if (tokensIn === undefined && tokensOut === undefined) return undefined;
  return { tokensIn: tokensIn ?? 0, tokensOut: tokensOut ?? 0 };
}

const ERROR_TYPES: ReadonlySet<EventType> = new Set([
  "llm.error",
  "internal.error",
  "run.failed",
  "run.cancelled",
]);

/** Whether the record reports a failure. */
export function isErrorEvent(event: Event): boolean {
  if (ERROR_TYPES.has(event.type)) return true;
  if (event.type === "tool.result") return dataOf(event).ok === false;
  return false;
}

/** A compact one-line summary for the dock row. */
export function recordSummary(event: Event): string {
  const data = dataOf(event);
  if (isPromptEvent(event) && (event.type as string) !== "prompt.rendered") {
    return `${str(data.strategy) ?? str(data.pass) ?? "prompt"}${str(data.instanceId) ? ` · ${str(data.instanceId)}` : ""}${str(data.hash) ? ` · ${str(data.hash)?.slice(0, 12)}` : ""}`;
  }
  switch (event.type) {
    case "turn.started":
      return str(data.text) ?? str(data.userInput) ?? "turn started";
    case "turn.completed":
      return str(data.reply) ?? `turn · ${str(data.termination) ?? "done"}`;
    case "turn.failed":
      return str(data.error) ?? str(data.kind) ?? "turn failed";
    case "pass.started":
      return `${str(data.pass) ?? "pass"} · attempt ${num(data.attempt) ?? 1} started`;
    case "pass.completed":
      return `${str(data.pass) ?? "pass"} · attempt ${num(data.attempt) ?? 1} · ${str(data.finished) ?? "done"}`;
    case "pass.failed":
      return `${str(data.pass) ?? "pass"} · attempt ${num(data.attempt) ?? 1} · ${str(data.error) ?? "failed"}`;
    case "pass.retry":
      return `${str(data.pass) ?? "pass"} · retry ${num(data.attempt) ?? 0}→${num(data.nextAttempt) ?? 0} · ${str(data.reason) ?? ""}`.trim();
    case "session.started":
      return str(data.title) ?? `session ${event.sessionId.slice(0, 8)}`;
    case "session.ended":
      return str(data.reason) ?? "ended";
    case "user.message":
      return str(data.text) ?? str(data.userInput) ?? "";
    case "prompt.rendered":
      return `${str(data.strategy) ?? "prompt"} · ${str(data.hash) ?? ""} · ${num(data.messageCount) ?? 0} msgs`;
    case "llm.request": {
      // The attempt number rides on the request itself (`data.attempt`); a
      // retry is a second request row, not a separate attempt row.
      const attempt = num(data.attempt) ?? 1;
      const attemptSuffix = attempt > 1 ? ` · attempt ${attempt}` : "";
      return `${str(data.purpose) ?? "call"} · ${num(data.messageCount) ?? 0} msgs · ${num(data.toolCount) ?? 0} tools${event.model ? ` · ${event.model}` : ""}${attemptSuffix}`;
    }
    case "llm.delta":
      return str(data.text) ?? "";
    case "llm.response": {
      const text = str(data.text)?.trim() ?? "";
      const calls = list((data as { toolCalls?: unknown }).toolCalls);
      const snippet = text.slice(0, 80);
      if (snippet) return `${str(data.model) ?? ""} · ${num(data.latencyMs) ?? 0} ms · ${snippet}`;
      if (calls.length > 0) return `${str(data.model) ?? ""} · ${num(data.latencyMs) ?? 0} ms · (${calls.length} tool call${calls.length === 1 ? "" : "s"})`;
      return `${str(data.model) ?? ""} · ${num(data.latencyMs) ?? 0} ms · (empty)`;
    }
    case "llm.error":
      return `${str(data.kind) ?? "error"} · ${str(data.message) ?? ""}`;
    case "tool.call":
      return `${str(data.name) ?? "tool"} ${str(data.arguments) ?? ""}`;
    case "tool.result":
      return `${str(data.name) ?? "tool"} · ${data.ok === false ? "failed" : "ok"} · ${num(data.durationMs) ?? 0} ms`;
    case "state.updated":
      return `revision ${num(data.revision) ?? 0}`;
    case "verification.registered":
      return `${list(data.checks).length} checks`;
    case "verification.result":
      return `${str(data.label) ?? "check"} · ${data.pass === true ? "pass" : "fail"} · ${str(data.backend) ?? ""}`;
    case "internal.action":
      return `${str(data.component) ?? ""} · ${str(data.action) ?? ""} · ${data.ok === false ? "failed" : "ok"}`;
    case "internal.error":
      return `${str(data.component) ?? ""} · ${str(data.action) ?? ""} · ${str(data.message) ?? ""}`;
    case "agent.message":
      return str(data.text) ?? "";
    case "run.started":
      return str(data.text) ?? `run · ${str(data.loop) ?? "?"} · ${str(data.backend) ?? "?"}`;
    case "run.tool_call":
      return `tool ${str(data.toolCallId) ?? "call"}`;
    case "run.tool_result": {
      // `detail` carries the drain's tool verdict (current data: tool name,
      // denial reason) plus `output` — the exact `ToolResult.content` text
      // the loop appends to history, i.e. what the LLM sees next request.
      const detail = object(data.detail);
      const failed =
        data.ok === false || detail.is_error === true || detail.ok === false;
      const denied = data.denied === true || detail.denied === true || detail.reason !== undefined;
      const status = failed ? "failed" : denied ? "denied" : "ok";
      const name = str(detail.tool) ?? str(data.name) ?? "tool";
      const output = str(detail.output) ?? str(data.output) ?? "";
      const snippet = output.trim().slice(0, 80);
      return snippet ? `tool ${status} ${name} · ${snippet}` : `tool ${status} ${name}`;
    }
    case "run.completed":
      return `run · ${str(data.termination) ?? "done"} · ${num(data.durationMs) ?? 0} ms`;
    case "run.failed":
      return `run · ${str(data.error) ?? str(data.termination) ?? "failed"}`;
    case "run.cancelled":
      return `run · ${str(data.termination) ?? "cancelled"}`;
    default:
      return "";
  }
}

/** One line per record for copy-as-text. */
export function copyText(records: Event[]): string {
  return records
    .map((event) => `${event.seq}\t${event.type}\t${passOf(event) ?? "-"}\t${recordSummary(event)}`)
    .join("\n");
}

/** The exact request payload, pretty-printed. The viewer never re-truncates it. */
export function requestJson(event: Event): string {
  return JSON.stringify(event.data, null, 2);
}

/** Whether the record is a run tool call. Backend log data is unchanged. */
export function isRunToolCallEvent(event: Event): boolean {
  return event.type === "run.tool_call";
}

/** Whether the record is a run tool result. Backend log data is unchanged. */
export function isRunToolResultEvent(event: Event): boolean {
  return event.type === "run.tool_result";
}

/** The call correlation id shared by a `run.tool_call` and its `run.tool_result`. */
export function toolCallKeyOf(event: Event): string | undefined {
  if (!isRunToolCallEvent(event) && !isRunToolResultEvent(event)) return undefined;
  return str(dataOf(event).toolCallId);
}

export type CoalescedRow = { kind: "event"; event: Event } | { kind: "toolPair"; call: Event; result?: Event };

/**
 * UI-only coalescing: fold each `run.tool_call` with its matching
 * `run.tool_result` (same `toolCallId`) into one display row. The backend log
 * keeps both events; only the rendered list merges them. Order is preserved:
 * other rows never move, an unmatched call renders as a pending pair, and an
 * unmatched result renders as its own row.
 */
export function coalesceToolRows(rows: Event[]): CoalescedRow[] {
  const out: CoalescedRow[] = [];
  const pending = new Map<string, CoalescedRow & { kind: "toolPair" }>();
  for (const event of rows) {
    const key = toolCallKeyOf(event);
    if (key !== undefined && isRunToolCallEvent(event)) {
      // A duplicate call id never steals the earlier call's result slot;
      // the extra call renders on its own line.
      if (pending.has(key)) {
        out.push({ kind: "event", event });
        continue;
      }
      const pair: CoalescedRow & { kind: "toolPair" } = { kind: "toolPair", call: event };
      out.push(pair);
      pending.set(key, pair);
      continue;
    }
    if (key !== undefined && isRunToolResultEvent(event)) {
      const pair = pending.get(key);
      if (pair && !pair.result) {
        pair.result = event;
        pending.delete(key);
        continue;
      }
      out.push({ kind: "event", event });
      continue;
    }
    out.push({ kind: "event", event });
  }
  return out;
}

/** The current state of a coalesced tool call, for the status icon. */
export type ToolCallState = "running" | "ok" | "failed" | "denied";

export function toolPairState(result: Event | undefined): ToolCallState {
  if (!result) return "running";
  const data = dataOf(result);
  const detail = object(data.detail);
  if (detail.is_error === true || detail.ok === false || data.ok === false) return "failed";
  if (detail.denied === true || detail.reason !== undefined || data.denied === true) return "denied";
  return "ok";
}

/** One-line summary for a coalesced tool pair: the call plus its outcome. */
export function toolPairSummary(call: Event, result?: Event): string {
  const callDetail = object(dataOf(call).detail);
  const resultDetail = result ? object(dataOf(result).detail) : undefined;
  const name = (resultDetail ? str(resultDetail.tool) : undefined) ?? str(callDetail.name) ?? "tool";
  if (!result || !resultDetail) {
    const args = callDetail.args;
    const argsText = typeof args === "string" ? args : args !== undefined ? JSON.stringify(args) : "";
    const snippet = argsText.trim().slice(0, 60);
    return snippet ? `tool ${name} · running · ${snippet}` : `tool ${name} · running`;
  }
  const status = toolPairState(result);
  const output = str(resultDetail.output) ?? "";
  const snippet = output.trim().slice(0, 80);
  return snippet ? `tool ${status} ${name} · ${snippet}` : `tool ${status} ${name}`;
}

/** The model-visible output text carried by a `run.tool_result`, if any. */
export function toolResultOutputOf(result: Event): string | undefined {
  return str(object(dataOf(result).detail).output) ?? str(dataOf(result).output);
}

/** The internal tool log carried by a `run.tool_result` (`detail.log`), if any. */
export function toolResultLogOf(result: Event): string | undefined {
  const log = str(object(dataOf(result).detail).log) ?? str(dataOf(result).log);
  return log && log.trim() ? log : undefined;
}

/**
 * The result payload for display, with the `output` and `log` keys removed
 * from both the details and the top level — each gets its own box in the
 * expanded view instead of staying inline in the JSON. The event itself is
 * untouched.
 */
export function toolResultDataWithoutOutput(result: Event): JsonObject {
  const data = dataOf(result);
  const rest: JsonObject = {};
  for (const [key, value] of Object.entries(data)) {
    if (key === "output") continue;
    rest[key] = key === "detail" ? withoutOutputKey(object(value)) : value;
  }
  return rest;
}

function withoutOutputKey(detail: JsonObject): JsonObject {
  const rest: JsonObject = {};
  for (const [key, value] of Object.entries(detail)) {
    if (key !== "output" && key !== "log") rest[key] = value;
  }
  return rest;
}

export function clock(at: number): string {
  return new Date(at).toLocaleTimeString("en-GB", {
    hour12: false,
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}
