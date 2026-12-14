# HEELO Output-Visibility Fix Plan (3 phases)

Source findings: `design/primitive/heelo_output_visibility_review.md` (13 items).
Grounding log: `data/core/agentstream/01m9r47t0nk5tby3rg6c9cv653.jsonl`
(seq 12 split reply, seq 13 self-loop, seq 15 VERIFY summary-only, seq 16 false fail, seq 24 delayed delivery).

Blast-radius rule (from review): `crates/mm-serve/src/primitive_run.rs` is the
retired graph-runner turn path; live turns run the `bash`-only loop via
`crates/mm-serve/src/run_bridge.rs`. Phases below fix the live loop first in
effect (Phases 1 and 3 are normative for live behavior), and retire-or-repair
the retired path so it cannot reintroduce the same shape (Phase 2). No phase
is complete until both the code change and its regression gate are green.

Conventions: each phase lists **Goal / Items covered / Changes / Tests /
Done**. Cumulative gating: Phase N complete iff all gates for phases ≤ N pass.

---

## Phase 1 — One judged work product (no split-brain)

**Goal:** there is exactly one downstream-visible work product per node/turn,
and every judge, reviser, viewer, and next turn sees the same bytes.

**Items covered:** 1, 2, 7, 8, 13.

### 1.1 Define the judged field

- `crates/mm-primitive-core/src/messaging.rs` + `envelope.rs` (`PrimitiveOutput`):
  designate one canonical judged artifact. Either:
  (a) `summary` is the work product and `messages[]` are routing-only side
      channels (then `resident_prompt` must forbid placing task deliverables
      in `messages[].payload`), or
  (b) judged artifact = `summary` + concatenated `messages[].payload` in a
      defined order (then every reader must render that concatenation).
- `crates/mm-serve/src/primitive_run.rs` `resident_prompt`: state explicitly
  which field is judged. Remove the current dual instruction that asks for
  both `summary` ("must report what the resource actually establishes") and
  `messages[]` with no precedence.
- `crates/mm-serve/src/primitive_catalog.rs` `descriptor()`: make
  `description` / `interface.outputs` agree with the chosen contract. Today
  both say `Outputs: {"summary": "string"}` while execution also produces
  directed messages (Item 13). Either declare messages as outputs or remove
  them from the contract — no third state.

### 1.2 VERIFY sees the work product, not the report string

- `crates/mm-serve/src/primitive_run.rs` `verify_prompt` + `outputs` vector:
  render the full judged artifact in the `Outputs:` section, not
  `- {producer} ({envelope}): {summary}` alone (Item 1).
- Seq-15/16 regression: the summarize node from seq 12 (paragraph summary +
  3-bullet `messages[0].payload`) must appear in the VERIFY prompt with both
  parts present and attributed, so a "3-bullet format" check judges the
  bullets, not the paragraph.

### 1.3 Evidence carries content, not just outcome

- `crates/mm-serve/src/primitive_run.rs` `collect_evidence`: add a
  content anchor to each host `Evidence` (content hash + byte length +
  short excerpt) so `crates/mm-primitive-verify/src/engine.rs` grouping /
  combining (which today sees only `result` + `"node {node} via {producer}"`)
  can be audited against what was actually produced (Item 7).
- No change to verdict semantics in this phase — only that the record exists
  and is inspectable.

### 1.4 `node_finished` persists what the judge saw

- `crates/mm-serve/src/run_bridge.rs` (live) and `schedule.rs` post-batch
  block + `events::node_finished_data` (retired): persist message ids, kinds,
  recipients, and payloads (or hashes + excerpts with a pointer to full
  bytes) alongside `summary`/`status`/`evidence_ids`/`usage` (Item 8).
- `frontend/src/lib/primitive/process.ts` `primitive.node_finished` case:
  store the persisted message payloads on the row so the detail panel and log
  table have a data source for the bullets, not just the paragraph.
- `frontend/src/lib/primitive/process.ts` `primitive.edge_traffic` case and
  subtitle line: indicate when the displayed summary is a projection of a
  larger artifact (Item 9 surface, full topology fix in Phase 2).

### Tests / gates (Phase 1)

- `seq12_replay`: construct the seq-12 output (paragraph summary + 3-bullet
  message payload) and assert the VERIFY prompt contains both, the evidence
  record contains a content anchor, and the `node_finished` event + frontend
  fold expose both to the viewer.
- `contract_agreement`: catalog `interface.outputs` for every seed descriptor
  parses to the same output set the executor produces; fails on
  summary-only-declared / summary+messages-produced skew.
