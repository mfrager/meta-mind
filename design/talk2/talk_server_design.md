# Talk Server Context and Tooling Design

This document combines `talk_context_design1.md` through
`talk_context_design7.md` and `conversation1.md` into one design for the Talk
server. It applies to the `talk-pack`, `talkd`, and supporting protocol code.
The `data` tool uses the exact flat batch structure from
`talk_context_design5.md`. The Conversational Frame Engine follows
`conversation1.md` and gives the assistant a small, explicit goal state
across turns.

The design keeps the model-facing surface small:

- `bash` discovers and reads the semantic VFS.
- `data` makes batch changes to persistent hierarchical data.
- `request` delegates bounded work to another configured model.

The Rust runtime owns storage, validation, prompt compilation, frame
management, conversation compaction, task tracking, scheduling,
cancellation, and limits. The outer model owns the user conversation, the
frame interpretation, and tool selection. The runtime validates and stores
each frame transition.

---

## 1. Goals, Scope, and Non-Goals

### 1.1 Goals

- Replace the single hard-coded `bash` tool and static prompt with a compact
  semantic runtime.
- Keep one RDF store as the durable source of truth.
- Map model-facing paths to RDF resources and literals. RDF identifiers stay
  internal.
- Compile a small stable system prompt plus a fresh dynamic context overlay
  for each model inference.
- Maintain a Conversational Frame Engine: the current goal, known and missing
  information, short plan, next conversational move, and suspended frames.
- Keep frames separate from tasks and durable data. A frame is an intention.
  A task is executable work. Durable facts belong in the data tree.
- Use Ogham for conversation accumulation, token accounting, compaction, and
  reversible history.
- Add a flat, atomic batch `data` tool with `set` and `delete` operations.
- Add progressive VFS discovery with `lsinfo`, `cat`, and read-only RDF
  inspection.
- Add bounded recursive delegation through `request`.
- Add a common Task runtime, process monitor (`ps`, `kill`), and persistent
  scheduler (`sched`).
- Preserve all current HTTP profiles and client behavior.
- Prove each subsystem with deterministic, build-time tests that exercise
  user-visible behavior and protocol contracts.

### 1.2 Non-Goals

- Do not add a second persistent knowledge store. RDF remains authoritative.
- Do not expose RDF subjects, predicates, or internal namespaces to the model
  through `data`.
- Do not give the model host shell access, host filesystem access, arbitrary
  process execution, or arbitrary model endpoints.
- Do not let Ogham compacted summaries become authoritative persistent data.
- Do not let delegated models speak directly to the user.
- Do not turn frames into rigid workflows, scripts, or large planning graphs.
- Do not store temporary frame working state as durable knowledge without
  the persistence policy in Section 7.
- Do not break the canonical, native, OpenAI, or VCHP HTTP contracts.

---

## 2. Current Code Baseline

The current Talk implementation has these parts:

- `talk/crates/talk-pack/src/rdf.rs` stores user name, sessions, messages, and
  transcripts in a cubecast `GraphEngine` over RDF. The `RdfStore` provides
  `IdentityService` and `ConversationHistory`.
- `talk/crates/talk-pack/src/vfs.rs` builds a small VFS over RDF with
  `/user/name.txt`, `/user/profile.ttl`, and read-only session transcripts.
- `talk/crates/talk-pack/src/bash.rs` exposes one model tool, `bash`, with a
  limited command set. Only `/user/name.txt` is writable through `echo ... >`.
- `talk/crates/talk-pack/src/prompt.rs` loads `talk/prompts/system.md`, takes
  recent user/assistant messages, trims them to `max_history_messages` and
  `max_history_chars`, and appends the current user message.
- `talk/crates/talk-pack/src/agent.rs` runs the turn loop, sends one `bash`
  tool schema, uses `CacheMode::Bypass`, stores messages in RDF, and emits
  `TurnEvent` values.
- `talk/crates/talk-pack/src/plugins.rs` wires the runtime through plugins and
  `TalkRuntimeBuilder`. `CORE_BINDINGS` defines the required faces.
- `talk/crates/talkd` exposes `/healthz`, canonical Talk, native sessions,
  OpenAI-compatible chat completions, VCHP, SSE replay, cancellation, and
  idempotency. Every request runs through the shared turn table and
  `AgentService`.
- `talk/crates/talk-cli` has the canonical client and a loopback OpenAI adapter
  for Chabeau. The adapter suppresses tool events and returns only text.
- `config/talk.toml` has `[server]`, `[llm]`, `[llm.openai]`, `[agent]`,
  `[prompt]`, `[plugins]`, and `[storage]`. Unknown keys are rejected.

### 2.1 Limits of the Current Design

- There is only one model tool.
- Persistent knowledge is limited to the user name and conversation messages.
- The VFS does not describe resources or support progressive discovery.
- The prompt is fixed text plus a sliding message window. It has no stable
  prompt prefix planning, token budget, folding, or recovery of folded data.
- The model has no way to update structured project, preference, goal, or
  relationship data.
- The model has no delegation tool and no task or scheduling model.
- Every LLM request uses `CacheMode::Bypass`.
- The tool execution face is synchronous. It cannot host asynchronous model
  delegation or long-running shell tasks.

The new design replaces these limits while keeping the plugin manager, the
RDF backend, the shared turn table, and the HTTP protocol profiles.

---

## 3. Target Architecture

```text
HTTP profiles
  canonical | native | OpenAI | VCHP
                  |
                  v
              talkd
  session/turn table, idempotency, SSE, cancellation
                  |
                  v
            Turn runtime
  Ogham context + frame engine + prompt compiler + tool dispatcher
       |              |              |
       v              v              v
  Conversational   prompt compiler   tool dispatcher
  Frame Engine     (stable + frame   bash / data / request
  goals, known,     + dynamic overlay)
  missing, next,
  plan, stack
       |              |              |
       v              v              v
    bash tool      data tool     request tool
  (semantic VFS)  (batch RDF)   (delegated LLM)
       |              |              |
       |              +------+-------+
       |                     |
       v                     v
  Task registry <------> Scheduler
  ps / kill / sched       (periodically)
       |                     |
       +----------+----------+
                  |
                  v
      RDF store (cubecast GraphEngine)
      data tree, frames, sessions, messages, schedules, process records
                  |
                  v
      Ogham CCR store (persistent, local)
      folded conversation originals
```

### 3.1 Responsibility Split

| Component | Owns |
|---|---|
| RDF store | Persistent semantic tree, sessions, transcripts, schedule definitions, process history |
| Data service | Path resolution, protected paths, batch validation, atomic RDF changes, revisions |
| Conversational Frame Engine | Active frame, suspended frame stack, frame facts, plan, next action, transitions, frame persistence policy |
| Prompt compiler | Stable system prompt, active frame context, dynamic context overlay |
| Ogham adapter | Conversation accumulation, token accounting, compaction, CCR recall |
| Turn runtime | Turn orchestration, tool calls, limits, cancellation, event emission |
| VFS | Read-only semantic view of data, sessions, process, and scheduler |
| Task runtime | Task lifecycle, IDs, parent links, cancellation tokens |
| Process monitor | `ps` and `kill` over the task registry |
| Scheduler | `periodically` adapter, cron/at/in definitions, recovery |
| `request` | Bounded delegated inference and result summarization |

The plugin manager still builds the runtime. New faces are added to the
builder: `data.store`, `context.manage`, `frames.manage`, `tasks.manage`, and
`schedules.manage`. Existing faces remain available. `CORE_BINDINGS` includes
the new required faces.

---

## 4. Hierarchical Semantic Data Model

### 4.1 Model-Facing Paths

The model works with one hierarchical key-value tree. The path is the model's
identifier for data. RDF identifiers remain internal.

Path rules:

- Dot-separated segments, for example `conversation.topic` or
  `project.language`.
- A segment matches `[a-z0-9][a-z0-9_-]*`. Uppercase is rejected. The runtime
  does not silently normalize case.
- Minimum one segment. Maximum eight segments.
- Maximum 256 bytes for the full path.
- A node is either a directory or a value. It is never both.
- A directory may have children. A value has no children.
- `set` creates missing intermediate directories.
- `set` on an existing value replaces it.
- `set` on an existing non-empty directory is rejected.
- `set` on a path whose parent is a value is rejected.
- `delete` removes an existing value or an empty directory.
- `delete` on a non-empty directory, an unknown path, or a protected path is
  rejected.

Initial data paths include:

```text
user.name: "Mike"
assistant.name: "Aisling"

conversation.context: "RLM Design"
conversation.topic: "Compact RDF Runtime"
conversation.activity: "Architecture Design"
conversation.summary: "Designing a recursive conversational agent."

personality.style: "Curious, candid, analytical, collaborative."

project.language: "Rust"
project.rdf_store: "Oxigraph"
project.context_manager: "Ogham"
```

The root names `user`, `assistant`, `conversation`, `personality`,
`behavior`, `relationship`, `goals`, `knowledge`, `projects`, `scripts`, and
`requests` are pre-created as directories. Their descriptions are seeded in
RDF. `/genome` is a read-only VFS view that exposes `personality` and
`behavior` under one discovery root.

### 4.2 Path-to-RDF Mapping

Each data node is an RDF resource in a dedicated Talk data graph, for example
`urn:talk:graph:data`. Each node has internal statements for:

- `rdf:type` = `urn:talk:type:DataNode`
- `urn:talk:kind` = `directory` or `value`
- `urn:talk:name` = segment name
- `urn:talk:parent` = parent node resource
- `urn:talk:path` = canonical dotted path
- `urn:talk:value` = literal value, for value nodes
- `urn:talk:datatype` = literal datatype, default `xsd:string`
- `urn:talk:description` = optional discovery description
- `urn:talk:order` = optional display order
- `urn:talk:updated_revision` = revision of the last change
- `urn:talk:protected` = optional protection marker for internal nodes

Node resource IRIs use `urn:talk:data:<path with segments percent-encoded>`.
The path is unique. The store also keeps a root node resource.

The runtime keeps an in-memory path index for fast reads. On boot it checks the
index against the RDF graph revision. Any mismatch forces a rebuild from RDF.
The RDF graph is authoritative.

The compiler and VFS read this tree through one `DataStore` face. The model
never sees node IRIs or internal triples unless it uses an explicit read-only
RDF view that filters internal metadata.

### 4.3 Revisions and Atomic Batches

The store keeps one monotonically increasing revision counter in RDF. The
current `graph_revision` remains available for `/healthz`.

Every `data` call is one batch:

1. Parse the complete JSON request.
2. Validate the batch size, path syntax, allowed roots, and fields.
3. Resolve every path against the current tree.
4. Validate every operation in order against a working copy of the tree.
5. Reject the whole batch if any operation is invalid.
6. Apply all changes under the `RdfStore` write lock.
7. Increment the revision once.
8. Commit the RDF quads.
9. Return the per-item results and new revision.

Rollback behavior:

- Read the old affected quads before writing.
- If any RDF write fails, restore the old quads and keep the old revision.
- Never return success if the commit fails.
- A single `data` call never exposes a partially applied batch.

The existing `RdfStore::write_lock` and `GraphEngine` remain the base. A
generic `apply_quads_transactional` helper prevents every caller from building
its own rollback logic.

### 4.4 Protected Paths

Protection is checked after path normalization and before any change.

| Path root | Access through `data` |
|---|---|
| `user`, `assistant`, `conversation`, `personality`, `behavior`, `relationship`, `goals`, `knowledge`, `projects`, `scripts`, `requests` | Allowed, subject to per-key rules |
| `identity.role` | Read-only |
| `conversation.session_id`, `conversation.turn_id` | Read-only |
| `runtime` | Read-only |
| `process` | Read-only; use `ps` and `kill` |
| `scheduler` | Read-only; use `sched` |
| `conversation.history` | Read-only virtual CCR view |
| `conversation.frames` | Read-only virtual frame view; owned by the Frame Engine |

Additional rules:

- User and assistant names must be non-empty, at most 80 characters, and must
  not contain control characters.
- `conversation.context`, `topic`, and `activity` values are labels, not RDF
  URIs. The internal resource for each is owned by the server.
- `scripts.*` and `requests.*` values are text files with the size limits in
  Section 11.5.
- The server may add protected subpaths later. The allowlist is explicit, not
  a denylist.
