# Talk

Talk is a separate local chat instance. It has its own RDF graph, VFS,
prompt, bash tool, HTTP API, and Chabeau TUI client. It does not change the
main Metamind server.

## Setup

Requirements: Rust, `curl`, `flock`, `git` for the pinned Chabeau dependency,
and a terminal for the TUI.

1. Start an OpenAI-compatible model host that the machine can reach.
2. Edit `config/talk.toml` and set `llm.model` and `llm.openai.host`.
3. Run `./run-talk.sh`.

The default config uses the local graph at `data/talk/graph`. It needs no
API key when `llm.openai.api_key_env` is empty. When that key names an
environment variable, Talk reads the key from that variable and sends it as
a Bearer token. An unset or empty key variable fails boot.

The first build also downloads and builds Chabeau from the pinned git
revision. After that, a fresh clone with a reachable LLM host can start with
only the default config.

## Script modes

```text
./run-talk.sh            Build talkd and talk-cli, start talkd, wait for
                         /healthz, open the TUI, then stop talkd.
./run-talk.sh server     Build talkd and run it in the foreground.
./run-talk.sh client     Build talk-cli and connect to a running server.
```

`./run-talk.sh check` is a boot check. It prints the active bindings and exits.

Default mode writes server logs to `data/talk/talkd.log`. If the server does
not become healthy in 15 seconds, the script prints that log and exits before
opening the TUI. A lock file at `data/talk/server.lock` blocks a second server.
The script stops `talkd` with `TERM` and waits for it on normal exit, error
exit, and signal paths. It also stops the TUI client.

`client` mode needs a running server. With no server, `talk-cli` prints the
Talk URL and exits with an error.

Use `TALK_CONFIG=/path/to/config.toml` to select another Talk config.
`talk-cli --url URL` and `TALK_URL=URL` override the URL from the Talk config.

## Talk config keys

`config/talk.toml` has these sections. Unknown keys are rejected.

| Key | Meaning |
|---|---|
| `server.bind` | IP address for `talkd`. Use `127.0.0.1` for local access or `0.0.0.0` for all interfaces. |
| `server.port` | TCP port for `talkd`. Must be above zero. |
| `llm.model` | LLM model name sent by `talk-llm`. |
| `llm.max_tokens` | Completion token limit for each model call. Must be above zero. |
| `llm.temperature` | Sampling temperature, from 0.0 to 2.0. |
| `llm.idle_timeout_seconds` | Idle timeout for an upstream model call. Must be above zero. |
| `llm.openai.host` | OpenAI-compatible base URL. Must include `http://` or `https://`. |
| `llm.openai.api_key_env` | Optional environment variable name for the key. Empty means no `Authorization` header. |
| `llm.openai.cache_ip` | Optional. When `true`, resolve the host once at server start and use its IP with the same port. Defaults to `false`. Only `http://` is supported. |
| `agent.max_steps` | Maximum model steps in one turn. Must be above zero. |
| `agent.max_tool_calls` | Maximum tool calls in one turn. Must be above zero. |
| `agent.max_history_messages` | Maximum recent messages sent as prompt history. Must be above zero. |
| `agent.max_history_chars` | Maximum history characters sent as prompt history. Must be above zero. |
| `agent.turn_timeout_seconds` | Wall-clock limit for one turn. Must be above zero. |
| `agent.tool_output_bytes` | Maximum tool output size before truncation. Must be above zero. |
| `prompt.path` | Path to the system prompt file. |
| `plugins.harness` | Harness section used by the plugin manager. |
| `plugins.pack` | Plugin pack name. Only `talk-core` is valid. |
| `storage.graph_path` | Directory for the Talk RDF graph. |

The Chabeau template is `talk/chabeau/config.toml`. On first start, `talk-cli`
copies it to `data/talk/chabeau/config.toml`. It keeps Markdown and syntax
highlighting on and uses the `talk-robot` theme. Chabeau config and saved
sessions stay under `data/talk/chabeau/`. The TUI sends model `talk` requests
to the loopback adapter, and the adapter sends canonical requests to `talkd`.
See `TUI client and loopback adapter` below.

## HTTP API

