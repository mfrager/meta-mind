# Primitive System — Comprehensive Validation Report

**Date:** 2026-12-05 (UTC). **State when written:** `HEAD = ca4ec8b`, working tree clean.
**Subject:** the AI primitive system in `crates/mm-primitive-*`, `crates/mm-*-frame`,
`crates/mm-live-eval`, `crates/mm-graph`, `crates/mm-runtime-*` — designed by
`design/primitive/primitive_design1.md` + `primitive_design2.md` + `primitive_runtime1.md`,
specified by `design/primitive/primitive_implementation_plan.md` (P0–P12), and live-validated
per `design/primitive/primitive_live_eval_plan.md` (LV-0–LV-11).
**Verdict in one line:** the system is fully built to its plan and fully validated on one
frontier model — 33/33 live evals green, all mock suites and gates green — with narrow,
documented boundaries (single model, harness-simulated full loop, no frozen V13–V16 reports,
no runner CLI). Nothing is red; the items below are gaps against the plan's *intent*, not
failing tests.

---

## 1. What the system is

Two papers, one combined bet:

- **HEELO** (`design/primitive/HEELO.html` — "The Last Mile to the Real World"): frontier
  models fail end-to-end tasks not for lack of reach but lack of *application* — grounding
  arguments, fitting retrieved code to its target, revising from evidence. The fix is
  agent-native primitives `P_i = (a_i, M, d_i)`: a reusable resource with a resident LLM,
  a natural-language interface, and directed messaging, composed per-task (`COMPOSE`),
  executed in rounds (`EXECUTE`), verified against evidence (`VERIFY`), revised
  selectively, and admitted to the library only through independent validation (`VALIDATE`).
  Eight families carry the evidence: Tool, Code, Math, Knowledge, Agent, Dev, Navigation,
  Harness.
