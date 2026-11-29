# Process pipeline

Durable, template-driven multi-step work. A process is a template: an ordered
list of steps that the engine executes through the same turn pipeline every
chat turn uses, with history, leases, and queues persisted as JSON.

The pipeline is **off by default**. Enable it with `[process] enabled = true`
in `config/process.toml` or `MM_PROCESS_V1=1`. Enabling it only accepts new
work; disabling it stops new starts while running instances pause.

## Core types

- **ProcessTemplate** — the recipe. Steps are `llm_tool_loop` (one turn),
  `wait_condition`, `subprocess`, `backend_call`, or `user_input`, with
  declared `toolsAllowed`, `outputBindings`, dependencies, and optional
  parallel groups. Saved templates are versioned and immutable; instances pin
  the version they started on.
- **ProcessInstance** — one run. Created → Running → Waiting → Paused →
  Completed or Failed. An optimistic-concurrency revision guards every write.
- **ProcessQueue** — durable per-instance inbox. FIFO with priority, leases,
  batches, and at-most-once completion keyed by journaled step executions.
- **Plan** — a goal plus markdown that compiles to an ephemeral template.
  Plans expire (default 24h); expired plans hide from listings and archive a
  day later. Ephemeral templates are deleted 7 days after their last linked
  instance finishes.

## Running a process

1. Save a template with `ProcessStore::save_template`.
2. `registry.start(template_uri, version, data, author, config)` binds
   `{{data.*}}` variables and opens a `process/<template>/<instance>`
   agentstream session.
3. `registry.run(uri)` drives steps until the instance waits, pauses, or
   terminates. One supervisor owns an instance at a time; a second one gets
   `SUPERVISOR_BUSY`.
4. Waits park the instance: `resume_input` delivers the operator's message,
   `signal` delivers an external key, `retry_step` re-runs a failed step,
   `pause`/`resume_instance`/`cancel` do the obvious things.

Step executions are journaled by execution id before they advance, so a
crash between completion and advance replays from the journal instead of
double-running the step. `recover` reclaims expired leases and replays
journaled successes.

## Sub-processes

A `subprocess` step names another template and runs it inline. Depth is
capped (default 5); cycles fail the parent with `PLAN_STRUCTURE_INVALID`
when the child is spawned (templates arrive in any order, so the check
runs at spawn time rather than at template-save time). A waiting child
parks the parent with a `child:<uri>` marker; resume and signal calls
forward to the child first. A failed child fails the parent (fail_fast is
the only policy).

## Queues, batches, and parallel groups

- Steps with the same `parallelGroup` run together under a semaphore (default
  4); merges happen in declaration order, so earlier members' bindings are
  visible to later ones.
- Templates with a `batch` policy consume their queue in batches instead of
  running the template loop; `pump_queue` leases, executes, journals, and
  completes each item. The synchronous pump consumes what is available
  immediately; `default_batch_timeout_ms` is parsed and validated for a
  future background driver that waits for batches to fill.
- Operators watch queue depth and the oldest item age through `analytics`.

## Plans and the plan builder

`PlanBuilder` (classify → generate → decode → judge) builds flat and tree
plans from markdown; the markdown path stops after generate. A failing pass
retries with the validator error appended (default 5 attempts), then the
build fails instead of silently downgrading. `compile_to_template` turns a
plan into an ephemeral template: flat plans get sequential guard steps, tree
plans get depth-first steps with parallel sibling groups, markdown plans get
one step per `##` section plus a report step.

## Storage layout

JSON is authoritative for this pipeline:

```
<root>/process/
  templates/<safe-uri>.v<version>.json
  instances/<safe-uri>.json
  queues/<safe-uri>.json
  steps/<safe-instance>/<safe-execution>.json
  plans/<safe-id>.json
```

## Limits to know

- `backend_call` steps always fail with `backend_unavailable`: no backend
  service runtime exists in this workspace, and the engine says so instead of
  pretending.
- `user_input` steps may not be parallel-group members.
- Template instructions are capped at 8 KiB rendered context per step.
- Sweep deletes ephemeral templates only when every linked instance is
  terminal; active links keep them alive.
