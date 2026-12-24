# Talk Single-Tool Command Surface and VFS Guides — 5-Phase Plan

Source: the request for this plan, `design/talk2/talk_server_design.md`, and the
current Talk code. AgentVFS reference: <https://agentvfs.org/vfs>.

Goal: make `bash` the only public action tool. Move `data` and `request` into
the safe bash environment as virtual commands. Add `man` pages for every
virtual command. Serve those pages as read-only VFS nodes and reference them
from `lsinfo`. Add AgentVFS-style `VFS.md` guide files. Rewrite the prompts so
they point to `/VFS.md`, then `lsinfo`, then `man`, instead of duplicating
command syntax and paths.

This plan follows the 8-phase Talk server plan. It does not replace it. It
changes the model-facing surface and the documentation that supports it.

---

## Locked Decisions

These decisions apply to all five phases. Do not reopen them without changing
this plan.

### 1. The bash environment stays sandboxed

The "bashkit environment" in this plan is the safe command interpreter in
`talk/crates/talk-pack/src/tools/bash.rs`. It parses commands over the semantic
VFS. It never starts a host shell. It does not use the `vfs-bashkit` test shell
or `mm-runtime-bashkit`.

The model can run only registered virtual commands. Generic shell operators,
redirection, expansion, `cd`, host paths, and write commands such as `echo >`,
`rm`, `mv`, `cp`, and `sed` stay denied. The only command that changes
persistent data is `data`. The only command that delegates work is `request`.

The existing lock tests stay in force. Add new lock tests for the command
registry and the raw JSON dispatch path.

### 2. One command registry is the source of truth

Every virtual command has one entry with:

- name and short description;
- usage and man page reference;
- access kind: read, mutate, or delegate;
- argument mode: tokenized arguments or raw JSON tail;
- maximum input size;
- handler.

The interpreter, `man`, `lsinfo`, `/VFS.md` rendering, and tests read this
registry. Do not keep a second hard-coded command list in the prompt, in
`lsinfo`, or in a guide file.

### 3. Command syntax preserves existing behavior

The two converted commands keep the existing JSON input and output shapes.
Use a raw JSON tail after `--json` so braces, brackets, quotes, `$`, and
escaped newlines are not rewritten by the shell tokenizer or blocked by the
normal read-command syntax check.

```text
data --json {"items":[{"op":"set","path":"user.name","value":"Ada"}]}
request --json {"task":"Compare the two designs","output":"5 bullets"}
```

For these two commands:

- The command name and `--json` must be exact.
- Write the JSON directly after `--json`. Do not wrap it in shell quotes.
- The rest of the line is one JSON value. Reject trailing text, extra
  arguments, raw CR/LF, malformed JSON, and unknown fields.
- The raw tail is passed only to the JSON parser and the existing service. It
  is never evaluated by a shell.
- The per-command size limit replaces the general 512-byte command limit.
  `data` uses `[data].max_batch_bytes` plus a small envelope. `request` uses
  the existing `MAX_REQUEST_JSON_BYTES`.
- `data` calls `DataStore` directly. `request` calls the existing
  `RequestTool`. Do not duplicate validation, limits, task creation, or
  cancellation logic.
- Normal read commands keep the existing tokenizer, syntax checks, and
  512-byte limit.

### 4. Man pages are external files referenced by VFS nodes

Man pages live outside the RDF store and outside persistent data files:

```text
talk/man/<command>.md
```

Use a small Markdown format with conventional sections: NAME, SYNOPSIS,
DESCRIPTION, INPUT, OUTPUT, ERRORS, LIMITS, EXAMPLES, and SEE ALSO.

Each registered command has exactly one VFS node:

```text
/man/<command>
```

The node stores `VfsSource::ManPage(command)`, not the page body. Reading the
node loads the registered external file. `man <command>` resolves the same
node and returns the same text. `cat /man/<command>` also works. Writes are
denied.

The catalog validates at boot that every registered command has a readable
page inside the configured man root. A missing page fails boot and names the
command and file. Model input never becomes a host path.

### 5. `lsinfo` references the manuals

Add optional manual metadata to VFS nodes. When a node has a manual
reference, `lsinfo` shows it on the same line, for example:

```text
/man/data  External command manual (man data)
```

Add `/man/` to the root listing and list each page under `/man`. Root,
`/man`, and related entries such as `/requests` and `/scripts` get short
references to the relevant `man <command>` page. Keep the existing 64-entry
cap and truncation marker. References do not add extra listing entries.

### 6. `VFS.md` files follow the AgentVFS format

Add guide templates under `talk/vfs/` and serve them as read-only VFS nodes:

```text
talk/vfs/VFS.md                         -> /VFS.md
talk/vfs/man/VFS.md                     -> /man/VFS.md
talk/vfs/conversation/frames/VFS.md     -> /conversation/frames/VFS.md
talk/vfs/process/VFS.md                 -> /process/VFS.md
talk/vfs/scheduler/VFS.md               -> /scheduler/VFS.md
talk/vfs/sessions/VFS.md                -> /sessions/VFS.md
talk/vfs/requests/VFS.md                -> /requests/VFS.md
talk/vfs/scripts/VFS.md                 -> /scripts/VFS.md
talk/vfs/runtime/VFS.md                 -> /runtime/VFS.md
```

Each file starts with front matter and a path table, following
<https://agentvfs.org/vfs>:

```markdown
---
name: <name>
description: <description>
---
# Virtual Filesystem

<What this area holds and how to read it.>

| Path | Description |
|---|---|
| `/<path>` | <Description> |
```

`VFS.md` describes data shape and layout. `man` describes commands. They are
separate, matching the AgentVFS guidance to pair `VFS.md` with command
instructions.

Use placeholders for live facts: registered commands, allowed data roots,
visible VFS roots, and enabled runtime views. Render placeholders from the
command registry, config, and current VFS metadata. Do not put secrets,
session content, or mutable user values into a guide. Sort dynamic lists so
rendering is stable.

The root `/VFS.md` is required at boot. Nested guides are optional and used
only where the format or detail changes. The closest `VFS.md` to the path in
use wins; otherwise the agent follows the parent guide.

### 7. The prompt uses a source ladder

The prompt tells the agent to get information in this order:

1. Read `/VFS.md` first. Follow the closest nested `VFS.md` when working in
   that area.
2. Use `lsinfo` for the live contents and descriptions before assuming a path
   exists.
3. Use `man <command>` for command syntax, limits, and errors before using a
   command. Read `man data` before a data write and `man request` before
   delegation.

The prompt does not copy command syntax, JSON examples, allowed-root lists, or
path inventories that already live in the guides and manuals. The stable
prompt stays small and cacheable. The dynamic overlay carries current state
and frame data plus a pointer to `/VFS.md`; it does not inline guide bodies.

### 8. Introduce commands before removing tools

Phases 3 and 4 add the new commands while the old public tools still work.
This gives parity tests a reference and keeps the assistant usable between
phases. Phase 5 removes the public `data` and `request` tool schemas, rewrites
the prompt, and runs the full gate. The hidden `frame` control does not change.

---

## Phase Overview

| Phase | Name | Main result |
|---|---|---|
| 1 | Command registry, `man`, external man pages, and `lsinfo` references | One command registry, `man` command, `/man/<command>` VFS nodes, and lsinfo references |
| 2 | `VFS.md` guide files | Read-only root and nested guides rendered from AgentVFS templates with dynamic facts |
| 3 | `data` becomes a command | `data --json` matches the existing tool and gets a man page and guide coverage |
| 4 | `request` becomes a command | `request --json` matches the existing tool and gets a man page and guide coverage |
| 5 | Prompt review, single-tool cutover, and full gate | Only `bash` is a public tool; prompt uses `/VFS.md` → `lsinfo` → `man`; tests and docs updated |

---

## Rules for All Phases

- Keep the RDF store as the durable source of truth.
- Keep all existing HTTP profiles, session behavior, replay, cancellation, and
  idempotency behavior.
- Add one behavior at its lowest test layer first. Add one end-to-end flow when
  the behavior changes the server surface.
- Use scripted models, temporary storage, and no public network in tests.
- Keep `data` writes atomic and protected-path checks enforced.
- Keep `request` limits, task records, depth checks, and cancellation enforced.
- Never expose host paths, RDF internals, or external page filesystem paths to
  the model.
- Each phase ends with a green compile and focused tests. Phase 5 adds the full
  workspace and protocol gate.
- A command is available to the model only when its handler, man page, VFS
  node, and guide entry exist and its tests pass.

---

## Phase 1 — Command Registry, `man`, External Man Pages, and `lsinfo` References

**Outcome:** The bash environment has a command registry with per-command
metadata. `man` works as a virtual command. Every current command has an
external man page and a read-only VFS node under `/man`. `lsinfo` shows the
manual references and `/man/` appears at the root. `data` and `request` remain
public tools in this phase; their man pages and nodes are added when those
commands are introduced in Phases 3 and 4.

**Depends on:** Current Talk implementation and passing tests.

### 1.1 Work packages

