# Vendor notes: yoagent + bashkit (gates Phases 2 and 3)

Status (start of Phase 2): **yoagent pinned — gate open for Phase 2.**
Phase 3 (bashkit) remains gated until its section below is completed.

## yoagent (Phase 2 gate) — DONE, pinned `yoagent = 0.27.9`

Workspace: `yoagent = { version = "0.27.9", default-features = false }`
(no `native`: host tools, reqwest SOCKS, tokio process/fs stay uncompiled;
core loop + provider traits build on the workspace tokio). Rust 1.96.1 OK
(yoagent rust-version: 1.86).

- [x] `StreamProvider` confirmed (`yoagent::provider::traits`):
  `stream(config: StreamConfig, tx: UnboundedSender<StreamEvent>, cancel)
  -> Result<Message, ProviderError`. `protocol()` default `None` (kept:
  a multi-protocol Agentstream adapter reports no single protocol).
  `StreamConfig::new(model, api_key)` + mutable pub fields; `Debug`
  redacts `api_key` (ours is always empty).
- [x] Stateless `agent_loop(prompts, &mut context, config, tx, cancel)
  -> Vec<AgentMessage>` confirmed; stateful `Agent` wrapper NOT used.
  `agent_loop_continue` exists but is not needed (single-run driver).
  Prompts are appended into `context.messages`, so the post-run transcript
  is complete.
- [x] `TurnHook::before_turn(&TurnContext) -> Option<String>` confirmed;
  installed via `TurnHookProvider::new(inner, hooks)` wrapping the
  Agentstream provider. `TurnContext::new` exists for hook tests.
- [x] `AgentTool` confirmed: `name/label/description/parameters_schema/
  execute(params, ToolContext)`; `ToolContext::new(id, name)` exists for
  tests; `ToolMiddleware::before_tool(&ToolCallRequest) -> ToolDecision
  {Allow, Modify(_), Deny(reason)}`; `ToolCallRequest { tool_call_id,
  tool_name, args, .. }` + `::new` for tests.
- [x] Provider knobs located and ALL unused: `ProviderRegistry`,
  `ModelConfig` constructors, built-in providers (`AnthropicProvider`,
  `OpenAiCompatProvider`, …), `MockProvider`. Disabled by construction:
  `AgentLoopConfig.model_config` is always `None`, and
  `AgentstreamProvider::new` accepts only `Arc<LlmGateway>`.
  Retry: `RetryConfig::none()` (every attempt is journaled by Agentstream;
  yoagent emits no `ProviderRetry` on our path).
- [x] Disabled and recorded: `Agent` stateful wrapper, yoagent
  session/history (`Session`), `LlmCompaction` / `compaction_strategy`
  / `context_config` auto-compaction (`None`), `tool_output_sink`
  (`None`), `input_filters` (`[]`), `extensions` / `tree_extensions`
  (`[]`), `output_schema` (`None`), `convert_to_llm` / `transform_context`
  (`None`), steering queues, sub-agents (`SubAgentTool` never installed),
  decision models, GASP, MCP, OpenAPI, skills.
- [x] `ToolExecutionStrategy` default is `Parallel`; the adapter sets
  `Sequential` explicitly (v1 rule).
- [x] Loop's own outcome map (`run_outcome`) mirrored by the adapter:
  `CANCELLED_MARKER` / `AGENT_STOPPED_PREFIX*` / `StopReason::{Aborted,
  Stop, Length, Refusal, Error}` (+ `LOOP_ABORT_PREFIX` markers).
- [x] `AgentEvent` variants mapped: `AgentStart/End`, `TurnStart/End`,
  `MessageStart/Update/End` (+ `StreamDelta::{Text, Thinking,
  ToolCallDelta}`), `ToolExecution{Start,Update,End}`, `ProgressMessage`,
  `ProviderRetry` (defensive; unreachable with retries off),
  `LoopDetected{aborted}`, `ContextCompacted` (defensive; unreachable),
  `InputRejected` (defensive; no filters installed).
- [x] `Message::assistant(content, stop_reason, model, provider, usage)`
  constructor confirmed (Assistant is `#[non_exhaustive]`);
  `Content::tool_call/text/thinking` constructors confirmed;
  `Usage { input, output, cache_read, cache_write, total_tokens }`.
- [x] No deviation from `agent_loops1.md` §3: the design's
  "`agent_loop()` / `agent_loop_continue()`" and "`StreamProvider`"
  names match 0.27.9 exactly.
- [x] Dependency audit: `cargo tree -p mm-agent-yoagent` shows direct deps
  `mm-agent`, `mm-agentstream`, `mm-llm`, `mm-core`, `yoagent` (+ serde /
  tokio / tracing utilities) only. `reqwest`/`hyper` appear ONLY
  transitively via yoagent's own provider transports (compiled, never
  instantiated — no provider constructor, registry, `ModelConfig`, or
  credential API is referenced outside doc comments).

