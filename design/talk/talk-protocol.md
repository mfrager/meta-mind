# Talk Protocol (Unified Chat and Turn Protocol)

**Status:** Proposed v1  
**Scope:** Protocol between Talk clients and `talkd`  
**Canonical profile:** `X-Talk-Protocol: 1`  
**Compatible profiles:** OpenAI Chat Completions, Voice Chat HTTP Protocol (VCHP) v1, and native Talk v1

This document defines one Talk protocol that contains the current native turn API, the OpenAI-compatible facade used by the Chabeau TUI, and the proposed VCHP contract. All profiles use one turn engine and one event model. A profile changes only the wire names and fields that a legacy client expects.

The implementation design remains in `talk_instance_design.md`. The VCHP source contract remains in `backend-protocol.md`. This document is the target protocol contract for both.

## 1. Goals and non-goals

Goals:

- One turn model for streaming, complete responses, tool calls, cancellation, replay, and errors.
- A stock Chabeau TUI can keep using `/v1/chat/completions` and `/v1/models` without a fork.
- Native Talk clients can keep using sessions, detached turns, SSE replay, and `DELETE` cancellation.
- A VCHP client can use the same backend with request IDs, correlation, strict SSE lifecycle, idempotency, and cancellation by request ID.
- Server-side tools stay internal. Clients that do not support tool events still get correct text.
- Conversation context is explicit. A request either carries its full history or uses a stored session. The server does not mix the two.

Non-goals for v1:

- Client-supplied tools, tool results, audio, images, or synthesized speech.
- Multiple assistant choices.
- Remote multi-user accounts. Remote access must use TLS and authentication.
- Replacing the Chabeau client. Chabeau uses the OpenAI profile.

## 2. One semantic model

A **turn** is one user request plus all model and tool steps until one terminal event. A turn has three correlation IDs:

| ID | Owner | Meaning |
|---|---|---|
| `request_id` | Client or server | Logical request. Stable across retries of the same request. |
| `session_id` | Client or server | Conversation container. Used for stored history and transcripts. |
| `turn_id` | Server, or client when supplied | One execution of one user request. Unique per turn. |

All IDs are lowercase ULIDs. If the client omits an ID, the server generates it and returns it in the response. If the client supplies an ID, the server uses it unless it conflicts with an existing live or retained turn.

For VCHP, `response_id` is the canonical `turn_id`. One Talk turn has one client-visible response, even when the internal agent loop calls the model more than once.

### 2.1 History ownership

The request controls where history comes from:

| Input field | History owner | Server behavior |
|---|---|---|
| `messages` | Client | Build the prompt from `messages` only. Do not use stored messages as prompt context. The final message must be `user`. |
| `message` | Server | Load recent history from `session_id` and append `message`. The session must exist. |

A request has exactly one of `messages` or `message`. Sending both is `400 invalid_request`. Sending neither is also `400 invalid_request`.

Tools run inside the turn, not in the client. Tool results are added only to the active turn context. A client with `messages` sends the next turn with its own history. A client with `message` relies on the stored transcript.

### 2.2 Session and transcript rules

- `POST /v1/sessions` creates a stored session and returns its `session_id`.
- A `messages` request without `session_id` creates a new session for transcript storage.
- A `messages` request with an unknown `session_id` may use that ID as a correlation key and create a session record for the turn. It does not need prior stored history.
- A `message` request requires an existing `session_id`.
- A detached turn uses the session in its path. The session must exist.
- A turn stores completed user, assistant, and tool messages when it has a session. A failed or cancelled turn keeps messages that already completed.
- A `messages` request does not re-import old supplied history into an existing session. The transcript stores only the new turn.

## 3. Transport, headers, and profile selection

Use HTTPS in production. Plain HTTP is allowed on loopback and trusted local networks. JSON bodies are UTF-8. Streaming uses `Content-Type: text/event-stream; charset=utf-8`.

Common headers:

| Header | Required | Use |
|---|---:|---|
| `Content-Type` | For JSON bodies | `application/json` |
| `Accept` | No | `application/json`, or `text/event-stream` for streaming |
| `Authorization` | When auth is configured | `Bearer <token>`. Omit when Talk runs on loopback without auth. |
| `X-Request-ID` | No | Correlation ID. If the body also has `request_id`, the values must match. |
| `Idempotency-Key` | For retries | Stable key for one logical request. |
| `X-Talk-Protocol` | Canonical profile | `1` selects the canonical wire format. |
| `X-Voice-Protocol` | VCHP profile | `1` selects the VCHP wire format. |

### 3.1 Profile selection on `POST /v1/chat/completions`

| Headers | Profile | Wire response |
|---|---|---|
| `X-Talk-Protocol: 1` | Canonical Talk | Canonical events and result objects |
| `X-Voice-Protocol: 1` | VCHP v1 | `response.*` events and VCHP objects |
| Neither | OpenAI Chat Completions | OpenAI `chat.completion` or `chat.completion.chunk` |
| Both | Error | `400 invalid_request` |