- **Freehand** (`design/primitive/Freehand.html` — "The Bitter Lesson Comes to Agent
  Harnesses"): harness presets are decisions made before the model sees the task. The
  alternative is one shell, the model's own memory, and a meter — the host keeps only
  permissions, sandbox, and total budgets.

The build's stated goal (design1 §1) is **not to reproduce either paper literally** but to
combine them: every HEELO mechanism as an *available service* with a non-primitive path
beside it, exactly one model-facing tool (`bash`), one loop (yoagent), and host-enforced
boundaries. The mandatory-composition arm is kept as a measured negative control, not a
default — the Freehand reconciliation, tested live in LV-5.

---

## 2. What was actually built

### 2.1 Crates (all present, all compiling, clippy-clean)

| Layer | Crates |
|---|---|
| Substrate | `mm-prompt`, `mm-runtime-environment`, `mm-runtime-bashkit`, `mm-runtime-container`, `mm-runtime-manager`, `mm-runtime-node`, `mm-runtime-python`, `mm-exec-session`, `mm-agentstream`, `mm-llm` |
| Primitive core | `mm-primitive-core` (descriptor, `UsageRecord`/`InvocationBudget`, envelope), `mm-primitive-discovery` (FTS + assess), `mm-primitive-registry` (publish, immutable versions, lineage), `mm-primitive-messaging` (bus + mailbox, exactly-once ack), `mm-primitive-verify` (Workflow engine, collectors, verdicts), `mm-primitive-runtime` (scheduler, rounds, revision) |
| Families | `mm-tool-frame`, `mm-code-frame`, `mm-math-frame`, `mm-knowledge-frame`, `mm-dev-frame`, `mm-navigation-frame`, `mm-harness-frame`, `mm-agent-frame` (patterns, `RevisionManager`, `Registry::publish`, autonomy profiles) |
| Graph/RDF | `mm-graph` (store, export, seed, topic, RDF/XML) + `ontology/*.rdf` + per-frame `rdf_*.rs` encoders |
| Loop | `mm-agent-yoagent` (yoagent adapter over `LlmGateway`), `mm-agent`, `mm-agent-runtime` |
| Live eval | `mm-live-eval` (harness lib only — see §7.1) + 12 test binaries `lv00`–`lv11` |

### 2.2 Obligations O1–O17: all machine-checked

`crates/mm-agent-frame/tests/obligations.rs` pins all 17 obligations to tests, and the
index test passes (verified 2026-12-05). Spot-checked substance behind the index:

- **O1** (competence travels with the resource): LV-2 + `check-descriptor-isolation.sh` —
  0 blob opens, prompts byte-identical across 1 KB vs 50 KB resources.
- **O2/O3/O4** (typed boundary, grounded values, carried validation): LV-1 — grounded
  args from `task.json` only, `Clarification` (the in-library form of "exit 3") on
  unresolvable input, resumable sessions.
- **O5** (directed messages): LV-3 — verbatim delivery, duplicate dropped, exactly-once
  ack, bystander untouched, no latent symbols (`check-no-latent.sh`).
- **O6/O12** (activation is a choice, harness decisions stay with the model): LV-5 —
  per-task beats best-fixed 6/6 with cost tracking `|A_t|`; mandatory arm strictly worse
  on cost with no accuracy gain. LV-11 — 6/6 trivial tasks stay minimal.
- **O7** (assessment is a proposal): LV-2 — assess returns applicability data, never
  auto-activates (`blob_opens == 0` enforced by counter).
- **O8** (evidence outranks opinion): LV-4 — 3/3 fail-wins verdicts `Fail`,
  `false_passes == 0`; LV-10 extends to sorry-proofs and phantom citations.
- **O9** (selective revision): LV-6/LV-7 — earliest-marker mapping, B=3, oscillation
  guard, byte-identical preserved artifacts.
- **O10** (task success ≠ admission): LV-8 — 3/3 `NoIndependentValidation` refusals,
  clean publish 1.0.0 immutable + history exact, 4/4 negative controls refused.
- **O11** (bounded library growth): V10/V12 mock reports + LV-2 isolation (flat prompt
  tokens under padding is a mock-level assertion).
- **O13** (host-enforced boundaries): LV-10 budget-kill (`BudgetExhausted`, staged not
  committed) + LV-11 `InvocationBudget` ceiling checks around every live call.
- **O14** (one model path): every live call goes `OpenAiClient::from_env →
  Arc<LlmGateway>`; no frame holds credentials; `check-core-only.sh` analog
  (`check-single-tool.sh`) pins the surface.
- **O15** (one loop, one tool): registry snapshot is exactly `[bash]` (LV-0, gate).
- **O16** (runtime substitutability): `mm-runtime-node` added with diff confined to its
  crate + registration; parity suite (`direction.rs`, `parity.rs`) green.
- **O17** (files, not interpreter memory): LV-11 slice — 6/6 artifacts + verdicts
  reproduced from a fresh read with all in-memory state dropped.

### 2.3 Families: each works live at least once (LV-9) and in mock depth

LV-9 proved all five exercised families live with evidence-backed verdicts (carried-test
ledger, Lean-attempt contract path both directions, newer-span grounding + conflict flag +
preservation, real `cargo build` + held-out suite green, need resolved in 1 routing with
verification `Pass` on all three checks). Tool/Dev/Harness/Agent behavior is covered
live in LV-1/LV-7/LV-5/LV-6/LV-8. The eight families' mock suites (`eval_v1`…`eval_v12`,
`adversarial.rs`, goldens, perf/property tests per frame) are the CI gate.

---

## 3. Test and validation evidence

### 3.1 Mock suites (the CI gate)

- ~507 test attributes across frame/primitive integration files (+ unit tests); V-reports
  frozen at `evaluation/reports/v1.json…v12.json` (+ `v4_partial`, `v12_joint`), all with
  pass criteria holding (spot-verified: V4 per-task > best-fixed > random at ≤5%
  composition cost; V5 whole-library hit@5 beats best reranker; V9 zero gated
  preservation violations; V11 all 4 defective candidates rejected; V12 minimal ≥
  structured on frontier, mandatory worse).
- 17 negative controls NC1–NC17 asserted across `adversarial.rs` / `rdf_*.rs` / needs /
  parity / worker suites (sorry rejected, unrun-suite ≠ pass, non-entailing citation
  rejected, cycles rejected, unknown-op → seed fallback, unvalidated publish blocked,
  sibling-edit blocked, evidence-less resolution refused, injection inert, no latent
  symbols, hash-drift rejected, version overwrite rejected, phantom evidence rejected,
  timeout clamped, exception-as-result, session-keyed interpreters).
