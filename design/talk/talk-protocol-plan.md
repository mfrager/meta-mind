# Talk Protocol Implementation Plan

**Status:** Design only  
**Target contract:** `design/talk/talk-protocol.md`  
**Scope:** Implement the unified Talk protocol in `talkd` and `talk-cli`

This plan has three phases:

1. Build the shared protocol model and the canonical server path.
2. Add the compatibility profiles for native Talk, OpenAI, and VCHP clients.
3. Move the TUI client path to the canonical protocol and harden all paths.

The plan keeps Talk isolated. It does not change the main Metamind server, the Talk RDF model, the VFS name rules, or the agent loop limits. The protocol contract is the source of truth for fields and semantics. This plan covers only how to build and test it.

## 1. Constraints and design choices

### 1.1 Keep Chabeau

Chabeau is pinned at commit `54f7c711cf378b88703a6156448159e40cda1d28` and speaks OpenAI Chat Completions. Do not fork Chabeau and do not make `talkd` depend on it.

The server keeps the OpenAI profile for stock Chabeau and other OpenAI clients. The TUI path moves to the canonical protocol through a small loopback adapter inside `talk-cli`:

```text
Chabeau (OpenAI wire)
  -> talk-cli loopback adapter
  -> canonical X-Talk-Protocol: 1
  -> talkd
```

The adapter is only in the client process. External clients connect to `talkd` directly and use any supported profile. The server does not rely on the adapter for OpenAI compatibility.

### 1.2 One protocol implementation

Add a workspace crate, `talk-protocol`, for wire types and pure conversions. It has no Axum, Chabeau, RDF, or VFS dependencies.

`talk-protocol` holds:

- Canonical request, result, event, and error DTOs.
- Lowercase ULID validation and ID rules.
- Role, finish reason, cancel reason, and error code constants.
- Canonical SSE event names and data types.
- OpenAI request parsing and OpenAI stream/result encoding, shared by the server facade and the client adapter.
- SSE framing and parsing helpers.

`talkd` owns HTTP routing, turn state, cancellation, idempotency, and profile selection. `talk-cli` owns the canonical HTTP transport and the loopback adapter. Do not put server state in the shared crate.

### 1.3 External client support

Support external processes on the same host through loopback HTTP. This includes a stock OpenAI client, a VCHP client, a native Talk client, and a canonical Talk client.

- Every profile is a public HTTP surface. No profile needs an internal Rust type or a server-side callback.
- Add raw-HTTP conformance tests that do not use `talk-cli` or internal handler functions.
- The server stays on loopback in this plan. Remote bind, TLS termination, and bearer-token configuration stay out of scope. The error envelope and `Authorization` rules already leave room for auth later.

### 1.4 Existing behavior to keep

- Session data, user names, and transcripts remain in the RDF graph.
- The VFS and bash tool rules do not change.
- The agent loop still uses the configured model and limits from `config/talk.toml`.
- Existing native and OpenAI requests keep working with their current fields.
- A tool failure stays a normal tool result. A step limit, tool limit, timeout, cancellation, or upstream failure ends the turn.

## 2. Shared architecture

| Component | Responsibility |
|---|---|
| `talk-protocol` | Wire DTOs, IDs, validation helpers, error codes, OpenAI codec, SSE helpers |
| `talk-pack` | Agent loop, prompt, tools, persistence, model calls. It emits typed turn events and the final visible text. |
| `talkd` turn service | Owns live turns, event sequence and replay buffer, request index, idempotency store, cancellation, and active session turns |
| `talkd` profile handlers | Validate and convert canonical, native, OpenAI, and VCHP HTTP requests to the turn service |
| `talk-cli` client | Canonical HTTP calls, SSE parsing and validation, cancellation, retry rules |
| `talk-cli` adapter | Accepts OpenAI requests from Chabeau and forwards one canonical turn per request |
| `run-talk.sh` | Builds and starts the same server and TUI entry points. No protocol-specific script modes are needed. |

### 2.1 Turn service boundary

Refactor the live turn table in `talk/crates/talkd/src/turns.rs` into one service used by all profiles. It must provide:

- `start`: validate the active session slot, allocate or accept IDs, insert the turn, and spawn the agent task.
- `events`: subscribe or replay canonical events with `Last-Event-ID` checks.
- `cancel_by_turn` and `cancel_by_request`: mark cancellation and return the current state.
- `attach_inline`: bind an inline stream to a turn and cancel on disconnect.
- `result`: wait for a terminal event for complete responses.
- `retain`: keep terminal turns and idempotency mappings for the retention window.

The service stores canonical event records once. Profile handlers format those records. They do not build separate event buffers or separate cancellation paths.

The service also owns:

