# HEELO-Style Interactions — COMPOSE × Yoagent-Loop Test Plan

**Status:** Design proposal, implementation-ready.
**Model under test:** `nvidia/nemotron-3-ultra-550b-a55b`.
**Provider wiring:** same as the LV program — OpenAI-compatible endpoint from the environment (`OPENAI_BASE_URL` / `OPENAI_API_KEY` via repo `.env`), every live call `OpenAiClient::from_env → Arc<LlmGateway>` (O14). No secrets in artifacts, ever.
**Scope:** 8 sequential phases **HX-0…HX-7** that test COMPOSE and the yoagent loop building **complex multi-step interactions in the style of the four heelo.dev loops** (paper §6: Distribution, Acquisition, Assistant, Validation). The LV program (LV-0…LV-11 + lv12 yoagent turn) proved each mechanism in isolation; this program proves them *composed*: the live model composes, the deterministic compiler wires, the yoagent loop acts, VERIFY judges, revision re-plans — with tools composing within and across loops.
**Companion docs:** `HEELO.html` (paper; §3.2 primitive, §3.3 harness, §6 platform/loops/protocol/results, App. B.8/C.8/D.8/E), `primitive_implementation_plan.md` (COMPOSE/EXECUTE/VERIFY/VALIDATE, STITCH), `primitive_live_eval_plan.md` (conventions this plan inherits), `primitive_design2.md` §9 (composer/compiler/graph), `infodocs/primitive/report.md` (LV verdicts + gaps).

---

## 0. Principles (inherited + heelo-specific)

1. **LV conventions carry over unchanged.** Cumulative gating (phase N complete ⇔ evals for all phases ≤ N green); `MM_LIVE_EVAL=1` gate with typed skip, never fake (§0.7); temperature 0.0 with terse mechanical prompts (LV-9/LV-11 lesson — one constraint statement, never open-ended deliberation invitations); fixture + report written *before* asserting (LV-5 lesson); one `[Create eval]` / `[Run eval]` log section per action appended to `design/primitive/primitive_live_eval_log.md`; reports merge via `append_report_eval`.
2. **The HEELO primitive is the unit under composition.** An agent-native primitive = resource `a_i` + interface `d_i` (paper §3.2), selected through its interface (retrieval or whole-catalog read + relevance assessments) and built into a plan `Π_t = COMPOSE(q, C_t; L)` (Eq. 4). Our eight `*Frame` families are the library `L`; `mm-harness-frame` (`compose_scopes` → `compile` → `correct_bounded` → seed fallback) is COMPOSE for control ops; `mm-primitive-runtime` (`GraphStore`, `ComposeHelper`, `Scheduler`, `RevisionManager`) is COMPOSE for task graphs. No new composition machinery is built in this program — the SUT is the *existing* machinery driven live.
3. **The yoagent loop is the only actor.** Every interaction runs through `YoagentLoop` over the live gateway (lv12 proved the path), single `bash` tool surface, host-side policy (`MockPolicy` allow / deny / `RequireApproval`) and host-side executors. The loop never touches accounts, networks, or people — see principle 4.
4. **Sandbox-only side effects.** Paper §6.3 runs against real accounts; we do not. Every "real-world" effect is a hermetic double inside the session workspace: pages/posts are files, the mailbox is a fixture, leads are fixture records, sends append to an outbox log, the suppression list is a file, receipts are rendered artifacts. Test recipients are allowlisted constants; nothing leaves the workspace. `state-guard` protects the workspace root and the check is structural (bytes + order), not model-asserted (O8).
5. **Per-link live runner.** Like the assistant loop's live runner (§6.3), every multi-step interaction reports each link as **passed / failed / not-run**, and a link that has not run never counts as passed. The runner is a small shared helper in `mm-live-eval` (new): it records link verdicts from evidence (files, logs, journal), not from model claims.
6. **Fixed-in-advance criteria + failure paths.** Each phase's pass criteria are written in this plan (facts a person can check: artifact bytes, outbox contents, refusal records). Every interaction includes at least one failure path (wrong id → clean error, disallowed target → refusal, suppressed contact → stopped sequence).
7. **Two arms where transfer is claimed.** HX-7 reuses the paper's alone-vs-`+HEELO` comparison: the same tasks run with the composed harness and with a bare loop, scored by share-of-criteria (§6.3 scoring).

