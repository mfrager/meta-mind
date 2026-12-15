# VFS Plugin Architecture — 8-Phase Build Plan

Source: `design/planning/vfs_plugin_architecture.md` plus `plugin_catalog.md`.
Scope: full plugin system plus basic VFS core. Keep hooks for deferred work.

## Phase 1 — Plugin core, contracts, registry

Goal: define the small code API all plugins use.

Build:
- `mm-plugin-core`: `Plugin`, `PluginManifest`, `PluginContext`, `SectionContext`, `PluginHandle`, `PluginError`.
- Manifest fields: `id`, `section`, `version`, `requires`, `optional`, `provides`, `uses`, `subscribes`, `permissions`, `config`.
- `mm-resource-registry`: typed register, find, and release. One owner per binding. Handle owns all its bindings.
- `ResourceContract`: `id`, `version`, face, access, merge mode, scope.
- Merge modes: `Exclusive`, `MultiProvider`, `Pipeline`, `Broadcast`, `SharedState`, `Aggregator`.
- Small catalog IDs only: `runtime.context`, `runtime.scheduler`, `runtime.audit`, `identity.service`, `conversation.history`, `prompt.assemble`, `graph.query`, `graph.mutate`, `memory.store`, `memory.recall`, `memory.policy`, `agent.manage`, `llm.complete`, `llm.embeddings`, `tools.execute`, `capabilities.resolve`, `environment.files`, `environment.exec`, plus 5 broadcast events.

Exit: a test plugin registers and releases a typed face. Two plugins feed one `Aggregator` face. No string lookups in hot paths.

## Phase 2 — Harness graph, config, resolver

Goal: one model for desired state with many file forms.

Build:
- `mm-harness-graph`: typed nodes `Harness`, `Namespace`, `Section`, `Plugin`, `PluginInstance`, `Activation`, `Resource`, `Tool`, `Event`, `Permission`, `Dependency`, `Session`, `Policy`. Edges `HAS_PLUGIN`, `REQUIRES`, `PROVIDES`, `USES`, `REGISTERS`, `SUBSCRIBES_TO`, `HAS_PERMISSION`, `ACTIVATES`, `BELONGS_TO`.
- Three views: config (desired), active (live), audit (append-only).
- Snapshots and revisions. One agent turn uses one snapshot.
- `mm-harness-config`: JSON and YAML plus narrow RDF profile. Same graph both ways. Round trip holds. Reject outside-profile OWL. Do not drop meaning in silence.
- `mm-harness-resolver`: deps, overlays, desired-vs-active diff. Config order: session over persistent over default.

Exit: same config in JSON and Turtle gives same graph. Desired-vs-active diff lists adds and drops.

## Phase 3 — Manager, sections, coordinator, native moves

Goal: run many plugins per power in a safe way. End with two loadable packs: `core` alone, `core` plus `heelo`.

Build:
- `mm-plugin-manager`: find, check, prepare, start, stop, remove. Scopes `Process`, `Persistent`, `Session`, `Dynamic`.
- Start order: build test graph, check names and config, resolve deps, check rights, prepare bindings, start, publish new snapshot at once, retire old bindings.
- Fail keeps old set. Rights cuts act at once. All acts go to audit.
- `SectionCoordinator`: find, choice, chain run, join, shared state, shared events, start and stop order. After resolve, use plain Rust calls.
- Exchange forms: direct call, event, shared state. Depend on contracts, not on fixed plugin IDs.
- Move eight native modules as section members: `identity`, `user`, `conversation`, `memory`, `goals`, `cognition`, `agent`, `capabilities`.
- Split final packs: `core` (basic loop only, no `mm-primitive-*`, no frames) and `heelo` (all `mm-primitive-*` plus eight `*-frame` packs). `heelo` needs `core`. Test `core` alone boots and chats. Test `core` plus `heelo` adds `primitive.*` bindings.
- Keep six face tools as is: `context`, `invoke`, `graph`, `topic.refresh`, `agent`, `system`.
- Frontend link: manifest gains `frontend.components`, `frontend.events`. Backend sends active binding set per session. Frontend mounts `core` parts always, `heelo` parts (`ProcessVisualizer` set, `primitive-process` fold) only when `heelo` bindings are live.