- Per-turn SSE event IDs starting at 1.
- Per-turn `text.delta` sequence numbers starting at 0 and `delta_count`.
- `turn.started` fields: request ID, session ID, turn ID, model, and creation time.
- The request ID to turn index for cancellation and idempotency.
- The per-session active turn slot.

### 2.2 Agent loop changes

The current loop streams visible text from each model step, but `turn.completed.text` is only the final step text. The protocol requires concatenated deltas to equal final text. Change the agent loop to:

- Collect every visible assistant text fragment emitted in the turn.
- Emit each fragment as a text delta in order.
- Set the completed `text` to the exact concatenation.
- Keep reasoning text out of both deltas and final text.
- Carry the upstream finish reason when available and map missing values to `stop`.
- Return usage in the canonical shape: `input_tokens`, `output_tokens`, `total_tokens`.

Tool events stay in the same places and keep the same order. The turn service can assign delta sequence numbers as it appends events.

## 3. Phase 1 — Shared protocol and canonical server

**Goal:** One working canonical protocol path. An external HTTP client can send a canonical request, receive streamed or complete results, see tool events, cancel by request ID, and get the common error envelope.

### 3.1 Build: shared crate

Add `talk/crates/talk-protocol` and add it to the workspace members.

Modules:

- `ids`: lowercase ULID validation, ID generation helpers, and conflict checks.
- `request`: canonical request DTOs, `messages` and `message` input, message roles, generation limits, metadata, and validation.
- `event`: canonical SSE event data types and event names.
- `result`: complete response object, usage, finish reasons, and tool summary.
- `error`: error envelope, error codes, status mapping, retryability, and details.
- `openai`: OpenAI request decoding and OpenAI response encoding. Build this now so the server and the Phase 3 client adapter share it later.
- `sse`: SSE frame parsing and encoding helpers. The parser must work across arbitrary byte splits.

Do not include Axum response types or Chabeau types in this crate. Unit tests cover serde shapes, validation, ULID rules, and error mappings.

### 3.2 Build: agent and turn service

Changes in `talk-pack`:

- Add finish reason to the completed turn event and make completed text equal all visible deltas.
- Add tests in `talk-pack/src/agent.rs` and `talk-pack/tests/agent_flow.rs` for text-only turns, text before and after tool calls, failed tools, and no visible text.

Changes in `talkd`:

- Create a turn service module for live state, replay, cancellation, and complete-response waiting. Move the existing turn table into it.
- Keep detached disconnect behavior: a disconnect does not cancel.
- Add inline stream handling: a disconnect cancels the turn unless a terminal event was already delivered.
- Add request ID and turn ID indexes, duplicate checks, and idempotency mapping with at least 60 seconds of retention after a turn ends.
- Return `409 request_conflict` with `details.earliest_event_id` when a replay request is older than the retained buffer.
- Ensure every turn has one terminal event, and no event can be pushed after it. Add a lock or transition test for this rule.

### 3.3 Build: canonical endpoint

Add a profile selector in `talkd/src/lib.rs` and route `/v1/chat/completions` to the canonical handler when `X-Talk-Protocol: 1` is present.

The canonical handler must:

- Reject unsupported versions and conflicting profile headers with `400 invalid_request`.
- Validate exactly one of `messages` or `message`.
- Apply session rules from `talk-protocol.md` Section 2.2.
- Generate missing `request_id`, `session_id`, and `turn_id`; validate supplied values and conflicts.
- Accept `generation` and `metadata` with the documented limits.
- Support `stream: true` with canonical SSE and `stream: false` with one canonical result object.
- Start the turn through the turn service, not a separate loop.
- Emit tool events in canonical streams. Put tool summaries in complete responses.
- Return the common error envelope for every error before the stream starts.
- Emit `turn.failed` or `turn.cancelled` after the stream starts.

Add `POST /v1/requests/{request_id}/cancel` with matching checks and the status rules in `talk-protocol.md` Section 4.4. Do not change the existing OpenAI and native route behavior in this phase, except where they call the shared turn service.

### 3.4 Tests and exit criteria

Add `talk/crates/talkd/tests/canonical.rs` with HTTP-level tests:

- Streamed turn with a tool: event order, `seq`, `delta_count`, concatenated text equality.
- Complete turn with a tool: result fields, usage shape, tool summary.
- Client history input and server history input, including session creation and `404` for an unknown server-history session.
- Invalid input: both inputs, neither input, empty final message, oversized input, bad IDs, bad generation, bad profile header.
- Conflict: second active turn, duplicate turn ID, mismatched cancel body.
- Idempotency: same key while running, completed complete response, completed stream conflict, different body conflict.
- Failure before stream start and failure after first delta.
- Cancel by request ID from active, terminal, and unknown states.
- Inline disconnect cancels; replay skips events with `Last-Event-ID`; replay gap returns the documented conflict.
- Keepalive comments are ignored as events.