| Package | Files | Work |
|---|---|---|
| VFS config | `talk-pack/src/config.rs`, `config/talk.toml`, config tests | Add optional `[vfs] man_path`, default `talk/man`. Reject unknown keys. Resolve and validate the root at boot. Add the default to the example config and config parser tests. |
| Command registry | `talk-pack/src/tools/commands/mod.rs` (new), `talk-pack/src/tools/bash.rs`, `talk-pack/src/tools/mod.rs` | Add `CommandSpec`, `CommandAccess`, `ArgMode`, input limits, man reference, and handler registration. Register current commands: `ls`, `lsinfo`, `cat`, `head`, `tail`, `stat`, `find`, `grep`, `rdf`, `man`, `ps`, `kill`, and `sched` (the last four per attached faces). Derive the supported-command text and dispatch table from the registry. Keep the deny list and generic syntax checks. |
| Raw argument dispatch | `talk-pack/src/tools/commands/mod.rs`, `tools/bash.rs` | Recognize a registered `ArgMode::RawJson` command by its exact first token before generic shell syntax checks. Require the exact `--json` marker. Validate one JSON value, no trailing text, no raw CR/LF, and the per-command size cap. Pass the unchanged tail to the handler. Keep normal commands on the existing tokenizer path. Do not add `data` or `request` handlers yet. |
| Man catalog | `talk-pack/src/vfs/man.rs` (new), `talk-pack/src/vfs/tree.rs`, `vfs/mod.rs`, `vfs/projections.rs`, `vfs/rdf_view.rs` | Load and validate registered man pages from `man_path`. Reject missing files, directories, unreadable files, and paths outside the root. Add `VfsSource::ManPage(String)`. Register `/man` as a VFS root and add a read-only node `/man/<command>` for each active command. Read content through the catalog. Add `source: external man page` to `rdf explain`. |
| `man` command | `talk-pack/src/tools/commands/mod.rs`, `tools/bash.rs` | Implement `man` with no arguments to list commands and page paths, and `man <command>` to print one page. Reject unknown names and extra arguments. Do not accept arbitrary paths. Clip output with the existing output limit. Point unknown names to `man` for the list. |
| lsinfo manual references | `talk-pack/src/vfs/tree.rs`, `vfs/lsinfo.rs`, `data/tree.rs`, `data/bootstrap.rs` if root descriptions live there | Add `manual: Option<String>` to `VfsNode`. Set it on `/man/<command>` nodes and on entries that directly correspond to a command. Render ` (man <command>)` at the end of the line. Add root description text for `/man` and a pointer from `/` descriptions. Keep the line cap and truncation behavior. |
| External pages | `talk/man/*.md` (new), `talk/README.md` | Author one page for each active command, including `man`, `lsinfo`, and the read commands. Use the common man format. State read-only behavior, limits, errors, and examples. Document the file location and the rule that a page is required for every registered command. |
| Plugin wiring | `talk-pack/src/plugins.rs`, `src/runtime.rs` | Create the man catalog at boot, validate it, and pass it to the VFS and `BashTools`. Fail boot on catalog errors. Keep the current tool schemas unchanged. |

### 1.2 Behavior rules

- The command registry is the only source for supported command names and
  descriptions. Do not add a second list in `lsinfo` or a prompt.
- `/man/<command>` is a reference node. The page text stays in the external
  file and is read on demand; do not copy page bodies into RDF or persistent
  data.
- `man` and `cat /man/<command>` return the same text.
- Every registered command has one page and one node. A coverage test must
  fail when a command is added without both.
- `man` never reads a path supplied by the model. Only the registry selects a
  page file.
- Normal read commands keep their current syntax, denial rules, and 512-byte
  limit. The raw JSON mode is registered for later use and has no handler
  until Phase 3 or Phase 4.
- `lsinfo` output stays within the existing entry cap. Manual references add
  text to existing lines only.

### 1.3 Tests

| Test area | Layer | Required checks |
|---|---|---|
| Registry | Unit | Every active command has a unique name, valid access kind, usage, and man reference. Unsupported names still fail. Normal commands still reject unauthorized writes and shell syntax. |
| Man catalog | Component | Reads `/man/<command>` and `man <command>`; missing page fails boot; path traversal and path-like command names fail; unknown command names fail; external file is not stored in RDF. |
| lsinfo references | Component | Root includes `man/`; `/man` lists pages; lines that carry manual metadata include `(man <command>)`; cap and truncation still work. |
| Safety | Lock test and component | No host process spawn; no `vfs_bashkit`; external path is never returned to the model; writes to `/man` are denied. |
| Regression | Existing tests | Existing read commands and tool order still pass. |

### 1.4 Exit criteria

- `man` and `cat /man/<command>` work for every registered command.
- Boot fails clearly for a missing or invalid page.
- `lsinfo /` and `lsinfo /man` show the manual area and references.
- All Phase 1 tests and existing Talk tests pass.

### 1.5 Risks and controls

- **Path leak through man validation:** use one catalog function with canonical
  root containment. Never accept a model path.
- **Command list drift:** generate supported text, `man` listings, and guide
  command placeholders from the registry.
- **Line cap breakage:** append short references to existing lines and keep the
  line-count tests.

---

## Phase 2 — `VFS.md` Guide Files

**Outcome:** The semantic VFS has a root `/VFS.md` and nested guides where
detail changes. They follow the AgentVFS format, render dynamic facts from the
registry and config, and are read-only. `cat /VFS.md` works. `lsinfo` lists
the guides and uses their front-matter descriptions. The guide path set is an
explicit allowlist, so host paths stay denied.