- A protected path error does not reveal internal RDF data.

### 4.5 Bootstrap Data

On first boot the store creates the root directories and fixed discovery
descriptions. It seeds `assistant.name` from the system prompt or config
default `Talk`. It does not invent a user name. Until `user.name` is set, the
compiled prompt shows `User: (not set)` and the model must not guess it.

Existing data from the current store is migrated once:

- `/user/name.txt` becomes `user.name`.
- Existing sessions and messages remain in the current session graph.
- Existing `/sessions/{id}/transcript.ttl` views continue to work.

### 4.6 Compatibility Views

Data paths map to VFS paths by replacing dots with slashes:

```text
conversation.topic  <->  /conversation/topic
personality.style   <->  /personality/style
project.language    <->  /project/language
```

Compatibility aliases:

- `/user/name.txt` is an alias for `/user/name` / `user.name`.
- `/user/profile.ttl` is a generated read-only Turtle projection of the user
  subtree and the current profile.
- `/sessions/{session_id}/transcript.ttl` remains the read-only transcript
  view from the RDF session graph.
- `/scripts/<name>.sh` maps to `scripts.<name>`.
- `/requests/<name>.txt` maps to `requests.<name>`.

The VFS does not become a second filesystem. Every path resolves to a data
node, a session view, a task view, a scheduler view, or a generated projection.

---

## 5. `data` Tool Contract

The model-facing tool follows `talk_context_design5.md` exactly.

### 5.1 Tool Definition

Name: `data`

Purpose: create, update, or delete persistent hierarchical information.

Input JSON schema:

```json
{
  "type": "object",
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "op": {"type": "string", "enum": ["set", "delete"]},
          "path": {"type": "string"},
          "value": {"type": "string"}
        },
        "required": ["op", "path"],
        "additionalProperties": false
      }
    }
  },
  "required": ["items"],
  "additionalProperties": false
}
```

Runtime rules beyond the schema:

- `items` must contain between 1 and 64 items.
- `path` is required and follows Section 4.1.
- `value` is required for `set`. Missing `value` is an error.
- `value` is ignored for `delete`.
- `value` is a string. Maximum 32 KiB per value.
- Total serialized value text in one batch is at most 256 KiB.
- Unknown fields are rejected.
- `items` with one item is a valid batch.

### 5.2 Operation Semantics

| Operation | Behavior |
|---|---|
| `set` | Create a missing path or replace its existing value. Missing intermediate directories are created. |
| `delete` | Delete an existing value or empty directory. Unknown paths and non-empty directories fail. |

Batch rules:

- Operations execute in order.
- A later operation sees the result of earlier operations in the same batch.
- Validation uses one working copy. If any item fails, no item commits.
- Protected paths fail validation.
- Duplicate paths in one batch are allowed only when the ordered result is
  valid. For example, `set a.b` then `delete a.b` is valid; `delete a.b` then
  `set a.b` is valid only if the parent remains valid.
- The error response names the failing item index and path.

### 5.3 Responses

Success:

```json
{
  "ok": true,
  "results": [
    {"op": "set", "path": "conversation.topic", "ok": true},
    {"op": "set", "path": "project.language", "ok": true},
    {"op": "delete", "path": "project.old_name", "ok": true}
  ],
  "revision": 142
}
```

Failure:

```json
{
  "ok": false,
  "error": "Protected path",
  "failed_index": 2,
  "path": "runtime.system_policy"
}
```

The failure form commits nothing. The runtime does not include a stack trace
or internal RDF identifiers.

### 5.4 Examples

Set two related values atomically:

```json
{
  "items": [
    {"op": "set", "path": "conversation.topic", "value": "RDF Runtime Design"},
    {"op": "set", "path": "project.language", "value": "Rust"}
  ]
}
```

Delete an old value:

```json
{
  "items": [
    {"op": "delete", "path": "project.old_name"}
  ]
}
```

### 5.5 Tool Events

`ToolStarted` keeps the existing event shape. For `data`, the `command` field
shows a short summary such as `data: 2 items` or the compact JSON of the
request, clipped to the tool output limit. `ToolFinished` reports success or
the compact error. The canonical profile may include the same summary in
`tools`; OpenAI and VCHP suppress tool events as before.

---

## 6. Prompt Compilation and Context Layout

### 6.1 Two Prompt Layers

The prompt has two independent RDF-derived layers.

**Stable system layer.** Changes only when stable source data changes:

- Base instructions from `prompt.path`.
- Assistant identity and name.
- User identity and name.
- Personality kernel and stable behavioral policies.
- Tool descriptions and schemas.
- Persistent-learning rules.
- Conversational planning rules from Section 7.
- VFS discovery rules.
- General response rules.

**Dynamic context layer.** Prepared fresh before every model inference:

- Current context, topic, and activity.
- Active conversational frame: goal, status, known facts, missing items,
  next objective, and plan.
- Brief list of suspended frame goals.
- Active objective.
- Short continuity summary from Ogham/Dynamic state.
- Data revision.
- Current protected/hot facts when the compiler selects them.

The dynamic layer is never inserted into Ogham as a normal history message and
is never folded. Old conversation text can say one topic while RDF says
another. The latest dynamic layer always states the current truth.

### 6.2 Compiler Inputs

| Data path | Compiled output |
|---|---|
| `user.name` | User identity |
| `assistant.name` | Assistant identity |
| `personality.*` | Compact personality instructions |
| `behavior.*` or stable policy paths | Core behavioral rules |
| `conversation.context` | Current context label |
| `conversation.topic` | Current topic label |
| `conversation.activity` | Current activity label |
| `conversation.summary` | Continuity summary fallback |
| `goals.active` | Active objective fallback |
| Active frame from the Frame Engine | Active conversational goal block |
| Suspended frame goals | Brief suspended-goal list |
| Relevant `project.*`, `relationship.*`, `knowledge.*` paths selected by rules | Optional task context |

Selection rules are deterministic:

- The stable layer reads only allowed stable roots.
- The dynamic layer starts from the fixed paths above.
- Additional project, relationship, or knowledge values are included only when
  they are small, unexpired, and relevant to the current context or objective.
- The compiler never walks the whole graph. Large knowledge is retrieved
  through `bash`.

### 6.3 Stable System Prompt Example

The prompt template is still `talk/prompts/system.md`, but it now contains
named sections and placeholders. Conceptually:

```text
# Identity
You are {ASSISTANT_NAME}, speaking with {USER_NAME}.
Be natural, curious, candid, helpful, and collaborative.
Maintain a consistent personality.

# Current Instructions
{STABLE_BEHAVIOR_RULES}

# Persistent Data
Persistent information is stored as a hierarchical key-value tree.
Use the data tool to set or delete values.
The data tool accepts an array named items.
Each item has op (set or delete), path, and value for set.
Set creates or replaces a value. Delete removes an existing value.
Save meaningful preferences, corrections, entities, decisions, goals,
and relationships. Do not save temporary details, speculation, or
hypotheticals. Never claim a value was saved until the tool confirms it.

# Discovering Information
Use bash to explore the semantic filesystem.
- lsinfo [PATH] discovers resources and descriptions.
- cat PATH reads a value.
- rdf query discovers structured relationships when available.
Discover before assuming a path exists. Read only relevant resources.

# Conversational Planning
Maintain a clear understanding of what the user is trying to accomplish.
Represent a conversational goal as a Frame with goal, known, missing, next,
plan, and status. When a new request arrives, identify the goal, create a
frame if ongoing work is needed, list known and missing information, plan a
few likely milestones, and choose the best next conversational action.
When the user responds, update the frame, incorporate new information,
reevaluate what is missing, revise the plan if needed, and choose the next
useful action. Ask natural, relevant questions. Prefer one useful question at
a time. Do not ask for known information or repeat answered questions. If
enough information is available, proceed with the work. If the user changes
subjects, decide whether to suspend, cancel, or retain the frame. Do not treat
every topic change as cancellation. Resume suspended goals when the user
returns to them. Keep planning lightweight. Plan milestones, but commit only
to the immediate next action. Frames guide behavior; they do not dictate the
wording of your responses.

# Delegation
Use request for complex reasoning, research, or specialized analysis.
Delegated models return results to you. They do not speak to the user.

# Tools
bash: Discover and read persistent information.
data: Batch create, update, or delete persistent information.
request: Delegate bounded work to another model.
```

The fixed parts of this template stay byte-identical. The template also has a
`conversational planning` section. The compiler hashes the
stable-layer template inputs. The hash is recorded in diagnostics and does not
appear in the prompt text.

### 6.4 Dynamic Context Example

The compiler inserts this as a separate system/developer message immediately
before the current user message:

```text
CURRENT STATE (revision {N})
Context: RLM Design
Topic: Compact RDF Runtime
Activity: Architecture Design
Objective: Design the minimal RLM architecture.

ACTIVE CONVERSATIONAL FRAME F102
Goal: Design the minimal RLM architecture.
Status: waiting
Known:
- RDF is the durable store
- The runtime owns validation
Missing:
- Package boundaries
Next: Ask which crate owns the frame state.
Plan:
- Confirm package boundaries
- Define the data contract
- Write the design

SUSPENDED FRAMES
- Plan a trip to Italy (waiting; read /conversation/frames/suspended for details)

CONTINUITY
Building an RDF-native RLM using Ogham, RDF, and three tools.

VFS ROOTS
/genome /conversation /relationship /goals /knowledge /projects
/scripts /requests /process /scheduler /runtime
```

The labels come from the current data values. Missing optional values are
omitted, except `Context`, `Topic`, and `Activity`, which show `(not set)`.
The active frame block is omitted when no frame is active. The suspended
list is omitted when the stack is empty. The dynamic layer is rebuilt from
the latest frame store and RDF revision on every inference.

### 6.5 Prefix Cache Layout

Current code uses `CacheMode::Bypass`. The new design uses provider-supported
prefix caching where the host supports it, and keeps the request layout
cache-friendly:

```text
[1] Stable system prompt
[2] Ogham historical conversation prefix
[3] Dynamic context overlay
[4] Current user message
```

Rules:

- The stable system prompt is first and stays byte-identical between turns
  unless stable RDF data, the prompt template, or tool schemas change.
- Tool schemas have a fixed order: `bash`, `data`, `request`.
- No timestamp, request ID, revision, or random value is placed in the stable
  prefix.
- The dynamic overlay goes near the end. When the topic or objective changes,
  only the suffix after the old stable prefix needs a new cache entry.
- Ogham messages are append-only between compactions. Compaction may change
  the conversation prefix, so the runtime records a compact event and expects
  a cache miss on the next inference.
- Client-provided history is part of the conversation prefix for that turn. If
  the client changes old history, the runtime treats it as a new prefix.
- Outer requests use `CacheMode::Use`. A per-profile setting can force
  `Bypass` for hosts with broken caching. Delegated `request` calls default to
  `Bypass` because their prompts are usually one-off.

This layout keeps a stable prefix for identity and instructions, and it keeps
the changing semantic state from invalidating the whole historical prefix.

---

## 7. Conversational Frame Engine

### 7.1 Role and Principle

The Frame Engine gives the conversation a small, explicit working goal. It is
not another language model and not a workflow engine. It is a small
structured state object, a set of transition rules, and a compact planning
instruction in the outer model's prompt.

The LLM understands the user and plans the next conversational move. The
runtime validates and stores the result. The assistant maintains continuity
at three levels:

| Level | Maintained by | What it maintains |
|---|---|---|
| Conversation | Ogham and RDF transcript | What was said and what happened |
| Frame | Frame Engine and RDF frame graph | What the user and assistant are trying to do, and what comes next |
| Knowledge | Data tree in RDF | What is durably known about the user, projects, and world |

A frame can exist for many turns without a task. A task can fail or be
cancelled without cancelling the frame.

The Frame Engine sits between the conversation state and the prompt compiler:

```text
Outer LLM: understand intent, reason, choose next move
                    |
                    v
Frame Engine: goal, known, missing, next, plan, status, stack
                    |
                    v
Prompt compiler: identity + policies + active frame + dynamic RDF overlay
                    |
                    v
Ogham: conversation history, compaction, recall
                    |
                    v
Inference and actions: respond, ask, read VFS, data, request, schedule
```

### 7.2 Frame Model