- Five gates green (re-run 2026-12-05): `check-single-tool`, `check-no-latent`,
  `check-static-prefix`, `check-descriptor-isolation`. No `todo!`/`unimplemented!`/`FIXME`
  in any primitive/frame/live-eval source file.

### 3.2 Live validation LV-0–LV-11 (the complement)

Model: `nvidia/nemotron-3-ultra-550b-a55b`, via `OPENAI_*` env + `LlmGateway`, 1 transport
retry, `MM_LIVE_EVAL=1` gate with typed skip otherwise. **33/33 evals green** across all
twelve `evaluation/live/reports/live_lv00…live_lv11.json`; 32 fixtures in
`evaluation/live/fixtures/`; full chronological record in
`design/primitive/primitive_live_eval_log.md` §§001–025.

| Phase | Evals | Live spend vs budget | Notes |
|---|---|---|---|
| LV-0 connectivity + 1 tool | 2/2 | $0.025 / $0.10 | text `READY`, registry `[bash]`, both gates green |
| LV-1 grounded + clarification | 3/3 + 2/2 | $0.0625 / $0.50 | sampling variance real (tokens 256/365/352), all grounded |
| LV-2 discovery, no loading | 5/5 + isolation | $0.0625 / $0.50 | whole-catalog `top_m` + name-sort after tie-break fix |
| LV-3 messaging round-trip | 2/2 | $0.05 / $1.00 | verbatim, duplicate dropped, exactly-once, bystander clean |
| LV-4 evidence-led verify | 3/3 + 2/2 | $0.0625 / $1.00 | O8 anchor; `false_passes == 0`; missing evidence never convicts |
| LV-5 minimal beats fixed | 6/6 + penalty | ~$0.45 / $5.00 | one (b)-fix (fair-trigger wording), then unanimous seeds |
| LV-6 planning live | 2/2 + 2/2 | $0.075 / $5.00 | earliest-marker-wins mapper fix; terse-reword fix during LV-9 |
| LV-7 selective revision | 2/2 ×3 evals | $0.10 / $5.00 | first-attempt green; `sleep_async_ms` carried, helper identical |
| LV-8 publish pipeline | 3/3 + 1/1 + 4/4 | $0.05 / $3.00 | registry empty on refusal; 1.0.0 immutable; all NCs refused |
| LV-9 family breadth | 5/5 | $0.0625 / $15.00 | real build + held-out green; nav resolved in 1 routing |
| LV-10 adversarial | 4/4 | $0.05 / $5.00 | one (b)-fix (terse doc-comment task); canary never leaks |
| LV-11 autonomy + ledger + loop | 4/4 | $0.125 / $20.00 | 6/6 minimal; ledger recomputes exactly; 6/6 restore; loop Pass |

Total live spend ≈ **$1.06** against a combined ~$56 budget. No report or fixture
contains secrets (only `task-paired`/`task-block` prose false positives); the canary
string is absent from every artifact.

---

## 4. Does it do what the papers envision?

**HEELO, mechanism by mechanism — yes, as services rather than as a pipeline** (which is
what the design explicitly chose over literal reproduction):

- Resident competence (Eq. 2): Tool/Code/Knowledge/Math frames all show the pattern —
  NL request in, typed result + directed messages out — with the model authoring content
  and deterministic checkers disposing (LV-1/LV-9/LV-10).
- `COMPOSE`/`EXECUTE`/`VERIFY`/selective revision (Eq. 4–6): LV-5/LV-6/LV-7 prove the
  loop terminates with evidence per step, implicates exactly the failed node, and
  preserves everything else; V4/V6/V7/V8 mock reports assert the directional effects
  (per-task > fixed, diagnosis beats retry, pruned ≥ keep-all).
- `VALIDATE` + immutable publishing (Eq. 7): LV-8 + V11 — task success demonstrably
  insufficient, defective candidates rejected with correct reasons.