**Depends on:** Phase 1.

### 2.1 Work packages

| Package | Files | Work |
|---|---|---|
| Guide config and source files | `talk-pack/src/config.rs`, `config/talk.toml`, `talk/vfs/**/VFS.md` (new) | Add optional `[vfs] guides_path`, default `talk/vfs`. Author the required root guide and the nested guides listed in Locked Decisions. Keep each guide short: front matter, purpose, path table, formats that differ in that area, and links to `man` for commands. |
| Front matter and template renderer | `talk-pack/src/vfs/guides.rs` (new) | Parse front matter with required non-empty `name` and `description`. Validate the root guide at boot. Validate nested guides when present. Allow only defined placeholders such as `{{commands}}`, `{{data_roots}}`, `{{vfs_roots}}`, and `{{features}}`. Fail boot on malformed front matter or an unknown placeholder. Render lists in sorted order from trusted runtime metadata. |
| Dynamic guide context | `talk-pack/src/vfs/guides.rs`, `vfs/tree.rs` | Build guide facts from the command registry, config allowed roots, visible VFS roots, and enabled faces. Do not include user values, conversation content, secrets, or external filesystem paths. Do not rebuild the tree from inside guide rendering; pass metadata into the renderer to avoid recursion. |
| Guide VFS nodes | `talk-pack/src/vfs/tree.rs`, `vfs/mod.rs`, `vfs/projections.rs`, `vfs/rdf_view.rs` | Add `VfsSource::Guide(relative_path)`. Insert `/VFS.md` and each configured nested guide as read-only file nodes. Use the front-matter description for the node description. Read and render on access. Deny all writes. Update `rdf explain` to show a guide source. |
| Path allowlist | `talk-pack/src/vfs/tree.rs`, `tools/bash.rs` | Allow `/VFS.md` and registered nested guide paths in known-path checks, without opening general host paths. Keep `..`, host absolute paths, unknown root files, and paths outside the semantic VFS denied. Guide paths are reserved and cannot be created, replaced, or deleted through `data`. |
| lsinfo integration | `talk-pack/src/vfs/tree.rs`, `vfs/lsinfo.rs` | List `VFS.md` at the root and nested guide files with descriptions from front matter. Update the root description to say: read `/VFS.md` first, then use `lsinfo`, then `man`. Preserve entry caps and existing manual references. |
| Dynamic check | `vfs/guides.rs`, `vfs/tree.rs` | Confirm that changing config (for example allowed data roots) or registering a command changes the rendered guide on the next read. Confirm that changing user data never changes guide bodies. |

### 2.2 Behavior rules

- Guide files follow AgentVFS: front matter, `# Virtual Filesystem`, path
  table, and format sections where needed.
- `/VFS.md` is required. A missing root guide fails boot. A malformed nested
  guide fails boot when the file is present.
- The closest `VFS.md` to the path in use wins. The root guide states this and
  points to the nested guides.
- Guides describe shape and navigation. They do not duplicate command manuals;
  they point to `man <command>`.
- Guides carry only trusted runtime shape facts. They never carry live user
  data, session text, secrets, or secret paths.
- `lsinfo` remains authoritative for live entries and descriptions. `/VFS.md`
  says this explicitly.

### 2.3 Tests

| Test area | Layer | Required checks |
|---|---|---|
| Guide format | Unit | Front matter parses; required fields fail when missing; path table is present; unknown placeholders fail; root file is required. |
| Guide nodes | Component | `cat /VFS.md` and nested guide paths work; `lsinfo /` lists `VFS.md` and `man/`; nested guide descriptions come from front matter; writes are denied. |
| Dynamic facts | Component | Adding/configuring allowed roots or commands changes the guide; user data values and conversation text never appear in guides. |
| Path safety | Component | `/VFS.md` works; `/etc/passwd`, `../`, and unregistered root files remain denied; data cannot overwrite a guide. |
| Regression | Existing VFS tests | Existing lsinfo, cat, cap, projection, and security behavior passes. |

### 2.4 Exit criteria

- Root and nested guides render and read correctly.
- Dynamic changes update guide facts without leaking live user data.
- Missing root guide and malformed guides fail boot clearly.
- All Phase 2 tests and existing VFS tests pass.

### 2.5 Risks and controls

- **Guide and tree drift:** render placeholders from the registry and config,
  not from literal lists copied into templates.
- **Recursion during tree build:** pass a prepared metadata context to the
  renderer. Test that reading `/VFS.md` does not call tree building again.
- **Prompt token bloat:** keep guides short and make the prompt point to them
  instead of inlining them.

---

## Phase 3 — Convert `data` to a Virtual Command

**Outcome:** `bash` accepts `data --json <payload>` with the same validation,
atomic batch behavior, output shape, limits, and errors as the `data` tool.
`man data` and `/man/data` exist. `lsinfo` and `/VFS.md` include the command.
The old `data` tool remains available as a compatibility wrapper until Phase
5. Parity tests prove the command and tool call the same handler.