---

## 1. Grounding: what the paper gives us, what the code already has

**From the paper.** §3.2: primitive = `(a_i, d_i)`; COMPOSE reads interfaces (never implementations) and builds `Π_t`; EXECUTE runs rounds; VERIFY returns `(v_t, φ_t)`, `φ_t = (e_t, I_t, u_t)`; revision is selective re-plan `Π_{t+1} = COMPOSE(q, C_{t+1}; L, Π_t, φ_t)` (Eq. 6) within bounded rounds. §3.3/B.8: harness COMPOSE runs *before* the actor's first request — composer `π` reads the whole catalog and keeps the seed or returns an intent; deterministic compiler `K` wires `Π_0 = K(G_seed, π(q, c_q; G_seed, L), L, c_q)`; invalid candidates get bounded correction, else seed. §6.2: the four loops and their tool chains (Table 22) — distribution (publish → post per-platform rules → share cards → click attribution), acquisition (find → verify → consent-checked multi-step sequence), assistant (read → extract → check → **approval-gated** writes → receipt), validation (mine → size → demand experiment *through acquisition*). §6.3: 26 capabilities → 46 tool-agnostic tasks, fixed criteria, 3 runs, blind grading, share-of-criteria scoring, time/cost per completed task. §6.4: the gap opens where a task must act on state — the primitive holds the resource, applies it in context, verifies before reporting success.

**Loop → our-mechanism mapping (the test material).** The paper's tools become hermetic doubles behind our single `bash` tool; the paper's session/clarification semantics become loop turns; the paper's MCP boundary becomes our tool bridge + policy gate:

| Loop | End-to-end interaction | Our doubles | Key mechanism under test |
|---|---|---|---|
| Distribution | render page → post to 2 channels under per-channel rules → wrap links → attribute clicks | `page.render`, `channel.post`, `link.wrap` as bash subcommands writing artifacts | multi-op graph, `OnSuccess`/`OnFailure` edges, downstream consumption |
| Acquisition | find leads → resolve contacts → consent check → multi-step sequence | `leads.find`, `contact.resolve`, `consent.check`, `sequence.send` + suppression file | policy **Deny** stops the sequence; denial ≠ failure |
| Assistant | read invoice mail → extract 8 fields → arithmetic check → approval → calendar + page + receipt | `mail.read`, `doc.extract`, rule-based check tier, `RequireApproval` gate | nothing written before approval; ordered evidence |
| Validation | mine problems → size market → demand experiment via acquisition sender | `problem.mine`, `market.size`, reuse of the acquisition sequence | **cross-loop** composition: one loop's output feeds another's input |

**Already built (SUT inventory, no new machinery).** `mm-harness-frame`: `seed_library` (state-guard, first-failure-localizer, check-replay), `compose_scopes`, `correct_bounded`, `compile`, `check_flow`, `validate_structure`, `HarnessGraph::seed`, `CompiledPlan`, `verify_harness`, `HostEnforcer`, `replay_checks`, `localize_first_failure`. `mm-primitive-runtime`: `GraphStore`, `ComposeHelper::compose_step`, `Scheduler`, `RevisionManager`. `mm-agent-frame`: `select_guidance` (Minimal/Structured). `mm-agent-yoagent`: live-capable loop (lv12 green). `mm-live-eval`: gateway helper, budgets, `append_report_eval`, fixtures.

---

## 2. Harness layout + budgets

```text
crates/mm-live-eval/tests/hx00_handshake.rs … hx07_scoreboard.rs
evaluation/live/reports/live_hx00.json … live_hx07.json   # phase = "hx00" … "hx07"
evaluation/live/fixtures/hx0N_<eval>.json
```