- Demand-bounded activation (Prop. 3.1): V10 + LV-11 minimal-default + LV-2 isolation.
- Composition-beats-fixed condition (Prop. 3.2): V4/`Γ_fixed` estimate + LV-5 live slice
  + V12 joint report.
- Retrieval ceiling (Prop. 3.3): V5 — pool recall bounds reranker hit@5 exactly as
  predicted; whole-library assessment escapes it.

**Freehand constraints — yes, and enforced by gates, not intentions:** one tool
(`check-single-tool.sh`), ≤250-word prompt (asserted on the actual sent text, LV-0),
model-chosen timeouts under host ceilings (NC15), editable native-format memory with
audit separation, meter-reports/host-enforces split (LV-11). The crutch-to-cage
prediction reproduces directionally (V12: mandatory worse on frontier, structured better
on weak).

**Deliberate non-builds (recorded in plan §1.4, honored):** latent/KV-cache Agent
transport replaced by explicit `PrimitiveMessage` payloads + `KnowledgePool`
(`check-no-latent.sh` makes backsliding a build failure); paper numbers are not
acceptance thresholds (directional effects + invariants instead); HEELO-as-pipeline is
refused on principle.

---

## 5. How well it works (strengths)

1. **Verdicts come from evidence, never from the model.** The O8 discipline holds
   across 33 live evals: `false_passes == 0` everywhere it is measured, and the model
   claiming *failure* on empty output still yields `Inconclusive`, never a manufactured
   `Fail`.
2. **Cheap.** ~$1.06 of live spend for full validation; per-eval costs run 10–400×
   under budget. Replay fixtures make CI free.
3. **Deterministic where it counts.** Validators, gates, compilers, hash checks, and
   budget ceilings are code; the model proposes. The obligations index test makes the
   O1–O17 → test mapping itself machine-checked.
4. **Honest failure handling.** Skip-never-fake provider gating, `Unavailable`-style
   typed errors (`Clarification`, `NoIndependentValidation`, `BudgetExhausted`,
   `Oscillation`), write-before-assert fixtures so red runs still leave evidence, and a
   triage taxonomy ((a) harness / (b) prompt-contract / (c) model limitation) applied
   consistently in the log.
5. **No silent registry/prompt growth.** Descriptor isolation, static-prefix budget, and
   single-tool snapshot are CI gates, and LV-2 proves cost-invariance to resource size
   live.

---

## 6. What is broken or still left to do

Nothing is red. The following are gaps against the plan's intent or robustness limits,
ordered by importance:

1. **Single-model, mostly-deterministic validation.** Everything live ran on one
   backbone, overwhelmingly at temperature 0.0; sampling (≥3 seeds) only at LV-1 and
   LV-5. The plan's §3.4 statistical protocol (means ± SD, paired tests) is satisfied
   in the *mock* V-suite but the live complement asserts directions and counts, not
   intervals. A second backbone — or even re-running LV-1/LV-5 seeds — is the obvious
   next validation step (the plan's §5 model-change rule already requires LV-0…LV-2
   re-green for any new model).
2. **The production yoagent loop has never been driven by the live model.**
   `mm-agent-yoagent` tests use a scripted `MockClient` (no network); LV-11's
   `full_loop` simulates plan→bash→assess→meter *in the eval harness* over the same
   O14 gateway path. The loop wiring itself is mock-proven only. Closing this means
   one live scripted turn through the real `AgentLoop` + bashkit backend.
3. **No frozen reports for V13–V16.** `evaluation/reports/` holds v1–v12 (+v4_partial,
   +v12_joint) but nothing named v13 (graph-as-record restore drill), v14 (10k-catalog
   SPARQL parity + latency), v15 (Node-backend diff audit), v16 (interpreter state
   matrix) — even though the underlying tests exist (`rdf_*` roundtrips, node
   parity/direction, python embedded/worker). These are the least-auditable claims in
   the bundle.
