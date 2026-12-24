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
| `agent.max_tool_result_chars` | Optional. Maximum tool result characters kept for context. Defaults to `8192`. |
| `context.enabled` | Optional. Turns on Ogham context management. Defaults to `true`. |
| `context.compact_at` | Optional. Compaction threshold percent. Require `0 < compact_target < compact_at < hard_limit <= 100`. |
| `context.compact_target` | Optional. Target percent after compaction. |
| `context.hard_limit` | Optional. Hard limit percent, at most `100`. |
| `context.recent_turns` | Optional. Recent turns kept through compaction. Defaults to `4`. |
| `context.output_reserve` | Optional. Tokens reserved for output. Must be above zero. |
| `context.safety_margin` | Optional. Token safety margin, `0.0` up to but not including `0.5`. |
| `context.window_tokens` | Optional. Model window budget. Must be above zero. |
| `context.compression` | Optional. Compression mode name. Must not be empty. |
| `context.reversible` | Optional. Keeps folded originals in CCR. Defaults to `true`. |
| `context.retention` | Optional. Fold retention name. Must not be empty. |
| `context.ccr_path` | Optional. Persistent CCR path. Required and non-empty when `context.reversible = true`. |
| `frames.enabled` | Optional. Turns on the Conversational Frame Engine. Defaults to `true`. |
| `frames.max_suspended` | Optional. Suspended frame limit, `0` to `32`. Zero disables the stack. |
| `frames.max_known` | Optional. Known-fact limit, `1` to `1024`. |
| `frames.max_missing` | Optional. Missing-item limit, `1` to `1024`. |
| `frames.max_plan` | Optional. Plan step limit, `1` to `128`. |
| `frames.max_goal_chars` | Optional. Goal character limit. Must be above zero. |
| `frames.max_update_bytes` | Optional. Frame update byte limit, `256` to `16384`. |
| `frames.persist_suspended` | Optional. Persist suspended frames. |
| `frames.archive_completed` | Optional. Archive completed and cancelled frames. |
| `frames.completed_retention_seconds` | Optional. Archive retention time. Must be above zero. |
| `frames.strict` | Optional. Make a frame persistence failure fail the turn. |
| `data.max_items` | Optional. Maximum items per batch, `1` to `1024`. |
| `data.max_value_bytes` | Optional. Maximum value size, up to `1048576` bytes. |
| `data.max_batch_bytes` | Optional. Maximum batch size, up to `4194304` bytes. |
| `data.allowed_roots` | Optional. Non-empty list of allowed root names. Unknown, overlapping, and protected roots (`runtime`, `process`, `scheduler`) fail validation. |
| `request.model` | Optional. Default model profile name. Defaults to `default` and must name an existing profile. |
| `request.max_depth` | Optional. Delegation depth, `0` to `8`. Zero disables nested delegation. |
| `request.max_tokens` | Optional. Delegated output token limit. Must be above zero. |
| `request.temperature` | Optional. Delegated temperature, `0.0` to `2.0`. |
| `request.timeout_seconds` | Optional. Delegated request timeout. Must be above zero. |
| `request.max_context_bytes` | Optional. Delegated context limit. Must be above zero. |
| `request.allow_tools` | Optional. Allow tools in delegated requests. Defaults to `false`. |
| `tasks.max_active_tasks` | Optional. Maximum active tasks. Must be above zero. |
| `tasks.max_schedules` | Optional. Maximum schedules. Must be above zero. |
| `tasks.shell_timeout_seconds` | Optional. Shell task timeout. Must be above zero. |
| `tasks.history_retention_seconds` | Optional. Task history age limit. Must be above zero. |
| `tasks.history_max_entries` | Optional. Task history count limit. Must be above zero. |
| `tasks.ps_scope` | Optional. `session` or `global`. Defaults to `session`. |
| `scheduler.enabled` | Optional. Turns on the scheduler. Defaults to `true`. |
| `scheduler.default_timezone` | Optional. Valid IANA timezone name. Defaults to `UTC`. |
| `scheduler.max_overlap` | Optional. `skip`, `queue`, `allow`, or `replace`. Defaults to `skip`. |
| `scheduler.missed_policy` | Optional. `skip` or `once`. `all` is rejected. Defaults to `skip`. |
| `scheduler.max_history_per_schedule` | Optional. Execution history limit per schedule. Must be above zero. |
| `models.<name>` | Optional named model profile. It must set `model`, `host`, `max_tokens`, and `temperature`; it does not reuse `[llm.openai]`. It can also set `idle_timeout_seconds`, `api_key_env`, and `cache_ip`. The name `default` is reserved for `[llm]`. |

`agent.max_history_messages` and `agent.max_history_chars` are legacy
fallback limits. They apply only when `[context] enabled = false`. With
context enabled, Ogham budgets govern conversation history. When context is
disabled, the old flat trimming behavior remains with these two values.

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

Tests:

```text
cargo test --workspace --all-targets
cargo build -p talkd -p talk-cli
python3 talk/test_contracts.py
python3 talk/test_protocol.py
```

`cargo test --workspace --all-targets` runs all unit, component, black-box,
security, fault, limit, and restart-matrix tests. `python3
talk/test_contracts.py --through-phase N` checks the contract manifest for
phases up to `N`; with no flag it checks all phases. `talk/test_contracts_selftest.py`
tests the gate script. `python3 talk/test_protocol.py` is the raw-HTTP smoke
test for all four protocol profiles and needs a built `talkd`. `cargo test -p
talk-cli` runs the client and loopback adapter tests.

## VFS paths

The Talk VFS is in memory over the RDF graph. It is not the host filesystem.
It is read-only for the model. Persistent data changes only through the
`data` tool.