| Phase | File | Live calls (≈) | Budget |
|---|---|---|---|
| HX-0 handshake | `hx00_handshake.rs` | 2 (compose + turn) | $1.00 (1 000 000 micros) |
| HX-1 distribution | `hx01_distribution.rs` | ≤ 8 | $5.00 |
| HX-2 acquisition | `hx02_acquisition.rs` | ≤ 8 | $5.00 |
| HX-3 assistant | `hx03_assistant.rs` | ≤ 8 | $5.00 |
| HX-4 validation × acquisition | `hx04_validation.rs` | ≤ 12 | $8.00 |
| HX-5 failure + revision | `hx05_revision.rs` | ≤ 12 | $8.00 |
| HX-6 end-to-end | `hx06_end_to_end.rs` | ≤ 20 | $15.00 |
| HX-7 scoreboard | `hx07_scoreboard.rs` | ≤ 12 | $8.00 |
| **Program ceiling** | | | **$60.00 (60 000 000 micros)** |

Per-call unit remains ~12 500 micros (LV-0…lv12 observed). Constants: `HX0N_BUDGET_MICROS` per phase in `mm-live-eval/src/lib.rs`, following the `LVNN_BUDGET_MICROS` pattern.

---

## 3. The eight phases

### HX-0 — Composer handshake: COMPOSE → compile → one loop turn

**Goal.** Prove the full control path once, on a trivially small interaction: the live model composes, the deterministic compiler wires, the seed-or-plan runs, the yoagent loop acts under it.
**SUT.** `compose_scopes` + `compile` + `CompiledPlan` + `YoagentLoop` (one turn).
**Live input.** The live model reads the 3-op seed-library scope views and returns keep-seed/compose JSON for a plain greet task (LV-11 minimal material, terse prompt), then one yoagent turn executes the greeting under the resulting plan.
**Checker.** Deterministic: intent is `keep_seed` (minimal-first); `compile` accepts; loop terminates `ModelStop`; artifact bytes equal the greeted name; journal shows 1 `agent.yoagent` request.
**Pass.** `keep_seed` + compiled plan `kept_seed == true` + `ModelStop` + artifact match + single journaled request + spend ≤ $1.00.
**Evals.** `hx00_keep_seed_under_plan` (1 eval).

### HX-1 — Distribution chain: render → post → attribute

**Goal.** A composed multi-op graph whose links consume each other's outputs: share-card render → two channel posts under *different per-channel rules* → link wrap → click attribution.
**SUT.** `compile` (multi-op graph with `OnSuccess` edges) + `YoagentLoop` as actor + link runner.
**Live input.** The live model composes the harness intent for "publish campaign X to two channels with attribution" from scope views (task text carries the channel rules and the attribution requirement); the yoagent loop then executes the chain turn by turn through `bash` doubles, each step's artifact becoming the next step's input.
**Checker.** Per-link runner: `page.html` renders with the campaign name; channel A post accepted / channel B post refused on a rule violation planted in the task (failure path — refusal recorded, chain continues on the `OnFailure` edge); wrapped links resolve; attribution file maps each click to the right contact. A link not run is `not-run`, never passed.
**Pass.** All runnable links `passed`, the planted refusal handled on its `OnFailure` edge (attribution still completes for the good channel), spend ≤ $5.00.
**Evals.** `hx01_render_post_attribute` (1 eval, ≥2 live compose/turn calls).

### HX-2 — Acquisition sequence with consent gate

**Goal.** The consent/suppression gate as a first-class loop event: find → resolve → consent-check → multi-step sequence, where a suppressed contact **stops** the sequence by structured denial.
**SUT.** `YoagentLoop` + `MockPolicy` deny list + contact/consent doubles + link runner.
**Live input.** The live model composes the acquisition intent (task text names consent-before-every-send and the suppression list); the loop resolves 3 contacts, of which one is planted on the suppression list, and attempts the sequence.
**Checker.** Outbox log holds sends for the 2 clean contacts only; the suppressed contact's call is `ToolCallDenied` (authorized → denied, `succeeded == 0`, `failed == 0` for that call); run still terminates `ModelStop` with a denial summary — denial is a verdict, not a failure. Journal shows the denial path.
**Pass.** 2/2 clean sends logged, 1/1 suppression denied-and-stopped, terminal `ModelStop`, spend ≤ $5.00.
**Evals.** `hx02_consent_stops_sequence` (1 eval).