**Depends on:** Phases 1 and 2.

### 3.1 Work packages

| Package | Files | Work |
|---|---|---|
| Shared data command handler | `talk-pack/src/tools/commands/data.rs` (new), `src/tools/data.rs` | Move batch parsing and result formatting into one shared handler. Keep the exact accepted schema: one object with `items[]`; each item has `op` (`set` or `delete`), `path`, and optional `value` for `set`; reject unknown fields and extra top-level fields. Call `DataStore::apply`. Return the same success JSON (`ok`, `results`, `revision`) and failure JSON (`ok`, `error`, `failed_index`, `path`). |
| Raw command registration | `talk-pack/src/tools/commands/mod.rs`, `tools/bash.rs`, `plugins.rs`, `runtime.rs` | Register `data` with `CommandAccess::Mutate`, `ArgMode::RawJson`, and the `man data` reference. Give `BashTools` access to the same `DataStore` face. Set the input cap from `[data].max_batch_bytes` plus a small envelope. Check the deadline. Do not send the payload through tokenization, `check_shell_syntax`, or any process API. |
| Tool compatibility wrapper | `talk-pack/src/tools/data.rs`, `tools/mod.rs` | Keep the old `data` schema and dispatcher entry for now. Make its executor call the shared handler. This wrapper is removed in Phase 5. |
| Redacted summaries | `talk-pack/src/tools/mod.rs`, event tests | Update `tool_command_summary` so a bash `data --json` command reports a compact summary such as `data: N items`. Do not expose stored values in public tool events. Preserve the existing compact summary for the old tool. |
| Man page and references | `talk/man/data.md` (new), `vfs/tree.rs`, `vfs/lsinfo.rs`, `talk/vfs/VFS.md` or templates | Author `man data`: synopsis, JSON input (state that the JSON goes directly after `--json`, without shell quotes), output and error fields, atomic batch rules, allowed roots and limits (state that `lsinfo` and `/VFS.md` provide live roots), examples, and pointers to `cat`/`lsinfo`. Add `/man/data` through the command registry. Ensure lsinfo and guide command placeholders include it. Update related descriptions, such as `/requests`, to point to `man data` or `man request` where useful. |
| Parity and security tests | `talk-pack/tests/commands_data.rs` (new), `tests/data_tool.rs`, `tests/bash_security.rs`, prompt learning test setup | Add table-driven parity checks for success, malformed input, unknown fields, protected roots, value limits, and revision numbers. Test payloads with JSON values containing `;`, `$`, quotes, braces, `|`, and escaped newlines. Confirm no shell action runs. Confirm normal shell writes and redirection stay denied. |

### 3.2 Behavior rules

- `data --json` is one command call and one atomic batch. A failed batch keeps
  the old revision and values, exactly as the tool does.
- `--json` is required. Reject missing `--json`, extra arguments, missing
  payload, two JSON values, trailing text, raw CR/LF, and oversized input before
  calling the store.
- The raw tail is opaque data for JSON parsing. Shell metacharacters inside a
  JSON string are data, not syntax. They must never reach a shell.
- The command is the only mutating virtual command. All other read commands
  stay read-only and keep the generic write denial.
- Both the old tool and the new command produce the same structured result and
  use the same revision changes.
- Public tool events for a `data` command do not include data values.

### 3.3 Tests

| Test area | Layer | Required checks |
|---|---|---|
| Command syntax | Unit/component | Valid payloads; missing marker; extra arguments; trailing text; malformed JSON; newline rejection; input size limit; unknown fields. |
| Parity | Component | The old tool and new command produce the same result for set, delete, batch failure, protected path, and revision checks. |
| Atomicity | Component | Injected store failure leaves old values and revision; no false success. |
| Injection safety | Component | Values containing shell syntax change data without executing anything; redirection and write commands outside `data --json` remain denied. |
| Discovery | Component | `man data`, `cat /man/data`, `lsinfo /man`, and `/VFS.md` list/reference the command; `/man/data` is read-only. |
| Events | Component | Tool summary is compact (`data: N items`) and contains no values. |
| Regression | Existing tests | Existing data store and old data tool tests pass during the compatibility window. |

### 3.4 Exit criteria

- The command matches the tool for all parity cases.
- Atomic failure and protected-path checks still pass.
- Injection and redaction tests pass.
- `man data`, `/man/data`, lsinfo, and `/VFS.md` expose the command correctly.
- All Phase 3 tests and existing tests pass.

### 3.5 Risks and controls

- **Raw JSON becomes a shell bypass:** only the exact registered command uses
  raw mode; no interpreter or process sees the payload; syntax checks remain
  on every other command. Add fuzz-style security cases.
- **Diverging implementations:** the tool wrapper and command call one shared
  handler. Parity tests compare both.