Exit:

- Canonical tests pass.
- Existing tests pass after the agent text change and turn service refactor.
- The OpenAI facade and native routes still work through their old handlers.
- No event is duplicated or lost when two sessions run at once.

## 4. Phase 2 — Compatibility profiles and external clients

**Goal:** All four protocol surfaces work through one turn service. External clients can use the server directly without the TUI.

### 4.1 OpenAI profile

Refactor `talk/crates/talkd/src/facade.rs` into a thin profile handler.

- Use the shared OpenAI decoder and encoder from `talk-protocol`.
- Keep `GET /v1/models` as the single model `talk`.
- Create a fresh session for each request and import supplied history into its transcript, as the current facade does.
- Run one canonical turn. Suppress tool events and send only visible assistant text.
- Keep the stream shape: role chunk, content chunks, finish chunk, optional usage, then `data: [DONE]`.
- Keep the pre-stream HTTP error path and the mid-stream error frame without `[DONE]`.
- Cancel on client disconnect.
- Keep the current `chabeau_decoder` test passing. Add tests for finish reasons, usage, error frames, and cancellation.

### 4.2 Native Talk v1 profile

Move the existing session and turn routes onto the new turn service.

- Keep paths, request shape, and response fields: `session_id`, `turn_id`, `events_url`, and `DELETE` status `cancelling`.
- Accept `message` for stored history and canonical `messages` input as an additive extension.
- Emit canonical event payloads with additive fields. Keep existing field names.
- Keep native event replay and non-cancelling disconnect behavior.
- Keep old native aliases where old clients expect them: `bad_request`, `backend_error`, `persistence`, and `upstream_unavailable`. Canonical and VCHP handlers use the normalized codes.
- Update `http_api.rs` and `phase5.rs` only for additive fields and the new text rule.

### 4.3 VCHP profile

Add a VCHP handler selected by `X-Voice-Protocol: 1` on `/v1/chat/completions`.

- Require VCHP v1 fields, protocol version, ULIDs, and `messages` input.
- Allow an unknown `session_id` as a correlation ID for client-owned history.
- Suppress tool events and return plain assistant text.
- Encode `response.started`, `response.text.delta`, `response.completed`, and `response.failed` from canonical events.
- Map `turn.cancelled` to `response.failed` with code `cancelled` in streams.
- For a complete request cancelled before it finishes, return the VCHP completion object with `finish_reason: "cancelled"`.
- Use the shared cancel endpoint with `status: "cancellation_requested"`.
- Return the common HTTP error envelope with the top-level `request_id`.

Add `talk/crates/talkd/tests/vchp.rs` for request validation, stream mapping, complete responses, tool suppression, cancellation, idempotency, and errors. Confirm that unknown non-terminal events are not sent in this profile.

### 4.4 External-client conformance

Add raw-HTTP tests that act like outside clients:

- One test for each profile, using the documented headers and bodies.
- A stock Chabeau decoder test against the OpenAI profile.
- A test that runs the profiles in parallel and confirms no event or transcript crosses sessions.
- A test that checks the error envelope and retryability for each shared error code.
- A smoke script or Python test that starts `talkd`, sends raw HTTP requests to all profiles, and checks status codes and stream endings. Use a fake model host so it does not need the live LLM.

Update `talk/README.md` with a short profile summary and links to `talk-protocol.md`. Do not copy the full protocol tables into the README.

### 4.5 Exit criteria

- Canonical, native, OpenAI, and VCHP tests pass.
- Existing Chabeau and native client behavior is preserved.
- An external HTTP client can use every profile without `talk-cli`.
- Idempotency, replay gaps, text accumulation, and error normalization have one implementation and one set of tests.

## 5. Phase 3 — Client path and hardening

**Goal:** The TUI path uses the canonical protocol. The server and client meet the conformance checklists. External profiles stay independent and tested.

### 5.1 Canonical client transport

Add a client module in `talk-cli` that uses `talk-protocol`.

- Use a small HTTP client dependency that can stream response bodies. Reuse the HTTP stack already present in the build if practical.
- Send canonical `X-Talk-Protocol: 1` requests with generated lowercase ULIDs.
- Support complete and streaming requests.
- Parse SSE across byte boundaries, ignore comments, and validate event order, IDs, delta sequence, `delta_count`, and exactly one terminal event.
- Treat an early close without a terminal event as incomplete. Do not surface partial text as a finished turn.
- Decode the common error envelope, keep unknown codes, and apply the retry rules from `talk-protocol.md` Section 8.
- Cancel active turns by request ID when a downstream request is abandoned or the process exits.
- Reuse IDs and `Idempotency-Key` only for an explicit retry of the same logical request before any text delta.

