# Phase 5 — Responsibility migration map

First artifact of Phase 5 (plan §5.1). Each row names the owner that the
cutover implements, and records the decision where the plan left one open.

| Today (`mm-cme`) | Moves to | Notes / decision |
|---|---|---|
| `prompt.rs` (`CmePromptManager`, `PromptVariables`, `STANDARD_SLOTS`, `Persona`) | Coordinator `prompt_ctx.rs` (rendered prompt + hash); surviving strategies/fragments stay in `mm-prompt` | Pass-specific templates (`cm.interpret/process/verify.*`) retired — single run prompt + per-request `[STATE]` refresh. Persona preamble becomes `RunSpec.system_prompt_base`. No `mm-prompt` asset changes in Phase 5 (wiring point, not requirement). |
| `interpret.rs` / `process.rs` / `verify.rs` orchestration | Deleted as passes; behavior subsumed by loop iterations | No pass counter, no pass-gated tools in the new path. The loop's `MaxIterations` replaces per-pass budgets. |
| `pass_scope.rs` (`PassScope`, `ALL/CONTROL/CONVERSATION_TOOLS`) | Run-scoped registry (`tools_registry.rs` + `RequiredCapabilities`) | Pass-gating → per-run tool resolution + auth. CI gate: new path never references `PassScope` (grep test in `mm-serve`). |
| `budget.rs` (`BudgetSnapshot`, `PassBudget`, `TurnEnvelope`) | `mm-agent-runtime/budgets.rs` + env limits + `RunLimits` | Per-pass budgets → per-run budgets at three layers. No `TurnEnvelope` in the new path. |
| `tools.rs` (`all_schemas`, `Approval`, `InterpretResult`, `tools_summary`, `default_action_check`) | `mm-tools` home = `mm-runtime-environment::tool` (frozen `bash` def) + coordinator `tool_exec.rs` | `default_action_check` → ported as a `CompletionCheck` definition, not a pass. `metamind.*` control tools are **not** ported (no pass machinery to drive them). `Approval` semantics → structured denials; out-of-band approval UI is Phase 6+. |
| `verification/*` + `verify.rs` (`BackendRegistry`, `VerifyCheck`, `ProcessResult`, checks, `LlmJudgeBackend`) | Deterministic `completion.rs` gates; loop-callable check tools where the check needs the environment | `LlmJudgeBackend` model calls stay Agentstream-journaled (routed through the gateway, never direct). Bounded retries with terminal `VERIFY_EXHAUSTED`-equivalent outcome. Phase 5 ports the *shape* (registry → hooks); individual check backends move as needed, not all at once. |
| `state_block.rs` | `ContextService` (`ServeContext` in `mm-serve`) | Rendered per model request, not once per turn. Session/run/time facts only in Phase 5. |
| `config.rs` (`ThreePassConfig`, per-pass configs) | `[agent]` + `[runtime_environment]` + `[agentstream]` in `config/server.toml` | Old keys: explicit `MM_THREE_PASS_CONFIG` + new mode → loud startup error pointing here. The default `config/three_pass.toml` file is ignored by the new path, not an error (dev trees carry it). |
| `pipeline.rs` (`TurnPipeline::run`, staged patches, retry loop, `CallContext(pass=…)`) | `RunCoordinator::run` | `CallContext` pass attribution `interpret/process/verify` → `agent-loop` + iteration/seq. `LlmGateway` journaling intact. Staged-commit discipline (commit-on-approval, rebase-on-conflict) ports into the coordinator persistence step as implemented by `ServeContext`/completion hooks. |
| `bool_lenient.rs`, `error.rs` (`CmeError`) | Owning crates' error types | No `CmeError` in the new path (grep-gated). |
| Pi-based autonomous runtime | **Verified absent** — no `Pi`/autonomous runtime exists in `mm-cme` or `mm-serve`; no direct model path outside `LlmGateway` | No action. Re-audit rule: any new `LlmClient` implementor outside `mm-llm` fails review. |

## Cutover decisions (locked)

- **Flag**: `--agent-runtime new|legacy` (also `MM_AGENT_RUNTIME`), default `new`.
  Both paths never run for one turn. Flag removed in Phase 6.
- **`202 Accepted + {session_id, turn_id, seq}` contract unchanged.**
- **SSE**: `run.*` persisted vocabulary streams on the existing session
  channel; `llm.*` gateway events stay live for diagnostics; `pass.*`
  stops in the new path (kept rendering for replay of old sessions).
- **Cancel**: `DELETE /api/turns/{turn_id}` cancels the run (loop + env via
  the run token). Client-disconnect cancel is out of scope (unchanged).
- **Approvals**: no out-of-band approver in Phase 5 — `RequireApproval`
  degrades to a structured denial (same rule as the loop adapter). The env
  sandbox (deny-by-default network, virtual FS) is the Phase 5 boundary.
- **`services.model`**: explicit `Unsupported` stub in serve. The yoagent
  loop owns its gateway-backed provider; no loop in the new path consumes
  `services.model` today, and a silent fake would be worse than a loud
  error.
- **Agentstream disabled** (`[agentstream].enabled = false`) + new mode →
  loud startup failure. No silent direct-provider fallback, ever.