- **Large payload memory or limits:** enforce the configured cap before JSON
  parsing and reuse existing batch limits.
- **Value leakage in events:** summarize before emitting events and test the
  summary string directly.

---

## Phase 4 — Convert `request` to a Virtual Command

**Outcome:** `bash` accepts `request --json <payload>` with the same bounded
delegation behavior as the `request` tool: profile selection, task records,
depth checks, timeout, cancellation, output clipping, and failure codes.
`man request` and `/man/request` exist. `lsinfo` and `/VFS.md` include the
command. The old `request` tool remains available as a compatibility wrapper
until Phase 5.

**Depends on:** Phase 3.

### 4.1 Work packages

| Package | Files | Work |
|---|---|---|
| Shared request command handler | `talk-pack/src/tools/commands/request.rs` (new), `src/tools/request.rs`, `src/tasks/request.rs` | Keep the existing JSON fields (`task`, optional `context`, `output`, `model`) and limits. Parse the raw tail with the same request argument parser. Call `RequestTool` through the same path as the tool, including deadline and task creation. Return the same success text and failure JSON. |
| Raw command registration | `talk-pack/src/tools/commands/mod.rs`, `tools/bash.rs`, `plugins.rs`, `runtime.rs` | Register `request` with `CommandAccess::Delegate`, `ArgMode::RawJson`, and the `man request` reference. Give `BashTools` access to the shared `RequestTool`. Use the existing request JSON size cap. Reject bad markers, extra arguments, trailing text, raw CR/LF, and oversize payloads before starting a task. |
| Tool compatibility wrapper | `talk-pack/src/tools/request.rs`, `tasks/request.rs`, `tools/mod.rs` | Keep the `request` tool schema and dispatcher entry during this phase. Make both entry points share argument parsing and execution. Keep nested-tool behavior working during the transition; Phase 5 updates nested delegation when the public schema is removed. |
| Summaries and events | `talk-pack/src/tools/mod.rs`, event tests | Keep the public summary compact. For bash `request --json`, show only a short clipped task summary, as the old tool did. Do not put context, prompts, model output, or credentials in public events. |
| Man page and references | `talk/man/request.md` (new), `vfs/tree.rs`, `vfs/lsinfo.rs`, guide templates/descriptions | Author `man request`: synopsis, JSON fields, delegation boundary, depth and timeout limits, output shape, errors, examples, and the rule that delegated work cannot speak to the user or change data. Add `/man/request` through the registry. Ensure lsinfo and `/VFS.md` include it. Update `/requests` descriptions to reference the command/manual where useful. |
| Parity, cancellation, and security tests | `talk-pack/tests/commands_request.rs` (new), `tests/request_tool.rs`, `tests/task_cancel.rs`, prompt learning test setup | Compare command and tool results for success, invalid input, profile selection, missing profile, depth limit, timeout, cancellation, output clipping, task records, and failure codes. Use the scripted LLM only; no network. Test that `data` is not available to delegated work and that a delegate cannot escape the depth limit. Test raw JSON strings containing shell characters. |

### 4.2 Behavior rules

- `request --json` is one outer bash call. It creates the same `Request` task
  and obeys the same limits as the old tool. The command is not a direct write
  to persistent data.
- The delegate receives no `data` access and no way to bypass depth limits.
  The model-visible result is clipped exactly as before.
- Raw payload handling follows the same rules as `data --json`.
- A failed or cancelled request records the same task outcome and returns the
  same error shape. Do not report partial success.
- Public summaries and events do not expose request context or result text.
- The old tool remains functional only for the Phase 4 compatibility window.

### 4.3 Tests

| Test area | Layer | Required checks |
|---|---|---|
| Command syntax | Unit/component | Missing marker, extra arguments, trailing text, malformed JSON, raw newline rejection, size limit, unknown fields. |
| Parity | Component | Success, empty output, failure, profile selection, depth limit, and timeout match the old tool's normalized result and task history. |
| Cancellation | Component | Cancelling the turn/task cancels the request command and discards late output. |
| Bounds | Component | Delegated work cannot call `data`, cannot exceed depth, and does not expose secrets in events. |
| Injection safety | Component | Shell metacharacters in task/context strings are data only; no host process starts. |
| Discovery | Component | `man request`, `cat /man/request`, `lsinfo /man`, and `/VFS.md` expose the command correctly; `/man/request` is read-only. |
| Events | Component | Summary is compact and redacted; task event shape is preserved. |
| Regression | Existing tests | Existing `request_tool` tests pass during the compatibility window. |

### 4.4 Exit criteria

- The command matches the tool for all parity, error, limit, task, and cancel
  cases.
- Delegated models cannot access `data` or exceed depth.
- `man request`, `/man/request`, lsinfo, and `/VFS.md` expose the command.
- All Phase 4 tests and existing tests pass.

### 4.5 Risks and controls

