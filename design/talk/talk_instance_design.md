# Talk — Separate Agent Instance Design

Status: design only. Build plan: five phases.

## 1. Summary

Talk is a second, isolated agent instance in this repository. It uses the plugin system, its own RDF store, its own VFS, its own configuration, and its own run script. It does not change the behavior of the main Metamind server.

Defaults:

- LLM model: `ternary-bonsai-2-4b-mlx`
- OpenAI-compatible host: `http://zincbook.local:8000`
- API key: none. The client sends no `Authorization` header for this host.
- Brain: one basic agent loop with one `bash` tool over a VFS.
- Character: a sarcastic robot. Replies are 1 to 3 sentences.
- Interface: async HTTP API with streamed responses, plus an OpenAI-compatible facade.
- Client: a CLI TUI built on [Chabeau](https://github.com/permacommons/chabeau).
- Data: an RDF graph is the source of truth. The VFS presents that data as files and directories.

Out of scope for the first version: HEELO primitives, memory and goals, multi-user accounts, plugin hot reload, remote access without a token, and arbitrary host shell commands.

## 2. Files and isolation

```text
config/talk.toml                  Talk configuration
run-talk.sh                       Top-level run script
talk/
  crates/
    talk-pack/                    Config, plugin pack, typed faces, loop, VFS, RDF access
    talkd/                        Async HTTP server
    talk-cli/                     Chabeau-based TUI wrapper
  prompts/system.md               Talk system prompt
  chabeau/config.toml             Template for the isolated Chabeau config
data/talk/                        Runtime data (ignored by git)
  graph/                          Talk RDF database
  chabeau/                        Chabeau config and saved sessions
  talkd.log                       Server log when started by run-talk.sh
```

Isolation rules:

- `talk/crates/*` are members of the root Cargo workspace. They use root crates as path dependencies. They do not change root binaries.
- The Talk graph is opened at `data/talk/graph`. The main server uses `data/core/graph` and never opens the Talk store.
- `talkd` reads only `config/talk.toml`. It does not read `config/server.toml` or `config/llm.toml`.
- Shared changes are additive: new workspace members, the new script, the new config, and a prefix rule in the plugin catalog for VFS bindings.
- `run-talk.sh` lives at the repository root and is the only entry point for build and launch.

## 3. Configuration

`config/talk.toml` holds the complete instance configuration:

```toml
[server]
bind = "127.0.0.1"
port = 8901

[llm]
model = "ternary-bonsai-2-4b-mlx"
max_tokens = 192
temperature = 0.7
idle_timeout_seconds = 60

[llm.openai]
host = "http://zincbook.local:8000"
api_key_env = ""                  # empty means no key and no Authorization header

[agent]
max_steps = 6
max_tool_calls = 8
max_history_messages = 12
max_history_chars = 6000
turn_timeout_seconds = 90
tool_output_bytes = 8192

[prompt]
path = "talk/prompts/system.md"

[plugins]
harness = "talk"
pack = "talk-core"

[storage]
graph_path = "data/talk/graph"
```

Rules:

- `TALK_CONFIG` overrides the config path. Default: `config/talk.toml`.
- `[llm.openai] host` is an origin. It also accepts a URL that ends in `/v1`. Both forms resolve the chat endpoint to `{host}/v1/chat/completions`. Trailing slashes are ignored.
- `api_key_env = ""` is the default. The OpenAI client then omits the `Authorization` header.
- If `api_key_env` names an environment variable, `talkd` reads the key from that variable. A named but missing or empty variable is a boot error. Secrets never go in TOML.
- Unknown keys are errors. The config parser uses `deny_unknown_fields`.
- `server.bind` must be a loopback address in v1. Boot rejects non-loopback binds. Client authentication and remote bind are later work.
- The server does not call the LLM at boot. A bad host or a down upstream appears as a turn error.

## 4. Plugin composition

### 4.1 Boot path

```text
config/talk.toml
  -> TalkConfig
  -> FileConfig { harness: "talk", plugins: [...] }
  -> PluginManager::discover_all + apply_config
  -> active binding snapshot
  -> frozen Arc<TalkRuntime>
  -> HTTP routes and agent loop use typed faces only
```

- Each Talk plugin is a `mm-plugin-core::Plugin` with a normal manifest. `talk-pack` builds six plugins in the `talk-core` pack.
- Each plugin receives its typed dependencies in its constructor. `apply` checks its config and dependencies, registers its typed face in a `TalkRuntimeBuilder`, and returns a `PluginHandle`.
- `PluginManager::apply_config` decides the active set and start order. If it fails, the builder is dropped and the process exits non-zero. There is no fallback path.
- After a successful apply, the builder freezes into one immutable `Arc<TalkRuntime>`. A turn uses that snapshot from start to end.
- v1 has no hot reload. A config or plugin change needs a restart.
- Routes in `talkd` call only the `agent.manage` face. They do not import the LLM client, the shell, or the RDF store.

### 4.2 Plugins and contracts

| Plugin | Section | Provides | Requires | Work |
|---|---|---|---|---|
| `talk-rdf` | `graph` | `identity.service`, `conversation.history` | none | Owns the Talk `GraphEngine`. Seeds the user role. Reads and writes the user name. Creates sessions and stores messages. |
| `talk-vfs` | `vfs` | `vfs.provider.rdf`, `vfs.layer.talk`, `environment.files` | `identity.service`, `conversation.history` | Builds the VFS tree. Projects RDF data as files. Maps writes back to RDF. |
| `talk-bash` | `tools` | `environment.exec`, `tools.execute` | `vfs.layer.talk`, `environment.files` | Runs the bounded bash command subset on the VFS. Exposes the `bash` tool. |
| `talk-prompt` | `prompt` | `prompt.assemble` | `conversation.history` | Loads `system.md`. Builds the system prompt, trimmed history, and user message. |
| `talk-llm` | `model` | `llm.complete` | none | Calls the configured OpenAI-compatible host. Supports streaming, tool calls, and an optional key. |
| `talk-loop` | `agent` | `agent.manage` | `prompt.assemble`, `llm.complete`, `tools.execute`, `conversation.history` | Runs one turn: model call, tool calls, final answer, persistence, event output. |

Active bindings in a healthy boot: `identity.service`, `conversation.history`, `vfs.provider.rdf`, `vfs.layer.talk`, `environment.files`, `environment.exec`, `tools.execute`, `prompt.assemble`, `llm.complete`, `agent.manage`.

### 4.3 Catalog change

`mm-plugin-core` checks resource IDs against a fixed list. That list has only two VFS example IDs. Talk needs `vfs.provider.rdf` and `vfs.layer.talk`.

Change the catalog check so that `vfs.provider.<name>` and `vfs.layer.<name>` are valid when `<name>` is non-empty and uses only lowercase letters, digits, and hyphens. Keep the 18 non-VFS IDs exact. Add tests for the two Talk IDs and for rejected IDs such as `vfs.provider.` and `vfs.layer.Bad`.

### 4.4 Typed faces

`TalkRuntime` holds plain Rust handles:

- `identity`: `read_name() -> Option<String>`, `write_name(name) -> Result<()>`.
- `history`: create session, append message, read recent messages, list sessions, read one transcript.
- `files`: list, stat, read, write, remove, rename, copy on VFS paths.
- `exec`: run one command string, with byte and time limits.
- `prompt`: assemble messages for a session and a user message.
- `llm`: stream one completion and return text plus tool calls.
- `tools`: execute one model tool call and return a model-facing result.
- `agent`: start a turn, subscribe to its events, cancel it.

Only faces whose contracts are in the active snapshot are callable.

## 5. RDF store and VFS

### 5.1 RDF store

`talk-rdf` opens one `mm-graph::GraphEngine` at `[storage] graph_path`. The engine uses cubecast over RocksDB. Talk uses the existing known graph IRIs in its own database:

- `urn:mm:graph:user` holds the user profile.
- `urn:mm:graph:agent` holds sessions, turns, and messages.

Bootstrap writes only these facts, idempotently:

```turtle
<urn:mm:person:user> <urn:mm:role> "primary-user" .
```

Talk does not seed a user name. Unlike the main server, it does not generate a fake name. An empty name is valid and means "not known yet".

Name storage:

```turtle
<urn:mm:person:user> <urn:mm:name> "Ada" .
```

A name write replaces this literal. It trims leading and trailing whitespace, rejects empty text, control characters, and text over 80 characters. RDF failure returns an error and keeps the old value.

Session storage in `urn:mm:graph:agent` uses `urn:mm:talk:` terms:

- Session: `urn:mm:talk:session:<ulid>`, type `urn:mm:talk:Session`.
- Message: `urn:mm:talk:message:<ulid>`, with `urn:mm:talk:inSession`, `urn:mm:talk:role`, `urn:mm:talk:content`, `urn:mm:talk:seq`, and optional tool-call fields.
- Store the user message before the first model call. Store each completed assistant or tool message as it completes. A cancelled or failed turn keeps the messages that already completed.

Writes go through an async mutex inside `talk-rdf`. Reads use the cubecast store directly. No second cache holds names or transcripts.

### 5.2 VFS tree

The VFS is a projection of the two graphs. It has no separate file backend.

| Path | Access | Content |
|---|---|---|
| `/user/` | list | Directory from the user profile. |
| `/user/name.txt` | read, write | `The user's name is: <NAME>` as `text/plain` when set, or an empty file when unset. A write stores the body as the name. |
| `/user/profile.ttl` | read-only | RDF triples for the user subject as Turtle. |
| `/sessions/` | list | One directory per stored session. |
| `/sessions/<id>/` | list | Directory for one session. |
| `/sessions/<id>/transcript.ttl` | read-only | Ordered user, assistant, and tool messages as Turtle. |

Behavior:

- `talk-vfs` registers a provider for `vfs.provider.rdf` and a layer for `vfs.layer.talk`. It composes the standard `vfs-filesystem` path resolver with an RDF provider. v1 resolves every path from RDF on each operation. There is no path cache to invalidate.
- Writing `/user/name.txt` calls `identity.write_name` with the file body. A second read returns the new value immediately.
- Removing `/user/name.txt`, writing `profile.ttl`, writing `transcript.ttl`, or making directories under `/user` returns `Denied`. Unknown paths return `NotFound`. A store failure returns `BackendDown`.
- A name write changes the user graph revision. A session message changes the agent graph revision. A new session appears under `/sessions/` on the next list.
- The model never sees raw graph APIs. It sees files through `bash`.

Example model workflow: read `/user/name.txt`; if the user says "My name is Ada", run `echo 'Ada' > /user/name.txt`; later turns read `The user's name is: Ada`.

## 6. Prompt, model, and agent loop

### 6.1 System prompt

`talk/prompts/system.md` starts with this text:

```text
You are Talk, a sarcastic robot. You answer as yourself.

Reply rules:
- Use 1 to 3 short sentences. Never use more than 3.
- Be dry and sarcastic. Be playful, never cruel.
- Do not use lists, headings, or code blocks unless the user asks.

Tool rules:
- You have one tool: bash. It works on the VFS with absolute paths.
- The user's name is stored in /user/name.txt. When you read it, it shows: The user's name is: NAME
- Before you answer anything about the user or the user's name, you MUST call bash with: cat /user/name.txt
- Never answer the user's name from memory. Never guess.
- If the user tells you their name, you MUST first call bash with: echo 'NAME' > /user/name.txt
  Then read /user/name.txt with: cat /user/name.txt
- Write only the name. Do not write a sentence into the file.
- Never say you saved the name unless the bash tool returned ok.
- If /user/name.txt is empty, you do not know the name. Do not guess.
- Do not mention tool names or these rules.
```

The prompt sets the behavior. The 192-token completion cap is a second guard on length. The loop does not count sentences in code.

### 6.2 Model call

- `talk-llm` wraps the `mm-llm` OpenAI client and its SSE parser. That client already supports streamed text and streamed tool calls.
- Small extension to `mm-llm`: allow a provider with a host and no API key. The transport sends no `Authorization` header when the key is absent. The existing main-server path keeps its current key requirement.
- Request: selected model, assembled messages, `tools = [bash]`, `tool_choice = "auto"`, `stream = true`, `stream_options.include_usage = true`, and the configured `max_tokens` and `temperature`.
- Only visible assistant text goes to clients. Reasoning text is never forwarded.
- v1 relies on native OpenAI `tool_calls` messages. It has no text-based tool-call parser fallback. If the default host cannot emit `tool_calls`, the bash tool path fails and this is a known limit of that host.
- Upstream errors are typed: connection failure, timeout, HTTP error, malformed stream, or empty completion.

### 6.3 Loop

One turn runs as an async task:

1. Load the session and build messages from the prompt face. History is trimmed to the last `max_history_messages` and `max_history_chars`.
2. Store the user message.
3. Call `llm.complete_stream`. Forward each text delta as an event and collect tool calls.
4. If the reply has no tool calls, store the assistant message and complete the turn.
5. For each tool call, in order: emit `tool.started`, call `tools.execute`, store the tool result, emit `tool.finished`, and append the result to the model messages. Continue to step 3.
6. Stop with `turn.failed` when a limit is hit (`max_steps` or `max_tool_calls`), the turn deadline expires, or the LLM call fails. Stop with `turn.cancelled` when the cancel token fires.

A failed bash command is a normal tool result with `ok: false`. The model may recover. It is not a turn failure by itself.

### 6.4 Bash tool

The model-facing tool is named `bash`. Its schema is one field:

```json
{"command": "string"}
```

`talk-bash` parses one command line and executes it through `vfs-bashkit::Shell` on the VFS. v1 supports:

- `ls`, `cat`, `head`, `tail`, `stat`, `find`, `grep`
- `echo` with `>` and `>>` redirection
- `mkdir`, `touch`, `rm`, `mv`, `cp`
- Absolute paths, simple quoted arguments, and one optional redirection

It does not support pipes, `;`, `&&`, variables, globbing, command substitution, `cd`, or background jobs. It does not spawn a host shell, read host files, run binaries, or use the network. Unknown syntax returns a short error that lists supported commands. The tool description gives the same list and one name-write example.

Limits: command length 512 bytes, stdout/stderr at most `tool_output_bytes`, one command at a time, and the remaining turn deadline as the time limit. Truncated output ends with a clear marker. Every result is `{"ok": true, "stdout": "..."}` or `{"ok": false, "error": "..."}`.

## 7. HTTP interface

`talkd` is an Axum server on `[server] bind:port`. One `AppState` holds the config, the frozen `TalkRuntime`, and an in-memory turn table. RDF is the durable state. The turn table holds only live tasks, cancel tokens, and replay buffers.

### 7.1 Native API

| Method and path | Result |
|---|---|
| `GET /healthz` | `200` with model, host, graph path, graph revision, and active bindings. No secrets. |
| `POST /v1/sessions` | `201 {"session_id": "<ulid>"}`. Creates the session in RDF. |
| `POST /v1/sessions/{id}/turns` body `{"message": "..."}` | `202 {"turn_id": "<ulid>", "events_url": "/v1/sessions/{id}/turns/{turn_id}/events"}`. The turn runs in a spawned task. |
| `GET /v1/sessions/{id}/turns/{turn_id}/events` | `text/event-stream` with replay from event 1, or from `Last-Event-ID`. |
| `DELETE /v1/sessions/{id}/turns/{turn_id}` | `202`. Requests cancellation. |
| `GET /v1/models` | OpenAI-style model list with id `talk`. Used by Chabeau. |
| `POST /v1/chat/completions` | OpenAI-compatible facade for Chabeau. See 7.4. |

A session accepts one running turn at a time. A second POST returns `409 {"error":{"code":"turn_in_progress",...}}`. Unknown sessions or turns return `404`. Empty or oversized messages return `400`.

### 7.2 Turn events

Each event has a per-turn `id` sequence number. The terminal event is `turn.completed`, `turn.failed`, or `turn.cancelled`.

| Event | Data fields |
|---|---|
| `turn.started` | `session_id`, `turn_id` |
| `text.delta` | `delta` |
| `tool.started` | `call_id`, `name`, `command` |
| `tool.finished` | `call_id`, `ok`, `output` or `error` |
| `turn.completed` | `text`, `steps`, optional `usage` |
| `turn.failed` | `code`, `message` |
| `turn.cancelled` | `reason` |

SSE rules:

- `Content-Type: text/event-stream`, `Cache-Control: no-cache`.
- Send a comment heartbeat every 15 seconds.
- Keep a bounded replay buffer per live turn. A disconnected native client may reconnect and resume. A disconnect does not cancel the turn.
- The buffer is removed after the turn ends and its retention time expires. Native reconnect is for live turns only in v1. RDF keeps the messages.
- `DELETE` sets the cancel token. The loop checks it before and after each LLM call and tool call. Dropping the upstream HTTP request cancels an in-flight model call. Completed messages stay stored.

Error response shape for non-stream routes: `{"error":{"code":"...","message":"..."}}`. Codes include `bad_request`, `not_found`, `turn_in_progress`, `upstream_unavailable`, `upstream_timeout`, and `upstream_error`.

### 7.3 OpenAI-compatible facade

Chabeau speaks OpenAI Chat Completions. The facade lets the stock Chabeau TUI use Talk without a fork:

- `GET /v1/models` returns `talk`.
- `POST /v1/chat/completions` accepts standard messages and the `stream` flag. A stream request returns OpenAI `chat.completion.chunk` SSE objects and ends with `data: [DONE]`.
- Each request is one turn. The facade creates a fresh Talk session, imports all supplied messages before the last user message as history, submits the last user message as the turn, runs the same loop, and streams only assistant text. Tool calls stay inside `talkd`.
- The server always uses `[llm] model` from `config/talk.toml`. The requested model name is only an alias.
- If the turn fails before any text is sent, return an HTTP error JSON body. If it fails after streaming starts, send an error frame and close the stream. A client disconnect cancels the turn.
- Non-stream requests return one `chat.completion` object.

The native API remains the full interface. Tool events, turn ids, cancellation, and replay are available there. The facade is a narrow adapter for the TUI.

## 8. Client and run script

### 8.1 Chabeau client

`talk-cli` is a small binary that embeds Chabeau as a library and starts its TUI. Pin Chabeau at commit `54f7c711cf378b88703a6156448159e40cda1d28` (version `0.7.4-dev`, 2026-12-13, license CC0-1.0). Update the pin only with a decoder compatibility test.

At startup, `talk-cli`:

1. Reads `config/talk.toml` and resolves the Talk URL. `--url` and `TALK_URL` override it.
2. Copies `talk/chabeau/config.toml` to `data/talk/chabeau/config.toml` when the target is missing. Sets `CHABEAU_CONFIG_DIR` to that directory. This keeps Chabeau settings and saved sessions out of the repository files.
3. Sets `OPENAI_BASE_URL={talk_url}/v1` and `OPENAI_API_KEY=talk-local`. Chabeau's environment mode requires a non-empty key. `talk-local` is a local placeholder. `talkd` ignores it, and it is never sent to the LLM host.
4. Calls `chabeau::ui::chat_loop::run_chat` with model `talk`, provider `None`, `env_only: true`, and `disable_mcp: true`. Characters, personas, and presets are off.

The TUI gives streamed replies, Markdown and syntax rendering, themes, multi-line input, transcript scrolling, and normal exit controls. It does not need to know about tool calls or RDF. The template theme uses a robot-like accent color and leaves Markdown and syntax highlighting on.

The wrapper has no separate `say` mode in v1. TUI behavior comes from Chabeau, not from new renderer code.

### 8.2 `run-talk.sh`

```text
./run-talk.sh            Build, start talkd, wait for /healthz, open the TUI, then stop talkd.
./run-talk.sh server     Build talkd and run it in the foreground with logs on the terminal.
./run-talk.sh client     Build talk-cli and connect to a running server.
```

Behavior:

- The script changes to the repository root first.
- Build with `cargo build -p talkd -p talk-cli`.
- In default mode, start `talkd --config "$TALK_CONFIG"` in the background with logs in `data/talk/talkd.log`. Wait up to 15 seconds for `GET /healthz`. On failure, print the log and exit.
- Start `talk-cli --config "$TALK_CONFIG"`. Server logs stay out of the terminal so they do not corrupt the TUI.
- Stop `talkd` with `TERM` on every exit path, then wait for it. A second `run-talk.sh` uses a lock file at `data/talk/server.lock` to refuse a duplicate server.
- The script never starts, stops, or reconfigures the main Metamind server.

## 9. Build phases

### Phase 1 — Instance skeleton, RDF store, and VFS

Goal: boot a separate Talk instance through the plugin manager and prove that the RDF store and VFS work.

Build:

- Add `config/talk.toml`, `talk/prompts/system.md`, the three Talk crates, and workspace members.
- Add the VFS prefix rule in `mm-plugin-core` with tests.
- Build `talk-pack` config parsing, `TalkRuntime`, `talk-rdf`, and `talk-vfs`.
- Open `data/talk/graph`. Seed only the user role. Add name read/write, the VFS tree, and the RDF error mapping.
- Add `talkd --check`: boot through `PluginManager`, verify active bindings, then exit. `/healthz` reports the same state.
- Create `run-talk.sh` with a `server` mode that can run the health endpoint. TUI mode comes in Phase 4.

Exit:

- A missing requirement or a bad manifest stops boot with a non-zero exit and no partial server.
- `/user/name.txt` reads empty on a new store. Writing `Ada` persists after closing and reopening the graph.
- `/user/profile.ttl` shows `urn:mm:name "Ada"`. `/user/` lists `name.txt` and `profile.ttl`.
- Removing or writing a read-only VFS path returns `Denied`.
- The main server tests still pass with the catalog change.

### Phase 2 — Prompt, model, bash tool, and agent loop

Goal: complete a full turn against the configured model, with RDF-backed name use.

Build:

- Add the optional-key mode to the `mm-llm` OpenAI client, keeping the existing key requirement for the main server.
- Build `talk-prompt`, `talk-llm`, `talk-bash`, and `talk-loop`.
- Add the `bash` subset parser and its limits over `vfs-bashkit::Shell`.
- Run the loop from a test harness. Persist messages in the agent graph and return typed turn events.
- Add the system prompt and tool description.

Exit:

- A fake OpenAI server test streams a `bash` call that writes `Ada` to `/user/name.txt`, then returns a final reply. RDF contains the name and the full transcript. Event order is `turn.started`, `text.delta` (if any), `tool.started`, `tool.finished`, `turn.completed`.
- A later turn reads the name through `cat /user/name.txt`.
- Unknown shell syntax, denied VFS writes, oversized output, step limits, tool-call limits, and the turn deadline each produce the documented result.
- The loop stops on cancel. No reasoning text appears in events.
- A manual run against `http://zincbook.local:8000` with `ternary-bonsai-2-4b-mlx` completes one name-write turn and one normal reply. This test is skipped when the host is unreachable.

### Phase 3 — Async HTTP API and OpenAI facade

Goal: serve turns to external clients and stream results.

Build:

- Add the native API, SSE replay, cancel, per-session busy state, and turn table in `talkd`.
- Add `/v1/models` and `/v1/chat/completions` with streamed and non-streamed responses.
- Add `/sessions/` and transcript files to the VFS from stored agent-graph data.
- Add request validation, error mapping, heartbeat comments, and a loopback-only bind check.

Exit:

- HTTP integration tests cover: create session, start turn (`202`), stream events in order, reconnect with `Last-Event-ID`, reject a second turn (`409`), cancel with `DELETE`, and read the transcript through VFS after completion.
- The facade test feeds recorded stream chunks to Chabeau's OpenAI decoder and gets the expected text. The final frame is `[DONE]`.
- Upstream failure before the stream returns a typed HTTP error. Failure after the first delta ends the stream cleanly. A client disconnect cancels a facade turn.
- Two sessions run at the same time without mixing events or RDF messages.

### Phase 4 — Chabeau TUI and run script

Goal: provide the daily-use client.

Build:

- Add `talk-cli` with the pinned Chabeau dependency, isolated Chabeau config, and the env-mode launcher.
- Add the Chabeau config template and theme.
- Finish `run-talk.sh`: default mode, `server`, `client`, health wait, log redirection, lock file, and cleanup trap.
- Document the three script modes and the config keys.

Exit:

- `./run-talk.sh server` starts `talkd`, and `/healthz` shows all ten active bindings.
- `./run-talk.sh` opens the Chabeau TUI. A typed message shows streamed text in the transcript. Markdown and code blocks render. `Ctrl+C` exits and leaves no `talkd` process behind.
- `./run-talk.sh client` connects to an already running server. With no server, it fails with a short message that names the URL.
- A failed server start prints `data/talk/talkd.log` and does not open the TUI.
- The TUI was viewed in a real terminal and checked against the exit list above.

### Phase 5 — Hardening and acceptance

Goal: close failure gaps and lock the architecture.

Build:

- Add restart tests: persisted name and transcript survive, running turns do not, and the next turn continues the same session.
- Add fault tests: RDF write failure, graph path not writable, malformed upstream stream, slow upstream, and event buffer overflow.
- Add a lock test that fails if `talkd` route code imports the LLM client, shell, or RDF store directly, or if any boot path skips the plugin manager.
- Check that the script leaves no orphan `talkd` after normal exit, error exit, and signals.
- Write `talk/README.md` with setup, the config reference, the API event list, VFS paths, and limits. Remove dead scaffolding.

Exit:

- All phase tests pass.
- The acceptance list below holds.
- A fresh clone can run `./run-talk.sh` with only the default config and a reachable LLM host.

## 10. Acceptance list

| Requirement | Proof |
|---|---|
| Separate subdir, top-level run script, separate config | `talk/`, `run-talk.sh`, `config/talk.toml`; main server config and data are untouched. |
| Default model, host, and no key | Config defaults; client test confirms no `Authorization` header when `api_key_env` is empty. |
| Plugin-powered instance | All six plugins boot through `PluginManager`; lock test blocks direct route access. |
| Basic loop with VFS and bash | Fake-host turn writes and reads `/user/name.txt` through `bash`. |
| Sarcastic robot, 1 to 3 sentences | Prompt file; 192-token cap; live and scripted reply checks. |
| Async HTTP with streaming | `202` turn start, SSE events, replay, cancel, and busy-session tests. |
| Chabeau TUI | Pinned library, decoder test, and manual TUI checklist. |
| VFS user-name directories | `/user/name.txt` read/write and `/user/profile.ttl`, both from RDF. |
| RDF backend for VFS data | Name and transcript persist in `data/talk/graph` and survive restart. |

## 11. Open choices held for later

- Server authentication and remote bind.
- A native Chabeau protocol adapter that shows tool activity in the TUI.
- Multiple tools, a fuller shell grammar, or a real bash interpreter with a VFS mount.
- Hot plugin reload and per-session plugin sets.
- Encryption at rest or graph backup for the Talk store.
