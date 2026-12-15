# Plugin Build List

Source: `vfs_plugin_architecture.md` sections 3.9 to 3.11, `plugin_catalog.md`, `vfs_plugin_implementation_plan.md`.

This file lists code packs that load as plugins, not sections.
Sections are link points. Packs are code.

## Final loadable libraries — 2

### 1. `core` — basic agent loop only

Runs alone. No HEELO acts. No `primitive.*` events.

Holds the eight moved native modules as section members:

- `identity`
- `user`
- `conversation`
- `memory`
- `goals`
- `cognition`
- `agent`
- `capabilities`

Serves plain bindings: `runtime.context`, `runtime.scheduler`, `runtime.audit`, `identity.service`, `conversation.history`, `prompt.assemble`, `agent.manage`, `llm.complete`, `llm.embeddings`, `tools.execute` (plain path), `capabilities.resolve`, `environment.files`, `environment.exec`.

Frontend parts always on:

- `components/chat/chat-pane.tsx`
- `components/chat/transcript-view.tsx`
- `components/chat/composer`
- `components/agentstream/agentstream-pane.tsx`

### 2. `heelo` — HEELO primitive pack

Needs `core`. When active, it makes the HEELO primitive free.

Holds:

- `mm-primitive-core`
- `mm-primitive-registry`
- `mm-primitive-discovery`
- `mm-primitive-messaging`
- `mm-primitive-verify`
- `mm-primitive-runtime`
- eight `*-frame` packs: agent, tool, code, math, knowledge, dev, navigation, harness

Adds bindings: `graph.query`, `graph.mutate`, `memory.store`, `memory.recall` (model-driven paths), and `primitive.*` events (COMPOSE, EXECUTE, VERIFY, VALIDATE).

With `heelo` off, these calls fail as `denied` or `unsupported`. The loop stays whole.

Frontend parts mount only when `heelo` bindings are live:

- `components/primitive/process-visualizer.tsx`
- `components/primitive/action-graph-visualizer.tsx`
- `components/primitive/action-log-table.tsx`
- `components/primitive/selection-detail.tsx`
- `lib/primitive/process.ts` fold
- `lib/wire/agentstream.ts` `primitive.*` types
- `lib/transcript/reducer.ts` `primitive-process` item

Rule: no `heelo` bindings means no HEELO cards. Saved views with old `primitive.*` data show a plain note, not a broken card.

## VFS backends — 8 providers

Phase 5 builds these first:

- `FilesystemProvider`
- `MemoryProvider`
- `RdfProvider`
- `ApplicationProvider`

Phase 6 adds these:

- `TemplateProvider`
- `ProcessProvider`
- `CommandProvider`
- `AggregateProvider`

These are backends. Plugins expose them as bindings with form `vfs.provider.<name>` or `vfs.layer.<name>`.

## VFS binding examples — 2

Phase 8 names these as examples:

- `vfs.provider.memory`
- `vfs.layer.crm`

## Note

No other plugin IDs are fixed. Pick one plugin per power, or many plugins per power. Keep the contract IDs from `plugin_catalog.md`. Manifest field `frontend.components` links each backend binding to its UI parts.