`talkd` listens on the `server.bind` address. The default config uses `0.0.0.0`. The protocol contract is
[`design/talk/talk-protocol.md`](../design/talk/talk-protocol.md).
All profiles use the same turn service, event state, cancellation, and
idempotency path. External clients connect to `talkd` directly and use any
profile below. The TUI uses the canonical profile through the loopback
adapter.

| Profile | Selection | Use |
|---|---|---|
| Canonical Talk | `X-Talk-Protocol: 1` on `POST /v1/chat/completions` | Native canonical protocol with complete or SSE results and tool events. |
| Native Talk v1 | `/v1/sessions` and `/v1/sessions/{session_id}/turns` routes | Existing detached session clients. |
| OpenAI | No profile header on `POST /v1/chat/completions` | Stock OpenAI clients and Chabeau. |
| VCHP v1 | `X-Voice-Protocol: 1` on `POST /v1/chat/completions` | Voice clients with VCHP fields and events. |

### Health and native turns

| Method and path | Result |
|---|---|
| `GET /healthz` | Returns `status`, `model`, `host`, `graph_path`, `graph_revision`, and `active_bindings`. |
| `POST /v1/sessions` | Creates a session. Returns `201` with `session_id`. |
| `POST /v1/sessions/{session_id}/turns` | Starts a turn with `{"message": "..."}` or additive canonical `messages` input. Returns `202` with `turn_id` and `events_url`. |
| `GET /v1/sessions/{session_id}/turns/{turn_id}/events` | Streams turn events as SSE. Supports `Last-Event-ID` replay. A disconnect does not cancel the turn. |
| `DELETE /v1/sessions/{session_id}/turns/{turn_id}` | Requests cancellation. Returns `202` with `status: "cancelling"`. |

Each native SSE event has an `id`, an `event` name, and JSON `data`:

- `turn.started`: `session_id`, `turn_id`, `request_id`, `model`, and `created_at`.
- `text.delta`: `seq` and `delta`.
- `tool.started`: `call_id`, `name`, `command`.
- `tool.finished`: `call_id`, `ok`, and `output` or `error`.
- `turn.completed`: `request_id`, `session_id`, `turn_id`, `model`, `created_at`, `text`, `finish_reason`, `steps`, `delta_count`, and optional canonical `usage`.
- `turn.failed`: `code`, `message`, and `retryable`.
- `turn.cancelled`: `reason`.

A `messages` turn uses client-owned history, like the canonical profile.
`message` turns keep server-side stored history. Canonical `generation` limits
apply to `messages` input and are clamped to the configured model limit.

Failure codes include `bad_request`, `not_found`, `turn_in_progress`,
`persistence`, `timeout`, `max_steps`, `max_tool_calls`,
`upstream_timeout`, `upstream_unavailable`, `upstream_error`, `cancelled`,
and `turn_failed`. Native and OpenAI profiles keep their legacy error aliases.
Native HTTP errors use this shape:

```json
{"error": {"code": "not_found", "message": "...", "retryable": false}}
```

### OpenAI facade

| Method and path | Result |
|---|---|
| `GET /v1/models` | Lists the single model `talk`. |
| `POST /v1/chat/completions` | OpenAI-compatible chat completion, streaming or non-streaming. |

The facade ignores the request `model` and uses `llm.model` from the config.
It accepts `messages` with `system`, `developer`, `user`, and `assistant`
roles. System and developer messages are ignored. The last message must be
`user` and must not be empty. Message content can be a string or an array of
text parts.

Each facade request imports its history into a new session, then runs one
turn through the shared turn service. Tool events are suppressed and only
visible assistant text is sent. For `stream: true`, the response is SSE
`chat.completion.chunk` data, optional `usage` data, and `[DONE]`. Errors
before the first stream chunk are typed JSON HTTP errors. Errors after the
first chunk send an SSE `error` data frame, omit `[DONE]`, and close the
stream. A client disconnect cancels the turn and keeps completed messages.
The facade keeps the old `bad_request` and `upstream_unavailable` codes.

### Canonical profile

Send `X-Talk-Protocol: 1` to `POST /v1/chat/completions`. The request accepts
exactly one of `messages` or `message`, optional lowercase ULID IDs, and
optional `generation` and `metadata`. `messages` input is client-owned;
`message` input uses stored session history. Streams use canonical event
names and tool events. Complete responses use the canonical result object
with tool summaries. Errors use the common envelope with normalized codes
and retryability. `POST /v1/requests/{request_id}/cancel` cancels by request
ID.