Exit: session start and stop test. `core`-only run has no `primitive.*`. Dynamic add and drop of `heelo` with rollback. Lease drain or cancel on unload.

## Phase 4 — VFS base: ontology, types, builders, store

Goal: define the filesystem as data.

Build:
- `vfs-ontology`, `vfs-graph`, `vfs-types`, `vfs-schema`: VFSO subset. Core classes `Filesystem`, `Namespace`, `Node`, `Directory`, `File`, `Mount`, `Link`, `Alias`, `Entry`, `NodeType`, `AccessPolicy`, `Metadata`, `Snapshot`, `View`. Behavior classes `Provider`, `DataSource`, `ReadOperation`, `WriteOperation`, `ListOperation`, `Template`, `Binding`, `Instance`, `Layer`, `LayerSet`, `ConflictPolicy`, `MetadataProjection`.
- Relations and fields per section 4.3 of the design. SHACL closed rules: one ID per node, one target per entry, one name per dir, write path for writable files, list path for dynamic dirs.
- Named graphs: `ontology`, `types`, `definitions`, `instances`, `templates`, `layers`, `metadata`, `provenance`, `validation`, plus `instance:{id}`.
- `vfs-builder`: `filesystem()`, `directory()`, `file()`, `node_type()`, `provider()`, `template()`, `enumerate()`, `generate()`, `mount()`, `layer()`, `metadata()`, `policy()`, `instantiate()`, `compose()`. Builders make RDF and check it. Definitions have versions and do not change.
- Oxigraph store behind a trait. Turtle for humans. JSON-LD for trade.

Exit: build a small tree from builders. Export and import keeps IDs. Bad defs fail SHACL.

## Phase 5 — Projection, resolve, core providers

Goal: turn graph into paths and bytes.

Build:
- `vfs-projection`, `vfs-namespace`, `vfs-filesystem`: effective index from layers, mounts, entries, provider bindings. Cache and patch by subtree.
- Path resolve one part at a time. Keep node ID and source in open handle. No re-resolve per read.
- `Entry` apart from `Node`. Stable child IDs from source ID plus template ID. Missing source hides path. No data loss.
- Dir acts: `list`, `lookup`, `refresh`, `invalidate`. Targeted `lookup` plus paged or streamed `list`.
- File acts: `read`, `write`, `append`, `stat`, `truncate`, `delete`. Write rules: Replace, Append, Patch, Merge, Command, Transaction. Fixed error set: not found, denied, not supported, bad input, prove fail, backend down, version clash, timeout, too large, source fault.
- First providers: `FilesystemProvider` (rooted, no escape), `MemoryProvider`, `RdfProvider` (narrow reads), `ApplicationProvider`.
- `vfs-cache`: TTL and refresh rules per dynamic dir. Snapshot, live, cached, event-driven modes.

Exit: `/processes/active/1234/status.json` resolves by lookup, not full scan. Missing record hides path. Range read works on one open handle.

## Phase 6 — Templates, layers, metadata, more providers

Goal: reuse trees and mix bindings.