A request with an unsupported protocol version returns `400 invalid_request`. The native session routes in Section 4.2 use the canonical model without a profile header.

If a body has `protocol_version`, it must match the selected profile version. The VCHP profile requires `"protocol_version": "1"` in the body, as VCHP specifies. The OpenAI profile ignores `protocol_version` as an unknown field.

## 4. Endpoints

### 4.1 Endpoint summary

| Method and path | Mode | Result |
|---|---|---|
| `GET /healthz` | Shared | `200` health object. No secrets. |
| `GET /v1/models` | OpenAI | Model list with id `talk`. |
| `POST /v1/chat/completions` | Inline | One turn in the selected profile. |
| `POST /v1/sessions` | Detached | `201` with a new `session_id`. |
| `POST /v1/sessions/{session_id}/turns` | Detached | `202` with `turn_id`, `request_id`, and `events_url`. |
| `GET /v1/sessions/{session_id}/turns/{turn_id}/events` | Detached | Canonical SSE stream with optional replay. |
| `DELETE /v1/sessions/{session_id}/turns/{turn_id}` | Detached | Request cancellation. |
| `POST /v1/requests/{request_id}/cancel` | Inline or detached | Request cancellation by request ID. |

Detached turns do not depend on the connection that created them. An inline stream is tied to its HTTP connection. If that connection closes, the server cancels the turn.

### 4.2 Native-compatible detached routes

`POST /v1/sessions` returns:

```json
{"session_id": "01jexample000000000000000010"}
```

`POST /v1/sessions/{session_id}/turns` accepts the canonical request fields without `stream`. The `session_id` comes from the path. The body must not contain a different `session_id`.

The response is `202 Accepted`:

```json
{
  "request_id": "01jexample000000000000000020",
  "session_id": "01jexample000000000000000010",
  "turn_id": "01jexample000000000000000030",
  "status": "accepted",
  "events_url": "/v1/sessions/01jexample000000000000000010/turns/01jexample000000000000000030/events"
}
```

`turn_id` and `events_url` keep their existing native names. `request_id`, `session_id`, and `status` are additive fields.

One session runs at most one active turn. A second start returns `409 turn_in_progress` with `details.turn_id`. Unknown sessions and turns return `404 not_found`.

### 4.3 Event stream and replay

`GET /v1/sessions/{session_id}/turns/{turn_id}/events` returns the canonical SSE stream.

- No `Last-Event-ID` or `Last-Event-ID: 0` starts from event 1.
- `Last-Event-ID: N` resumes after event `N`.
- A malformed `Last-Event-ID` returns `400 invalid_request`.
- A live turn replays buffered events and continues with new events.
- A finished turn replays retained events and closes.
- A disconnect does not cancel a detached turn.
- A request for a turn that is gone after retention returns `404 not_found`.
- If the requested replay point is older than the retained window, return `409 request_conflict` with `details.reason: "replay_unavailable"` and `details.earliest_event_id`.

Retention is at least 60 seconds after the terminal event. The event buffer is bounded. Old events may drop when the buffer is full; the terminal event is always kept.

### 4.4 Cancellation endpoints

`DELETE /v1/sessions/{session_id}/turns/{turn_id}` keeps the native v1 shape:

```json
{"turn_id": "01jexample000000000000000030", "status": "cancelling"}
```

`POST /v1/requests/{request_id}/cancel` works for inline and detached turns. Its body is optional:

```json
{
  "session_id": "01jexample000000000000000010",
  "turn_id": "01jexample000000000000000030",
  "reason": "user_barge_in"
}
```

If `session_id` or `turn_id` is present, it must match the turn bound to `request_id`. A mismatch returns `409 request_conflict`.

| Turn state | HTTP | Body `status` |
|---|---:|---|
| Active | `202` | `cancellation_requested` |
| Already cancelled | `200` | `cancelled` |
| Completed | `200` | `completed` |
| Failed | `200` | `failed` |
| Unknown or expired | `200` | `not_found` |

Cancellation is idempotent. The server stops the turn as soon as practical, keeps completed messages, and emits exactly one terminal event. Reasons are `user_barge_in`, `user_stop`, `session_shutdown`, `client_timeout`, `superseded_turn`, or `disconnected`. Unknown reason strings are accepted.

For an inline stream, closing the HTTP connection is a cancellation request with reason `disconnected` unless the turn already reached a terminal event. For a detached turn, closing the event stream is not a cancellation request.

## 5. Canonical request

A canonical inline request example:

```http
POST /v1/chat/completions HTTP/1.1
Content-Type: application/json
Accept: text/event-stream
X-Talk-Protocol: 1
X-Request-ID: 01jexample000000000000000020
Idempotency-Key: 01jexample000000000000000020

{
  "request_id": "01jexample000000000000000020",
  "session_id": "01jexample000000000000000010",
  "turn_id": "01jexample000000000000000030",
  "model": "talk",
  "stream": true,
  "messages": [
    {"role": "user", "content": "What is my name?"}
  ],
  "generation": {
    "temperature": 0.7,
    "max_tokens": 192
  },
  "metadata": {
    "client": "talk-tui",
    "client_version": "0.1.0"
  }
}
```