Unit tests cover SSE split frames, comments, multiple fields, malformed JSON, IDs, sequence gaps, terminal rules, and retry decisions.

### 5.2 Chabeau adapter

Add a loopback adapter inside `talk-cli`.

- Bind `127.0.0.1:0` and set `OPENAI_BASE_URL` to `http://127.0.0.1:<port>/v1`.
- Serve `GET /v1/models` and `POST /v1/chat/completions` using the shared OpenAI codec.
- For each Chabeau request, start one canonical turn with `messages` input and `stream` set from the request.
- Convert canonical deltas and completion to OpenAI chunks, or one OpenAI completion for non-stream requests.
- Suppress tool events. Do not show internal commands or outputs in the TUI transcript.
- Convert canonical errors to OpenAI HTTP errors before the stream and error frames after the stream.
- When Chabeau closes a request or exits, cancel the matching canonical turn. Cancel all active turns when `talk-cli` exits.
- Keep the adapter loopback-only and bind an ephemeral port. Do not print the adapter URL or accept requests from other hosts.

Chabeau continues to own TUI input, Markdown, themes, local history, and saved sessions. The adapter is the only protocol translation layer in the client process.

Tests:

- Adapter stream and non-stream translation with a fake canonical server.
- Disconnect cancellation in both directions.
- Adapter errors before and after first delta.
- Existing Chabeau decoder test.
- `cargo test -p talk-cli`.

### 5.3 Hardening and acceptance

Add focused tests for the protocol failure cases:

- Restart: names and transcripts survive; live turns and idempotency state do not; the next server-history turn on the same session works.
- RDF write failure and unreadable graph.
- Malformed upstream stream, slow upstream, and turn timeout.
- Cancel before first event, during a model call, during a tool call, and after a terminal event.
- Cancellation race: exactly one terminal event and no late text.
- Idempotency expiry and conflicting reuse.
- Request body limits and history limits.
- Concurrent sessions on all profiles.
- Server and client conformance checklists from `talk-protocol.md`.

Manual checks:

- `./run-talk.sh server`, then a canonical streaming request with `curl` and `X-Talk-Protocol: 1`.
- One VCHP and one OpenAI request against the same running server.
- `./run-talk.sh` opens the TUI through the loopback adapter. A normal reply, a tool-using name turn, cancellation, and clean exit work.
- `./run-talk.sh client` against a running server works with the adapter.
- No `talkd` or adapter process remains after exit.

### 5.4 Exit criteria

- TUI traffic uses canonical requests between `talk-cli` and `talkd`.
- External clients can still use OpenAI, native, and VCHP profiles directly.
- All conformance tests pass.
- Live TUI testing confirms streamed text, tool use through the server loop, cancellation, and clean stop.
- `talk/README.md` states which profile the TUI uses and how external clients connect.

## 6. Risks and controls

| Risk | Control |
|---|---|
| Chabeau changes break its OpenAI decoder | Keep the pin and run `chabeau_decoder.rs` on every change. Update the pin only with a new decoder and live test. |
| Text changes break old native clients or tests | Make the text rule explicit in Phase 1. Update old tests once and verify tool/text event order. |
| The client adapter duplicates OpenAI logic | Keep OpenAI decode/encode in `talk-protocol` and use it in both the server facade and the client adapter. |
| External clients depend on legacy error strings | Keep profile-specific aliases for native and OpenAI. Normalize only canonical and VCHP. |
| Cancellation races create two terminal events | Keep terminal transition under the turn mutex. Test cancel at each event boundary. |
| Live replay and idempotency grow memory | Bound event buffers, retain terminal turns for a fixed window, and test expiry. |
| The loopback adapter adds a failure point | Bind only in the client process, use ephemeral ports, propagate cancellation, and stop it on every exit path. |

## 7. Completion checklist

- [ ] `talk-protocol` holds the shared wire types, validation, error mapping, OpenAI codec, and SSE helpers.
- [ ] The turn service is the only owner of live turns, event IDs, replay, cancellation, and idempotency.
- [ ] Canonical requests work for streaming and complete responses, with tool events.
- [ ] Native, OpenAI, and VCHP profiles map to the same turn service.
- [ ] Raw-HTTP tests prove external client support for all profiles.
- [ ] `talk-cli` uses the canonical protocol and keeps stock Chabeau through a loopback adapter.
- [ ] Existing name, VFS, RDF, and tool behavior still pass their tests.
- [ ] Live TUI and external-client checks pass.
