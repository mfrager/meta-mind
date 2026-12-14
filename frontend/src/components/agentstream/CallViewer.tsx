import {
  clock,
  dataOf,
  list,
  num,
  object,
  str,
  usageOf,
} from "@/lib/transcript/model.ts";
import { referenceOf } from "@/lib/transcript/prompt.ts";
import type { Event } from "@/lib/wire/agentstream.ts";

/**
 * The expanded `llm.request`: an accent-tinted header plus the prompt
 * messages as a series of boxes in one scrollable container. Prompt only —
 * no tabs and no other sections. Message boxes always read on white so the
 * text content stays legible on either row stripe.
 */
export function CallViewer({ request }: { request: Event }) {
  const data = dataOf(request);
  const messages = list(data.messages);
  const reference = referenceOf(data);
  const model = str(data.model);
  const purpose = str(data.purpose);

  return (
    <section data-call-viewer={request.seq} className="border-border mt-1 border-y">
      <div className="bg-azure-100 text-accent-foreground flex items-center gap-2 px-2 py-1 dark:bg-azure-950">
        <h3 className="font-mono text-xs">Prompt</h3>
        {model ? <span className="font-mono text-xs">{model}</span> : null}
        {purpose ? <span className="font-mono text-xs opacity-80">{purpose}</span> : null}
        <span className="font-mono text-xs opacity-80">
          {messages.length} {messages.length === 1 ? "message" : "messages"}
        </span>
      </div>
      <ol
        data-viewer-prompt
        data-prompt-source={reference ? "reference" : "inline"}
        className="max-h-96 space-y-2 overflow-auto p-2 text-xs"
      >
        {reference ? (
          <li className="text-muted-foreground flex flex-wrap gap-2 font-mono">
            <span>loaded by reference</span>
            <span data-prompt-ref={reference} className="text-foreground">
              {reference}
            </span>
          </li>
        ) : null}
        {messages.length === 0 ? (
          <li className="text-muted-foreground">No messages in this request.</li>
        ) : (
          messages.map((value, index) => {
            const message = object(value);
            const role = str(message.role) ?? "unknown";
            const content = str(message.content) ?? "";
            const calls = list(message.tool_calls);
            return (
              <li
                key={`${role}:${index}`}
                data-message-role={role}
                className="border-border border bg-white"
              >
                <p className="bg-accent flex flex-wrap gap-2 px-2 py-0.5 font-mono">
                  <span>{index + 1}</span>
                  <span className="uppercase">{role}</span>
                  {str(message.name) ? <span>name={str(message.name)}</span> : null}
                  {str(message.tool_call_id) ? <span>tool_call_id={str(message.tool_call_id)}</span> : null}
                </p>
                <div className="space-y-1 p-2">
                  {content ? (
                    <pre className="whitespace-pre-wrap break-words font-mono">{content}</pre>
                  ) : null}
                  {calls.map((value, callIndex) => {
                    const call = object(value);
                    return (
                      <div key={callIndex} className="border-l-2 border-azure-400 pl-2">
                        <p className="font-mono">tool call {str(call.name) ?? ""}</p>
                        <pre className="whitespace-pre-wrap break-words font-mono">
                          {str(call.arguments) ?? ""}
                        </pre>
                      </div>
                    );
                  })}
                </div>
              </li>
            );
          })
        )}
      </ol>
    </section>
  );
}

/**
 * The expanded `llm.response`: the matching response for one `llm.request`,
 * shown when the response row itself is expanded. Same transparent wrapper
 * as the request viewer so the row stripe shows through.
 */
export function ResponseViewer({ request, records }: { request: Event; records: Event[] }) {
  const callId = str(dataOf(request).callId);
  const response = callId
    ? records.find((event) => event.type === "llm.response" && str(dataOf(event).callId) === callId)
    : undefined;
  const error = callId
    ? records.find((event) => event.type === "llm.error" && str(dataOf(event).callId) === callId)
    : undefined;
  // The attempt number is an attribute of the request; a retry is a second
  // request row with its own call id.
  const attempt = num(dataOf(request).attempt) ?? 1;

  return (
    <section data-call-response={request.seq} className="border-border mt-1 border-y">
      <div className="bg-azure-100 text-accent-foreground flex items-center gap-2 px-2 py-1 dark:bg-azure-950">
        <h3 className="font-mono text-xs">Response</h3>
        <span className="text-muted-foreground font-mono text-xs">attempt {attempt}</span>
      </div>
      <div className="max-h-96 space-y-2 overflow-auto p-2 text-xs">
        {error ? (
          <div data-viewer-response className="space-y-1">
            <p className="text-red-700">{str(dataOf(error).kind) ?? "error"}</p>
            <pre className="whitespace-pre-wrap break-words font-mono">
              {str(dataOf(error).message) ?? ""}
            </pre>
          </div>
        ) : !response ? (
          <p data-viewer-response className="text-muted-foreground">
            No response yet. The live text is in the row above.
          </p>
        ) : (
          <ResponseBody response={response} />
        )}
      </div>
    </section>
  );
}

function ResponseBody({ response }: { response: Event }) {
  const data = dataOf(response);
  const usage = usageOf(response);
  const calls = list(data.toolCalls);
  return (
    <div data-viewer-response className="space-y-2">
      <p className="text-muted-foreground flex flex-wrap gap-2">
        <span>{str(data.model) ?? ""}</span>
        <span>finish={str(data.finishReason) ?? "unknown"}</span>
        {usage ? (
          <span>
            tokens {usage.tokensIn}/{usage.tokensOut}
          </span>
        ) : null}
        <span>{num(data.latencyMs) ?? 0} ms</span>
        <span>{clock(response.at)}</span>
      </p>
      <div data-response-section="content" className="border-border border bg-white">
        <p className="bg-accent flex flex-wrap gap-2 px-2 py-0.5 font-mono">
          <span>1</span>
          <span className="uppercase">content</span>
        </p>
        <div className="p-2">
          <pre data-viewer-content className="whitespace-pre-wrap break-words font-mono">
            {str(data.text) ?? "(empty)"}
          </pre>
        </div>
      </div>
      {str(data.reasoningText) ? (
        <div data-response-section="thinking" className="border-border border bg-white">
          <p className="bg-accent flex flex-wrap gap-2 px-2 py-0.5 font-mono">
            <span>2</span>
            <span className="uppercase">thinking</span>
          </p>
          <div className="p-2">
            <pre data-viewer-thinking className="whitespace-pre-wrap break-words font-mono">
              {str(data.reasoningText)}
            </pre>
          </div>
        </div>
      ) : null}
      {calls.length ? (
        <div data-response-section="tool calls" className="border-border border bg-white">
          <p className="bg-accent flex flex-wrap gap-2 px-2 py-0.5 font-mono">
            <span>3</span>
            <span className="uppercase">tool calls</span>
          </p>
          <div className="space-y-1 p-2">
            {calls.map((value, index) => {
              const call = object(value);
              return (
                <p key={index} className="font-mono">
                  {str(call.name) ?? ""} {str(call.arguments) ?? ""}
                </p>
              );
            })}
          </div>
        </div>
      ) : null}
    </div>
  );
}