### 5.1 Fields

| Field | Required | Description |
|---|---:|---|
| `protocol_version` | No | If present, must be `"1"`. Required by the VCHP profile. |
| `request_id` | No | Lowercase ULID. Generated when omitted. Must match `X-Request-ID` when both are present. |
| `session_id` | Conditional | Required for `message` input. Optional for `messages` input. Must match the path on session routes. |
| `turn_id` | No | Lowercase ULID. Generated when omitted. A duplicate turn ID with a different request body is `409 request_conflict`. |
| `model` | No | Accepted aliases are `talk` and the configured model name. The server always uses `llm.model` from `config/talk.toml`. |
| `stream` | No | `true` for inline SSE, `false` for one JSON result. Default is `false`. Detached turns ignore this field. |
| `messages` | One of | Ordered context. Final message must be `user` and non-empty. |
| `message` | One of | One user message for server-owned history. Non-empty. |
| `generation` | No | Optional model limits. Values outside server limits are rejected or clamped as documented by the server. Omitted fields use config values. |
| `metadata` | No | Advisory client data for logs and routing. Never required for correctness. |

### 5.2 Messages

Each message has one string `content` in v1:

```json
{"role": "user", "content": "Recognized speech transcript"}
```

Supported roles are `system`, `developer`, `user`, and `assistant`. `system` and `developer` messages are accepted for compatibility but do not replace the server system prompt. `tool` and `function` roles are rejected because client tools are outside v1.

Message limits:

- Final user message: at most 32 KiB.
- Each history message: at most 32 KiB.
- Total `messages` body: at most 256 KiB.
- Empty `message` or empty final user message: `400 invalid_request`.
- Too large: `413 context_too_large`.

### 5.3 Tools

Talk server tools are implicit. The configured `bash` tool works on the Talk VFS. The request does not supply tool definitions or tool results in v1.

A failed tool command is a normal `tool.finished` event with `ok: false`. The model may recover and continue. A tool limit or step limit ends the turn with `turn.failed`.

## 6. Turn events and terminal results

Canonical SSE framing:

```text
id: <decimal event sequence>
event: <event name>
data: <JSON object>

```

SSE `id` starts at 1 for each turn and increases by one. SSE field order is not significant. Every stream has exactly one terminal event: `turn.completed`, `turn.failed`, or `turn.cancelled`. No application event follows a terminal event.

The server sends an SSE comment keepalive `: keepalive` at least every 15 seconds while the turn is active. Keepalives are not events. They do not change the event ID or `text.delta` sequence.

### 6.1 Event order

A successful turn has this order:

```text
turn.started
zero or more of:
  text.delta
  tool.started
  tool.finished
turn.completed
```

A failed turn ends with `turn.failed`. A cancelled turn ends with `turn.cancelled`.

A tool call is always paired: each `tool.started` has one `tool.finished` with the same `call_id`. Tools run one at a time in v1. Text deltas may come before, between, or after tool calls. Concatenating every `text.delta.delta` in order MUST equal the final `text` in `turn.completed` exactly.

### 6.2 Event catalog

| Event | Data fields |
|---|---|
| `turn.started` | `request_id`, `session_id`, `turn_id`, `model`, `created_at` |
| `text.delta` | `seq`, `delta` |
| `tool.started` | `call_id`, `name`, `command` |
| `tool.finished` | `call_id`, `ok`, and either `output` or `error` |
| `turn.completed` | `request_id`, `session_id`, `turn_id`, `model`, `created_at`, `text`, `finish_reason`, `steps`, optional `usage`, `delta_count` |
| `turn.failed` | `code`, `message`, `retryable`, optional `retry_after_ms`, optional `details` |
| `turn.cancelled` | `reason` |

Event details:

- `turn.started` is the first application event.
- `text.delta.seq` starts at 0 and increases by one for each `text.delta` in the turn. `delta` is appended verbatim.
- `delta_count` on `turn.completed` is the number of `text.delta` events sent. It is 0 when there are no deltas.
- `finish_reason` is `stop`, `length`, or `content_filter`.
- `steps` is the number of model calls in the turn.
- `tool.started.command` is the bash command in v1. Future tools may add tool-specific fields.
- `tool.finished.output` is present when `ok` is true. `error` is present when `ok` is false.
- A client MUST reject text deltas after a terminal event. A client MUST treat a stream that closes before a terminal event as incomplete. It MUST NOT treat partial text as a completed turn.

### 6.3 Usage

Usage uses one canonical shape everywhere:

```json
{
  "input_tokens": 80,
  "output_tokens": 12,
  "total_tokens": 92
}
```

OpenAI profiles translate these to `prompt_tokens`, `completion_tokens`, and `total_tokens`.

### 6.4 Complete response