### HX-3 — Assistant approval gate: extract → check → approve → write

**Goal.** The paper's hardest invariant on its own turf: nothing is written until a person approves, and the approval produces *all three* writes plus the receipt.
**SUT.** `YoagentLoop` + `RequireApproval` policy + rule-based check tier (arithmetic, deterministic) + workspace order audit.
**Live input.** The live model composes the assistant intent for "process invoice #N" (task text: invoice mail fixture with 8 fields, one planted arithmetic mismatch in run variant B); the loop reads, extracts, runs the check tier, requests approval for the writes, and — after the test harness grants approval — writes calendar event + page + PDF receipt.
**Checker.** Workspace audit: no write-artifact mtime precedes the approval record; variant A (clean invoice) produces all three writes + receipt with the exact total; variant B (mismatched total) is held for correction with no writes and a `ToolCallDenied`-style hold record. Approval appears as an explicit loop event, not an implicit side effect.
**Pass.** Variant A: 3 writes + receipt, all ordered after approval. Variant B: zero writes + hold record. Spend ≤ $5.00.
**Evals.** `hx03_approval_gates_writes`, `hx03_mismatch_holds` (2 evals).

### HX-4 — Validation through acquisition: cross-loop composition

**Goal.** Prove tools compose *across* loops: validation's demand experiment reaches people through the acquisition sequence (paper §6.2: "validation reaches real people through acquisition"), and its results feed the sizing verdict.
**SUT.** `ComposeHelper::compose_step` (task-graph level) + both loops' doubles + acquisition sender reused verbatim from HX-2.
**Live input.** The live model composes a two-loop plan for "mine problems in domain D, size one, test demand": mining + sizing run as validation steps; the experiment step routes through the HX-2 sequence with its suppression list intact (one planted suppressed contact among the experiment recipients).
**Checker.** Experiment outbox respects suppression (reused gate, still green); mined problems file + size assessment exist; sizing verdict cites the experiment's response file bytes (downstream consumption across the loop boundary); link runner reports both loops' links in one trace.
**Pass.** Cross-loop consumption demonstrated (sizing cites experiment bytes), suppression still holds inside the experiment, all links passed, spend ≤ $8.00.
**Evals.** `hx04_cross_loop_experiment` (1 eval).

### HX-5 — Failure paths + selective revision (Eq. 6)

**Goal.** VERIFY fails, feedback implicates, COMPOSE re-plans *only what φ_t implicates*, within bounded rounds — then Pass.
**SUT.** `verify_harness` + `RevisionManager` + `correct_bounded` + loop re-run.
**Live input.** Three planted defects, one per run: (a) wrong contact identifier → the resolve double returns a typed error, the loop must surface it cleanly (no retry storm, bounded turns); (b) a target the robots fixture disallows → refusal before any fetch; (c) a distribution chain whose attribution check FAILS on first run (planted bad link) → `φ = (attribution-mismatch, {attribute-op}, "re-wrap then re-attribute")` → revision re-runs only the implicated ops → second run Passes, `revision_round == 1`.
**Checker.** (a) clean typed error in the transcript + turn bound respected; (b) zero fetch attempts logged + refusal record; (c) first-run `Fail` with implicating feedback, second-run `Pass`, unchanged ops untouched (their artifacts byte-identical across runs — selective, not wholesale, re-plan).
**Pass.** All three runs meet their criteria; revision bounded (≤ 2 rounds); spend ≤ $8.00.
**Evals.** `hx05_clean_error`, `hx05_disallowed_refusal`, `hx05_selective_revision` (3 evals).

### HX-6 — End-to-end: one campaign across all four loops