```rust
pub type FrameId = String;      // "F" + lowercase ULID

pub struct FrameFact {
    pub key: String,
    pub value: String,
}

pub struct ConversationFrame {
    pub id: FrameId,
    pub session_id: String,
    pub goal: String,
    pub status: FrameStatus,
    pub known: Vec<FrameFact>,
    pub missing: Vec<String>,
    pub next: NextAction,
    pub plan: Vec<String>,
    pub task_ids: Vec<TaskId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub enum FrameStatus {
    Active,
    Waiting,
    Ready,
    Executing,
    Suspended,
    Completed,
    Cancelled,
}

pub enum NextAction {
    Ask { question: String },
    Clarify { question: String },
    Confirm { statement: String },
    Inform { topic: String },
    Execute,
    Delegate,
    Wait,
    Resume { frame_id: FrameId },
    Complete,
    Cancel,
}

pub struct FrameManager {
    pub active: Option<ConversationFrame>,
    pub suspended: Vec<ConversationFrame>,
}
```

Field rules:

- One session has at most one active primary frame.
- Suspended frames are a bounded stack, default maximum 8, most recent last.
- `goal` is at most 512 characters, `known` at most 32 facts, `missing` at
  most 32 items, `plan` at most 8 milestones, and each milestone at most 256
  characters.
- `missing` describes the knowledge gap. `next` describes the best immediate
  conversational action. A frame can have many missing items and still ask
  one question.
- `plan` is provisional. It lists likely milestones, not utterances. It never
  dictates user-facing wording.
- Empty frames are not stored. A new frame needs a non-empty `goal`.
- Facts in `known` are current working facts for the frame. Durable facts are
  saved to the data tree under the Section 9 policy.

### 7.3 Lifecycle and Stack Rules

| From | Allowed next states |
|---|---|
| `active` | `waiting`, `ready`, `executing`, `suspended`, `completed`, `cancelled` |
| `waiting` | `active`, `ready`, `executing`, `suspended`, `completed`, `cancelled` |
| `ready` | `active`, `waiting`, `executing`, `suspended`, `completed`, `cancelled` |
| `executing` | `active`, `waiting`, `ready`, `suspended`, `completed`, `cancelled` |
| `suspended` | `active`, `cancelled` |
| `completed` | terminal; archive only |
| `cancelled` | terminal; archive only if durable knowledge exists |

State meanings:

- `active`: the goal is the current focus; the runtime processes a turn for it.
- `waiting`: the frame needs user information or a decision.
- `ready`: the frame has enough information to proceed.
- `executing`: a task, tool action, or delegated request is doing the work.
- `suspended`: the user moved to another subject; the frame keeps its value.
- `completed`: the goal is achieved; retain useful outcome, not the whole plan.
- `cancelled`: the user abandoned the goal.

Stack rules:

- A new unrelated goal suspends the current frame when it still has value.
- A direct correction or changed requirement updates the current frame.
- An explicit cancellation cancels the named frame.
- A return to a suspended goal reactivates it and pushes the current frame to
  the suspended stack if needed.
- Multiple independent goals use separate frames, not one merged frame.
- Starting an unrelated frame when the stack is full fails the frame update.
  The runtime keeps the current state and reports a diagnostic. It never
  silently drops a suspended frame.
- A short unrelated factual question can suspend the current frame only when
  that frame still has value and the user does not cancel it. The runtime does
  not treat every topic change as abandonment.

### 7.4 Next-Action Vocabulary

The planner uses a fixed, small action set:

| Action | Meaning |
|---|---|
| `ask` | Request missing information. |
| `clarify` | Resolve ambiguity or conflicting information. |
| `confirm` | Verify an important interpretation or decision. |
| `inform` | Explain something before continuing. |
| `execute` | Perform the requested work in the current turn. |
| `delegate` | Create a `Request` task and wait for its result. |
| `wait` | Let the user decide or respond. |
| `resume` | Reactivate a suspended frame. |
| `complete` | Finish the goal. |
| `cancel` | Abandon the goal. |

A natural conversation can move through actions in any useful order, for
example `ask -> clarify -> inform -> confirm -> execute -> complete`. The
runtime does not force a fixed sequence.

Question selection for `ask` and `clarify`:

1. Resolve a genuine blocker to progress.
2. Have a clear, answerable question.
3. Avoid asking for facts already in the frame, the data tree, or recent
   conversation history.
4. Minimize user effort.
5. Fit the current conversation naturally.

Prefer one high-value question at a time. Ask several only when the answers
are closely related and easy to give together.

### 7.5 Frame Planning Output and Modes

The model returns a compact frame update as an internal structured control
output. The runtime presents it as a hidden control Tool named `frame`. It is
not one of the three action tools in Section 3 and Section 18, is never
shown as a public tool event, and is never stored as an ordinary conversation
tool message. The runtime validates the update and applies it to the frame
store.

Compact model input example:

```json
{
  "mode": "continue_frame",
  "frame_id": "F102",
  "goal": "Plan a trip to Italy",
  "status": "waiting",
  "known": ["destination=Italy"],
  "missing": ["dates", "departure"],
  "next": "ask:travel_dates",
  "plan": ["dates", "departure", "preferences", "itinerary"]
}
```

The runtime accepts both the compact string form and the expanded object form
from Section 7.2 for `next` and `known`. It resolves `ask:travel_dates` into
an `Ask` action with the matching missing item. A free-form question for
`ask` or `clarify` can also be supplied as `ask:"When are you thinking of
traveling?"`. Free-form text must respect the frame field limits.

Modes:

| Mode | When used | Runtime behavior |
|---|---|---|
| `new_frame` | New goal or materially changed objective | Create a frame, set the short plan, choose the next action |
| `continue_frame` | User answers or advances the current goal | Update facts, missing items, plan, status, and next action |
| `interrupt_frame` | User changes subject, cancels, or returns to a suspended frame | Apply suspend, resume, or cancel rules |

The mode is an internal runtime classification, not a user-facing tool or
workflow step. The model selects it inside the frame update.

Rules:

- One frame update is accepted per model step. The runtime applies the last
  valid update in a step and discards earlier duplicates.
- The frame control call does not count toward `agent.max_tool_calls`.
- The update payload is limited to 4 KiB. Oversized or malformed updates are
  rejected without changing frame state.
- An invalid transition is rejected. The previous frame state stays valid.
- A rejected frame update does not fail the user turn by default. The runtime
  records a compact diagnostic and lets the normal response continue.
- The assistant must not expose the frame plan as a questionnaire or script.
  It writes normal conversational text.
- On a tool-only step with no new user information, the model may omit the
  frame update. The runtime keeps the current frame unchanged.
- The frame engine never creates a frame for trivial one-turn requests unless
  the request has an ongoing goal or the user defers it.

### 7.6 Frame Persistence Policy

Temporary frame state and durable project knowledge are different.

Temporary frame state, owned by the Frame Engine:

- Current missing information, next question, provisional plan, status, and
  suspended stack.

Durable knowledge, owned by the data tree through `data`:

- User decisions, hardware constraints, selected technologies, requirements,
  and important conclusions.

Persistence rules:

- A meaningful project or multi-step goal saves a resumable frame in RDF.
- A small temporary request stays in session state only and is not saved as
  a long-lived goal.
- An explicitly deferred request saves a resumable frame.
- A cancelled frame is archived only when it contains durable decisions.
- A completed frame keeps its useful outcome and task references, not its
  full working plan.
- The data tree never stores temporary frame facts through automatic
  mirroring. The model saves durable facts with `data` under Section 9.

Each frame record in RDF keeps the frame fields, session ID, task IDs, and a
bounded reference to the conversation range in Ogham or the CCR fold IDs that
hold its original context. Resume rebuilds only the relevant context; it does
not replay the whole original conversation.

### 7.7 Context Compilation and Invalidation

The active frame is compiled into the dynamic context layer from Section 6.
The compiler includes:

- The active frame's goal, status, known facts, missing items, next objective,
  and short plan.
- A brief goal list of suspended frames, bounded to a few short lines. Full
  suspended frames are read through the VFS.

The compiler does not inject every historical frame. Completed and cancelled
frames stay out of the prompt unless the model reads them through the VFS.

The frame overlay is rebuilt independently of Ogham compaction whenever:

- A new goal is established.
- A required fact is collected or a question is answered.
- A frame is suspended or resumed.
- A goal is completed or cancelled.
- The plan changes in a meaningful way.
- A task linked to the frame changes state.

The latest frame context always states the current truth. Ogham keeps what
was said. A stale frame update inside old history never overrides the current
frame overlay.

### 7.8 Relationship to Tasks and the Scheduler

A frame is an intention. A task is executable work.

- A frame may stay `waiting` for several turns without a task.
- When enough information exists, the frame moves to `ready` or `executing`
  and may create a `Request`, `Shell`, or scheduled task through the existing
  Task runtime.
- Every task ID created from a frame is recorded in `frame.task_ids`.
- A frame can own several tasks. Cancelling one task does not cancel the
  frame or its other tasks.
- The `delegate` next action creates a bounded `Request` task as in Section
  10 and sets the frame to `executing`. When the task finishes, the runtime
  records the outcome and sets the frame to `active`, `ready`, `completed`,
  or `waiting` as the subsequent frame update decides.
- A failed task does not automatically fail the frame. The model can choose a
  different plan or ask the user.
- A scheduled task can reference a frame ID as its origin context, but the
  scheduler never edits a frame directly. Only the normal frame update path
  changes a frame.

### 7.9 Events, Diagnostics, and Failure Handling

- Public turn events keep the existing shape. Frame updates and rejected
  frame transitions do not add new public event types.
- `/runtime/diagnostics` may show frame counts, active frame ID, and the
  last validation result. It never shows full private prompts or secrets.
- A frame store write failure during a user turn returns `turn.failed` with
  `persistence` when the frame update is required for correctness. If the
  frame update is optional and the model response is complete, the runtime
  may finish the turn and report the failure in diagnostics. The design
  prefers the strict fail when persistence was explicitly configured as
  required by `[frames] strict = true`.
- A missing or unreadable frame on resume returns a clear tool error through
  the VFS and never invents a frame.

---

## 8. Semantic VFS and `bash`

### 8.1 VFS Tree

The semantic VFS exposes a read-only view over the data tree and runtime
views:

```text
/
├── user/
│   ├── name
│   ├── name.txt              (compatibility alias)
│   └── profile.ttl           (generated)
├── assistant/
├── genome/                    (read-only alias view over personality and behavior)
├── conversation/
│   ├── context
│   ├── topic
│   ├── activity
│   ├── summary
│   ├── frames/                (read-only Frame Engine view)
│   │   ├── active
│   │   ├── suspended
│   │   ├── completed
│   │   └── {frame_id}
│   └── history/
│       └── folds/            (read-only CCR recall view)
├── personality/
├── relationship/
├── goals/
├── knowledge/
├── projects/
├── scripts/
├── requests/
├── process/
│   ├── active/
│   ├── completed/
│   ├── failed/
│   └── stats
├── scheduler/
│   ├── entries/
│   ├── history/
│   └── status
├── sessions/
│   └── {session_id}/transcript.ttl
└── runtime/
    ├── capabilities/
    ├── policies/
    └── diagnostics/
```

All directories are semantic. They do not need physical directories on the
host.

### 8.2 Node Metadata

Each VFS node has internal metadata:

| Property | Required | Purpose |
|---|---|---|
| `uri` | yes | Internal RDF resource |
| `name` | yes | Path segment shown to the model |
| `type` | yes | `directory` or `file` |
| `description` | optional | Short discovery text for `lsinfo` |
| `parent` | optional | Parent node |
| `target` | optional | Backing data node or runtime view |
| `content` | optional | Projected text, or read through the target |

Descriptions answer three questions in compact form:

- What is stored here?
- When should the model inspect it?
- Which child resources are likely relevant?

Built-in descriptions are seeded in RDF. The `data` tool cannot edit
descriptions because its schema is fixed by design5. The runtime may update
built-in descriptions on boot using a fixed catalog.

### 8.3 `lsinfo`

`lsinfo` is a first-class bash command. It lists names, types, and short
descriptions.

Syntax:

```text
lsinfo
lsinfo PATH
lsinfo -r PATH
lsinfo -l PATH
lsinfo -d N PATH
lsinfo -a PATH
```

Rules:

