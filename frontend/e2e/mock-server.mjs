// A deterministic stand-in for mm-serve. It serves the retained routes and,
// on POST /api/turns, streams one complete action turn over SSE.
import { createServer } from "node:http";

const port = Number(process.env.MOCK_PORT ?? 8897);
const sessionId = "s-demo";
const clients = new Set();
let seq = 1;

const stored = [
  event(
    seq++,
    "session.started",
    { userId: "operator", title: "Demo session" },
    undefined,
  ),
];

function event(number, type, data, turnId = "t-demo") {
  return {
    v: 2,
    seq: number,
    id: `evt-${String(number).padStart(4, "0")}`,
    sessionId,
    ...(turnId ? { turnId } : {}),
    at: Date.now(),
    type,
    source: "mock",
    data,
  };
}

function tool(name, description, parameters) {
  return { name, description, parameters };
}

const tools = [
  tool("bash", "Run a shell command in the virtual environment.", {
    type: "object",
    properties: { command: { type: "string" } },
    required: ["command"],
  }),
];

function messages(pass) {
  return [
    {
      role: "system",
      content: `You are Metamind. FULL SYSTEM PROMPT for ${pass}.`,
    },
    { role: "system", content: "[STATE]\nrun=r-demo\nepoch_s=1700000000" },
    { role: "user", content: "Please set the topic to incident" },
  ];
}

function turnEvents() {
  let n = seq;
  const next = () => n++;
  const out = [
    event(next(), "run.started", {
      runId: "r-demo",
      loop: "yoagent",
      backend: "bashkit",
      text: "Please set the topic to incident",
    }),
    // A prompt loaded by reference: the text lives in the llm.request below.
    event(next(), "llm.prompt", {
      pass: "agent-loop",
      strategy: "agent.loop.v1",
      promptRef: "agent.loop.v1@process-hash",
    }),
    event(next(), "prompt.rendered", {
      pass: "agent-loop",
      strategy: "agent.loop.v1",
      hash: "process-hash",
      variables: { user_input: "Please set the topic to incident" },
      messageCount: 3,
    }),
    event(next(), "llm.request", {
      callId: "c-run",
      pass: "agent-loop",
      attempt: 1,
      round: 1,
      provider: "mock",
      purpose: "converse",
      model: "mock-small",
      messageCount: 3,
      toolCount: tools.length,
      messages: messages("agent loop"),
      tools,
    }),
    event(next(), "llm.response", {
      callId: "c-run",
      status: "ok",
      model: "mock-small",
      text: "Setting the topic.",
      toolCalls: [
        { id: "tc-1", name: "bash", arguments: '{"command":"echo incident"}' },
      ],
      usage: { tokensIn: 30, tokensOut: 12 },
      latencyMs: 35,
      finishReason: "tool_calls",
    }),
    event(next(), "run.tool_call", {
      runId: "r-demo",
      toolCallId: "tc-1",
      modelRequestId: "c-run",
      detail: { name: "bash", arguments: '{"command":"echo incident"}' },
    }),
    event(next(), "run.tool_result", {
      runId: "r-demo",
      toolCallId: "tc-1",
      modelRequestId: "c-run",
      ok: true,
      detail: { output: "incident\n" },
    }),
    event(next(), "llm.request", {
      callId: "c-run-2",
      pass: "agent-loop",
      attempt: 1,
      round: 2,
      provider: "mock",
      purpose: "converse",
      model: "mock-small",
      messageCount: 4,
      toolCount: tools.length,
      messages: messages("agent loop"),
      tools,
    }),
    event(next(), "llm.response", {
      callId: "c-run-2",
      status: "ok",
      model: "mock-small",
      text: "The topic is now incident.",
      toolCalls: [],
      usage: { tokensIn: 40, tokensOut: 17 },
      latencyMs: 20,
      finishReason: "stop",
    }),
    event(next(), "primitive.graph_snapshot", {
      graph: "g-demo",
      task: "task-demo",
      revisionRound: 0,
      nodes: [
        {
          node: "a",
          primitive: "prim-plan",
          request: "plan the incident review",
          state: "scheduled",
          needId: "need:1",
          rationale: "plan first",
        },
        {
          node: "b",
          primitive: "prim-exec",
          request: "summarize the incident timeline",
          state: "proposed",
          needId: "need:2",
          rationale: "then summarize",
        },
      ],
      edges: [{ from: "a", to: "b", channels: { result: true } }],
    }),
    event(next(), "primitive.node_started", {
      graph: "g-demo",
      node: "a",
      primitive: "prim-plan",
      request: "plan the incident review",
      needId: "need:1",
      rationale: "plan first",
      attempt: 1,
    }),
    event(next(), "primitive.node_finished", {
      graph: "g-demo",
      node: "a",
      status: "done",
      attempt: 1,
      summary: "plan ready",
      evidenceIds: [],
      elapsedMs: 40,
    }),
    event(next(), "primitive.node_started", {
      graph: "g-demo",
      node: "b",
      primitive: "prim-exec",
      request: "summarize the incident timeline",
      needId: "need:2",
      rationale: "then summarize",
      attempt: 1,
    }),
    event(next(), "primitive.node_finished", {
      graph: "g-demo",
      node: "b",
      status: "done",
      attempt: 1,
      summary: "timeline summarized",
      evidenceIds: [],
      elapsedMs: 25,
    }),
    event(next(), "run.completed", {
      runId: "r-demo",
      termination: "model_stop",
      reply: "The topic is now incident.",
      usage: { tokensIn: 40, tokensOut: 17 },
      durationMs: 80,
    }),
  ];
  seq = n;
  return out;
}