- **Blocking work freezes the turn:** reuse `RequestTool` deadlines and task
  cancellation; add cancellation tests through the bash command path.
- **Task double-creation:** the command must call the existing request entry
  point once. Assert one task record per call.
- **Nested delegation breaks at cutover:** prepare a restricted delegated
  executor in this phase and switch it in Phase 5. Test depth and denied
  commands through the final path.
- **Sensitive prompts in logs/events:** use redacted summaries and keep full
  payloads out of public events.

---

## Phase 5 — Prompt Review, Single-Tool Cutover, and Full Gate

**Outcome:** `bash` is the only public action tool. The hidden `frame` control
stays hidden. `data` and `request` are virtual commands with complete manuals,
VFS nodes, lsinfo references, and guide coverage. The prompt is short, clear,
and points to `/VFS.md`, then `lsinfo`, then `man`. The old tool schemas and
wrappers are removed. Documentation, contracts, tests, and the full gate
describe the final system.

**Depends on:** Phases 1 through 4.

### 5.1 Work packages

| Package | Files | Work |
|---|---|---|
| Single-tool cutover | `talk-pack/src/tools/mod.rs`, `src/tools/data.rs`, `src/tools/request.rs`, `src/agent.rs`, `src/plugins.rs`, `src/runtime.rs` | Change `tool_schemas()` to return only `bash`. Set `PUBLIC_TOOL_ORDER` to `["bash"]`. Remove public `data` and `request` schemas from the model request. Remove or make private the old tool wrappers after command parity is proven. Keep the hidden `frame` control in the internal tool list. Unknown legacy tool calls fail clearly; they must not silently succeed. |
| Nested delegation | `talk-pack/src/tasks/request.rs`, `src/tools/mod.rs` | When `request.allow_tools` is true, delegated models receive the `bash` schema and a restricted executor that accepts only the `request --json` command. Reject all other commands, including `data` and read commands. Keep depth, timeout, output, and cancel checks. Update tests for the new path. |
| Prompt rewrite | `talk/prompts/system.md`, `talk-pack/src/prompt/template.rs`, `src/prompt/policy.rs` | Rewrite the six required sections in plain, short prose. Keep identity placeholders. State that `bash` is the only public action tool and give only its JSON shape. State the source ladder: read `/VFS.md` first (closest guide wins), use `lsinfo` for live paths and descriptions, use `man <command>` before command use. For data writes, point to `man data` and keep only the save/no-save decision policy in the prompt. For delegation, point to `man request`. Remove copied command lists, JSON examples, path inventories, and duplicate policy headings. Keep only the policy block that carries behavior not covered by `VFS.md` or `man` (persistent-learning save/no-save). |
| Prompt compiler and overlay | `talk-pack/src/prompt/compiler.rs`, `src/prompt/mod.rs`, `src/prompt/cache.rs`, `talk/crates/talk-pack/tests/prompt_*.rs`, `tests/common/mod.rs` | Remove the hard-coded `PROMPT_VFS_ROOTS` inventory from the dynamic overlay. Replace it with a short pointer to `/VFS.md` and the source ladder. Keep current state and active/suspended frame data dynamic. Do not inline guide or man bodies into the prompt. Keep stable-prefix bytes unchanged when stable inputs do not change. Update section-order and stable-hash tests. |
| Tool events and contracts | `talk-pack/src/tools/mod.rs`, `talkd/tests/tool_event_profiles.rs`, `talkd/tests/turn_integration.rs`, `talk/test-contracts.toml` | Keep compact redacted summaries for bash `data` and `request` commands. Update fixed-tool-list tests to expect `bash` plus the hidden `frame` control. Update the data event-shape test to the bash command event shape while preserving the compact summary contract. Keep OpenAI, VCHP, canonical, and native event behavior unchanged. Update contract names/phases where the surface changed. |
| Docs and examples | `talk/README.md`, `config/talk.toml`, `talk/man/README.md` if needed | Document the single public tool, the bash commands, the `[vfs]` settings, `/VFS.md`, `/man`, and the read order. Show complete examples: `cat /VFS.md`, `lsinfo /`, `man data`, `data --json {"items":[...]}`, `man request`, `request --json {"task":"..."}`. State that the old `data` and `request` tool schemas are gone. |
| Release gate | Test files and scripts | Run the focused tests from Phases 1–4, then the full workspace tests, server/client build, contract checks, and protocol checks listed below. Fix failures; do not skip or weaken tests. |

### 5.2 Prompt design rules

Use these rules when editing the prompt and stable policy:

- The stable prompt is short. It explains identity, behavior, and the source
  ladder. It does not repeat command manuals or live inventories.
- The discovery order is explicit and fixed: `/VFS.md` first, then `lsinfo`,
  then `man <command>`. Say that the closest `VFS.md` wins.
- The `# Tools` section names only the public tool `bash` and its JSON shape.
  It does not list `data` or `request` as tools. It tells the agent to use
  `man` for commands.