- No path means `/`.
- Default output gives a short description of 10 to 25 words for each entry.
- `-l` gives a longer description of 25 to 60 words.
- `-r` lists recursively with default depth 2 and maximum depth 4.
- `-a` includes hidden or system nodes when permitted.
- Output has a hard entry limit of 64 entries per listing. When more entries
  exist, the output ends with `[listing truncated; use a narrower path]`.
- Entries are ordered by configured `order`, then by name.
- A node without a description still appears with its name and type.
- `lsinfo` never reveals protected internal RDF statements.

Example:

```text
$ lsinfo /

user/          Identity and profile values.
conversation/  Current context, topic, activity, continuity, and history.
personality/   Personality kernel and communication style.
projects/      Project facts, decisions, and requirements.
genome/        Extended behavior and communication policies.
process/       Active, completed, and failed task instances.
scheduler/     Registered schedules and execution history.
runtime/       Runtime state and diagnostics (read-only).
```

### 8.4 Read Commands

`bash` supports the existing safe commands plus new discovery commands:

```text
ls [PATH]
find PATH [DEPTH]
cat PATH
head PATH [LINES]
tail PATH [LINES]
stat PATH
grep TEXT PATH
rdf query QUERY
rdf traverse PATH
rdf explain PATH
ps ...
kill ...
sched ...
lsinfo ...
```

Rules:

- All paths must be absolute.
- No pipes, `;`, `&&`, `||`, backticks, variables, globbing, command
  substitution, `cd`, or background jobs.
- Maximum command length remains 512 bytes.
- Maximum output remains `agent.tool_output_bytes` with the existing
  truncation marker.
- `rdf query` is a restricted read-only query over the public graph view. It
  cannot write, construct graphs, call services, or read protected internal
  metadata. Results are clipped and sorted.
- `rdf traverse` follows outgoing and incoming relationships for a semantic
  node. `rdf explain` returns a compact description of a node and its
  connections.
- `cat` on a directory fails with `is a directory`; use `lsinfo` or `ls`.

### 8.5 Bash Is Read-Only for Persistent Data

The old `echo ... > /user/name.txt`, `mkdir`, `touch`, `rm`, `mv`, and `cp`
writes are removed from `bash`. The model changes persistent data only through
`data`.

Read-only scripts and request files live under `/scripts` and `/requests`.
The runtime updates them only through the `data` tool or dedicated
administration. The scheduler reads them but never writes them.

This gives one write path and avoids two different update mechanisms with
different validation and revision semantics.

### 8.6 Script Execution

A shell task reads the script text from the VFS and runs it through the same
embedded interpreter:

- One command per line.
- Blank lines and lines starting with `#` are skipped.
- Supported commands are the read-only bash commands plus
  `lsinfo`, `cat`, and `rdf` reads.
- `echo TEXT` writes to task stdout, not to a VFS path.
- Redirection is rejected in scripts.
- `data`, `request`, `sched`, and `kill --all` are not allowed inside scripts.
- `kill` may cancel a child task owned by the same script context.
- The interpreter does not spawn a host shell or host process.
- Each script run has a timeout, output byte limit, and task record.

### 8.7 Permissions

The VFS enforces path classes:

- Model-readable: all normal data roots and allowed runtime views.
- Model-writable only through `data`: allowed data roots.
- Runtime-only: internal RDF metadata and protection markers.
- Read-only projections: `/user/profile.ttl`, `/sessions/.../transcript.ttl`,
  `/conversation/history`, `/process`, `/scheduler`, `/runtime`.
- Binary or secret data is never exposed.

---

## 9. Persistent Learning Policy

The learning policy is part of the stable system prompt. It is short and uses
the `data` schema from design5.

### 9.1 When to Save

The model saves information that should remain useful beyond the current
conversation:

- User identity and stable preferences.
- Explicit corrections to stored values.
- New projects, organizations, or important entities.
- Project requirements, technical decisions, and constraints.
- Goals, commitments, plans, and milestones.
- Relationships and dependencies between entities.
- Stable communication preferences.
- Important conclusions or decisions reached in the conversation.

### 9.2 When Not to Save

The model does not save:

- Temporary debugging details or one-off questions.
- Hypothetical examples or speculation.
- Repeated information that is already stored.
- Unverified assumptions as facts.
- Sensitive personal information or sensitive inferences.
- Information that only matters for the immediate reply.
- Temporary frame state such as missing items, the next question, or a
  provisional plan. The Frame Engine owns that state; see Section 7.6.

### 9.3 Decision Procedure in the Prompt

```text
When new information appears:
1. Is it a correction, stable preference, decision, identity detail,
   commitment, or new persistent entity?
2. Is it likely to matter in a future conversation?
3. Is there enough evidence to store it?
If all are yes, call data before finishing the response.

Explicit statements are stronger evidence than inference.
Use set to update an existing path. Use delete to remove an obsolete value.
Use one batch for related changes.
Never invent paths or overwrite unrelated data.
Never claim a value was saved until data returns ok: true.
```

The model also performs a brief turn-end review: if the conversation gradually
produced a decision or preference, it saves that value before the final reply.

### 9.4 Path Selection Examples

Preference:

```json
{"items": [{"op": "set", "path": "user.preferences.language", "value": "Rust"}]}
```

Correction:

```json
{"items": [{"op": "set", "path": "project.language", "value": "Rust"}]}
```

New project:

```json
{
  "items": [
    {"op": "set", "path": "projects.semantic_runtime.label", "value": "Semantic Runtime"},
    {"op": "set", "path": "projects.semantic_runtime.language", "value": "Rust"},
    {"op": "set", "path": "projects.semantic_runtime.rdf_store", "value": "Oxigraph"}
  ]
}
```

Remove an obsolete value:

```json
{"items": [{"op": "delete", "path": "project.old_name"}]}
```

### 9.5 Harness Safeguards

- Validate every path before commit.
- Reject protected paths.
- Reject writes that contradict path types.
- Keep revisions and return them on success.
- Detect obvious duplicate writes inside one batch.
- Return compact success or failure and never hide a failed commit.
- Keep the data tool result in the conversation as a tool message.

---

## 10. `request` Tool: Bounded Delegation

### 10.1 Schema

Name: `request`

Input:

```json
{
  "task": "Evaluate the proposed RDF versioning architecture.",
  "context": "The system uses RDF and immutable revisions.",
  "output": "Concise recommendation with tradeoffs.",
  "model": "strong"
}
```

Fields:

| Field | Required | Meaning |
|---|---|---|
| `task` | yes | Objective for the delegated model |
| `context` | no | Bounded supplied context |
| `output` | no | Desired result shape |
| `model` | no | Named model profile; default profile when absent |

Limits:

- `task` at most 8 KiB.
- `context` at most 32 KiB.
- `output` at most 1 KiB.
- Total request JSON at most 48 KiB.
- The runtime clips supplied context, tool results, and VFS excerpts.
- Unknown model profiles fail with a clear tool error.

### 10.2 Execution

1. Create a child `Request` task with parent task ID and cancellation token.
2. Resolve the model profile from config.
3. Build a bounded prompt from the task, context, and optional selected
   read-only semantic context.
4. Run one model call with its own timeout and token limit.
5. Capture a compact structured result.
6. Summarize and store the result as a tool message.
7. Finish the task with success, failure, cancellation, or timeout.

The delegated model does not receive the user conversation unless the harness
explicitly includes a bounded excerpt. It does not receive unrestricted VFS
access.

### 10.3 Default Delegation Policy

- Delegated models have no tools by default and never receive the `frame`
  control output.
- The harness controls model selection, recursion depth, token budgets, and
  summarization.
- Default recursion depth is 1: a delegated request cannot call `request`
  again.
- If config enables deeper delegation, only the `request` tool is allowed up
  to `request.max_depth`. Delegated models never get `data`.
- A delegated model never sends output directly to the user.
- The outer model reviews the result and writes the final answer.

### 10.4 Returned Result

The tool result is text in this shape:

```text
REQUEST: completed

SUMMARY:
Use immutable change graphs with parent revision references.

FINDINGS:
- Preserve historical revisions.
- Validate changes before commit.

RECOMMENDATION:
Implement a small revision coordinator above the RDF store.

UNCERTAINTIES:
Merge conflict policy requires further design.
```

For failure, the result contains `REQUEST: failed`, the error code, and a short
message. The outer model may retry only within turn limits.

### 10.5 Tool Events

`tool.started` uses the existing event shape. For `request`, `command` is the
bounded task text. `tool.finished` contains the compact result or error. The
full internal prompt is not emitted on the canonical stream. Diagnostics may
record token usage and model profile without secrets.

---

## 11. Tasks, Process Monitor, and Scheduler

### 11.1 Common Task Model

Every unit of asynchronous work is a task with an identity, lifecycle, owner,
and cancellation mechanism.

```rust
pub type TaskId = String;      // "T" + lowercase ULID
pub type ScheduleId = String;  // "S" + lowercase ULID

pub enum TaskKind {
    Turn,
    Request,
    Shell,
}

pub enum TaskOrigin {
    UserTurn,
    Tool,
    Schedule(ScheduleId),
    System,
}

pub enum TaskState {
    Created,
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    Interrupted,
}

pub struct TaskStatus {
    pub id: TaskId,
    pub kind: TaskKind,
    pub origin: TaskOrigin,
    pub name: String,
    pub state: TaskState,
    pub parent_id: Option<TaskId>,
    pub session_id: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub progress: Option<f32>,
    pub stage: Option<String>,
    pub cancelable: bool,
}
```

`TaskKind` and `TaskOrigin` are separate dimensions so a scheduled request
still records both `Request` execution and `Schedule` origin. Each task has a
`tokio_util::sync::CancellationToken` and a `TaskContext` with parent task ID,
session ID, VFS handle, model handles, output capture limits, and deadline.

### 11.2 Task Registry and Lifecycle

The registry owns:

- Active task map by ID.
- Parent-to-child index for cancellation propagation.
- Bounded completed/failed/cancelled history.
- Per-session and per-type filtering.
- Event hooks for `ps` and task views.
- Graceful cancellation on server shutdown.

Allowed transitions:

```text
Created -> Queued -> Running -> Completed
                         | -> Failed
                         | -> TimedOut
                         | -> Cancelling -> Cancelled
                         | -> Interrupted (after restart)
```

Rules:

- A cancelled task stops at the next safe point and on its cancellation token.
- A parent turn cancellation propagates to child tool tasks and delegated
  requests.
- A scheduled task instance is independent of the initiating schedule entry.
- A running task never stays `Running` after restart. Boot marks it
  `Interrupted`.
- The task history is capped by count and age. Active state is in memory;
  bounded records are also stored in RDF for `/process` and restart history.

### 11.3 `ps`

Syntax:

```text
ps
ps -a
ps -r
ps -s
ps -f
ps -p TASK_ID
ps -t KIND
```

| Flag | Meaning |
|---|---|
| none | Running and queued tasks for the current session scope |
| `-a` | All visible tasks, including scheduled entries |
| `-r` | Running tasks only |
| `-s` | Schedule entries only |
| `-f` | Full details |
| `-p ID` | One task |
| `-t KIND` | Filter by `turn`, `request`, or `shell` |

Example:

```text
PID     TYPE      ORIGIN      STATE      ELAPSED
T01J... request   tool        running    00:18
T01J... shell     schedule    running    00:04
T01J... request   schedule    queued     --
```

Rules:

- `ps` shows the current session and its children by default.
- `ps -a` shows visible global tasks under configured permission.
- If progress is not measurable, show stage or `--`; do not invent a
  percentage.
- Detailed view includes ID, kind, origin, state, name, model profile, start,
  elapsed, stage, parent, and whether it can be cancelled.
- Secrets, full prompts, and internal paths are not shown.

### 11.4 `kill`

Syntax:

```text
kill TASK_ID
kill TASK_ID --force
kill TASK_ID --reason "No longer needed"
kill --all --type shell
```

Behavior:

- Default requests cooperative cancellation.
- `--force` aborts the task future where safe. For shell tasks it stops the
  wrapper and all child work. For requests it drops the HTTP/LLM future and
  discards late output.
- `--reason` is recorded on the task.
- `--all` applies only to tasks visible in the caller's scope and matching the
  type filter.
- Protected runtime services, the scheduler engine, and the server task
  cannot be killed through ordinary task IDs.