- Existing suites: mock/recorded suites stay green; no live-model runs
  required for this phase (replay with the seq-12 fixture).

**Done when:** a split reply like seq 12 cannot produce a seq-15 prompt that
shows the paragraph but hides the bullets; evidence + finish events +
frontend rows all expose the same judged bytes; catalog text agrees with the
executor contract.

---

## Phase 2 — Correct routing, identity, and history of the work product

**Goal:** messages reach the intended reader exactly once with their identity
intact, and revision history does not rewrite or renumber the work.

**Items covered:** 3, 4, 5, 6, 9, 10.

### 2.1 No silent drops (Item 3)

- `ResidentModelExecutor::execute` message-mapping stage
  (`crates/mm-serve/src/primitive_run.rs`, `filter_map` over
  `parsed.messages`): replace silent `None` for unresolvable/empty `to`
  with a typed record — either route to a dead-letter recipient visible to
  VERIFY, or emit an event + evidence entry naming the dropped payload.
- Assert: any `messages[]` entry the model emits is either delivered with its
  bytes intact or surfaced as an explicit drop; nothing vanishes between the
  reply parse and `PrimitiveOutput`.

### 2.2 Self-addressed results are not graph edges (Item 4)

- `crates/mm-primitive-runtime/src/schedule.rs` message-send loop: define
  the semantics of `to == sender primitive` (fold into the sender's own
  judged artifact vs. explicit self-delivery), and stop emitting
  `primitive.edge_traffic` rows with `from == to` on graphs whose snapshot
  edge set is empty (seq 9/22 vs seq 13 skew).
- Decide once and document: a result message to self either extends the
  node's own output (then no traffic edge) or is a real loop (then a graph
  edge). Both views must agree.

### 2.3 Bus keyed by node, correlated on drain (Item 5)

- `crates/mm-primitive-messaging/src/bus.rs` (`send`/`drain_for`) +
  `schedule.rs` per-node drain: stop keying queues by recipient *primitive*
  id string while executing per *node*. Key by node id (or by
  `(primitive, correlation)`), and consult `correlation` on drain.
