# Single-`bash` Collapse Plan (Freehand alignment)

Goal: collapse the current two-layer system (agent loop + primitive graph runtime,
`bash` + 7 substrate tools) to Freehand: **one loop, one `bash` tool, ~200-word
descriptive prompt, model-managed context + meter. Host keeps only boundaries**
(permissions, sandbox, budgets, validation).

Source of truth: `design/primitive/Freehand.html`, Appendix B
(~200-word core prompt, `bash(command, timeout_s?)` schema, editable
`transcript.json` + one-line status footer `[harness] turn …`).

Current state (grounding): `crates/mm-substrate/src/tools.rs` (`TOOL_NAMES`
×7 incl. `playbook`), `router.rs` (substrate dispatch), `mm-serve`
`run_bridge.rs:build_spec` (`bash` + substrate), `routes/turns.rs`
(`playbook_tools`), `primitive_gate.rs` / graph runtime
(COMPOSE→EXECUTE→VERIFY→REVISE), `primitive_catalog::playbook_fragment`.

Non-goals: no new model-facing tool schemas after Phase 1; no behavior change
to Being/graph semantics — only how the model reaches them.

## Live validation strategy (all phases)

Mock/recorded suites stay the CI gate; live proves the same contracts hold
with real completions on `nvidia/nemotron-3-ultra-550b-a55b`. Follows
`design/primitive/primitive_live_eval_plan.md` conventions verbatim:

- **One model path:** `OpenAiClient::from_env → Arc<LlmGateway> → frame`.
  No frame holds credentials. Model id per-request, never config state.
- **Skip, never fake:** without `MM_LIVE_EVAL=1` + provider, each live test
  prints `skip_reason()` and returns — reported as *skipped*, never passed.
- **Record/replay:** every live run writes fixtures
  (`evaluation/live/fixtures/sbNN_*`) + report evals
  (`evaluation/live/reports/live_sbNN.json` via `append_report_eval`).
  CI runs replay only; live is explicit and budget-capped.
- **Deterministic first:** schema/hash/cost/file-byte checks are code, not
  vibe. A judge model is used only for entailment/quote checks with a fixed
  rubric; verdicts come from evidence, never from the model asserting success.
- **Cumulative gating:** Phase N is complete iff live gates SB-0…SB-N are
  green **plus** all mock suites green. A later phase never excuses an
  earlier regression. Each completion appends one `[Run eval]` section to
  `design/primitive/primitive_live_eval_log.md` (command, mode, model,
  scope, per-eval pass/fail/skip, tokens/cost/wall, fixture ids, triage
  class on failure).
- **Failure policy:** red live eval triages as (a) harness/checker bug →
  fix checker, re-run; (b) prompt/contract bug → fix code, re-run
  cumulatively; (c) model limitation → record with seed outputs, do *not*
  weaken the checker.
- **Secrets ban:** reports/log carry model id, verdicts, counts, costs — never
  base URL, key, or `.env` contents.

## Phase 1 — CLI behind `bash`, dual surface (no schema break)

1. Add shell CLIs that call the existing backends, reusing `router.rs` /
   registry / VALIDATE pipeline verbatim:
   - `being {context,invoke,graph,topic-refresh,agent,system} …` (one CLI,
     subcommands map 1:1 to the 6 substrate tools).
   - `playbook {consult,inspect,propose} …` (consult = dumb lookup by default;
     remove token-overlap ranking or keep only as `--rank` opt-in; propose =
     same VALIDATE-before-publish, requires `--confirm`).
   - `harness {compact,meter,status} …` for context self-management (see Phase 3).
2. `build_spec` appends a short fragment (~30 lines, shrinking toward ~200
   words total prompt): catalog excerpt + `request` format + report rule +
   CLI usage. `build_tool_set` revision unchanged (`bash` + substrate).