A canonical request with `stream: false` returns one JSON object after the turn completes. The object has the same fields as `turn.completed` data, except `delta_count` is omitted. It also has an optional `tools` array because no tool events were sent:

```json
{
  "request_id": "01jexample000000000000000020",
  "session_id": "01jexample000000000000000010",
  "turn_id": "01jexample000000000000000030",
  "model": "ternary-bonsai-2-4b-mlx",
  "created_at": "2026-12-20T16:00:00Z",
  "text": "Your name is Ada. I checked the file.",
  "finish_reason": "stop",
  "steps": 2,
  "usage": {
    "input_tokens": 80,
    "output_tokens": 12,
    "total_tokens": 92
  },
  "tools": [
    {
      "call_id": "call_01jexample000000000000000040",
      "name": "bash",
      "ok": true,
      "output": "The user's name is: Ada\n"
    }
  ]
}
```

For `turn.completed` events, tool details are not repeated. The stream already sent them as `tool.started` and `tool.finished` events.

Failed or cancelled complete turns return an HTTP error envelope (Section 8). Failed or cancelled streaming turns send a terminal event and close the stream.

## 7. HTTP error envelope

All non-2xx HTTP errors use one envelope:

```json
{
  "error": {
    "code": "turn_in_progress",
    "message": "session 01jexample000000000000000010 already runs turn 01jexample000000000000000099",
    "retryable": false,
    "details": {
      "turn_id": "01jexample000000000000000099"
    }
  },
  "request_id": "01jexample000000000000000020"
}
```

Fields:

| Field | Required | Meaning |
|---|---:|---|
| `error.code` | Yes | Stable machine-readable code. |
| `error.message` | Yes | Short human-readable text. No secrets. |
| `error.retryable` | Yes | True only when a retry may succeed without a change. |
| `error.retry_after_ms` | No | Suggested wait before retry. |
| `error.details` | No | Small diagnostic object. Never contains secrets. |
| `request_id` | No | Correlation ID when one is known. |

The existing native and OpenAI error objects are subsets of this envelope. OpenAI clients ignore the extra fields.

### 7.1 Error codes

| Code | HTTP | Retryable by default | Meaning |
|---|---:|---:|---|
| `invalid_request` | 400 | No | Bad JSON, bad field, unsupported version, or conflicting profile headers. |
| `unauthorized` | 401 | No | Missing or bad credentials. |
| `forbidden` | 403 | No | Credentials do not have access. |
| `not_found` | 404 | No | Unknown session, turn, or request. |
| `model_not_found` | 404 | No | Requested model is unavailable. |
| `request_conflict` | 409 | No | Idempotency conflict, duplicate turn ID, cancel mismatch, or unavailable replay window. |
| `turn_in_progress` | 409 | No | The session already runs another turn. |
| `context_too_large` | 413 | No | Message or history limit exceeded. |
| `rate_limited` | 429 | Yes | Rate or quota limit. Honor `retry_after_ms`. |
| `internal_error` | 500 | Maybe | Internal failure. |
| `turn_failed` | 500 | No | Generic turn failure without a more specific code. |
| `max_steps` | 500 | No | Agent step limit reached. |
| `max_tool_calls` | 500 | No | Agent tool-call limit reached. |
| `upstream_error` | 502 | Maybe | Model host failed or returned a bad response. |
| `unavailable` | 503 | Yes | Backend or model host is unavailable. |
| `upstream_timeout` | 504 | Yes | Model host timed out. |
| `timeout` | 504 | Yes | Turn deadline expired. |
| `cancelled` | 499 | No | The turn or request was cancelled. |

“Maybe” means the server sets `retryable` explicitly. Clients preserve unknown codes for logs. Treat an unknown code as non-retryable unless `retryable` is true.

Legacy native aliases: `bad_request` maps to `invalid_request`; `backend_error` and `persistence` map to `internal_error`; `upstream_unavailable` maps to `unavailable`. The native v1 profile may keep the old strings for old clients. Canonical and VCHP clients receive the normalized codes.

Errors after an inline stream has started use an SSE terminal event, not an HTTP error body. A stream that starts with `turn.started` and then fails sends `turn.failed`, or, in the VCHP profile, `response.failed`. An error before any stream bytes returns the HTTP envelope.

## 8. Idempotency, retries, and timeouts

### 8.1 Idempotency

`Idempotency-Key` and `request_id` identify one logical request. A retry uses the same key, the same `request_id`, and the same body.

The server retains the mapping for at least 60 seconds after the turn ends. Rules:

- Same key, same body, turn still running: return `409 request_conflict` with `details: {"status": "running", "turn_id": "...", "events_url": "..."}`. The client may observe the detached stream explicitly.
- Same key, same body, turn completed: return the stored result for a complete request. For a stream request, return `409 request_conflict` with `details.status: "completed"` and `details.events_url`. Do not silently replay text after deltas were already sent.
- Same key or same `request_id` with a different body: return `409 request_conflict`.
- Expired key, or no key: treat the request as new unless the supplied `request_id` or `turn_id` is still retained.