- Killing an already terminal task returns a clear no-op result.
- Killing an unknown task returns an error.

### 11.5 Scheduler

The scheduling engine is the `periodically` crate with Tokio integration and
the cron feature. Its adapter is isolated behind the `schedules.manage` face.

#### Schedule Types

```rust
pub enum ScheduleSpec {
    Cron {
        expression: String,
        timezone: String,
    },
    At {
        datetime: DateTime<Utc>,
    },
    In {
        duration: Duration,
    },
}
```

- `in` resolves to an absolute due time on registration.
- `at` parses and normalizes to UTC.
- `cron` keeps its timezone.
- Cron input uses the documented field convention. Internally support a
  six-field expression with seconds. Accept five-field minute expressions and
  map seconds to zero.
- Timezone names come from a validated IANA timezone list.

#### Command Syntax

```text
sched add cron "EXPRESSION" PATH
sched add at "DATETIME" PATH
sched add in DURATION PATH
sched list
sched list --all
sched show SCHED_ID
sched cancel SCHED_ID
sched cancel SCHED_ID --running
sched cancel --all
```

Examples:

```text
sched add cron "0 9 * * 1-5" /scripts/daily-review.sh
sched add at "2026-12-22 14:30" /scripts/report.sh
sched add in 15m /scripts/cleanup.sh
sched add cron "0 8 * * 1" /requests/weekly-review.txt
```

Rules:

- `sched` operations are commands inside `bash`; they call the scheduler face
  directly and do not launch a shell.
- Times without a timezone use the configured default timezone.
- Relative durations accept `s`, `m`, `h`, and `d` suffixes.
- Target path must be under `/scripts` or `/requests` and must exist.
- Extension selects task type: `.sh` is a `ShellTask`; `.txt` is a `Request`
  task. The executable bit is irrelevant.
- `sched list` lists schedules, not running task instances. Use `ps` for task
  instances.
- `sched cancel` removes future executions. Existing running instances remain
  unless `--running` is given.
- Deleting the target VFS file does not delete the schedule. The next run
  fails with a clear error and records the failure in history.

#### Persistence Model

Schedules are internal RDF resources under the protected scheduler namespace:

```text
urn:talk:scheduler:entry:S<ULID>
  type: CronSchedule | AtSchedule | InSchedule
  expression: "0 9 * * 1-5"
  timezone: "America/New_York"
  target: "/scripts/daily-review.sh"
  task_kind: shell | request
  model_profile: default
  enabled: true
  overlap: skip
  next_run: ...
  last_run: ...
```

The runtime persists:

- Schedule definition and enabled state.
- Task kind and target path.
- Model profile for request schedules.
- Overlap policy and retry policy.
- Timezone and missed-execution policy.
- Last and next execution times.
- Bounded execution history with task IDs, status, start, end, and error code.

The scheduler stores the target path, not a permanent copy of file content.
Each execution reads a fresh snapshot. Already-running snapshot tasks are not
changed by later file edits.

#### Overlap and Recovery Policy

| Policy | Behavior |
|---|---|
| `skip` | Skip the occurrence if the previous instance still runs |
| `queue` | Queue the occurrence after the previous instance |
| `allow` | Permit concurrent instances |
| `replace` | Cancel the previous instance and start a new one |

Default policy is `skip`.

On boot:

1. Load enabled schedules from RDF.
2. Revalidate target paths and permissions.
3. Recalculate next execution times.
4. Register them with the scheduler adapter.
5. Mark previously running task records `Interrupted`.
6. Apply the missed-execution policy.

Default missed-execution policy is `skip`: do not replay every missed cron
occurrence. Optional `once` catch-up runs one occurrence after boot. Optional
`all` is rejected by default because it can cause a burst.

#### Request Files

A `.txt` request file contains the task prompt. Optional simple front matter
at the top controls the request:

```text
---
model: strong
output: report
timeout: 10m
---
Review the current project goals and recent decisions.
Return a concise report.
```

Fields are parsed only when the file starts with `---` on the first line.
Unknown keys fail the run. Remaining text is the request prompt. Plain `.txt`
files remain valid without front matter.

Each execution creates a fresh `Request` task with a snapshot of the prompt,
resolved model profile, timeout, and output limit. The result is recorded in
task history. It does not automatically call `data`; if persistent knowledge
should change, the outer conversation or a future explicit workflow must do
it.

#### Limits

- Schedule target text at most 32 KiB.
- At most `tasks.max_schedules` active schedules, default 128.
- At most `tasks.max_active_tasks` running tasks, default 16.
- Shell task timeout default 30 seconds, capped by `tasks.shell_timeout`.
- Request task timeout default `requests.timeout_seconds`.
- Output capture uses the existing `agent.tool_output_bytes` limit.
- Completed task history retention default 1 hour and 1024 entries.

---

## 12. Ogham Conversation Management

### 12.1 Responsibilities

Ogham manages conversation history between the runtime and the outer model:

- Accumulate messages as they happen.
- Track token usage against a configurable usable budget.
- Compact older content at thresholds.
- Preserve protected messages and recent turns.
- Keep folded originals in a persistent CCR store.
- Produce an append-only message sequence for each inference.

Ogham does not compile semantic context, call models, mutate RDF semantic data,
or schedule work.

### 12.2 Session Mapping

- One `ContextSession` exists for each Talk session ID.
- The session is created lazily when a turn starts.
- System prompt and dynamic overlay are not stored as ordinary Ogham history
  messages.
- The stable system prompt is supplied separately by the compiler.
- The dynamic overlay is inserted only in the outgoing prompt.
- RDF continues to store the authoritative session transcript and messages
  for native clients, replay, restart, and transcript views.
- Ogham stores the active conversation context and fold ledger. Persisted
  CCR content holds folded originals.
- On boot, an Ogham session is rebuilt from the RDF transcript when that
  session is next used. Fold records and CCR entries remain available. If a
  persisted Ogham snapshot exists, it is validated against the RDF transcript
  revision before use.

### 12.3 Accumulation

Accumulate in chronological order:

| Message | Treatment |
|---|---|
| Stable system prompt | Supplied by compiler, protected |
| Dynamic RDF overlay | Supplied per inference, not accumulated |
| User messages | Accumulate; latest is protected |
| Assistant replies | Accumulate |
| Assistant tool calls | Keep structured call information |
| Tool results | Keep recent; old successful ones may fold |
| Tool errors | Preserve |
| Delegated request results | Accumulate as tool results |
| Latest user message | Protected |
| Latest assistant response | Preserve |

Structured tool calls and tool results use Ogham rich-message support when
available. Never leave a tool result without its matching tool call in the
outgoing message sequence. If compaction removes a call, remove its paired
result, or replace the pair with a coherent summary.

### 12.4 Thresholds

Use percentages of the usable prompt budget, not the raw model window.

| Setting | Default | Meaning |
|---|---|---|
| `compact_at` | 65% | Start compaction |
| `compact_target` | 50% | Target usage after compaction |
| `hard_limit` | 85% | Force budget enforcement before inference |
| `recent_turns` | 4 | Desired number of recent turns kept verbatim |
| `output_reserve` | 4096 | Tokens reserved for model output |
| `safety_margin` | 0.05 | Extra budget margin |

The usable budget is:

```text
min(model_context_window, configured_context_window)
  - output_reserve
  - safety margin
```

The stable system prompt and dynamic overlay count toward the budget.

Compaction policy:

- Check budget after appending a user message, assistant message, or tool
  result.
- Check again before every model inference.
- At or above `compact_at`, compact toward `compact_target`.
- At or above `hard_limit`, force compaction before inference.
- If compaction cannot reach the hard limit, fail the turn with
  `context_too_large`; never send an oversized prompt.
- If compaction fails, keep the original messages and report the failure.
- Preserve the latest user message, system instructions, tool errors,
  unresolved work, and recent turns.
- Fresh successful large tool results may be cleared into reversible CCR
  references. Errors and recent results stay.
- Record a fold ledger entry and metrics for every compaction.

### 12.5 Persistent CCR Store

The CCR store must survive a process restart if folded history must remain
recoverable. Configure a local SQLite-backed CCR store at a path such as
`data/talk/context/ccr.sqlite`, or the configured storage context path.

CCR records contain:

- Fold ID/reference.
- Session ID.
- Original message or tool result content.
- Message index/range.
- Creation time.
- Content hash.

The original is never deleted while a live folded reference exists. Retention
defaults to `keep_all`. A configured retention limit may prune old folds only
when no active reference points to them and the operator accepts the loss.

### 12.6 CCR Recall Through VFS

The runtime exposes read-only recall through the VFS:

```text
/conversation/history/
  folds
  folds/<fold_id>
```

`cat /conversation/history/folds` lists fold IDs and short summaries.
`cat /conversation/history/folds/<id>` returns the original content clipped by
the tool output limit. A missing or expired fold returns a clear not-found
error. The model does not need a fourth tool for recall.

Frame views follow the same read-only pattern:

```text
/conversation/frames/active      active frame in compact text form
/conversation/frames/suspended   suspended frame summaries and IDs
/conversation/frames/completed   recent completed frames
/conversation/frames/<id>       one full frame record
```

`lsinfo /conversation/frames` describes these views. `cat` returns frame
text clipped by the tool output limit. `data` and `bash` cannot change a
frame. Only the validated frame update path changes frames.

CCR retrieval is not semantic memory retrieval. CCR recovers earlier
conversation content. RDF stores accepted persistent knowledge.

### 12.7 Client-History Requests

For canonical `messages`, native `messages`, OpenAI, and VCHP requests, the
client owns supplied history:

- Build an ephemeral Ogham session from the supplied history for that turn.
- Apply the same budget, protection, and compaction rules.
- Do not write the supplied old history into the RDF transcript of an
  existing session.
- Store only the new user message, tool messages, and assistant reply in the
  session transcript, matching the current protocol rule.
- If the request has no session ID, create a session as the current facade
  does; the new turn is stored there.

For native `message` input and canonical `message` input:

- Use the session's persistent Ogham conversation.
- Build it from the RDF transcript if needed.
- Append the new user message and reply normally.

### 12.8 Interaction with the Dynamic Overlay

- The dynamic overlay is compiled from the latest RDF revision and the latest
  Frame Engine state for every inference, including every tool step of a turn.
- A `data` tool call can change `conversation.topic`, `conversation.activity`,
  or `project.*`. The next tool-step inference sees the new values.
- A frame update changes the active goal block for the next inference without
  adding a history message.
- The overlay is not appended to Ogham, so later compaction cannot preserve a
  stale copy as history.
- The compiler includes the data revision in the overlay for diagnostics, not
  in the stable prefix.
- Ogham compaction never deletes frame state. If a suspended frame references
  a fold or message range, the reference remains valid under the CCR
  retention rules.
- On restart, the active frame and suspended stack load from the RDF frame
  graph before the first inference. If the frame graph is missing a record,
  the runtime starts without that frame and reports a diagnostic. It never
  reconstructs a frame from old conversation text alone.

---

## 13. Turn Orchestration

### 13.1 Detailed Flow

1. `talkd` validates the HTTP profile, request, session ID, turn ID, and
   idempotency key using the existing shared turn table.
2. Resolve or create the session according to the profile input rules.
3. Build `AgentTurnInput`: message, optional client history, generation
   options.
4. Reserve the turn, create `TurnState`, and spawn the turn task.
5. Register the turn as a root `Turn` task in the task registry.
6. For client history, create an ephemeral Ogham session; otherwise load the
   persistent session's Ogham context from snapshot/RDF transcript.
6a. Load the session's active frame and suspended frame stack from the Frame
   Engine state or RDF frame graph.
7. Append the new user message to Ogham.
8. Persist the new user message in the RDF transcript. On persistence failure,
   emit `turn.failed` with `persistence` and stop.
9. Before each model step:
   - Check cancellation and turn deadline.
   - Check task and tool-call limits.
   - Check Ogham token usage and compact if needed.
   - Compile the latest dynamic RDF overlay, including the active frame and
     suspended-goal summaries.
   - Assemble messages in cache-friendly order.
   - Enforce the hard context limit.
   - Build `LlmRequest` with model, generation options, `CacheMode::Use`,
     the fixed action tool schema list `[bash, data, request]`, and the
     internal `frame` control schema from Section 7.5.