| Path | Access | Content |
|---|---|---|
| `/user/name.txt` | Read only | User name. A read returns `The user's name is: <NAME>` (empty when unset). |
| `/user/profile.ttl` | Read only | Turtle profile from the RDF graph. |
| `/genome`, `/personality`, `/behavior`, `/relationship`, `/goals`, `/knowledge`, `/projects` | Read only | Persistent data roots. |
| `/scripts`, `/requests` | Read only | Script and request files from data, with compatibility aliases `/scripts/<name>.sh` and `/requests/<name>.txt`. |
| `/sessions`, `/sessions/{session_id}/transcript.ttl` | Read only | Session list and Turtle transcripts. |
| `/conversation/frames/active`, `/conversation/frames/suspended`, `/conversation/frames/completed` | Read only | Frame views. |
| `/conversation/history/folds` | Read only | Fold summaries and recall originals. |
| `/process/active`, `/process/completed`, `/process/failed`, `/process/stats` | Read only | Task views. `ps` and `kill` act on the same task registry. |
| `/scheduler/entries`, `/scheduler/history`, `/scheduler/status` | Read only | Schedule definitions, history, and status. |
| `/runtime/capabilities`, `/runtime/policies`, `/runtime/diagnostics` | Read only | Runtime descriptions without secrets. |

## Tools and tasks

The model receives the public tools `bash`, `data`, and `request` in fixed
order, plus the hidden `frame` control. The hidden control emits no public
tool event or normal tool message.

- `bash` runs one command on the semantic VFS. The tool call must be a JSON
  object with a string `command` field. The working directory is `/`, and
  relative paths resolve from it for `ls`, `lsinfo`, and the other path
  commands. It supports `ls`, `cat`,
  `head`, `tail`, `stat`, `find`, `grep`, `lsinfo`, `rdf`, `ps`, `kill`, and
  `sched`. It cannot write data, use a host shell, read host files, or use
  the network. Pipes, redirection, background jobs, subshells, and unknown
  syntax fail.
- `data` applies one atomic `items` batch with `set` and `delete`. Protected
  roots (`runtime`, `process`, `scheduler`) and read-only paths are denied.
  A failed item commits nothing.
- `request` delegates to a configured model profile. Profiles come only from
  `[llm]` or `[models.<name>]`; arbitrary hosts are rejected. A delegated
  request never receives the `data` tool and cannot call `request` past
  `request.max_depth`.

Tasks share one registry and history with kinds `turn`, `request`,
`schedule`, and `shell`. `ps` lists active and recent tasks by
`tasks.ps_scope`; `kill` cancels a task and its children. Protected tasks
reject kill. Shell scripts (`/scripts/<name>.sh`) use the same safe command
language as `bash`, with output capped by `agent.tool_output_bytes` and the
`tasks.shell_timeout_seconds` timeout. `.txt` files are request files, not
shell scripts. Request front matter starts only when the first line is `---`
and supports `model`, `output`, and `timeout`; unknown keys fail the run.

## Schedules

Schedules are persisted in the task-history graph and reload on boot. Use
`/scripts/<name>.sh` as a shell target or `/requests/<name>.txt` as a request
target. `sched add` supports `cron`, `at`, and `in` expressions; `sched list`,
`show`, `cancel`, `enable`, and `disable` manage them. Timezones must be valid
IANA names. Overlap policies are `skip` (default), `queue`, `allow`, and
`replace`. Missed policies are `skip` (default) and `once`. A running task on
restart becomes `interrupted`; schedule definitions and bounded history stay.
When `scheduler.enabled = false`, no schedules load and `sched` returns a
clear disabled error.

## Context, frames, and restart

Ogham context management accumulates user, assistant, and tool messages,
compacts at `context.compact_at`, keeps recent turns, and stores folded
originals in the CCR at `context.ccr_path` for recall under
`/conversation/history/folds`. The hard limit fails the turn with
`context_too_large` and sends no oversized prompt. The active frame appears in
the dynamic prompt overlay; frames persist in the RDF graph and are protected
runtime state. A frame store write failure fails the turn with `persistence`
when `frames.strict = true` and keeps the last good state with a diagnostic
otherwise.

Sessions, transcripts, data, frames, schedules, task history, and CCR recall
survive restart. Live turn event streams do not survive restart. On graceful
shutdown, `talkd` cancels active turns and task children and stops the
scheduler driver without deleting schedules. A malformed persisted schedule or
frame fails boot with its ID.

## Limits and security

- Native `message` input: at most 32 KiB. OpenAI, canonical, and VCHP
  messages: at most 32 KiB each and 256 KiB imported history. Empty messages
  fail.
- Data: `data.max_items` per batch, `max_value_bytes` per value,
  `max_batch_bytes` per batch, at most 8 path segments, and at most 256 path
  bytes.
- Frames: `frames.max_suspended`, `max_known`, `max_missing`, `max_plan`,
  `max_goal_chars`, and `max_update_bytes` are enforced before state changes.
- Agent and model calls: `agent.max_steps`, `agent.max_tool_calls`,
  `agent.turn_timeout_seconds`, `agent.tool_output_bytes`,
  `agent.max_tool_result_chars`, `llm.max_tokens`, and
  `llm.idle_timeout_seconds`.
- Tasks and schedules: `tasks.max_active_tasks`, `tasks.max_schedules`,
  `tasks.shell_timeout_seconds`, `tasks.history_max_entries`, and
  `tasks.history_retention_seconds`.
- Protocol replay: at most 4096 events per turn and 60 seconds of retention.
  SSE keep-alive heartbeat: every 15 seconds.
- Secrets from `*_api_key_env` never appear in prompts, health responses,
  events, task records, logs, or diagnostics. The API key is sent only as
  the upstream `Authorization` header.