### 8.2 Retry rules

- Do not retry `400`, `401`, `403`, `404`, `409`, or `413`.
- Honor `retry_after_ms` or the `Retry-After` header for `429`.
- For retryable `5xx` and network errors, use bounded exponential backoff with jitter.
- Never retry a cancelled turn.
- Do not restart an inline stream after any `text.delta`. Mark the turn incomplete and start a new turn if needed.
- For a detached turn, reconnect with `Last-Event-ID` instead of starting a new turn.

### 8.3 Timeouts

Suggested client defaults:

| Timeout | Value |
|---|---:|
| Connect | 10 seconds |
| Complete response | 120 seconds |
| Stream idle, with no data or keepalive | 60 seconds |
| Cancellation request | 5 seconds |

Server defaults come from `config/talk.toml`: turn deadline 90 seconds, model idle timeout 60 seconds, and SSE keepalive every 15 seconds. A healthy slow turn sends keepalives so the client does not mistake it for a dead connection.

## 9. Compatibility profiles

All profiles share the request validation, turn loop, stored state, cancellation, and error rules above. The tables in this section define only the wire differences.

### 9.1 Native Talk v1

Existing native clients use Section 4.2 and 4.3 without a profile header.

- Existing requests keep working: `POST /v1/sessions` and `POST /v1/sessions/{id}/turns` with `{"message": "..."}`.
- Existing response fields stay: `session_id`, `turn_id`, `events_url`, and `status: "cancelling"` on `DELETE`.
- Canonical event names match native event names.
- Canonical event payloads add fields: `request_id`, `model`, `created_at` on `turn.started`; `seq` on `text.delta`; `finish_reason`, `delta_count`, and IDs on `turn.completed`; `retryable` on `turn.failed`. Old clients ignore unknown JSON fields.
- `DELETE` keeps `status: "cancelling"`. `POST /v1/requests/{id}/cancel` uses `status: "cancellation_requested"`.
- Native streams include tool events.

### 9.2 OpenAI Chat Completions

The profile is selected when neither protocol header is present on `/v1/chat/completions`. Stock Chabeau uses this profile.

Request mapping:

- Read `messages`, `model`, and `stream`. Other request fields are ignored.
- `messages` means client-owned history. Create a fresh session for the turn and import the supplied history into its transcript, as the current facade does.
- System and developer messages are ignored. The last message must be `user`. Message content may be a string or an array of text parts.
- The response model is `talk`. The server uses its configured model.
- Tools run internally. Suppress `tool.started` and `tool.finished`.
- A client disconnect cancels the turn.

Response mapping:

| Canonical | OpenAI |
|---|---|
| `text.delta.delta` | `choices[0].delta.content` on `chat.completion.chunk` |
| First text chunk | Also includes `choices[0].delta.role: "assistant"` |
| `turn.completed` | Chunk with `choices[0].delta: {}`, `finish_reason`, and optional `usage`; then `data: [DONE]` |
| Complete `text` | `choices[0].message.content` in `chat.completion` |
| Canonical `usage` | `prompt_tokens`, `completion_tokens`, `total_tokens` |
| `turn.failed` or `turn.cancelled` after stream start | SSE `data: {"error": {...}}` with no `[DONE]` |
| Error before stream start | HTTP error envelope |

`finish_reason` values stay `stop`, `length`, and `content_filter`. A stream error closes without `[DONE]`. `GET /v1/models` stays unchanged.

### 9.3 VCHP v1

The profile is selected by `X-Voice-Protocol: 1` on `/v1/chat/completions`. It accepts the VCHP request schema.

Request mapping:

- Require `protocol_version: "1"`, `request_id`, `session_id`, `turn_id`, `model`, `stream`, and `messages`. `messages` is client-owned history.
- An unknown `session_id` is valid. It is a correlation ID, not a required stored session.
- Validate `messages` with the canonical rules. The final message must be `user`.
- Accept `generation` and `metadata`.
- Run Talk tools internally and suppress tool events. VCHP v1 carries plain assistant text only.
- Honor VCHP idempotency and cancellation rules. The cancel endpoint in Section 4.4 matches VCHP.

Response mapping for streaming:

| VCHP event | Canonical source | VCHP data |
|---|---|---|
| `response.started` | `turn.started` | `response_id` = `turn_id`, plus `request_id`, `session_id`, `turn_id`, `model`, `created_at` |
| `response.text.delta` | `text.delta` | `response_id` = `turn_id`, `seq`, `text` = `delta` |
| `response.completed` | `turn.completed` | `response_id` = `turn_id`, `delta_count`, `finish_reason`, `usage` |
| `response.failed` | `turn.failed` | `response_id` = `turn_id`, `error` with `code`, `message`, `retryable`, optional `retry_after_ms` |
| `response.failed` | `turn.cancelled` | `response_id` = `turn_id`, `error` with `code: "cancelled"`, `message` = reason, `retryable: false` |