10. Stream model output to the existing `TurnEvent` stream and Ogham sink.
10a. If the model returned a `frame` control call, validate the mode and
    transition, apply the frame update under the frame store write lock, and
    rebuild the dynamic overlay for the next inference. Do not emit a public
    tool event or store an ordinary tool message for the control call.
10b. If a frame update fails validation, keep the previous frame state and
    record a compact diagnostic. Continue the turn.
11. If there are no task tool calls:
    - Append the assistant message to Ogham.
    - Persist it in the RDF transcript.
    - Emit `turn.completed` with finish reason, steps, and usage.
12. If there are task tool calls (the `frame` control call is handled in
    step 10a and does not count here):
    - Validate the total tool-call limit before running any call.
    - Append the assistant tool-call message to Ogham and transcript.
    - For each call in order, check cancellation/deadline, emit
      `tool.started`, dispatch asynchronously, emit `tool.finished`, append
      the tool result to Ogham and transcript, and append it to the model
      message list.
    - Check budget after each large tool result.
    - Continue to the next model step.
13. On cancel, timeout, max steps, max tool calls, model failure, or
    persistence failure, emit exactly one terminal event.
14. On terminal completion or failure, update RDF/Ogham state as allowed,
    persist the latest valid frame state when the frame persistence policy
    requires it, finish the task record, and release the session busy flag.
    A `delegate` frame action links the created `Request` task ID to the
    frame before the task starts.
15. Keep the turn replayable for the existing 60-second retention window.

### 13.2 Asynchronous Tool Execution

`ToolsExecute` becomes asynchronous and receives a `ToolContext`:

```rust
pub struct ToolContext {
    pub session_id: String,
    pub turn_id: String,
    pub request_id: String,
    pub parent_task_id: TaskId,
    pub cancel: CancellationToken,
    pub deadline: Option<Instant>,
    pub output_limit: usize,
    pub model_profile: String,
}
```

The dispatcher owns all three tools:

- `bash` runs on a blocking-safe task and returns `ToolResult`.
- `data` calls the data service and returns compact JSON text.
- `request` creates a child task and awaits the delegated model with
  cancellation.
- The internal `frame` control call goes to the Frame Engine, never to a
  task. It is suppressed from public events and from normal tool-message
  history.
- Tool calls in one model response are validated against the action tool
  limit before execution. The frame control call is not part of that count.
- Errors from unknown tool names or invalid arguments become failed tool
  results, not panics.
- Tool calls in one model response run sequentially in order. Parallel tool
  calls are not required and do not change protocol behavior.
- A cancellation requested during a tool call stops the tool and prevents any
  later tool call in that response from starting.

### 13.3 Events and HTTP Compatibility

The existing turn events remain:

- `turn.started`
- `text.delta`
- `tool.started`
- `tool.finished`
- `turn.completed`
- `turn.failed`
- `turn.cancelled`

Compatibility rules:

- Canonical profile keeps its exact event names, IDs, ordering, terminal
  event rule, complete response shape, and tool summaries.
- Native session routes keep replay, `Last-Event-ID`, heartbeat, and
  cancellation semantics.
- OpenAI facade suppresses tool events and returns only assistant text.
- VCHP keeps its response event names and suppresses tool events.
- `talk-cli` adapter and client continue to validate canonical streams without
  changes. Tool events from `data` and `request` are already valid canonical
  tool events.
- New failure code `context_too_large` is mapped in native and canonical
  error normalization. It is non-retryable. Existing error aliases stay
  valid.
- `healthz` keeps all current fields. It may add `data_revision` and
  `context_enabled` without removing or renaming fields.

### 13.4 Failure Codes for New Features

| Code | Meaning | Retryable |
|---|---|---|
| `context_too_large` | Prompt cannot fit after compaction | No |
| `tool_failed` | Tool returned a structured failure when the turn cannot continue | No |
| `data_failed` | Data batch failed; normally returned as a tool result | No |
| `schedule_failed` | Schedule operation failed | No |
| `request_failed` | Delegated model failed | Maybe, based on upstream error |

Tool-level failures normally stay inside the turn as failed tool results. They
become terminal turn errors only when limits, cancellation, storage, or the
model loop require the turn to stop.

---

## 14. Persistence and Storage Layout

### 14.1 RDF Graphs

Retain the current `GraphEngine` and graph naming. Add dedicated graph names
for new data:

- Semantic data tree graph: data nodes, values, types, descriptions, paths,
  update revisions.
- Frame graph: frame records, status, known facts, missing items, next
  action, plan, task links, session links, bounded conversation/CCR
  references, and archive records.
- Session graph: existing sessions, messages, tool messages, transcripts.
- Task history graph: bounded task records, schedule entries, execution
  history.
- Metadata graph or statements: data revision, schema/bootstrap version.

No new independent database replaces the RDF store. Cubecast already uses the
Oxigraph engine; the design uses the existing backend rather than adding a
second RDF library.

### 14.2 Ogham CCR Path

The CCR store is local persistent storage, for example
`data/talk/context/ccr.sqlite`. It is configured under `[storage]`. It is not
a second semantic knowledge store.

### 14.3 Startup Checks

Boot fails when:

- The RDF store cannot open or is unreadable.
- Required data-tree roots cannot be seeded.
- The frame graph cannot open or a persisted frame record is malformed.
- Required plugin faces are missing.
- The CCR store cannot open when context management is enabled.
- Any enabled schedule has an invalid persisted definition. The error names
  the schedule ID. The server does not silently drop a malformed schedule.

Boot does not call the LLM.

### 14.4 Restart Behavior

- Data tree values and revisions persist.
- Frame records, active frame, and suspended stack persist and load before
  the first inference.
- Sessions and transcripts persist.
- Ogham sessions hydrate from RDF transcript plus persisted fold state.
- CCR originals remain available.
- Active turns from the previous process are gone, as today.
- Running task records become `Interrupted`.
- Enabled schedules re-register and compute their next run from persisted
  definitions.
- Missed cron runs follow the configured missed-execution policy.

---

## 15. Configuration

Keep the current sections and keys where possible. Extend
`config/talk.toml` with new sections. All sections reject unknown keys.

### 15.1 Existing Sections

Retain:

- `[server]`: `bind`, `port`.
- `[llm]`: `model`, `max_tokens`, `temperature`,
  `idle_timeout_seconds`.
- `[llm.openai]`: `host`, `api_key_env`, `cache_ip`.
- `[prompt]`: `path`.
- `[plugins]`: `harness`, `pack`.
- `[storage]`: `graph_path`.

`[agent]` keeps `max_steps`, `max_tool_calls`, `turn_timeout_seconds`,
`tool_output_bytes`. Add `max_tool_result_chars` (optional, default 8192) to
bound what enters Ogham.

`max_history_messages` and `max_history_chars` are legacy fallback settings.
They apply only when `[context] enabled = false`. With context enabled, Ogham
budgets govern conversation history. When disabled, the old flat trimming
behavior remains with these two values.

### 15.2 New `[context]` Section

```toml
[context]
enabled = true
compact_at = 65
compact_target = 50
hard_limit = 85
recent_turns = 4
output_reserve = 4096
safety_margin = 0.05
window_tokens = 8192
compression = "safe_agent_default"
reversible = true
retention = "keep_all"
ccr_path = "data/talk/context/ccr.sqlite"
```

Validation:

- `0 < compact_target < compact_at < hard_limit <= 100`.
- `output_reserve > 0`.
- `0.0 <= safety_margin < 0.5`.
- `window_tokens > 0`; the effective budget is the smaller of this value and
  the model's known context window when configured.
- `ccr_path` is required when `reversible = true`.

### 15.3 New `[frames]` Section

```toml
[frames]
enabled = true
max_suspended = 8
max_known = 32
max_missing = 32
max_plan = 8
max_goal_chars = 512
max_update_bytes = 4096
persist_suspended = true
archive_completed = true
completed_retention_seconds = 2592000
strict = false
```

Validation:

- `max_suspended` is 0 to 32. Zero disables the suspended stack.
- `max_known`, `max_missing`, and `max_plan` are positive and bounded.
- `max_update_bytes` is at least 256 and at most 16384.
- `completed_retention_seconds` is above zero.
- `strict = true` makes a required frame persistence failure fail the turn.

### 15.4 New `[data]` Section

```toml
[data]
max_items = 64
max_value_bytes = 32768
max_batch_bytes = 262144
allowed_roots = [
  "user", "assistant", "conversation", "personality", "behavior",
  "relationship", "goals", "knowledge", "projects",
  "scripts", "requests",
]
```

Validation rejects an empty root list, unknown or overlapping roots, and
values above hard maximums. Protected roots are always denied even if listed.

### 15.5 New `[request]` Section and Model Profiles

`[llm]` and `[llm.openai]` define the default outer profile. Optional named
profiles are added under `[models.<name>]` with the same fields as the
default model configuration. The `request` tool selects a profile by name.

```toml
[request]
model = "default"
max_depth = 1
max_tokens = 1024
temperature = 0.2
timeout_seconds = 60
max_context_bytes = 32768
allow_tools = false
```

- The default profile refers to the existing `[llm]` configuration.
- Named profiles must set model, host, token limit, and temperature.
- `max_depth` is 0, 1, or a bounded configured maximum. Zero disables nested
  delegation.
- `timeout_seconds` must be above zero.
- `model` must name an existing profile.

### 15.6 New `[tasks]` Section

```toml
[tasks]
max_active_tasks = 16
max_schedules = 128
shell_timeout_seconds = 30
history_retention_seconds = 3600
history_max_entries = 1024
ps_scope = "session"
```

### 15.7 New `[scheduler]` Section

```toml
[scheduler]
enabled = true
default_timezone = "UTC"
max_overlap = "skip"
missed_policy = "skip"
max_history_per_schedule = 100
```

- `max_overlap` and `missed_policy` are validated enum values.
- `default_timezone` must be a valid timezone.
- When `scheduler.enabled = false`, `sched` commands return a clear disabled
  error and no schedules load.

### 15.8 Prompt File

`prompt.path` remains the source of the stable instruction template. Boot
fails if the file is missing, empty, or lacks required named sections
(`identity`, `conversational planning`, `persistent data`, `discovery`,
`delegation`, `tools`). The compiler fills identity placeholders and inserts
stable policy blocks.

---

## 16. Crate, Plugin, and Module Changes

### 16.1 `talk-pack`

Keep existing faces and add:

- `DataStore`: read tree, batch apply, revision, snapshot.
- `ContextManage`: load/save session context, push message, compact,
  assemble messages, recall fold.
- `FramesManage`: load/apply/validate frames, active frame, suspended stack,
  frame persistence, frame views.
- `TasksManage`: create/update/query/cancel tasks.
- `SchedulesManage`: add/list/show/cancel schedules and run scheduler adapter.

New modules:

```text
talk/crates/talk-pack/src/
├── data/
│   ├── mod.rs          # DataStore face and service
│   ├── paths.rs        # Path syntax, normalization, protection
│   ├── tree.rs         # Path index and working-copy validation
│   └── rdf.rs          # RDF node mapping and atomic quad writes
├── prompt/
│   ├── mod.rs          # PromptAssemble implementation
│   ├── compiler.rs     # Stable + dynamic prompt compilation
│   ├── policy.rs       # Learning, discovery, and tool instructions
│   └── cache.rs        # Stable hash and prompt layout
├── context/
│   ├── mod.rs          # ContextManage adapter
│   ├── ogham.rs        # Ogham ContextSession integration
│   ├── budget.rs       # Thresholds and token budget
│   ├── ccr.rs          # Persistent CCR store and recall
│   └── hydrate.rs      # Rebuild from RDF transcript
├── conversation/
│   ├── mod.rs          # FramesManage face and service
│   ├── frame.rs        # ConversationFrame and value types
│   ├── planner.rs      # Compact frame update parsing and planning modes
│   ├── transitions.rs  # Lifecycle and stack transition validation
│   ├── manager.rs      # Active frame, suspended stack, task links
│   ├── questions.rs    # Missing items and next-action helpers
│   └── store.rs        # RDF frame graph persistence and archive
├── tools/
│   ├── mod.rs          # Tool registry and dispatcher
│   ├── bash.rs         # Read-only semantic VFS commands
│   ├── data.rs         # design5 `items[]` tool
│   └── request.rs      # Delegated model tool
├── tasks/
│   ├── mod.rs
│   ├── task.rs         # Task trait/types/context
│   ├── registry.rs     # Active tasks, parent links, history
│   ├── process.rs      # ps and kill commands
│   └── shell.rs        # VFS script interpreter task
├── scheduler/
│   ├── mod.rs
│   ├── engine.rs       # periodically adapter
│   ├── schedule.rs     # cron/at/in parsing
│   ├── commands.rs     # sched command handling
│   ├── persistence.rs  # RDF schedule and history storage
│   └── recovery.rs     # boot load and missed-run policy
└── vfs/
    ├── mod.rs          # VFS plugin and EnvironmentFiles
    ├── lsinfo.rs       # Discovery and descriptions
    ├── rdf_view.rs     # Read-only RDF query/traverse/explain
    └── projections.rs  # user profile and session transcripts
```