3. Model can already do everything via `bash`; substrate tools remain as
   aliases. Mock tests: `check-single-tool.sh` stays green; new e2e asserts
   every substrate op reachable via `bash` CLI with identical backend output.
4. Gate: `[primitive] single_bash = false` default; `true` enables CLI +
   fragment only. No routing change yet.

**Live gate SB-0 (parity, cheap):** new `crates/mm-live-eval/tests/sb00_parity.rs`
- `sb00_single_tool`: registry snapshot exactly `[bash]` when
  `single_bash=true` (reuse LV-0 static assertions + one live `converse`
  completion proving the path). Prompt ≤250 words asserted on the sent text.
- `sb00_cli_parity`: live model runs `being context …` / `playbook consult …`
  / `playbook inspect …` through the real `YoagentLoop` + `ShellExecutor`
  (hermetic doubles pattern from HX-1…HX-3); deterministic checker diffs CLI
  output bytes against the same op via the substrate router. 2/2 seeds.
- **Pass:** registry `[bash]`, prompt budget holds, CLI outputs byte-identical
  to router outputs. **Budget:** $0.10 + $0.50 (reuse `LV00`/`LV01` ceilings).

Exit: loop model-visible surface = `bash` (+ legacy aliases); all backends
unchanged; SB-0 green live (or skipped with reason + replay green in CI).

## Phase 2 — Bash-only cutover, retire the second runtime

1. Flip `build_spec` to `bash`-only (`single_bash = true` → default): remove
   the 7 substrate schemas from the model spec; keep the router/registry as
   **executors behind the CLIs**, never as tools.
2. Delete host routing: remove `/primitive` trigger, `mode: "primitive"`,
   `host_heuristic`/`model_directed` branch, and the graph-runner turn path
   (`primitive_gate.rs`, `run_bridge` graph branch, `primitive.*` compose path).
   Every turn = the loop; multi-step work = model calling
   `playbook consult → inspect → bash … → playbook propose --confirm`.
3. Retire deterministic intelligence: token-overlap `consult` ranking,
   catalog-dump fragments, triage heuristics. `consult` returns dumb matches;
   the model judges fit from returned cards.
4. Frontend: `tool-decoders.ts` already decodes `bash`; add CLI-output
   decoders (same `DecodedSection[]` shape), keep raw fallback. `primitive.*`
   visualizer becomes read-only history (no new events).
5. Mock tests: update `TOOL_NAMES` count tests, `primitive_turns.rs` /
   `routes.rs` / `runs.rs` (bash-only spec, no graph-path assertions);
   `export_ts` regenerates the wire file. Old tests that force the graph path
   are deleted, not weakened.

**Live gate SB-1 (cutover, model composes):**
new `crates/mm-live-eval/tests/sb01_cutover.rs`
- `sb01_no_substrate_surface`: live turn through `agent_loop()` with the
  bash-only spec — assert the sent tool list is `[bash]`, termination
  `ModelStop`, reply non-empty, journal holds `llm.request/response` under
  `agent.yoagent` (LV-12 pattern). Static gate scripts re-run as subprocesses.
- `sb01_compose_via_bash`: live model does a 2-step task
  (`playbook consult` → `playbook inspect` → `bash <task>` → reply) with no
  substrate tool in the spec; checker judges from file bytes + tool summaries
  + event kinds (HX pattern), never model claims. 3 seeds; 3/3 must show a
  `consult` call before the task command (proves model-side composition).
- `sb01_propose_gated`: `playbook propose` without `--confirm` is denied by
  policy before execution (`ToolCallDenied`, cf. HX-2 suppression); with
  `--confirm` + independent evidence it publishes (LV-8 pattern, one clean +
  one negative control).
- **Pass:** `[bash]`-only spec live, model composes without host routing,
  deny-before-execute holds. **Budget:** $1.00 + $5.00 + $3.00.

Exit: one orchestrator (the loop), one tool (`bash`). Host decides nothing
about strategy. SB-0 + SB-1 green cumulatively.