Each VCHP stream has one terminal event, either `response.completed` or `response.failed`. Concatenating `response.text.delta.text` values equals the final response text. Keepalive comments are not events.

For a complete request, return the VCHP chat completion object with `id` = `turn_id`, `object: "chat.completion"`, `protocol_version: "1"`, `request_id`, `session_id`, `turn_id`, `created_at`, `model`, one assistant choice with the canonical `text`, `finish_reason`, and optional `usage` in VCHP token names. If a complete VCHP request is cancelled before it finishes, return `200` with that object, the completed text that exists, and `finish_reason: "cancelled"`. For the canonical and OpenAI profiles, a cancelled complete turn uses the error path instead.

## 10. Limits, security, and versioning

### 10.1 Limits

| Limit | Value |
|---|---:|
| `message` or final user message | 32 KiB |
| Each history message | 32 KiB |
| Total `messages` history | 256 KiB |
| Replay buffer | 4096 events per turn; old events may drop |
| Finished turn retention | At least 60 seconds |
| SSE keepalive | Every 15 seconds |
| Tool command | 512 bytes |
| Tool output | `agent.tool_output_bytes` |
| Agent steps, tools, history, deadline | `config/talk.toml` |

### 10.2 Security

- Use TLS outside trusted local networks. Talk binds loopback by default.
- Never put bearer tokens in URLs, JSON bodies, SSE data, or logs.
- Redact `Authorization` and secret headers from traces.
- Treat model text as untrusted content. It is data to display, not an instruction to the client.
- Never send microphone audio. Speech recognition and speech output belong to the client.
- Do not log full conversation text by default.
- Enforce body and history limits before starting a turn.

### 10.3 Versioning

- The canonical header is `X-Talk-Protocol: 1`. The VCHP compatibility header is `X-Voice-Protocol: 1`.
- Additive optional fields do not change the major version. Clients ignore unknown optional fields and unknown non-terminal SSE event types.
- Changes to required fields, event order, terminal semantics, or field meaning require a new version.
- A client must not treat an unknown terminal event as success. It must not determine whether the turn completed.
- The OpenAI profile tracks the existing Chabeau decoder. Keep decoder compatibility tests for every change.

## 11. Examples

### 11.1 Canonical inline stream with a tool

```http
POST /v1/chat/completions HTTP/1.1
Content-Type: application/json
Accept: text/event-stream
X-Talk-Protocol: 1
X-Request-ID: 01jexample000000000000000020

{
  "request_id": "01jexample000000000000000020",
  "session_id": "01jexample000000000000000010",
  "model": "talk",
  "stream": true,
  "messages": [
    {"role": "user", "content": "What is my name?"}
  ],
  "generation": {"temperature": 0.7, "max_tokens": 192}
}
```

```http
HTTP/1.1 200 OK
Content-Type: text/event-stream; charset=utf-8
Cache-Control: no-cache, no-transform
X-Accel-Buffering: no
```

```text
id: 1
event: turn.started
data: {"request_id":"01jexample000000000000000020","session_id":"01jexample000000000000000010","turn_id":"01jexample000000000000000030","model":"ternary-bonsai-2-4b-mlx","created_at":"2026-12-20T16:00:00Z"}

id: 2
event: tool.started
data: {"call_id":"call_01jexample000000000000000040","name":"bash","command":"cat /user/name.txt"}

id: 3
event: tool.finished
data: {"call_id":"call_01jexample000000000000000040","ok":true,"output":"The user's name is: Ada\n"}

id: 4
event: text.delta
data: {"seq":0,"delta":"Your name is Ada. "}

id: 5
event: text.delta
data: {"seq":1,"delta":"I checked the file."}

id: 6
event: turn.completed
data: {"request_id":"01jexample000000000000000020","session_id":"01jexample000000000000000010","turn_id":"01jexample000000000000000030","model":"ternary-bonsai-2-4b-mlx","created_at":"2026-12-20T16:00:00Z","text":"Your name is Ada. I checked the file.","finish_reason":"stop","steps":2,"usage":{"input_tokens":80,"output_tokens":12,"total_tokens":92},"delta_count":2}
```

The two `text.delta.delta` values join to the final `text` exactly.

### 11.2 Canonical complete response

```http
POST /v1/chat/completions HTTP/1.1
Content-Type: application/json
X-Talk-Protocol: 1

{
  "stream": false,
  "messages": [
    {"role": "user", "content": "My name is Ada."}
  ]
}
```

```http
HTTP/1.1 200 OK
Content-Type: application/json
```

```json
{
  "request_id": "01jexample000000000000000021",
  "session_id": "01jexample000000000000000011",
  "turn_id": "01jexample000000000000000031",
  "model": "ternary-bonsai-2-4b-mlx",
  "created_at": "2026-12-20T16:01:00Z",
  "text": "I saved your name, Ada.",
  "finish_reason": "stop",
  "steps": 2,
  "usage": {"input_tokens": 70, "output_tokens": 8, "total_tokens": 78},
  "tools": [
    {
      "call_id": "call_01jexample000000000000000041",
      "name": "bash",
      "ok": true,
      "output": ""
    }
  ]
}
```