The existing `prompt.rs`, `vfs.rs`, `bash.rs`, and `agent.rs` are reworked or
replaced by these modules. Existing public faces needed by `talkd` and tests
remain stable.

### 16.2 Plugin Pack

Extend `talk_core_pack` with order-correct plugins so each provider is live
before consumers:

1. `talk-rdf` provides identity, conversation history, data storage, and
   frame storage.
2. `talk-context` provides `context.manage` and uses history/RDF.
3. `talk-frames` provides `frames.manage` over RDF and session state.
4. `talk-vfs` provides files and discovery over data/history/context/frames/
   tasks.
5. `talk-tools` provides the tool dispatcher over data, VFS, request, frame
   control, and task faces.
6. `talk-tasks` provides task registry, process commands, and shell tasks.
7. `talk-scheduler` provides schedule management over tasks and RDF.
8. `talk-request` provides delegated model profiles and request execution.
9. `talk-prompt` provides the compiler over data, context, and frames.
10. `talk-llm` provides the outer LLM face.
11. `talk-loop` provides the turn agent over prompt, LLM, tools, context,
    frames, and history.

`CORE_BINDINGS` adds `data.store`, `context.manage`, `frames.manage`,
`tasks.manage`, and `schedules.manage`. Boot still fails on any missing
required face.

### 16.3 `talk-protocol`

Keep the protocol version and existing schemas unchanged. Add only
`context_too_large` normalization and status mapping. Tool event names and
event field names stay unchanged. Client-side validation in `talk-cli` stays
valid.

### 16.4 `talkd`

`AppState` holds the runtime plus the task registry and scheduler handle. On
shutdown and `Drop`, it cancels active turns, cancels active tool tasks, stops
the scheduler adapter, and leaves persisted schedules intact for restart.

The turn worker uses the new asynchronous tool dispatcher and Ogham-aware
agent loop. The existing `TurnState`, replay buffer, SSE adapters, idempotency,
and cancellation by request ID remain.

### 16.5 Dependencies

Add to the workspace/talk crates:

- `ogham` with context session, rich message, compaction, and persistent CCR
  support needed by the selected version.
- `periodically` with Tokio and cron features.
- `tokio-util` for `CancellationToken` (already present in the workspace).
- A timezone data source for validating IANA timezone names, such as the
  `chrono-tz` crate.
- A persistent CCR backend supported by Ogham (for example SQLite support).

If a backend feature is unavailable, boot fails clearly; the server does not
silently fall back to memory when persistence was configured.

---

## 17. Security, Limits, and Failure Handling

### 17.1 Security Rules

- No host shell execution. Scripts and bash run only on the semantic VFS.
- No network access from bash or scripts.
- No host filesystem paths from the model.
- No arbitrary model hosts from the `request` tool. Model profiles come only
  from config.
- Protected data paths and internal RDF metadata are denied.
- Frames are protected runtime state. The model changes them only through
  the validated frame control output, never through `data` or `bash`.
- Secrets are never included in prompts, public health responses, tool events,
  task records, or diagnostics.
- RDF queries run in a read-only public view and cannot construct graphs or
  call services.
- Subprocess-like behavior is not available except the internal task runtime.
- Scheduler and request tasks respect the same scope and cancellation rules as
  other tasks.

### 17.2 Resource Limits

- Message size: existing 32 KiB per message and 256 KiB client history.
- Data item count, path size, value size, and batch size: Section 5.1.
- Frame goal, known items, missing items, plan length, stack size, update
  bytes, and archive retention: Section 7.2 and `[frames]`.
- Bash command: 512 bytes.
- Tool output: `agent.tool_output_bytes`.
- Model steps: `agent.max_steps`.
- Tool calls per turn: `agent.max_tool_calls`.
- Turn wall clock: `agent.turn_timeout_seconds`.
- Active tasks: `tasks.max_active_tasks`.
- Active schedules: `tasks.max_schedules`.
- Context prompt: hard token limit; fail closed.
- Script output and runtime: `tool_output_bytes` and shell timeout.
- Delegated request input, output, tokens, and timeout: Section 10 and config.
- Frame update payload: 4 KiB per model step; one accepted update per step.
- Event replay: existing 4096-event buffer and 60-second retention.

### 17.3 Failure Behavior

- Failed `data` validation returns a tool error. No partial commit.
- RDF write failure during commit rolls back and returns a tool error with
  code `persistence` when the turn cannot continue.
- Compaction or budget failure stops the turn with `context_too_large` and
  never sends an oversized prompt.
- Cancelled turn cancels child tasks and propagates to active delegated model
  calls. Late results are discarded and do not write transcript messages.
- Timed-out tasks end in `TimedOut`; their parent tool result reports timeout.
- Failed scheduled runs record failure history and do not auto-disable the
  schedule unless the error is a permanent configuration or target error and
  the policy says disable after repeated failures.
- Schedule storage corruption fails boot with the schedule ID.
- Missing CCR entry for a live fold reference fails recall with a clear error
  and does not corrupt the conversation.
- An invalid frame transition is rejected and leaves the previous frame
  state intact. It does not create a task, write data, or corrupt history.
- A frame store write failure follows Section 7.9: strict mode fails the turn
  with `persistence`; non-strict mode records the failure in diagnostics.

### 17.4 Invariants

- There is exactly one successful write path to persistent data: `data`.
- A batch commits all items or none.
- Protected paths never change through the model.
- RDF is authoritative; Ogham summaries never override RDF values.
- One session has at most one active primary frame, and suspended frames are
  bounded and never silently dropped.
- A frame is an intention, not a task. A task failure never silently cancels
  a frame, and a frame never bypasses task limits, cancellation, or scope.
- The current frame state comes only from the validated frame store, never
  from stale conversation text or an old frame update in history.
- Temporary frame state is not written to the durable data tree unless the
  model saves a durable fact through `data`.
- The latest dynamic context always reflects the current RDF revision before
  each inference.
- The stable prompt prefix is byte-identical unless stable inputs change.
- Every model tool call maps to exactly one tool result in conversation
  structure.
- Every turn has exactly one terminal event.
- Every running task has an owner, scope, and cancellation token.
- A schedule definition survives restart; a running task instance does not.
- Host shell and host network access remain impossible from model tools.

---

## 18. Verification Contracts

The design is satisfied when these observable contracts hold:

- **C01 — Data batch contract:** `items` accepts `set` and `delete`; a bad item
  commits nothing and returns `ok: false`, `failed_index`, and `path`.
  Protected path writes fail. Setting a path creates intermediate directories.
  Deleting a non-empty directory fails.
- **C02 — Persistence contract:** data values, sessions, transcripts, schedule
  definitions, and bounded task history survive restart. Reopening the graph
  produces the same paths and revision.
- **C03 — Prompt contract:** the stable part is unchanged across turns with no
  stable-data change. A topic change changes only the dynamic overlay. No
  timestamps or request IDs appear in the stable prefix.
- **C04 — Context contract:** Ogham accumulates user, assistant, and tool messages;
  compaction runs at thresholds; latest user message and tool errors survive;
  folded originals are retrievable through `/conversation/history`; hard
  limits fail closed.
- **C05 — VFS contract:** `lsinfo` lists names, types, and descriptions with output
  caps; `cat` reads values and projects files; write commands are denied;
  session transcripts remain readable; model data changes appear in the VFS.
- **C06 — Frame contract:** a new goal creates or updates one active frame; a user
  answer updates known/missing/plan and chooses the next action; a topic
  change suspends instead of cancelling when the goal still has value; resume
  restores the suspended frame; completion and cancellation are terminal.
  Invalid transitions leave state unchanged. The active frame appears in the
  dynamic overlay, suspended frames appear read-only under
  `/conversation/frames`, frames survive restart, and the frame control call
  emits no public tool event or normal tool message.
- **C07 — Tool contract:** the model receives the action tools `bash`, `data`, and
  `request` in a fixed order, plus the internal `frame` control output.
  Bash cannot write persistent data. `data` uses only the design5 structure.
  Request output is bounded and returned only to the outer model. The frame
  control output is not visible as a public tool event.
- **C08 — Task and scheduler contract:** `ps` shows active and completed tasks;
  parent cancellation reaches children; protected tasks cannot be killed;
  schedules persist, reload, compute next runs, and follow overlap and missed
  policies; `.sh` and `.txt` targets execute as their task kinds.
- **C09 — Protocol contract:** canonical, native, OpenAI, and VCHP tests pass with
  tool events suppressed where required. Existing SSE replay, cancellation,
  and idempotency behavior is unchanged.
- **C10 — Security contract:** no command reaches the host shell, host filesystem,
  or arbitrary network. Protected graphs and secrets are not exposed through
  tools, events, health, or diagnostics.

---

## 19. Testing Framework

### 19.1 Purpose

The build must show that each subsystem works as the user would expect, not
only that modules compile. Tests use user-visible behavior: prompts sent to a
scripted model, tool outputs, HTTP streams, files in the semantic VFS, stored
data after restart, and task or schedule results.

A test belongs to the build gate only when it:

- Runs through `cargo test` with no external network or external model.
- Uses a temporary store and a scripted model.
- Checks the same contract that the design promises.
- Has strict assertions and no silent skip.
- Fails when the promised behavior is removed.

### 19.2 Build-Time Gate

The required gate is:

```text
cargo test --workspace --all-targets
cargo build -p talkd -p talk-cli
python3 talk/test_contracts.py
python3 talk/test_protocol.py
```

Rules:

- `cargo test --workspace --all-targets` runs every unit, component, and
  black-box test.
- `talk/test_contracts.py` reads `talk/test-contracts.toml` and fails if any
  required contract ID has no matching non-ignored test.
- `talk/test_protocol.py` keeps the existing raw-HTTP smoke check over the
  real `talkd` binary and the canonical, native, OpenAI, and VCHP profiles.
- Required tests must not use `#[ignore]`, `#[should_panic]` without a
  contract check, or a test that only checks a mock call count.
- A test can use a longer timeout for restart or scheduler work, but it must
  wait on an observable condition, not a fixed sleep.
- The gate stops on the first failing test or script.
- The optional interactive TUI check is not part of the build gate. A headless
  adapter test covers its protocol path.

### 19.3 Test Layers

| Layer | Lives in | Uses | Proves |
|---|---|---|---|
| Unit | Module `#[cfg(test)]` | Pure types, parsers, state machines | Rules such as path syntax, transitions, budget math, schedule parsing |
| Component | `talk-pack/tests/` | Real temporary RDF store, Ogham CCR, data service, prompt compiler, testkit | One subsystem behaves correctly without HTTP |
| Black-box server | `talkd/tests/` | Real `talkd` on an ephemeral loopback port, raw HTTP, scripted model | The user sees correct streams, tool calls, errors, and persisted results |
| Process restart | `talkd/tests/` | Start, stop, and start a second server over the same temporary storage | Data, frames, sessions, schedules, and task history survive restart |
| Protocol smoke | `talk/test_protocol.py` | Built `talkd` binary, fake socket model server | The four existing HTTP profiles stay compatible |
| Contract manifest | `talk/test_contracts.py` | `talk/test-contracts.toml`, `cargo test -- --list` | Every promised contract has a real build-time test |

Tests stay inside these layers. A subsystem rule is first tested at its lowest
layer. A user-facing flow gets one black-box test at the server layer. The
same behavior does not need duplicate tests at every layer.

### 19.4 Testkit and Fixtures

