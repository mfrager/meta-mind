# HEELO output-visibility review (findings only)

Scope: the class of problem confirmed in
`data/core/agentstream/01m9r47t0nk5tby3rg6c9cv653.jsonl`
(seq 12 resident reply splits the work across `summary` + `messages`,
seq 13 result message self-loops, seq 15 VERIFY sees the summary only,
seq 16 fails on the resulting false premise).
Reviewed end to end across the retired graph-runner path and the live
`bash`-only loop for recurrences of the same pattern: a downstream reader
(a judge, a reviser, a next turn, a human viewer) is shown one projection
of a node's work while the remaining projections travel elsewhere or are
dropped. No remedies are proposed here; each item is a statement of what
the code and the logs show.

Note on blast radius: `crates/mm-serve/src/primitive_run.rs` is headed as
a retired turn path (Phase 2 cutover; live turns run the `bash`-only loop
via `run_bridge.rs`, and the serving registry backs the `playbook` shell
CLIs). Items 1–10 concern the retired path and its logs; items 11–13
concern the live path and share the same shape.

## 1. VERIFY's "Outputs" section contains summaries only

`verify_prompt` (`crates/mm-serve/src/primitive_run.rs`, `Outputs:` lines)
renders each node output as `- {producer} ({envelope}): {summary}`. The
`outputs` vector built at the call site carries `(producer name, envelope,
summary)` triples; node `messages[].payload` values are not rendered there.
Log seq 15 shows the consequence: the judge's user message lists the
summarize node as a single paragraph, while the 3-bullet payload that seq 12
returned inside `messages` is absent from the prompt. The seq 16 verdict
("not in 3-bullet format") is accurate about the summary and inaccurate
about the node's total output.

## 2. The resident reply contract has two output fields and no designated judged field

`resident_prompt` (`crates/mm-serve/src/primitive_run.rs`) instructs the
model to return both `summary` (which "must report what the resource
actually establishes") and `messages[]` (`{to, kind, payload}`). Nothing in
the system or user text states which of the two fields downstream readers
judge. Log seq 12 shows a compliant-but-split reply: a paragraph in
`summary`, the requested bullets in `messages[0].payload`. The model's own
`reasoningText` in that row records uncertainty about where the timeline
belongs ("maybe include a result message… I'll include a message"), i.e.
the ambiguity is visible in the log itself.

## 3. Unresolvable message recipients are dropped without a trace in the output

The executor's message-mapping stage (`ResidentModelExecutor::execute`,
`filter_map` over `parsed.messages`) returns `None` for any entry whose
`to` name matches no catalog descriptor, and for empty names. Dropped
entries leave no marker in `PrimitiveOutput`, no evidence record, and no
event. In the reviewed log the `to: "summarize"` entry happened to resolve;
any entry naming a non-catalog recipient would have vanished one stage
earlier with the same downstream symptom (judge sees the summary only).

## 4. A result message addressed to the sender's own primitive becomes a self-loop

The scheduler routes each output message via `bus.send` and emits one
`primitive.edge_traffic` row per consumer looked up by recipient primitive
id (`schedule.rs`, message-send loop). When `to` resolves to the sender's
own primitive id, the consumer set contains the sender's own node, so the
logged edge has `from == to` (log seq 13: `"kind": "result"`, 123 bytes,
self-edge on node `01m9r499d…`). The graph snapshot for that turn lists
`edges: []` (seq 9/22): the traffic edge exists in the event stream but not
in the graph edge set, so the graph view and the traffic view disagree about
the topology.

## 5. The bus is keyed by primitive id, while execution is per node

`MessageBus::send`/`drain_for` (`crates/mm-primitive-messaging/src/bus.rs`)
queue and drain by recipient *primitive* id string. The scheduler drains
once per node execution (`drain_for(&activation.primitive)`), so two nodes
running the same primitive in one batch race for one queue: whichever node
executes first in batch order takes everything queued for that primitive,
including messages correlated to the other node (`correlation` is set on
send but never consulted on drain). Conversely, a message sent to a
primitive with no node in the current batch waits in the queue until some
later execution of that primitive drains it — which is how the seq 24 retry
saw the seq 12 bullet payload as its own inbound context two rounds later.

## 6. Inbound context strips sender identity and truncates payloads

The executor builds the next node's `Context:` from predecessor summaries
(`"predecessor {node}: {summary}"`, 500 chars) and inbound messages
(`"message [{kind:?}]: {payload}"`, 500 chars, 2000 chars total). The
rendered message line carries the channel kind but not the sender, not the
recipient, and not the correlation id, although all three are present on
`PrimitiveMessage`. Two messages of the same kind from different senders
are indistinguishable in the prompt. Payloads longer than the truncation
bound are cut without an indicator of how much was cut.