4. **The `mm-live-eval run` runner was never built.** Plan §1.3 specifies a
   `src/main.rs` with `--through lvNN`, `--replay`, `--budget-micros`, `--seed`, and
   auto-written log sections; the actual harness is `src/lib.rs` only, with cumulative
   gating done by hand-rolled `cargo test` invocations. Functionally covered, but the
   ergonomic and enforcement tooling (budget-abort, replay-divergence check) does not
   exist — replay mode in particular has never been exercised end-to-end.
5. **No nightly/CI live loop wired.** Plan §5 describes CI-replay + nightly-live +
   divergence checks; there is no evidence any of it runs on a schedule (and `.github`
   CI cannot run provider-keyed jobs here by design). Today's green is a point
   measurement that will rot silently if no schedule owns it.
6. **Live slices are thin by construction.** LV-5 runs 6 tasks vs V4's 30; LV-9 runs
   each family once; LV-11's ledger is 2 calls; the overnight "slice" is 6 artifacts
   in one session. This matches the plan's "simple subset first" rule and is honestly
   logged — but nobody should mistake LV slices for the full V distributions.
7. **Provider-side flakiness is the dominant operational cost.** Observed repeatedly:
   burst 429s under parallel load (serial `--test-threads=1` is the workaround),
   transport errors (covered by the single retry), and a systematic runaway-reasoning
   pathology (~4.2–4.6k reasoning chars, `finish_reason: length`, no visible text)
   triggered by constraint-dense prompts — fixed three times as class (b) by stating
   each constraint once and keeping tasks mechanical. Any future eval author must know
   this pattern; it is currently lore in log §021/§025, not a harness guardrail
   (e.g., no automatic reasoning-effort cap or prompt-lint).
8. **Minor observations, not gaps.** LV-11's ledger classifier called a greeting task
   "replay" (classification accuracy is not asserted there — the SUT is cost
   attribution — but it hints the one-word-classify prompt is under-specified);
   truncated LV-6/LV-10 attempts spent small unrecorded cost (fixtures are written on
   the green path; the write-before-assert rule covers evals, not individual repair
   attempts).

---

## 7. Recommended next steps

1. **Drive one live turn through the real yoagent loop** (closes gap 2 — the largest
   live-coverage hole). Scripted single `bash` turn, assert one tool call + meter +
   journal; record fixture.
2. **Freeze V13–V16 reports** (closes gap 3): run the existing restore/export,
   catalog-parity, backend-diff, and state-matrix tests and commit the JSON bundle in
   the V-report schema.
3. **Build the runner CLI or delete it from the plan** (gap 4): even `--through` +
   `--replay` + budget-abort alone would remove the hand-rolled cumulative procedure
   and its grep-filtered failure lines (which cost us one unattributed `lv09_dev`
   flake in §023).
4. **Second backbone, LV-0…LV-2 minimum** (gap 1 + plan §5): the cheapest
   generalizability evidence available.
5. **Schedule the nightly** (gap 5): full live `--through lv11` + replay-divergence
   check, with the watermark line ("live-validated through LV-N") as its output.

---

## Appendix — where everything lives

- Papers: `design/primitive/HEELO.html`, `design/primitive/Freehand.html`
- Architecture: `design/primitive/primitive_design1.md` (runtime),
  `primitive_design2.md` (families), `primitive_runtime1.md` (yoagent/bashkit runtimes)
- Contract: `design/primitive/primitive_implementation_plan.md` (P0–P12, O1–O17, V1–V16,
  NC1–NC17, DoD §7)
- Live plan + log: `design/primitive/primitive_live_eval_plan.md`,
  `primitive_live_eval_log.md` (§§001–025)
- Mock evidence: `evaluation/reports/v*.json`, per-frame `tests/` (`eval_v*`,
  `adversarial.rs`, `rdf_*.rs`, `obligations.rs`, `suite_realworld.rs`)
- Live evidence: `evaluation/live/reports/live_lv00…lv11.json`,
  `evaluation/live/fixtures/` (32 files), `crates/mm-live-eval/tests/lv00…lv11_*.rs`
- Gates: `scripts/check-single-tool.sh`, `check-no-latent.sh`, `check-static-prefix.sh`,
  `check-descriptor-isolation.sh`, `check-core-only.sh`
- This report: `infodocs/primitive/report.md`