Add `talk/crates/talk-testkit` as a test-only library crate. Other crates use
it through `[dev-dependencies]`. It provides:

```text
talk/crates/talk-testkit/src/
├── lib.rs
├── server.rs       # TestServer start/stop, ephemeral port, temp storage
├── fake_llm.rs     # Scripted model replies, tool calls, streaming chunks
├── http.rs         # Raw canonical, native, OpenAI, and VCHP requests
├── events.rs       # Parse SSE, collect events, assert one terminal event
├── store.rs        # Temp RDF/CCR directories and reopen helpers
├── clock.rs        # Controlled time for scheduler and task tests
├── faults.rs       # Injected RDF, persistence, model, and timeout failures
└── snapshot.rs     # Normalized golden files for prompts and events
```

Fixture rules:

- **Scripted model.** The fake model is an in-process or loopback server. A
  test gives it an ordered script of replies. A reply can contain text, one
  or more tool calls including the internal `frame` control, stream delays,
  an error status, a broken stream, or no response. The fake model records
  each request: messages, tool schemas, order, cache mode, model name, and
  limits. Tests assert on that record when the contract is about the prompt.
- **Temporary storage.** Each test gets a fresh temporary directory for RDF
  and CCR. No test reads or writes the project's real `data/` directory.
- **Reopen helper.** A restart test drops the first server, keeps the temp
  directory, starts a second server, and checks the same session, data path,
  frame, or schedule.
- **Controlled clock.** Scheduler tests use a clock that advances on demand.
  A test must not wait for a real cron minute. Manual trigger and missed-run
  checks use the same clock.
- **Fault injection.** The testkit can fail the next RDF commit, fail CCR open,
  return a model HTTP error, close a stream early, hold a task, or expire a
  deadline. The server must show the documented error and must not corrupt
  stored state.
- **Event assertions.** Each stream is checked for event order, exactly one
  terminal event, no tool event where the profile suppresses it, and no secret
  content.
- **Golden files.** Prompt and event snapshots replace IDs, timestamps, temp
  paths, and revision values with stable placeholders before comparison.
  Tests compare semantic sections, not unstable random values.
- **Parallel safety.** Tests never bind a fixed port. They never share a temp
  directory or a global mutable fixture.

### 19.5 Required Behavior Scenarios

Every row below is a required suite. The manifest maps each test name to its
contract ID and behavior name so the build can verify coverage.

#### Data and Learning (C01, C02, C09)

| Scenario | User-visible expectation |
|---|---|
| `C01 data_set_creates_paths` | A valid batch sets values; later reads show the values in their paths. |
| `C01 data_batch_is_atomic` | A batch with one bad item changes nothing and returns the failing index and path. |
| `C01 data_protected_path_denied` | A write to `runtime.*` or `conversation.frames.*` fails and changes nothing. |
| `C01 data_directory_rules` | `set` creates parents, replaces a value, rejects a directory, and `delete` rejects a non-empty directory. |
| `C01 data_value_limits` | Oversized value, too many items, and unknown fields fail with a clear tool error. |
| `C09 data_tool_event_shape` | Canonical stream shows a compact tool summary; OpenAI and VCHP streams show no tool event. |
| `C02 data_survives_restart` | After restart, the same path has the same value and revision. |
| `C01 learning_prompt_guides_save` | The stable prompt contains the learning rules; a scripted model saves a decision through `data` and reads it back in a later turn. |

#### Prompt and Context (C03, C04)

| Scenario | User-visible expectation |
|---|---|
| `C03 stable_prefix_unchanged` | Two turns with no stable change send a byte-identical stable prefix; a topic change changes only the dynamic overlay. |
| `C03 dynamic_overlay_has_live_values` | After `data` changes `conversation.topic` during a turn, the next tool step sees the new topic. |
| `C03 prompt_has_no_unstable_values` | No timestamp, request ID, or revision appears in the stable prefix. |
| `C04 context_compaction_at_threshold` | A long scripted conversation compacts at the configured threshold, keeps the latest user message and tool errors, and continues. |
| `C04 context_hard_limit_fails_closed` | When compaction cannot fit the prompt, the turn fails with `context_too_large` and the fake model receives no oversized request. |
| `C04 context_recall_fold` | A folded original can be read through `/conversation/history/folds/<id>` and matches the removed content. |
| `C04 context_tool_pair_integrity` | Compaction never leaves a tool result without its matching tool call. |
| `C09 client_history_not_rewritten` | A client-history turn uses the supplied history for that turn but does not add old supplied messages to the stored transcript. |

#### Frames (C06)

| Scenario | User-visible expectation |
|---|---|
| `C06 frame_new_goal_sets_active` | A multi-step request creates one active frame and shows its goal, missing items, and next action in the dynamic overlay. |
| `C06 frame_answer_advances` | A user answer updates known/missing/plan and changes the next action; no repeated question is asked. |
| `C06 frame_topic_change_suspends` | An unrelated question suspends the old frame instead of cancelling it; the suspended goal appears through `/conversation/frames`. |
| `C06 frame_resume_restores` | Returning to the suspended goal reactivates it with its known facts and plan intact. |
| `C06 frame_complete_and_cancel_terminal` | Completed and cancelled frames cannot return to active; cancelled durable facts remain readable in the data tree. |
| `C06 frame_invalid_transition_is_safe` | A skipped-status or malformed frame update leaves the previous frame intact and does not fail a valid reply. |
| `C06 frame_control_is_hidden` | The `frame` control output causes no public tool event and no ordinary tool message in the transcript. |
| `C06 frame_survives_restart` | The active frame and suspended stack load after restart before the first inference. |
| `C06 frame_links_task` | A `delegate` frame action creates a `Request` task and records its task ID on the frame. |

#### VFS and Tools (C05, C07)

| Scenario | User-visible expectation |
|---|---|
| `C05 vfs_lsinfo_descriptions_and_caps` | `lsinfo` shows names, types, and descriptions; a large directory ends with the truncation marker. |
| `C05 vfs_cat_and_projection` | `cat` reads a data value, follows the name alias, and returns the generated profile and transcript projections. |
| `C05 vfs_writes_are_denied` | Shell redirection and write commands fail and change no data. |
| `C05 vfs_data_changes_are_visible` | A value changed by `data` appears in the VFS at the mapped path. |
| `C07 tool_list_is_fixed` | The fake model receives `bash`, `data`, `request` in that fixed order, plus the internal `frame` control. |
| `C07 request_delegates_bounded` | A `request` call runs a child task against the selected model profile, returns a clipped result to the outer model only, and records success or a clear failure. |
| `C07 request_depth_limit` | A delegated model cannot call `request` past the configured depth and never receives `data`. |
| `C07 script_interpreter_rules` | A `.sh` task runs allowed read commands, emits task stdout, rejects redirection and forbidden commands, and records a task. |

#### Tasks and Scheduler (C08)

| Scenario | User-visible expectation |
|---|---|
| `C08 ps_and_kill` | `ps` shows active tasks; `kill` cancels a turn, a child request, and a shell task; protected tasks reject kill. |
| `C08 parent_cancel_reaches_children` | Cancelling a turn cancels its request and shell children and discards late output. |
| `C08 schedule_runs_on_controlled_clock` | A cron schedule fires once when the controlled clock reaches its time, creates a task with schedule origin, and records history. |
| `C08 schedule_overlap_and_missed_policy` | Overlap and missed-run policy match config, and a missed run is recorded under the chosen policy. |
| `C08 schedule_survives_restart` | A schedule reloads after restart and computes the next run; a malformed persisted schedule fails boot with its ID. |
| `C08 task_restart_marks_interrupted` | A task that was running at stop becomes `Interrupted` after restart. |

#### Protocol, Client, and Compatibility (C09)

| Scenario | User-visible expectation |
|---|---|
| `C09 canonical_stream_contract` | Canonical responses emit valid ordered events with one terminal event and valid IDs. |
| `C09 native_replay_and_cancel` | Native sessions replay after `Last-Event-ID`, send heartbeats, and cancel by request ID. |
| `C09 openai_vchp_suppress_tools` | OpenAI and VCHP responses contain text events only in their existing shapes. |
| `C09 idempotency_replays_once` | Repeating a turn with the same idempotency key returns the original result and does not run the model twice. |
| `C09 talk_cli_adapter_roundtrip` | The loopback adapter and canonical client complete a turn and cancel active work on disconnect. |
| `C09 healthz_fields` | `/healthz` keeps all existing fields and only adds new optional fields. |

#### Persistence, Restart, and Recovery (C02, C04, C06, C08)

| Scenario | User-visible expectation |
|---|---|
| `C02 full_restart_preserves_state` | Data, frames, sessions, transcripts, schedules, and bounded task history are the same after restart. |
| `C02 ogham_hydrates_from_transcript` | With a persisted CCR store, a session rebuilds its active context and can still recall folded originals. |
| `C02 missing_ccr_entry_is_clear_error` | Recall of a missing fold returns a clear error and does not corrupt the conversation. |

#### Security and Failure Handling (C10)

| Scenario | User-visible expectation |
|---|---|
| `C10 no_host_access` | Bash and script commands cannot reach the host shell, host files, or network; unknown commands and injection syntax fail. |
| `C10 secrets_not_exposed` | Secrets from model config never appear in prompts, events, health, task records, or diagnostics. |
| `C10 protected_data_not_exposed` | RDF queries, VFS reads, and errors do not reveal protected internal metadata or hidden graphs. |
| `C10 rdf_commit_failure_rolls_back` | An injected RDF commit failure leaves old values and revision intact and returns a failure. |
| `C10 strict_frame_failure_reports_persistence` | In strict frame mode, an injected frame write failure fails the turn with `persistence`. |
| `C10 model_errors_and_timeouts` | Model errors, early stream close, and tool timeouts produce one clear terminal event and no partial success. |

### 19.6 Contract Manifest and Traceability

`talk/test-contracts.toml` lists every contract and required test filter:

```toml
[contracts.C01]
name = "data batch contract"
tests = ["data_set_creates_paths", "data_batch_is_atomic", "data_directory_rules"]

[contracts.C06]
name = "frame contract"
tests = ["frame_new_goal_sets_active", "frame_topic_change_suspends", "frame_resume_restores"]

[contracts.C10]
name = "security contract"
tests = ["no_host_access", "secrets_not_exposed", "protected_data_not_exposed"]
```

The manifest includes C01 through C10. `talk/test_contracts.py` runs
`cargo test --workspace --all-targets -- --list --format terse`, checks that
every listed test exists and is not ignored, and fails when any contract list
is empty or a listed test is missing. A contract change in this design must
update the manifest and the matching tests in the same change.

Traceability rules:

- Each contract ID in Section 18 appears in the manifest and in at least one
  behavior scenario.
- A test named for a contract checks that contract. It does not pass when the
  feature is absent.
- Tests use public or plugin faces where possible, so a refactor inside a
  module does not remove the user-visible check.
- A new subsystem or changed promise adds a scenario, a manifest entry, and a
  contract row before it is considered complete.

### 19.7 Test Data and Isolation Rules

- Use small deterministic fixtures: names such as `Mike`, `Aisling`,
  `project.topic`, and a fixed trip-planning frame.
- Never call a real model, real clock, real scheduler service, or the public
  network in a required test.
- Never depend on test order or shared global state.
- Prefer assertions on observable output and stored state over private fields.
- Each test owns its process or server. A restart test uses the same temporary
  storage twice and no other test shares it.
- A failing test message names the contract ID, the input, and the observed
  result. It does not print secrets or full private prompts.
- The build gate treats a missing test, an ignored test, or an empty contract
  list as a failure, not a warning.

### 19.8 Build-Time Evidence

At the end of the gate, the build has all of these:

- Passing unit tests for path rules, frame transitions, budget math, schedule
  parsing, and tool argument validation.
- Passing component tests for data, VFS, prompt compilation, Ogham context,
  frames, tasks, scheduler, and request execution.
- Passing black-box and restart tests through the real `talkd` server for the
  user-visible flows above.
- Zero required tests skipped or ignored.
- A contract report that shows C01 through C10 each covered by named tests.
- The existing protocol smoke check passing for all four HTTP profiles.

A green gate means the documented contracts hold for a user. It does not
prove the optional TUI interaction or a real provider's cache behavior; those
remain outside the required build gate.