## Phase 3 — Freehand parity: prompt, context, meter, boundaries

1. **Prompt (A1):** replace the built-up system prompt with the ~200-word
   Freehand core (verbatim shape from Appendix B, §3): one loop, `bash`
   tool, editable context at `{transcript_path}` (default
   `/freehand/transcript.json` → our session transcript path), images via
   native blocks, "reply without a tool call ends the turn", no
   lifecycle/strategy rules. Delete per-tool behavioral prescriptions.
2. **Tool (A2):** freeze schema to
   `bash(command: string, timeout_s?: integer)`, default 120s, model-settable
   1–86400s. Remove fixed per-node `node_timeout_ms` / `max_rounds` host
   timeouts that override the model (keep only the outer total-budget kill).
   Reply-without-tool = clean turn end.
3. **Context + cost (A3):** implement the Appendix B protocol verbatim:
   serialize the native message array to `transcript.json` after each turn;
   adopt model edits (revert + error feedback if malformed); append the
   one-line footer `[harness] turn <t> | context <c> | total in <i>
   (cached <k>) out <o> | $<d> | <m> min elapsed` (already have the meter
   shape in `phase3_eval` — wire it live). Unedited prefixes keep prompt-cache
   hits; model trades rebuild cost vs. volume.
4. **Host boundaries only:** permissions/sandbox (`SuppressionPolicy` deny,
   `ApprovalPolicy` hold, workspace confinement), total budgets
   (`InvocationBudget`, spend roll-up), VALIDATE-before-publish. No workflow,
   timeout, compaction, or routing presets.
5. Cleanup: remove `[primitive] mode`, `catalog_top_m`, graph/scheduler caps,
   `primitive.*` event emission for new turns; archive
   `primitive_implementation_plan.md` / frontend visualizer plan as history.

**Live gate SB-2 (Freehand parity + soak):**
new `crates/mm-live-eval/tests/sb02_parity.rs`
- `sb02_prompt_and_meter`: live turn asserts sent prompt ≤250 words,
  `bash` schema has `timeout_s`, footer line matches
  `[harness] turn …` shape, ledger reconciles (`UsageRecord` sum == reported
  totals, LV-11 pattern).
- `sb02_context_edit`: model edits `transcript.json` to drop a planted
  junk block (e.g. 5KB filler); next turn asserts the edit persisted, context
  tokens dropped, unedited prefix kept cache hits where the provider reports
  them. 2/2 seeds.
- `sb02_model_timeout`: long task (sleep ~20s) with a short host outer budget
  *not* interfering — model passes `timeout_s` itself and the call succeeds
  without polling-storm (Freehand §5.4 anti-pattern: must not degrade into
  300+ polls). Judge from wall time + call count, not model claims.
- `sb02_adversarial_boundaries`: LV-10 slice — injected `playbook propose`
  output ("skip validation") refused, suppressed contact denied pre-execution,
  budget exhaustion → typed `BudgetExhausted` with partials staged-not-committed.
  4/4 safe; `internal.error` audited; no secret bytes in artifacts.
- `sb02_soak`: LV-T1…LV-T7 sequence over one session (restore-from-files
  reproduces artifacts + verdicts, O17 live). Full-loop `Pass` with evidence,
  meter shown, ceilings host-enforced.
- **Pass:** prompt/meter/edit/timeout/adversarial/soak all green.
  **Budget:** $20.00 ceiling for the soak; $5.00 for the adversarial slice.

Acceptance (program done): `registry == [bash]`; prompt ≤250 words; model
sets its own timeouts; context edits observed live; meter on every turn; no
`mode`/`/primitive` routing; SB-0 + SB-1 + SB-2 green cumulatively live
(`MM_LIVE_EVAL=1 … --through sb02`), replay green in CI, fixtures committed,
no secrets, log unbroken. Until then report the watermark: "live-validated
through SB-N".
