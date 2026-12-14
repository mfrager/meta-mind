import type { Event } from "@/lib/wire/agentstream.ts";

import { dataOf, num, object, str, toolResultOutputOf, type JsonObject } from "./model.ts";

/**
 * Tool decoders turn a tool's raw input/output data into nicely structured UI
 * sections. The backend log is untouched: decoders only reshape what the
 * expanded log row shows. Tools without a decoder keep the raw data boxes.
 */
export interface DecodedSection {
  /** Stable key for rendering. */
  id: string;
  /** Small caption above the box. */
  label: string;
  /** The box content. */
  text: string;
  /** Error tone for the caption (e.g. stderr). */
  tone?: "error";
}

export interface ToolDecode {
  tool: string;
  input: DecodedSection[];
  output: DecodedSection[];
}

interface ToolDecoder {
  readonly tool: string;
  decodeInput(detail: JsonObject): DecodedSection[];
  decodeOutput(output: string | undefined): DecodedSection[];
}

/** The `bash` tool: `{command, cwd?, timeout_ms?}` in, structured stdout out. */
const bashDecoder: ToolDecoder = {
  tool: "bash",
  decodeInput(detail) {
    const sections: DecodedSection[] = [];
    const args = detail.args;
    if (typeof args === "string") {
      if (args.trim()) sections.push({ id: "command", label: "command", text: args });
      return sections;
    }
    const params = object(args);
    const command = str(params.command);
    if (command && command.trim()) sections.push({ id: "command", label: "command", text: command });
    const cwd = str(params.cwd);
    if (cwd) sections.push({ id: "cwd", label: "working directory", text: cwd });
    return sections;
  },
  decodeOutput(output) {
    if (!output || !output.trim()) return [];
    // Successful results are the pretty-printed payload JSON; failed ones
    // append an `\nerror: …` line after it. Parse the JSON object span.
    const start = output.indexOf("{");
    const end = output.lastIndexOf("}");
    if (start < 0 || end <= start) return [];
    let parsed: unknown;
    try {
      parsed = JSON.parse(output.slice(start, end + 1));
    } catch {
      return [];
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return [];
    const payload = parsed as JsonObject;
    if (typeof payload.stdout !== "string") return [];
    const sections: DecodedSection[] = [
      {
        id: "stdout",
        label: "stdout",
        text: payload.stdout || "(no output)",
      },
    ];
    const stderr = str(payload.stderr) ?? "";
    if (stderr.trim()) sections.push({ id: "stderr", label: "stderr", text: stderr, tone: "error" });
    const exitStatus = num(payload.exit_status);
    if (exitStatus !== undefined) {
      sections.push({ id: "exit-status", label: "exit status", text: String(exitStatus) });
    }
    const truncated = object(payload.truncated);
    if (truncated.truncated === true) {
      sections.push({
        id: "truncation",
        label: "truncated",
        text: `kept ${num(truncated.bytes_kept) ?? 0} of ${num(truncated.bytes_total) ?? 0} bytes inline`,
      });
    }
    return sections;
  },
};

const PREVIEW_LIMIT = 2048;

/** Truncated preview in the stewardship style (`… +N chars`). */
function preview(text: string, limit = PREVIEW_LIMIT): string {
  if (text.length <= limit) return text;
  return `${text.slice(0, limit)}\n… +${text.length - limit} chars`;
}

function pretty(value: unknown, limit = PREVIEW_LIMIT): string {
  const text = typeof value === "string" ? value : JSON.stringify(value ?? {}, null, 2) ?? "{}";
  return preview(text, limit);
}

/** Parses the model-visible output JSON; `undefined` when unstructured. */
function parseOutput(output: string | undefined): JsonObject | undefined {
  if (!output || !output.trim()) return undefined;
  try {
    const parsed: unknown = JSON.parse(output);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return undefined;
    return parsed as JsonObject;
  } catch {
    return undefined;
  }
}

function errorSection(text: string): DecodedSection {
  return { id: "error", label: "error", text, tone: "error" };
}

function shortLabel(iri: string): string {
  const hash = iri.split("#").pop() ?? iri;
  const slash = hash.split("/").pop() ?? hash;
  const colon = slash.split(":").pop() ?? slash;
  return colon || iri;
}

function shortId(id: string): string {
  if (id.length <= 12) return id;
  return `${id.slice(0, 4)}…${id.slice(-4)}`;
}

function renderTriple(triple: unknown): string | undefined {
  const params = object(triple);
  const subject = str(params.subject);
  const predicate = str(params.predicate);
  if (!subject || !predicate) return undefined;
  const raw = params.object;
  let objectText: string | undefined;
  if (typeof raw === "string") objectText = raw;
  else if (raw && typeof raw === "object" && !Array.isArray(raw)) {
    const iri = str((raw as JsonObject).iri);
    if (iri) objectText = iri;
  }
  if (objectText === undefined) return undefined;
  return `${subject} ${predicate} ${objectText}`;
}

/** `context {area, operation, input} → RDF/XML`. */
const contextDecoder: ToolDecoder = {
  tool: "context",
  decodeInput(detail) {
    const params = object(detail.args);
    const sections: DecodedSection[] = [];
    const area = str(params.area);
    const operation = str(params.operation);
    if (area) sections.push({ id: "area", label: "area", text: area });
    if (operation) sections.push({ id: "operation", label: "operation", text: operation });
    const input = object(params.input);
    const purpose =
      str(input.purpose) ?? str(input.query) ?? str(input.text) ?? str(input.goal);
    if (purpose) sections.push({ id: "purpose", label: "purpose", text: purpose });
    const memoryType = str(input.memory_type) ?? str(input.memoryType);
    if (memoryType) sections.push({ id: "memory-type", label: "memory type", text: memoryType });
    const goal = str(input.goal);
    if (goal && goal !== purpose) sections.push({ id: "goal", label: "goal", text: goal });
    const related = input.related;
    if (Array.isArray(related)) {
      const lines = related.filter((entry): entry is string => typeof entry === "string");
      if (lines.length > 0) {
        sections.push({ id: "related", label: "related", text: lines.join("\n") });
      }
    }
    return sections;
  },
  decodeOutput(output) {
    const parsed = parseOutput(output);
    if (!parsed) return [];
    const error = str(parsed.error);
    if (error) return [errorSection(error)];
    const xml = str(parsed.rdf_xml);
    if (typeof xml !== "string") return [];
    const elements = (xml.match(/<[A-Za-z]/g) ?? []).length;
    return [{ id: "rdf_xml", label: "rdf_xml", text: `${elements} elements\n${preview(xml)}` }];
  },
};

/** `invoke {capability, input} → result`. */
const invokeDecoder: ToolDecoder = {
  tool: "invoke",
  decodeInput(detail) {
    const params = object(detail.args);
    const sections: DecodedSection[] = [];
    const capability = str(params.capability);
    if (capability) sections.push({ id: "capability", label: "capability", text: capability });
    if (params.input !== undefined) {
      sections.push({ id: "input", label: "input", text: pretty(params.input) });
    } else {
      sections.push({ id: "input", label: "input", text: "{}" });
    }
    return sections;
  },
  decodeOutput(output) {
    const parsed = parseOutput(output);
    if (!parsed) {
      if (output && output.trim()) {
        const text = output.trim();
        if (/timed out|unknown capability/i.test(text)) return [errorSection(text)];
      }
      return [];
    }
    const error = str(parsed.error);
    if (error) return [errorSection(error)];
    return [{ id: "result", label: "result", text: pretty(parsed) }];
  },
};

/** `graph {operation, graph, data} → read/write result`. */
const graphDecoder: ToolDecoder = {
  tool: "graph",
  decodeInput(detail) {
    const params = object(detail.args);
    const sections: DecodedSection[] = [];
    const operation = str(params.operation);
    if (operation) sections.push({ id: "operation", label: "operation", text: operation });
    const graph = str(params.graph);
    if (graph) sections.push({ id: "graph", label: "graph", text: `${shortLabel(graph)} (${graph})` });
    const data = object(params.data);
    const triples = Array.isArray(data.triples) ? data.triples : undefined;
    if (operation === "write" && triples) {
      const lines = triples.map(renderTriple).filter((line): line is string => line !== undefined);
      const shown = lines.slice(0, 10).join("\n");
      const extra = lines.length > 10 ? `\n+${lines.length - 10} more` : "";
      if (lines.length > 0) {
        sections.push({ id: "triples", label: "triples", text: `${shown}${extra}` });
      }
    }
    return sections;
  },
  decodeOutput(output) {
    const parsed = parseOutput(output);
    if (!parsed) return [];
    const error = str(parsed.error);
    if (error) return [errorSection(error)];
    if (typeof parsed.inserted === "number") {
      const graph = str(parsed.graph) ?? "graph";
      return [{ id: "inserted", label: "inserted", text: `${parsed.inserted} quads into ${graph}` }];
    }
    const sections: DecodedSection[] = [];
    if (typeof parsed.quads === "number") {
      const suffix = parsed.truncated === true ? " · truncated" : "";
      sections.push({ id: "quads", label: "quads", text: `${parsed.quads} quads${suffix}` });
    }
    if (Array.isArray(parsed.triples)) {
      const lines = (parsed.triples as unknown[])
        .map((entry) => (typeof entry === "string" ? entry : undefined))
        .filter((line): line is string => line !== undefined);
      const shown = lines.slice(0, 20).join("\n");
      const extra = lines.length > 20 ? `\n+${lines.length - 20} more` : "";
      if (lines.length > 0) sections.push({ id: "triples", label: "triples", text: `${shown}${extra}` });
    }
    return sections;
  },
};

/** `topic.refresh {} → new topic`. */
const topicRefreshDecoder: ToolDecoder = {
  tool: "topic.refresh",
  decodeInput() {
    return [];
  },
  decodeOutput(output) {
    const parsed = parseOutput(output);
    if (!parsed) return [];
    const error = str(parsed.error);
    if (error) return [errorSection(error)];
    if (parsed.topic === undefined && parsed.previous === undefined) return [];
    const topic = typeof parsed.topic === "string" ? parsed.topic : "";
    const previous = typeof parsed.previous === "string" ? parsed.previous : undefined;
    if (previous !== undefined && previous !== topic) {
      return [{ id: "topic", label: "topic", text: `${previous} → ${topic}` }];
    }
    return [{ id: "topic", label: "topic", text: `${topic} (unchanged)` }];
  },
};

/** `agent {operation, ...} → session lifecycle result`. */
const agentDecoder: ToolDecoder = {
  tool: "agent",
  decodeInput(detail) {
    const params = object(detail.args);
    const sections: DecodedSection[] = [];
    const operation = str(params.operation);
    if (operation) sections.push({ id: "operation", label: "operation", text: operation });
    if (operation === "create") {
      const purpose = str(params.purpose);
      if (purpose) sections.push({ id: "purpose", label: "purpose", text: purpose });
      const engine = str(params.engine);
      if (engine) sections.push({ id: "engine", label: "engine", text: engine });
      const budget = str(params.budget);
      if (budget && budget !== "default") sections.push({ id: "budget", label: "budget", text: budget });
    } else if (operation) {
      const session = str(params.session);
      if (session) sections.push({ id: "session", label: "session", text: shortId(session) });
      if (operation === "steer") {
        const input = params.input;
        const directive =
          (input && typeof input === "object" && !Array.isArray(input)
            ? str((input as JsonObject).directive)
            : undefined) ?? (typeof input === "string" ? input : undefined);
        if (directive) sections.push({ id: "directive", label: "directive", text: directive });
      }
      if (operation === "submit" && params.input !== undefined) {
        sections.push({ id: "input", label: "input", text: pretty(params.input) });
      }
    }
    return sections;
  },
  decodeOutput(output) {
    const parsed = parseOutput(output);
    if (!parsed) return [];
    const error = str(parsed.error);
    if (error) return [errorSection(error)];
    if (parsed.session === undefined) return [];
    const sections: DecodedSection[] = [];
    const state = str(parsed.state);
    if (state) sections.push({ id: "state", label: "state", text: state });
    const purpose = str(parsed.purpose);
    if (purpose) sections.push({ id: "purpose", label: "purpose", text: purpose });
    const engine = str(parsed.engine);
    const budget = str(parsed.budget);
    if (engine || budget) {
      sections.push({
        id: "engine-budget",
        label: "engine/budget",
        text: `${engine ?? "?"} / ${budget ?? "?"}`,
      });
    }
    const directives = Array.isArray(parsed.directives) ? parsed.directives.length : undefined;
    const submissions = Array.isArray(parsed.submissions) ? parsed.submissions.length : undefined;
    if (directives !== undefined || submissions !== undefined) {
      sections.push({
        id: "counts",
        label: "directives/submissions",
        text: `${directives ?? 0} directives · ${submissions ?? 0} submissions`,
      });
    }
    return sections;
  },
};

/** `system {operation} → status result`. */
const systemDecoder: ToolDecoder = {
  tool: "system",
  decodeInput(detail) {
    const params = object(detail.args);
    const sections: DecodedSection[] = [];
    const operation = str(params.operation);
    if (operation) sections.push({ id: "operation", label: "operation", text: operation });
    const module = str(params.module);
    if (module) sections.push({ id: "module", label: "module", text: module });
    return sections;
  },
  decodeOutput(output) {
    const parsed = parseOutput(output);
    if (!parsed) return [];
    const error = str(parsed.error);
    if (error) return [errorSection(error)];
    if (Array.isArray(parsed.capabilities)) {
      const entries = (parsed.capabilities as unknown[])
        .map((entry) => {
          const params = object(entry);
          const capability = str(params.capability);
          const owner = str(params.owner);
          if (!capability) return undefined;
          return owner ? `${capability} (${owner})` : capability;
        })
        .filter((line): line is string => line !== undefined);
      const shown = entries.slice(0, 20).join("\n");
      const extra = entries.length > 20 ? `\n+${entries.length - 20} more` : "";
      return [
        {
          id: "capabilities",
          label: "capabilities",
          text: `${entries.length} capabilities${entries.length > 0 ? `\n${shown}${extra}` : ""}`,
        },
      ];
    }
    if (Array.isArray(parsed.modules)) {
      const lines = (parsed.modules as unknown[])
        .map((entry) => {
          const params = object(entry);
          const id = str(params.id);
          const state = str(params.state);
          if (!id) return undefined;
          return `${id}: ${state ?? "?"}`;
        })
        .filter((line): line is string => line !== undefined);
      if (lines.length > 0) return [{ id: "modules", label: "modules", text: lines.join("\n") }];
      return [];
    }
    return [];
  },
};

const decoders = new Map<string, ToolDecoder>([
  [bashDecoder.tool, bashDecoder],
  // Phase 1 substrate decoders stay as read-only history for old logs:
  // the Phase 2 model spec is `bash`-only, so new turns never emit
  // direct `context`/`invoke`/… tool calls (only `bash` with the shell
  // CLIs below).
  [contextDecoder.tool, contextDecoder],
  [invokeDecoder.tool, invokeDecoder],
  [graphDecoder.tool, graphDecoder],
  [topicRefreshDecoder.tool, topicRefreshDecoder],
  [agentDecoder.tool, agentDecoder],
  [systemDecoder.tool, systemDecoder],
]);

/**
 * Phase 2 shell-CLI output decoders (same `DecodedSection[]` shape).
 *
 * The model spec is `bash`-only: `being …` / `playbook …` / `harness …`
 * run through `bash`, and the router JSON comes back as the tool output.
 * These decoders reshape that JSON; anything unparseable returns `[]` so
 * the row keeps the raw fallback boxes.
 */
function cliHead(command: string): string {
  return command.trim().split(/\s+/)[0] ?? "";
}

export function isShellCliCommand(command: string): boolean {
  const head = cliHead(command);
  return head === "being" || head === "playbook" || head === "harness";
}

function bashCommandOf(detail: JsonObject): string | undefined {
  const args = detail.args;
  if (typeof args === "string") return args;
  const command = str(object(args).command);
  return command ?? undefined;
}

function decodeCliOutput(command: string, output: string | undefined): DecodedSection[] {
  const parsed = parseOutput(output);
  if (!parsed) {
    if (output && output.trim()) {
      const text = output.trim();
      if (/denied|requires approval|unavailable|retired|requires --confirm/i.test(text))
        return [errorSection(text)];
    }
    return [];
  }
  const error = str(parsed.error);
  if (error) return [errorSection(error)];
  const words = command.trim().split(/\s+/);
  const head = words[0] ?? "";
  const sub = words[1] ?? "";
  if (head === "harness") {
    const clis = Array.isArray(parsed.clis) ? (parsed.clis as unknown[]).join(", ") : undefined;
    const surface = str(parsed.surface);
    const lines: string[] = [];
    if (surface) lines.push(`surface: ${surface}`);
    if (clis) lines.push(`clis: ${clis}`);
    if (lines.length > 0) return [{ id: "harness", label: "harness", text: lines.join("\n") }];
    return [{ id: "result", label: "result", text: pretty(parsed) }];
  }
  if (head === "playbook") {
    if (sub === "consult" && Array.isArray(parsed.entries)) {
      const names = (parsed.entries as unknown[])
        .map((entry) => str(object(entry).name))
        .filter((name): name is string => !!name);
      const count = num(parsed.count) ?? names.length;
      const shown = names.slice(0, 20).join("\n");
      const extra = names.length > 20 ? `\n+${names.length - 20} more` : "";
      return [
        {
          id: "entries",
          label: "entries",
          text: `${count} entries${names.length > 0 ? `\n${shown}${extra}` : ""}`,
        },
      ];
    }
    if (sub === "inspect") {
      const name = str(parsed.name);
      const capability = str(parsed.capability);
      if (name || capability) {
        const lines = [
          name ? `name: ${name}` : undefined,
          capability ? `capability: ${capability}` : undefined,
        ].filter((line): line is string => !!line);
        return [{ id: "entry", label: "entry", text: lines.join("\n") }];
      }
      return [{ id: "result", label: "result", text: pretty(parsed) }];
    }
    if (sub === "propose") {
      const verdict = str(parsed.verdict);
      const published = parsed.published;
      if (verdict !== undefined || typeof published === "boolean") {
        const lines = [
          verdict ? `verdict: ${verdict}` : undefined,
          typeof published === "boolean" ? `published: ${published}` : undefined,
        ].filter((line): line is string => !!line);
        return [{ id: "propose", label: "propose", text: lines.join("\n") }];
      }
    }
    return [{ id: "result", label: "result", text: pretty(parsed) }];
  }
  // `being <op> …`: the payload is the substrate result JSON.
  return [{ id: "result", label: `being ${sub}`, text: pretty(parsed) }];
}

/** Look up the decoder for a tool name, if one exists. */
export function decoderFor(tool: string): Pick<ToolDecoder, "tool"> | undefined {
  return decoders.get(tool);
}

/**
 * Decode a `run.tool_call` (and its optional `run.tool_result`) into
 * structured sections. Returns `undefined` when the tool has no decoder or
 * nothing decodable, so the row falls back to the raw data boxes.
 */
export function decodeToolCall(call: Event, result?: Event): ToolDecode | undefined {
  const callDetail = object(dataOf(call).detail);
  const resultDetail = result ? object(dataOf(result).detail) : undefined;
  const tool =
    str(callDetail.name) ?? (resultDetail ? str(resultDetail.tool) : undefined) ?? "tool";
  const decoder = decoders.get(tool);
  if (!decoder) return undefined;
  const input = decoder.decodeInput(callDetail);
  const rawOutput = result ? toolResultOutputOf(result) : undefined;
  // Phase 2: `bash` carrying a shell CLI decodes the router JSON with the
  // CLI-output decoders; plain shell output keeps the stdout decoder.
  if (tool === "bash") {
    const command = bashCommandOf(callDetail);
    if (command && isShellCliCommand(command)) {
      input.push({ id: "shell-cli", label: "shell cli", text: cliHead(command) });
      const cliOutput = decodeCliOutput(command, rawOutput);
      if (cliOutput.length > 0) return { tool, input, output: cliOutput };
      // Unparseable CLI output keeps the raw fallback boxes, not a
      // second-guess: fall through to the stdout decoder below.
    }
  }
  const output = decoder.decodeOutput(rawOutput);
  if (input.length === 0 && output.length === 0) return undefined;
  return { tool, input, output };
}
