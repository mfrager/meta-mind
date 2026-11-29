import type { Event } from "@/lib/wire/agentstream.ts";
import { dataOf, list, object, passOf, str } from "@/lib/transcript/model.ts";

/** One prompt message, as it appears in a log record or a resolved request. */
export type PromptMessage = { role: string; content: string };

/** What the log renders for a prompt row. */
export type PromptView = {
  /** The complete prompt text. Never truncated. */
  text: string;
  /** Whether the text came from a reference (another record) instead of this one. */
  byReference: boolean;
  /** The reference that identifies the prompt (instance id, hash, or path). */
  reference: string | null;
  /** How many messages the prompt has. */
  messageCount: number;
};

/**
 * Read the full prompt for a prompt row (`prompt.rendered`, `llm.prompt`).
 *
 * A record either carries the text inline or — when the prompt is loaded by
 * reference — only the instance id/hash, with the text living in the matching
 * `llm.request`. Both cases return the complete text so the collapsed row can
 * show it without expanding anything.
 */
export function promptView(event: Event, records: Event[]): PromptView {
  const data = dataOf(event);
  const request = requestFor(event, records);
  const reference = referenceOf(data) ?? (request ? referenceOf(dataOf(request)) : null);

  const inline = inlineMessages(data);
  if (inline.length > 0) {
    return { text: renderPrompt(inline), byReference: false, reference, messageCount: inline.length };
  }

  const resolved = request ? messagesOf(dataOf(request)) : [];
  return {
    text: renderPrompt(resolved),
    byReference: Boolean(reference || resolved.length > 0),
    reference,
    messageCount: resolved.length,
  };
}

/** Every prompt message in a record's payload, in order. */
export function inlineMessages(data: Record<string, unknown>): PromptMessage[] {
  const messages = messagesOf(data);
  if (messages.length > 0) return messages;
  const prompt = data.prompt;
  if (typeof prompt === "string") return prompt ? [{ role: "prompt", content: prompt }] : [];
  if (prompt && typeof prompt === "object") {
    const nested = messagesOf(object(prompt));
    if (nested.length > 0) return nested;
    const text = str(object(prompt).text) ?? str(object(prompt).content);
    if (text) return [{ role: "prompt", content: text }];
  }
  for (const key of ["text", "content", "fullPrompt", "promptText", "system", "template"]) {
    const text = str(data[key]);
    if (text) return [{ role: "prompt", content: text }];
  }
  return [];
}

/** The reference that points at a prompt, if the record has one. */
export function referenceOf(data: Record<string, unknown>): string | null {
  const explicit = data.promptRef ?? data.ref ?? data.reference;
  if (typeof explicit === "string" && explicit) return explicit;
  if (explicit && typeof explicit === "object") {
    const ref = object(explicit);
    const label = str(ref.instanceId) ?? str(ref.id) ?? str(ref.hash) ?? str(ref.path);
    if (label) return label;
  }
  const instanceId = str(data.promptInstanceId) ?? str(data.instanceId);
  const hash = str(data.promptHash) ?? str(data.hash);
  if (instanceId && hash) return `${instanceId} · ${hash}`;
  return instanceId ?? hash ?? null;
}

function messagesOf(data: Record<string, unknown>): PromptMessage[] {
  return list(data.messages)
    .map((value) => {
      const message = object(value);
      const role = str(message.role) ?? "unknown";
      const content = str(message.content) ?? "";
      return { role, content };
    })
    .filter((message) => message.content.length > 0);
}

/** The request that carries this prompt: same turn, same pass, nearest after. */
function requestFor(event: Event, records: Event[]): Event | undefined {
  const pass = passOf(event);
  const sameTurn = records.filter(
    (entry) => entry.type === "llm.request" && entry.turnId === event.turnId && entry.seq >= event.seq,
  );
  const scoped = pass ? sameTurn.filter((entry) => passOf(entry) === pass) : sameTurn;
  return (scoped.length > 0 ? scoped : sameTurn)[0];
}

function renderPrompt(messages: PromptMessage[]): string {
  if (messages.length === 0) return "";
  if (messages.length === 1 && messages[0]?.role === "prompt") return messages[0].content;
  return messages.map((message) => `[${message.role}]\n${message.content}`).join("\n\n");
}