## bashkit (Phase 3 gate) — DONE, pinned `bashkit = 0.22` (+ `http_client`)

- [x] Exact version pinned: `bashkit = 0.22` with default features
  (`bash_tool`, `ring`, `tzdata`, `iconv_charsets`) **plus `http_client`**
  (`reqwest` + `rustls` transport for the mediated egress path). `realfs`
  and every other host-access feature stay off: no `RealFs`/`mount_real_*`
  in the build, `FilesystemKind::Host`/`Mounted` refused at `start`.
  Rationale for `http_client`: the plan's §3.2.3 requires an allowlisted
  egress path that actually governs something; without a transport the
  allowlist would be decoration. Deny-by-default is preserved structurally
  (empty allowlist blocks all; private-IP blocking stays on).
- [x] `Bash` builder confirmed: `.profile()` (baseline first, overrides
  after), `.limits(ExecutionLimits)` / `.session_limits(SessionLimits)` /
  `.memory_limits(MemoryLimits)` / `.filesystem_limits(FsLimits)`,
  `.username()` / `.hostname()` (virtual identity), `.cwd()`,
  `.network(NetworkAllowlist)`, `.build() -> Bash`. FS backend = default
  in-memory VFS (no `.fs()` override); `.mkdir(recursive)` creates the
  scoped working dir at `start`.
- [x] Per-execution vs session-accumulated limits confirmed:
  `ExecutionLimits { max_commands, timeout, max_function_depth (capped 16),
  … }`, `SessionLimits { max_total_commands, max_exec_calls }`,
  `FsLimits { max_total_bytes 64 MiB default, max_file_size, … }`.
  Execution path used: `bash.execute(&script).options(ExecOptions{timeout,
  stdin}).cancel_with(AtomicBool).stdout_fn/stderr_fn(...).await` —
  callbacks give exact byte totals (kept + counted), `.capture()` not
  needed; per-call timeout only tightens (`ExecOptions::timeout` takes the
  min). `session_counters() -> (commands, exec_calls)` read live.
  Quirk: session-command exhaustion surfaces as `Error::Execution`, not
  `ResourceLimit` — the adapter reclassifies against live counters.
- [x] Single `Bash` instance per handle confirmed as the persistence model:
  `exec(&mut self, …)` borrows mutably, so one `Arc<tokio::Mutex<Bash>>`
  per session serializes calls and preserves env/cwd/files.
- [x] Network allowlist API confirmed: `NetworkAllowlist::new()` (empty =
  block all) / `.allow(pattern)` / `.check(url) -> UrlMatch` /
  `.is_allowed(url)`; patterns are `scheme://host[:port][/path]`, exact
  host match, path prefix; `block_private_ips` defaults on (no knob).
  Default-off confirmed: `ProfileNetworkPolicy::Disabled` is the default
  and `Hardened` ships no network.
- [x] `BashTool` NOT reused: Phase 1 already froze the `bash` tool def in
  `mm-runtime-environment::tool` (`RuntimeToolDef`, `bash_tool_json_schema`)
  and the adapter reuses it verbatim — no fork, no direct registration.
  Execution path is the backend's `Execution::…` builder, not `BashTool`.
- [x] Script-analysis API confirmed: `Bash::analyze(&script)` (same input
  gate as `exec`) → `ScriptAnalysis::{command_names, is_opaque, …}`;
  recorded as advisory-only (execution gates stay authoritative).
- [x] Snapshot API confirmed: `bash.snapshot() -> Result<Vec<u8>>` /
  `restore_snapshot(&[u8])` (+ keyed variants), reader v2 (crate-internal
  const, not nameable). `restore` has no v1 contract surface, so the
  backend checkpoints bytes + returns
  `SnapshotMeta { backend: "bashkit", format_version: 1 (adapter
  envelope), env_id, counters, project/session }` — non-portable, same
  bashkit version only.
  Cancellation: `Execution::cancel_with(Arc<AtomicBool>)` (per-execution
  flag; no reset footgun) bridged from the run `CancellationToken`.
- [x] Deviation from `agent_loops1.md` §5: none structural. `Session`
  retention has no session key in the v1 contract, so `start` always
  creates (documented gap for Phase 4); `NamedWorkspace` attach-or-create
  is implemented in the manager.

## How to complete this note

1. `cargo search yoagent` / `cargo search bashkit` (or inspect
   docs.rs for the current release).
2. Add pinned versions to `[workspace.dependencies]`, `cargo update -p
   <crate>`, verify `cargo metadata` resolves under Rust 1.96.1.
3. Fill in the API confirmations above with signatures + doc links.
4. Phase 2/3 kickoffs re-check this file before writing adapter code.