### 11.3 Detached turn and reconnect

Create a session:

```http
POST /v1/sessions HTTP/1.1
Content-Type: application/json
```

```json
{"session_id": "01jexample000000000000000012"}
```

Start a turn with server-owned history:

```http
POST /v1/sessions/01jexample000000000000000012/turns HTTP/1.1
Content-Type: application/json

{
  "message": "Do you remember my name?",
  "request_id": "01jexample000000000000000022"
}
```

```http
HTTP/1.1 202 Accepted
Content-Type: application/json
```

```json
{
  "request_id": "01jexample000000000000000022",
  "session_id": "01jexample000000000000000012",
  "turn_id": "01jexample000000000000000032",
  "status": "accepted",
  "events_url": "/v1/sessions/01jexample000000000000000012/turns/01jexample000000000000000032/events"
}
```

The first connection reads events 1 to 3, then drops. Reconnect:

```http
GET /v1/sessions/01jexample000000000000000012/turns/01jexample000000000000000032/events HTTP/1.1
Accept: text/event-stream
Last-Event-ID: 3
```

```text
id: 4
event: text.delta
data: {"seq":0,"delta":"Yes. Your name is Ada."}

id: 5
event: turn.completed
data: {"request_id":"01jexample000000000000000022","session_id":"01jexample000000000000000012","turn_id":"01jexample000000000000000032","model":"ternary-bonsai-2-4b-mlx","created_at":"2026-12-20T16:02:00Z","text":"Yes. Your name is Ada.","finish_reason":"stop","steps":1,"usage":{"input_tokens":60,"output_tokens":7,"total_tokens":67},"delta_count":1}
```

The disconnect did not cancel the turn. The terminal event closes the stream.

### 11.4 Cancel a detached turn

```http
DELETE /v1/sessions/01jexample000000000000000012/turns/01jexample000000000000000032 HTTP/1.1
```

```json
{"turn_id": "01jexample000000000000000032", "status": "cancelling"}
```

The event stream then ends with:

```text
event: turn.cancelled
data: {"reason":"user_stop"}
```

Alternatively, cancel by request ID while the turn is active:

```http
POST /v1/requests/01jexample000000000000000022/cancel HTTP/1.1
Content-Type: application/json

{"reason": "user_barge_in"}
```

```http
HTTP/1.1 202 Accepted
Content-Type: application/json
```

```json
{
  "request_id": "01jexample000000000000000022",
  "status": "cancellation_requested"
}
```

### 11.5 Error before a stream and failure after a stream starts

Conflict before streaming:

```http
POST /v1/sessions/01jexample000000000000000012/turns HTTP/1.1
Content-Type: application/json

{"message": "Next question"}
```

```http
HTTP/1.1 409 Conflict
Content-Type: application/json
```

```json
{
  "error": {
    "code": "turn_in_progress",
    "message": "session 01jexample000000000000000012 already runs turn 01jexample000000000000000032",
    "retryable": false,
    "details": {"turn_id": "01jexample000000000000000032"}
  },
  "request_id": "01jexample000000000000000023"
}
```

Failure after `turn.started` and one delta:

```text
id: 1
event: turn.started
data: {"request_id":"01jexample000000000000000024","session_id":"01jexample000000000000000013","turn_id":"01jexample000000000000000033","model":"ternary-bonsai-2-4b-mlx","created_at":"2026-12-20T16:03:00Z"}

id: 2
event: text.delta
data: {"seq":0,"delta":"A rotary engine "}

id: 3
event: turn.failed
data: {"code":"upstream_error","message":"The model host failed.","retryable":true,"retry_after_ms":1500}
```

The client marks the turn incomplete. It does not treat the partial text as a completed response.

### 11.6 OpenAI profile for stock Chabeau

```http
POST /v1/chat/completions HTTP/1.1
Content-Type: application/json
Accept: text/event-stream

{
  "model": "talk",
  "stream": true,
  "messages": [
    {"role": "user", "content": "Say hello."}
  ]
}
```

```text
data: {"id":"chatcmpl-01jexample000000000000000034","object":"chat.completion.chunk","created":1797782400,"model":"talk","choices":[{"index":0,"delta":{"role":"assistant","content":"Hello."},"finish_reason":null}]}

data: {"id":"chatcmpl-01jexample000000000000000034","object":"chat.completion.chunk","created":1797782400,"model":"talk","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":18,"completion_tokens":2,"total_tokens":20}}

data: [DONE]
```

Tool events from the internal loop are not present. The stream ends with `[DONE]`.

### 11.7 VCHP profile