## 7. Evidence records carry outcome, not content

`collect_evidence` (`crates/mm-serve/src/primitive_run.rs`) mints one host
`Evidence` per node output with `result` derived from the envelope and
`subject` of the form `"node {node} via {producer}"` (`EvidenceSubject`
has `subject` + `kind` + optional `command`/`exit_code`; none are set to
output content here). The deterministic verify engine
(`crates/mm-primitive-verify/src/engine.rs`) groups and combines exactly
these records. At no point in the chain does a content hash, excerpt, or
length of the work product enter the host-owned record, so the only content
any judge ever sees is the model-written summary string.

## 8. `node_finished` persists the summary and drops the messages

`events::node_finished_data` and the `PrimitiveNodeFinished` sink record
(`schedule.rs` post-batch block) carry `summary`, `status`, `evidence_ids`,
and `usage`. `output.messages` is iterated only for bus routing; message
ids, kinds, recipients, and payloads are not written into the finish event.
The frontend fold (`frontend/src/lib/primitive/process.ts`,
`primitive.node_finished` case) therefore stores `summary` on the row and
has no field for message payloads. The detail panel and the log table can
show the paragraph but have no data source for the bullets.

## 9. The frontend graph can show traffic edges that are not graph edges

`foldPrimitiveProcesses` (`process.ts`, `primitive.edge_traffic` case)
inserts an edge view keyed `from→to` for any traffic event, including
pairs absent from the snapshot edge set. In the reviewed log this yields a
self-loop edge view (`from == to`) on a graph whose snapshot edges are
empty. The visualizer's edge list, message counts, and node subtitles then
describe traffic the graph structure does not contain, and the subtitle line
(`primitive` name) gives no indication that the payload behind the traffic
count is invisible to the judge.

## 10. Revision splices guidance into the request text and double-counts attempts

`RevisionManager` (`crates/mm-primitive-runtime/src/revision.rs`,
`Replan` arm) rewrites the implicated node's request as
`"{current} [revise: {rationale}]"` via `store.set_request`. The original
localized request and the appended instruction become one string with no
delimiter recorded in the schema; the log's seq 22/23 node rows show the
concatenated form. `Reactivate` bumps the attempt counter, and the
scheduler bumps it again on re-execution, so the log's attempt numbering
goes 1 → 3 across a single revision (seq 10 attempt 1, seq 23 attempt 3)
with no event marking the intermediate value. Attempt counts in VERIFY's
graph lines and in the UI therefore skip values that never corresponded to
an execution.

## 11. Live loop: next-turn history keeps replies, drops tool outputs

`load_history` (`crates/mm-serve/src/run_bridge.rs`) folds prior turns into
`user` (earlier `run.started{text}`) and `assistant` (earlier terminal
`run.*{reply}`) messages, and its comment states that intermediate
`run.tool_*` verdicts and `llm.*` deltas "never enter the next turn's
history". The terminal reply itself (`append_terminal`) is the last
assistant text. So in the live path, as in the retired path, the artifact a
later reader judges (the reply, the history) is a model-written
restatement, while the machine-observed work (tool call results) is present
in the event stream but absent from what the next turn's model receives.

## 12. Live loop: `transcript.json` persists text and counts, not tool content

`persist_transcript` (`crates/mm-serve/src/run_bridge.rs`) writes one entry
per message with `role`, `text`, and `toolCalls` (a count). Tool names,
arguments, results, and outputs are not serialized. The editable transcript
the model may prune and reorganize therefore contains the conversation
shape but not the grounded observations the turns produced; a later turn
consulting the transcript file sees that tools ran, not what they returned.

## 13. Catalog descriptors declare summary-only outputs

Every seed descriptor (`crates/mm-serve/src/primitive_catalog.rs`,
`descriptor()`) sets both `description` ("Outputs: {\"summary\": \"string\"}")
and `interface.outputs` to `"{\"summary\":\"string\"}"`. The COMPOSE catalog
rendered from these entries therefore presents `summarize` (and every other
primitive) as producing a summary string, while the execution contract
(`PrimitiveOutput`, `resident_prompt`) additionally produces directed
messages. The capability text the composer judges ("condensing provided
source text into a timeline or brief") describes a work product; the
outputs text describes a report string. Log seq 8 shows compose routing to
`summarize` on the capability reading; seq 16 shows verify judging on the
outputs reading.