Build:
- `vfs-templates`: multi-root and nested typed templates. Params: required, optional, default, list, map, resource link. Static plus hybrid grow. `TemplateContext` frozen per grow. Fix rules: keep data, fix shape only, replace made content, merge, need manual fix.
- `vfs-layers`: layer holds nodes, entries, templates, sources, metadata, access, mounts, deps, clash rules. Dirs merge by default. Files never merge in silence. Clash modes `Exclusive`, `Priority`, `Merge`, `Overlay`, `Fallback`, `Explicit`. Keep `ConflictPolicy` open for later `Coalesce`.
- Mount is a slot. Layer is a binding. One layer can mount in many slots.
- Rest providers: `TemplateProvider`, `ProcessProvider`, `CommandProvider` (read and list only), `AggregateProvider` (order rules for `AGENTS.md`, `VFS.md`).
- `vfs-metadata`: central `/.vfs/` and local `<dir>/.vfs/` with ten live files: `node.json`, `entries.json`, `layers.json`, `provider.json`, `template.json`, `provenance.json`, `access.json`, `schema.json`, `graph.ttl`, `graph.jsonld`. Same rights checks. Hide secrets and foreign agents. No self loop.

Exit: agent env template grows `agent/`, `memory/`, `processes/`, `commands/`, `workspace/`, `AGENTS.md`. Two layers merge dirs with clear file winner. `.vfs` shows same view as resolver sees.

## Phase 7 — Bashkit, default tree, rights, speed, snapshots

Goal: let shell use the VFS in a safe way.

Build:
- `vfs-bashkit`: map `ls`, `stat`, `cat`, `head`, `tail`, `>`, `>>`, `mkdir`, `touch`, `rm`, `mv`, `cp`, `find`, `grep` to VFS acts. Keep file handles with node ID, source, mode, version, offset. Device nodes `/dev/stdin`, `/dev/stdout`, `/dev/stderr`, `/dev/null`. Reserve `Execute` and `Watch`. Return normal file errors for deferred acts.
- Default agent tree per section 4.12. Memory items per record (`content.md`, `metadata.json`, `provenance.json`). Process items (`status.json`, `command.txt`, `input.json`, `output.json`, `logs/`). Config writes go through service API with proof.
- LLM join layer for `AGENTS.md`, `VFS.md`, `llms.txt` (plus `TOOLS.md`, `MEMORY.md` when needed). Only seen and allowed nodes feed it.
- `vfs-security`: rights from node rule, dir inherit, layer rule, agent ID, call caps. Check on resolve and again before source run. One agent cannot see a new agent's nodes. Writes touch only allowed fields.
- Limits: max entries, file size, template depth and count, source timeout, query cost, walk depth, concurrent calls.
- Structural edits as atomic graph deals: stage, prove, check rights, commit, recompute view, publish version, clear cache.
- `vfs-snapshot`: save layers, membership, template versions, bindings, source versions, config, source revisions. Live bytes stay in backends when revision reads allow it.

Exit: shell script reads and writes test tree. Denied reads fail as denied, not as missing. Snapshot restore shows same tree.

## Phase 8 — Plugin plus VFS join, audit, harden

Goal: run VFS bindings as plugins and lock deferred seams.

Build:
- VFS bindings from plugins: `provides` e.g. `vfs.provider.memory`, `vfs.layer.crm`. Register Rust impl in `apply`. Graph tracks owner per binding. Drop removes that layer binding only.
- Same layered config for VFS: default tree, persistent tweaks, session view.
- Gate VFS use by `environment.files`, `graph.query`, `graph.mutate` rights. Structural posts go to audit.
- Prove `heelo` on/off end to end: with `heelo` off, chat works and HEELO calls fail clean; with `heelo` on, `primitive.*` events flow and `ProcessVisualizer` shows. Frontend hides HEELO parts when bindings are gone.
- Deferred hooks stay clean: core has no `fuser`. Keep `NodeId -> inode` map outside core. Keep `RdfProvider` narrow. Keep `CommandProvider` read-only. Keep `graph.reasoner` and `graph.schema` as narrow checks. Reserve `Execute` and `Watch`. Return `unsupported` or `denied` for deferred use, never a wrong result.
- End-to-end tests: config round trip, session override, dynamic swap with rollback, template grow, layer merge, rights filter, snapshot restore, owner drop.

Exit: remove a VFS plugin and peers stay whole. All deferred calls fail clean. Test set maps to build list in design section 6.