### VCHP profile

Send `X-Voice-Protocol: 1` to `POST /v1/chat/completions` with required
`protocol_version: "1"`, lowercase ULID `request_id`, `session_id`, and
`turn_id`, `model`, boolean `stream`, and `messages`. An unknown `session_id`
is accepted as a correlation ID for client-owned history. Tool events are
suppressed. Streams use `response.started`, `response.text.delta`,
`response.completed`, and `response.failed`. A cancelled stream ends with
`response.failed` and code `cancelled`. A complete request cancelled before
it finishes returns the VCHP completion object with `finish_reason:
"cancelled"`. HTTP errors use the common envelope with top-level `request_id`
and normalized codes.

### TUI client and loopback adapter

`talk-cli` uses the canonical Talk profile. It has a canonical HTTP client
that sends `X-Talk-Protocol: 1`, generated lowercase ULIDs, and canonical
`messages` input. The client parses SSE across byte boundaries, ignores
comments, and checks event IDs, order, delta sequence, `delta_count`, tool
pairs, and the one-terminal-event rule. An early close without a terminal
event is an incomplete error, not a finished turn. It decodes the common
error envelope, keeps unknown codes, and applies the retry rules from
`talk-protocol.md` Section 8.

Chabeau still speaks OpenAI Chat Completions. `talk-cli` starts a loopback
adapter on `127.0.0.1:0` and sets `OPENAI_BASE_URL` to its ephemeral port.
The adapter serves `/v1/models` and `/v1/chat/completions`, sends one
canonical `messages` turn for each Chabeau request, suppresses tool events,
and returns OpenAI chunks, one completion, or OpenAI error responses. Errors
before the first delta become HTTP errors. Errors after the first delta
become SSE error frames without `[DONE]`. When Chabeau closes a request or
`talk-cli` exits, the adapter cancels active canonical turns by request ID.
The adapter binds loopback only, does not print its URL, and stops on exit.

Run `cargo test -p talk-cli` for client and adapter tests. Run
`python3 talk/test_protocol.py` after `cargo build -p talkd` for the raw-HTTP
profile smoke test. `cargo test -p talkd` includes the profile and hardening
tests.

## VFS paths

The Talk VFS is in memory over the RDF graph. It is not the host filesystem.

| Path | Access | Content |
|---|---|---|
| `/user/name.txt` | Read and write | User name. A read returns `The user's name is: <NAME>` (empty when unset). A write replaces the name and updates `profile.ttl`. Invalid or blank names fail. |
| `/user/profile.ttl` | Read only | Turtle profile from the RDF graph. |
| `/sessions` | Read only | Directory of session IDs. |
| `/sessions/{session_id}/transcript.ttl` | Read only | Turtle transcript for the session. |

The `bash` tool works on absolute VFS paths with one bounded command. It
supports `ls`, `cat`, `head`, `tail`, `stat`, `find`, `grep`, `echo` with
`>` and `>>`, `mkdir`, `touch`, `rm`, `mv`, and `cp`. Pipes, background jobs,
subshells, and other unsupported syntax fail with a clear error. Writes and
removals to read-only paths return errors.

## Limits

- Native `message` input: at most 32 KiB. Empty messages are rejected.
- OpenAI, canonical, and VCHP messages: each message at most 32 KiB and
  imported history at most 256 KiB.
- Native event replay buffer: at most 4096 events per turn. Old events are
  dropped when the buffer is full. Completed and failed turns stay replayable
  for 60 seconds.
- SSE keep-alive heartbeat: every 15 seconds.
- Agent limits come from `config/talk.toml`: default `max_steps` 6,
  `max_tool_calls` 8, `max_history_messages` 12, `max_history_chars` 6000,
  `turn_timeout_seconds` 90, and `tool_output_bytes` 8192.
- Model call limit: `llm.max_tokens` per call and
  `llm.idle_timeout_seconds` idle timeout.
- Bash tool: command text at most 512 bytes. Output is cut at
  `agent.tool_output_bytes` with an output-truncated marker. Commands also
  stop at the turn deadline.
- Live turns are in memory. On restart, finished and running turn event
  streams are gone. Sessions, names, messages, and transcripts remain in the
  RDF graph, and a session can run a new turn after restart.
