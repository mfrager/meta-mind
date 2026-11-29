# Metamind — streamlined core

Metamind is a coordinated agent runtime with one transparent event log. Every
turn runs through the coordinator: the yoagent loop drives the model, the
bashkit environment executes tools, and serve-owned services provide policy,
context, and artifacts. The whole runtime is ten Rust crates and one React
workspace:

| Crate | Responsibility |
|---|---|
| `mm-core` | Config, session/turn IDs, hashing |
| `mm-prompt` | Prompt tree rendering and hashes |
| `mm-llm` | Provider client, request/response types, mock client |
| `mm-agentstream` | Event envelope, JSONL store, live bus, projections, LLM gateway |
| `mm-agent` | Agent-loop and service contracts |
| `mm-runtime-environment` | Environment contracts |
| `mm-agent-yoagent` | The yoagent loop backend |
| `mm-runtime-bashkit` | The bashkit virtual-shell environment |
| `mm-runtime-container` | The OCI container environment (OS isolation) |
| `mm-agent-runtime` | The run coordinator (loops × environments) |
| `mm-serve` | `POST /api/turns`, cancel, sessions, event snapshot/SSE, health |

## Environments

Two backends implement the same `RuntimeEnvironment` contract; the loop never
knows which one a run uses. Selection is per server config
(`[runtime_environment] default = "bashkit" | "container"`):

| Backend | Boundary | Filesystem | Network | Snapshots |
|---|---|---|---|---|
| `bashkit` | In-process virtual shell (not a sandbox) | `memory` | deny-by-default | yes |
| `container` | OS process isolation (Docker/Podman) | `mounted` host workspace | deny-by-default (`--network none`; allowlists refused loudly) | no (fresh-env resume) |

Both expose the identical frozen `bash` tool, so the run record keeps the
same `v1:bash:1` tool revision on either backend. The container backend needs
no daemon at boot — the first `start` fails loudly when none answers — and
its daemon-gated tests (`MM_CONTAINER_LIVE=1`) are the only ones that need
one. See `crates/mm-runtime-container/src/lib.rs` for the CLI-over-API
decision and the test-double honesty rules.

Everything else — the legacy kernel, controller, CME v3, data/RDF layer, agent
runtime, inspector, and their tests — is frozen in `archive/legacy/` and
excluded from the workspace. The annotated tag `legacy-freeze-2026-11-25` is the
last full-workspace reference:

```bash
git worktree add /tmp/metamind-legacy legacy-freeze-2026-11-25
```

## What a turn does

1. `POST /api/turns` validates the text, creates the session if absent, and
   returns `202 {sessionId, turnId, seq}` before the run starts.
2. The coordinator runs the yoagent loop against the bashkit environment:
   the model answers through the gateway (every call journaled as `llm.*`),
   tool calls execute in the virtual shell, and the trace persists as
   `run.started` → `run.tool_call`/`run.tool_result` → terminal
   (`run.completed` / `run.failed` / `run.cancelled`).
3. `run.completed` carries the user-visible reply. `DELETE /api/turns/{id}`
   cancels a live run: the loop and environment unwind cooperatively and the
   trace records the cancellation.

Every model call goes through the gateway, so no call can bypass the log.
There is exactly one execution path — the three-pass pipeline, its flags, and
its configuration were deleted in Phase 6.

## Agentstream

`data/core/agentstream/<session>.jsonl` is the only LLM/internal log. Each line
is one versioned event with a per-session `seq`, and `data` is the full payload:

- `llm.request` contains every message and every offered tool schema, not a
  preview.
- `prompt.rendered` records the strategy, hash, variables, and message count.
- `internal.action` records state load/stage/commit/discard and verification
  dispatch; `internal.error` records recovered failures.
- `state.updated` is written only when staged state commits.
- `llm.delta` is live-only and never persisted.

The snapshot route returns the same bytes the file holds:

```bash
curl -s 'http://127.0.0.1:8899/api/agentstream/sessions/<id>/events?from=1&limit=50'
curl -N 'http://127.0.0.1:8899/api/agentstream/sessions/<id>/stream?from=1'
```

The SSE frame is `id: <seq>`, `event: <type>`, `data: <record>`. A cursor below
the retained segment start receives a `resync` frame carrying the current page.

## Run it

```bash
# tests and guards
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
./scripts/check-core-only.sh

# server (config/server.toml, data/core/)
./start-mm-serve.sh

# console on http://127.0.0.1:8900 (proxies /api to 8899)
./start-console.sh
```

Provider credentials come from `OPENAI_BASE_URL` and `OPENAI_API_KEY`; they are
never in `config/llm.toml`. Without them the server still boots and health
answers, but a run reports the provider error in `run.failed`.

The HTTP surface is deliberately small:

| Route | Purpose |
|---|---|
| `POST /api/turns` | Validate text, create the session if absent, return `202 {sessionId, turnId, seq}`, then run the turn |
| `GET /api/sessions` | Session index, newest activity first |
| `GET /api/agentstream/sessions` | The same index |
| `GET /api/agentstream/sessions/{id}/events` | JSONL page from a cursor |
| `GET /api/agentstream/sessions/{id}/stream` | Replay from a cursor, then live tail |
| `GET /api/health` | Status, version, data root, session and turn counters |

There is no chat SSE, no `/api/llm-activity`, and no separate inspector feed.
The transcript and the log are two views of one stream.

## Frontend

The console is one workspace: a session picker, the transcript, the composer,
and the Agentstream dock. The transcript is derived from events
(`run.started` → user, `llm.*` → call progress, `run.completed{reply}` →
assistant, `run.failed`/`run.cancelled` → error). The dock groups rows by turn
and its expanded request shows **Prompt**, **Tools**, **Response**, and
**Internals** tabs, reading `record.data` directly.

```bash
cd frontend
npm ci
npm run typecheck
npm test
npm run build
npm run test:e2e   # one Playwright smoke test against e2e/mock-server.mjs
```

See [`frontend/README.md`](./frontend/README.md) for the frontend contract.

## Tests

Only the kept crates and the kept frontend are tested. The matrix covers the
event envelope and store, gateway full-prompt capture, the coordinator
(loop × environment matrix, budgets, cancel), the normalized `run.*`
lifecycle, prompt fidelity, SSE byte
equality and resync, and the frontend event reducer, store, viewer, and stream
hook. `cargo test -p mm-serve export_agentstream_bindings` rewrites
`frontend/src/lib/wire/agentstream.ts`; CI fails if the checked-in file differs.