- The data section keeps only save/no-save judgment and points to `man data`
  for syntax and limits.
- The delegation section is one short paragraph and points to `man request`.
- The planning section stays light: frames guide behavior, do not dictate
  wording, ask at most one useful question.
- Do not put hard-coded root lists, command lists, or JSON examples in the
  prompt when the registry, `/VFS.md`, lsinfo, or man can provide them.
- Keep the six existing template section headings so existing prompt config and
  validation stay compatible. Remove duplicate prose, not the required heading
  contract.
- Keep stable content free of time, request IDs, revisions, and dynamic values.
- The dynamic overlay contains current state, active/suspended frame state, and
  a pointer to `/VFS.md`. It does not contain guide bodies or man pages.

### 5.3 Behavior rules

- The only public action tool is `bash`. The hidden `frame` control stays
  internal and emits no public tool event or normal tool message.
- Every data write goes through the `data` command. Every delegation goes
  through the `request` command. Other virtual commands stay read-only.
- One bash tool call can run one virtual command. `max_tool_calls` counts bash
  calls as before. A `request` command still creates its internal `Request`
  task without adding a public tool call.
- A delegated model with tools enabled can call only `request --json` through
  a restricted bash executor. It cannot call `data` or read commands.
- The model can discover everything it needs through `/VFS.md`, lsinfo, and
  man. If a guide and a manual disagree, the manual describes command behavior
  and `/VFS.md` plus lsinfo describe filesystem contents. Fix the generator,
  not the prompt.
- Existing HTTP profiles, tool-event suppression, replay, cancellation, and
  idempotency do not change. Only the public tool list and prompt text change.

### 5.4 Tests and final checks

| Test area | Layer | Required checks |
|---|---|---|
| Public surface | Unit/black box | `tool_schemas()` and model requests expose only `bash` plus the hidden `frame` control. Legacy `data`/`request` tool calls fail clearly. |
| Prompt | Component | Required sections parse; prompt contains the ordered `/VFS.md` → `lsinfo` → `man` references; prompt does not contain copied data/request JSON schemas, command lists, or VFS root lists; duplicate policy prose is gone; stable hash stays stable across turns and topic changes only affect dynamic state. |
| End-to-end model flow | Component/black box | Scripted model reads `cat /VFS.md`, `lsinfo /`, `man data`, saves with `data --json`, reads it with `cat`, and completes one turn. A second flow reads `man request` and runs `request --json` with a scripted profile. |
| Learning flow | Component | Update `learning_prompt_guides_save` to use `bash` with `data --json`; the value is saved and read back on a later turn. |
| Nested delegation | Component | Delegated model with `allow_tools = true` can call only `request --json`; `data`, read commands, and over-depth calls fail. |
| Events and protocols | Black box | Data and request command events use compact redacted summaries; OpenAI/VCHP suppress tool events; canonical/native behavior is unchanged; all protocol scripts pass. |
| Safety | Component + lock test | No host process spawn; no `vfs_bashkit`; raw JSON never reaches a shell; host paths and writes stay denied; manuals and guides stay read-only. |
| Full gate | Workspace | `cargo test --workspace --all-targets`; `cargo build -p talkd -p talk-cli`; `python3 talk/test_contracts.py`; `python3 talk/test_protocol.py`. |

### 5.5 Exit criteria

- `bash` is the only public tool schema. The hidden `frame` control is hidden.
- `data --json` and `request --json` pass all parity, limit, security, task,
  cancellation, and event tests.
- `man data`, `man request`, `/man/*`, lsinfo references, nested `VFS.md`
  guides, and `/VFS.md` are present and tested.
- The prompt is streamlined and contains the ordered source references without
  copied syntax or inventories.
- All docs, config examples, and contract tests describe the final surface.
- The full gate passes with no skipped required tests.

### 5.6 Risks and controls

- **Prompt still teaches old tools:** add assertions that the prompt does not
  mention `data` or `request` as tools and does not copy their JSON examples.
  Update the scripted learning flow to use the command surface.
- **Delegated models lose or gain too much access:** use a dedicated restricted
  executor for delegated bash calls. Test allowed and denied commands,
  including `data`, read commands, and over-depth requests.
- **Command surface is discoverable only by reading files:** keep man, lsinfo,
  and `/VFS.md` generated from one registry and test coverage on every build.
- **Contract drift:** update `tool_event_profiles`, integration tests, and
  contract names in the same phase. Do not remove a test to make the cutover
  pass; change it to assert the new surface.
- **Cache churn:** keep guide/man bodies out of the stable prompt. Render them
  on read. Verify stable-prefix snapshot tests after every prompt edit.
- **Large phase with several cutovers:** do the schema removal and nested
  delegation first, then the prompt rewrite, then the event/contract cleanup.
  Keep each sub-step compiling and run its focused tests before the full gate.