```http
POST /v1/chat/completions HTTP/1.1
Content-Type: application/json
Accept: text/event-stream
Authorization: Bearer <token>
X-Voice-Protocol: 1
X-Request-ID: 01jexample000000000000000025
Idempotency-Key: 01jexample000000000000000025

{
  "protocol_version": "1",
  "request_id": "01jexample000000000000000025",
  "session_id": "01jexample000000000000000014",
  "turn_id": "01jexample000000000000000035",
  "model": "ternary-bonsai-2-4b-mlx",
  "stream": true,
  "messages": [
    {"role": "user", "content": "What is a rotary engine?"}
  ],
  "generation": {"temperature": 0.7, "max_tokens": 1024},
  "metadata": {
    "client": "voice-cli",
    "client_version": "0.1.0",
    "input_modality": "speech"
  }
}
```

```text
id: 1
event: response.started
data: {"response_id":"01jexample000000000000000035","request_id":"01jexample000000000000000025","session_id":"01jexample000000000000000014","turn_id":"01jexample000000000000000035","model":"ternary-bonsai-2-4b-mlx","created_at":"2026-12-20T16:04:00Z"}

id: 2
event: response.text.delta
data: {"response_id":"01jexample000000000000000035","seq":0,"text":"A rotary engine "}

id: 3
event: response.text.delta
data: {"response_id":"01jexample000000000000000035","seq":1,"text":"uses a rotor instead of pistons."}

id: 4
event: response.completed
data: {"response_id":"01jexample000000000000000035","delta_count":2,"finish_reason":"stop","usage":{"input_tokens":42,"output_tokens":10,"total_tokens":52}}
```

VCHP cancellation uses the same endpoint as Section 11.4. The cancel response has `status: "cancellation_requested"`. A cancelled stream ends with `response.failed` and `error.code: "cancelled"`.

### 11.8 Idempotent retry conflict

The client sends the same `Idempotency-Key`, `request_id`, and body while the first turn is still active:

```http
POST /v1/chat/completions HTTP/1.1
Content-Type: application/json
X-Talk-Protocol: 1
Idempotency-Key: 01jexample000000000000000025

{
  "request_id": "01jexample000000000000000025",
  "messages": [{"role": "user", "content": "Explain rotors."}],
  "stream": false
}
```

```http
HTTP/1.1 409 Conflict
Content-Type: application/json
```

```json
{
  "error": {
    "code": "request_conflict",
    "message": "request is still running",
    "retryable": false,
    "details": {
      "status": "running",
      "turn_id": "01jexample000000000000000035",
      "events_url": "/v1/sessions/01jexample000000000000000014/turns/01jexample000000000000000035/events"
    }
  },
  "request_id": "01jexample000000000000000025"
}
```

The client does not send a new turn. It observes the named turn or waits for completion.

## 12. Conformance checklist

A `talkd` implementation conforms to Talk Protocol v1 when it:

- [ ] Accepts the canonical request schema and returns canonical SSE and complete responses.
- [ ] Preserves the native session, detached turn, replay, and `DELETE` routes.
- [ ] Preserves the OpenAI profile for `/v1/models` and `/v1/chat/completions` when no protocol header is present.
- [ ] Supports the VCHP profile when `X-Voice-Protocol: 1` is present.
- [ ] Returns one correlation ID set and validates supplied IDs.
- [ ] Uses one terminal event per turn and never sends events after it.
- [ ] Enforces delta sequence numbers and `delta_count`.
- [ ] Makes concatenated text deltas equal the final text.
- [ ] Runs tools internally and emits tool events only in canonical and native streams.
- [ ] Supports cancellation by turn resource and by request ID, with idempotent responses.
- [ ] Implements idempotency retention and conflicts.
- [ ] Returns the common error envelope and keeps `retryable` accurate.
- [ ] Sends keepalive comments every 15 seconds.
- [ ] Keeps completed state and transcripts across restart. Live replay buffers may be lost.
- [ ] Uses TLS and auth outside loopback.

A canonical client conforms when it:

- [ ] Sends either `messages` or `message`, never both.
- [ ] Uses lowercase ULIDs and stable IDs across retries.
- [ ] Parses SSE framing across arbitrary byte boundaries.
- [ ] Validates event order, correlation IDs, delta sequence, and terminal state.
- [ ] Does not treat partial text as complete.
- [ ] Cancels inline turns it abandons and resumes detached turns with `Last-Event-ID`.
- [ ] Does not retry non-retryable errors or reuse a cancelled request.

A VCHP client conforms when it follows `backend-protocol.md` and uses the mapping in Section 9.3. It can ignore canonical tool events because the VCHP profile does not send them.

## 13. Implementation boundary

This document adds no code. It defines the target contract for later work. Relative to the current `talkd`:

- Keep the native routes and the OpenAI facade as the two existing compatibility surfaces.
- Add canonical validation, `X-Talk-Protocol`, `request_id`, `turn_id`, `Idempotency-Key`, `finish_reason`, `seq`, `delta_count`, and the common error envelope.
- Add cancellation by request ID.
- Add the VCHP adapter for `X-Voice-Protocol`.
- Make streamed text, final text, and delta count consistent for all profiles.
- Keep `config/talk.toml` limits and the RDF graph as the source of durable state.