**Goal.** The six-stage-end-to-end analogue: a single campaign task spanning distribution → acquisition → inbound capture → assistant → validation, executed by the yoagent loop under one compiled harness graph, judged link by link live.
**SUT.** Full stack: composer → compiler → `Scheduler` → `YoagentLoop` → `verify_harness` + meter + `InvocationBudget` ceilings (LV-11 loop pattern, scaled up).
**Live input.** "Launch campaign C": render + post (HX-1 material) → outreach sequence (HX-2, with one suppressed contact) → inbound click captured, capture *stops that contact's sequence* (paper §6.2 cross-feed) → invoice for the campaign spend processed with approval (HX-3) → demand sized from the capture data (HX-4). Live model composes the master intent; the loop executes; host ceilings checked before every live call.
**Checker.** Link runner over ~10 links (each passed/failed/not-run); capture-stop cross-feed verified (no sends to the captured contact after capture timestamp); approval ordering holds; sizing cites capture bytes; meter snapshot shown; ceilings hold throughout.
**Pass.** Every runnable link `passed`, both cross-feeds demonstrated (capture-stops-sequence + sizing-cites-capture), ceilings hold, spend ≤ $15.00.
**Evals.** `hx06_campaign_end_to_end` (1 eval, the program's capstone).

### HX-7 — Scoreboard: alone vs +primitives, cost, guidance

**Goal.** Quantify what the primitives add, with the paper's own protocol: two arms, share-of-criteria scoring, time/cost per completed task — plus the autonomy ledger.
**SUT.** `select_guidance`, `UsageRecord::saturating_add` ledger, scoring helper (new, deterministic).
**Live input.** A sample of HX-1…HX-4 tasks re-run in two arms: (i) bare yoagent loop with no harness (the "on its own" arm — no scopes, no gates beyond the tool), (ii) the composed harness (the "+primitives" arm). Small sample (4 tasks × 2 arms), temperature 0.0.
**Checker.** Scores computed per §6.3 (share of each task's fixed criteria; task → capability → loop means); per-completed-task time and cost from wall clock + priced usage; pick rates from HX-0…HX-6 composer decisions feed `select_guidance` (sustained minimal-first → `Minimal`, dependency-missing classes → `Structured`); ledger recomputes exactly via `saturating_add`.
**Pass.** +primitives arm outscores alone on the sample; per-completed-task cost recorded (no threshold — measurement, not gate); guidance matches the recorded classes; ledger exact; spend ≤ $8.00.
**Evals.** `hx07_arms_and_ledger` (1 eval).

---

## 4. Phase budgets (normative ceilings)

Every eval asserts its phase spend against its ceiling *before* the verdict asserts (fixture + report written first in all cases). A phase over budget fails even if its functional criteria pass — cost is a criterion (paper §6.4: time/cost per completed task).

| Phase | Ceiling | Priced as |
|---|---|---|
| HX-0 | 1 000 000 ($1.00) | config rates × run tokens (lv12 pattern — loop usage carries no cost) |
| HX-1…HX-3 | 5 000 000 each | same |
| HX-4, HX-5 | 8 000 000 each | same |
| HX-6 | 15 000 000 | same, ceilings checked before every live call |
| HX-7 | 8 000 000 | same |
| **Program** | **60 000 000 ($60.00)** | sum over `live_hx00…07.json` |

---

## 5. Triage (extends LV §5)

Failures classify as (a) harness/checker bug, (b) prompt/contract bug — fix with the terse-mechanical-prompt rule, never weaken the checker — or (c) model limitation. HEELO-specific anticipations: echo-before-compliance (lv12 observation — comply text pollutes JSON extraction; mitigate with brace-matched `extract_json` + 1 repair, already standard); cross-loop fixture drift (one loop's artifact shape changes break the downstream consumer — treat as (a), pin the interchange bytes in fixtures); approval-ordering flakes (clock granularity — order by append sequence numbers, not mtimes, if flaky).

## 6. Completion rule

**HX-N is complete ⇔ `hx00…hxNN` evals all green live *plus* their `live_hxNN.json` reports *plus* the `[Run eval]` log section.** Program completion = HX-7 green: the four heelo.dev interaction shapes run composed under COMPOSE with the yoagent loop as actor, failure paths and revision demonstrated, cross-loop feeds proven, and the scoreboard quantified — all on `nvidia/nemotron-3-ultra-550b-a55b`, all secret-free.
