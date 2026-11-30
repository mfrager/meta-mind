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

const decoders = new Map<string, ToolDecoder>([[bashDecoder.tool, bashDecoder]]);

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
  const output = decoder.decodeOutput(result ? toolResultOutputOf(result) : undefined);
  if (input.length === 0 && output.length === 0) return undefined;
  return { tool, input, output };
}