- Regressions from the log that must close:
  (a) two nodes of the same primitive in one batch must not race for one
      queue (first-in-batch takes everything, including the other's mail);
  (b) a message to a primitive with no node in the current batch must not
      surface two rounds later as another node's "own inbound context"
      (seq 12 → seq 24 delay).

### 2.4 Inbound context keeps identity, marks truncation (Item 6)

- Executor `Context:` builder (`primitive_run.rs`): render each inbound
  message with sender + recipient + correlation id (all present on
  `PrimitiveMessage` today, all dropped in rendering), not just
  `"message [{kind:?}]: {payload}"`.
- Enforce and mark bounds: keep the 500/2000-char caps or replace them, but
  any cut payload must carry how much was cut; two same-kind messages from
  different senders must be distinguishable in the prompt.

### 2.5 Traffic views cannot invent edges (Item 9)

- `frontend/src/lib/primitive/process.ts` `foldPrimitiveProcesses`
  (`primitive.edge_traffic` case): only insert an edge view for pairs in the
  snapshot edge set, or render traffic-only pairs in a visually distinct
  "traffic without graph edge" treatment — never as a normal graph edge.
  Covers the seq-13 self-loop view on an empty-edge graph.
- Node subtitles must distinguish "traffic count" from "judged content";
  a traffic count behind which the payload is invisible to the judge must
  not present as progress.

### 2.6 Revision preserves the request, counts attempts once (Item 10)

- `crates/mm-primitive-runtime/src/revision.rs` (`Replan` arm,
  `store.set_request`): stop concatenating `"{current} [revise: {rationale}]"`
  into one undelimited string (seq 22/23). Store base request + revision
  guidance as separate fields (or a delimited, schema-recorded structure) so
  the original localized request remains recoverable.
- `Reactivate` + scheduler re-execution double-bump (attempt 1 → 3 across one
  revision, seq 10 → seq 23): bump exactly once per re-execution and emit an
  event for every attempt value that appears in VERIFY graph lines or the UI.
  No skipped numbers.

### Tests / gates (Phase 2)

- `drop_visibility`: emit a message to a non-catalog recipient; assert a
  dead-letter event/evidence row exists with the payload bytes or hash.
- `self_send`: node sends a result to itself; assert graph snapshot and
  traffic view agree (both show a loop or neither does, per the §2.2 choice).
- `same_primitive_two_nodes`: two nodes, same primitive, one batch, each
  messaged distinctly; assert each drains only its own correlated mail.
- `delayed_delivery`: message to an unscheduled primitive is not redelivered
  as another node's inbound context rounds later (seq-24 pattern).
- `context_identity`: two same-kind messages from different senders render
  distinctly with sender + correlation; over-long payloads render with a
  cut marker.
- `traffic_without_edge`: traffic event for a non-snapshot pair does not
  create a normal graph edge view.
- `revision_fidelity`: revise once; assert base request recoverable,
  guidance delimited, attempt numbering dense (1 → 2, not 1 → 3).

**Done when:** every message is delivered once to the intended node with
identity intact or explicitly dead-lettered; graph, traffic, and prompt views
agree on topology; revision history is lossless and attempt counts are dense.
Retired-path code is either repaired to these gates or deleted so it cannot
regress them — "retired" alone does not satisfy this phase.

---

## Phase 3 — Live-loop grounding + anti-regression

**Goal:** the live `bash`-only loop (`run_bridge.rs`) carries the same
guarantee as Phases 1–2: the next reader (model, judge, human) sees the
grounded work, not a model-written restatement of it.

**Items covered:** 11, 12, plus cumulative anti-regression for 1–10 in live
terms.

### 3.1 Next-turn history carries tool observations (Item 11)

- `crates/mm-serve/src/run_bridge.rs` `load_history`: include the
  machine-observed work the next turn needs (tool call results / `run.tool_*`
  verdicts / `llm.*` deltas that today "never enter the next turn's history"),
  in a bounded, attributable form (tool name + args hash + result excerpt or
  pointer), instead of history = prior `run.started{text}` + terminal
  `run.*{reply}` only.
- The terminal reply (`append_terminal`) remains the last assistant text, but
  it must no longer be the *only* record of what the turn established: a
  later turn must be able to distinguish "the model said X" from "the tool
  returned X".

### 3.2 Transcript persists observations, not just shape (Item 12)

- `persist_transcript` (`run_bridge.rs`): extend each entry beyond
  `{role, text, toolCalls: count}` with tool names + argument hashes +
  result excerpts (or content pointers) sufficient for a later turn consulting
  the editable transcript to see *what tools returned*, not merely *that
  tools ran*.
- Keep the model-editable transcript protocol unchanged (model may prune and
  reorganize; malformed edits revert with error feedback); only the persisted
  content gets richer. Bound entry sizes and mark cuts per the Phase-2
  truncation rule.

### 3.3 Live VERIFY/judge parity

- Port the Phase-1 rule to the live loop: any live judge, critic, or
  "did this turn establish X" check reads the grounded observations
  (§3.1–3.2), never the reply paragraph alone. A live analogue of seq 15/16
  (reply paragraph judged while tool results hidden) must fail review.
- Catalog / prompt text the live composer sees (`primitive_catalog.rs`
  capability text, `playbook` fragment, °200-word core prompt) must describe
  the same outputs the live executor produces — the Item-13 skew
  (capability reading routes, outputs reading judges) closed for the live
  surface.

### Tests / gates (Phase 3)

- `history_grounding`: two-turn replay — turn 1 runs a tool returning a
  planted observable (e.g. the 3-bullet timeline); assert turn 2's history
  contains the observable bytes/excerpt, not just the turn-1 reply paragraph.
- `transcript_grounding`: run a tool turn, persist, reload; assert the
  transcript entry names the tool + result excerpt and round-trips through a
  prune-and-reorganize edit without losing attribution.
- `live_seq15_analog`: feed a split artifact (summary paragraph + tool-result
  bullets) to the live judge path; assert the judge prompt contains both and
  the verdict judges both.
- `skew_guards` (anti-regression for 1–10, live terms): silent-drop,
  self-delivery, correlation-misdelivery, identity-strip, traffic-without-edge,
  revision-rewrite, and attempt-skip each have a live-path Morguefile-style
  negative test — the log shapes of seq 12/13/15/16/24 replayed against
  `run_bridge.rs` must not reproduce.
- Live-model gate (per `primitive_live_eval_plan.md` conventions: skip never
  fake, record/replay, budget caps): one recorded/replayable two-turn eval
  proving the bullets survive reply → history → next-turn prompt. Live mode
  is explicit (`MM_LIVE_EVAL=1`); CI runs replay only.

**Done when (program done):** split artifacts survive end to end in the live
loop — tool result → reply → history/transcript → next-turn prompt → judge —
with identity and truncation marks intact; replay gates green cumulatively
(Phase 1 + Phase 2 + Phase 3); live eval recorded with fixtures; no report or
log contains secrets. Until then report the watermark: "visibility-fixed
through Phase N".