function json(response, status, body) {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(body));
}

function sseFrame(response, record) {
  response.write(
    `id: ${record.seq}\nevent: ${record.type}\ndata: ${JSON.stringify(record)}\n\n`,
  );
}

function broadcast(record) {
  for (const response of clients) sseFrame(response, record);
}

const server = createServer((request, response) => {
  const url = new URL(request.url ?? "/", `http://127.0.0.1:${port}`);

  if (request.method === "GET" && url.pathname === "/api/health") {
    json(response, 200, {
      status: "ok",
      version: "mock",
      dataDir: "/tmp/mm-mock",
      sessions: 1,
      turnsStarted: 1,
      turnsCompleted: 1,
      turnsFailed: 0,
      runsStarted: 1,
      runsCompleted: 1,
      runsFailed: 0,
    });
    return;
  }

  if (request.method === "GET" && url.pathname === "/api/sessions") {
    json(response, 200, {
      sessions: [
        {
          sessionId,
          userId: "operator",
          title: "Demo session",
          createdAt: Date.now() - 1_000,
          lastSeq: seq - 1,
          updatedAt: Date.now(),
        },
      ],
    });
    return;
  }

  if (
    request.method === "GET" &&
    url.pathname === `/api/agentstream/sessions/${sessionId}/events`
  ) {
    const from = Number(url.searchParams.get("from") ?? "1");
    const limit = Number(url.searchParams.get("limit") ?? "500");
    const events = stored
      .filter((record) => record.seq >= from)
      .slice(0, limit);
    json(response, 200, {
      sessionId,
      from,
      next: events.length ? (events.at(-1)?.seq ?? from) + 1 : from,
      events,
    });
    return;
  }

  if (
    request.method === "GET" &&
    url.pathname === `/api/agentstream/sessions/${sessionId}/stream`
  ) {
    const from = Number(url.searchParams.get("from") ?? "1");
    response.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
      connection: "keep-alive",
    });
    response.write(": connected\n\n");
    for (const record of stored.filter((entry) => entry.seq >= from))
      sseFrame(response, record);
    clients.add(response);
    request.on("close", () => clients.delete(response));
    return;
  }

  if (request.method === "POST" && url.pathname === "/api/turns") {
    let body = "";
    request.on("data", (chunk) => {
      body += chunk;
    });
    request.on("end", () => {
      let text = "Please set the topic to incident";
      try {
        text = JSON.parse(body).text ?? text;
      } catch {
        // Keep the default prompt.
      }
      json(response, 202, { sessionId, turnId: "t-demo", seq: seq });
      const events = turnEvents();
      for (const record of events) {
        stored.push(record);
        setTimeout(() => broadcast(record), 15);
      }
      void text;
    });
    return;
  }

  json(response, 404, { message: "not found" });
});

server.listen(port, "127.0.0.1", () => {
  console.log(`mock mm-serve on http://127.0.0.1:${port}`);
});
