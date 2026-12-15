# Unified Design: Full Plugin Architecture + Basic Dynamic VFS

## 1. Goal and scope

This design covers two systems in one runtime:

- Full plugin architecture. Build all of it now.
- Basic dynamic VFS. Build core now. Keep hooks so the full VFS can be added later.

No step plan is in this file. This file describes the end state for this scope.

Sources: `design/plugin_arch/plugin_design1.md`, `design/plugin_arch/plugin_design2.md` and `design/dynamic_vfs/dynamic_vfs_design1.md`, `dynamic_vfs_design2.md`, `dynamic_vfs_design3.md`.

## 2. Design principles

- Graph describes composition. Code implements behavior.
- One canonical model per system. Many serializations allowed.
- Paths are projections. Stable URIs are identity.
- RDF describes the filesystem. Backends own content.
- Bashkit sees files. It does not see RDF, OWL, templates, or providers.
- Plugins are plain Rust components. They do not edit the harness graph directly.
- Desired state is separate from active state.

## 3. Full plugin architecture

### 3.1 Layers

```
Config files -> Config compiler -> Harness graph -> Plugin manager -> Resource registry -> Runtime
```

- Config layer loads default, persistent, and session overrides. It accepts JSON, YAML, RDF, OWL.
- Harness graph is the canonical desired state.
- Plugin manager resolves, activates, and retires plugins.
- Resource registry holds live typed services, tools, events, capabilities.
- Runtime is the existing agent runtime, substrate, environment, Agentstream.

### 3.2 One canonical config model

JSON, YAML, and RDF/OWL compile to the same typed graph. No format has special runtime behavior.

- JSON/YAML parse to the canonical graph.
- RDF/Turtle parses to the same graph through a restricted Harness Configuration Profile.
- Both forms validate against one schema.
- Both forms export from the graph.
- Round trip must hold: JSON -> graph -> RDF -> graph gives the same graph, and reverse.

The profile rejects unsupported OWL constructs. It does not silently drop meaning. Full knowledge-graph data can live outside the profile.

Core config fields: harness id and version, section id, plugin id, package, version, enabled flag, scope, requires, optional, provides, uses, subscribes, permissions, config values.

### 3.3 Harness graph

Typed Rust graph. Not raw triples at runtime.

Node kinds: Harness, Plugin, PluginInstance, Activation, Service, Tool, Event, EventHandler, Capability, Configuration, Permission, Dependency, Resource, Session, Policy.

Edge kinds include: HAS_PLUGIN, REQUIRES, PROVIDES, REGISTERS, SUBSCRIBES_TO, HAS_PERMISSION, ACTIVATES, BELONGS_TO, INVOKES, READS, WRITES.

Three views:

- Configuration graph: desired state.
- Active graph: what is running now. Only the manager writes it.
- Audit graph: append-only record of changes, actor, result, revision.

The graph supports immutable snapshots. One agent turn uses one registry snapshot.

### 3.4 Plugin code API with sections

A section groups plugins in one functional domain. Many plugins can serve one coordinated resource. Each plugin declares needs and bindings.

```rust
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> PluginManifest;
    fn apply(&self, ctx: &PluginContext, section: &SectionContext) -> Result<PluginHandle, PluginError>;
}

pub struct PluginManifest {
    pub id: PluginId,
    pub section: SectionId,
    pub version: Version,
    pub requires: Vec<ResourceRequirement>,
    pub optional: Vec<ResourceRequirement>,
    pub provides: Vec<ResourceDeclaration>,
    pub uses: Vec<ResourceUse>,
    pub subscribes: Vec<EventId>,
    pub permissions: Vec<Permission>,
}

pub struct PluginContext {
    pub runtime: RuntimeContext,
    pub resources: ResourceResolver,
    pub events: EventBus,
    pub config: PluginConfig,
    pub permissions: PermissionContext,
}

pub struct SectionContext {
    pub id: SectionId,
    pub resources: ResourceResolver,
    pub events: EventBus,
    pub coordinator: SectionCoordinator,
}
```

Fields:

- `requires` lists resources that must exist for activation.
- `optional` lists resources used when present.
- `provides` lists resources made free for others.
- `uses` says how the plugin touches a resource: read, write, invoke, subscribe, schedule. Two plugins can need the same resource with distinct access.
- `ctx` gives runtime-wide resources. `section` gives domain resources plus coordination acts.
- A plugin does not need to know who supplies a resource: core, own section, or other section.

Rules:

- Manager injects dependencies before it calls `apply`.
- `apply` returns a `PluginHandle`. The manager owns the handle.
- The handle owns all registrations: services, tools, event subscriptions, tasks, timers.
- A plugin cannot remove resources owned by another plugin.
- Direct plugin-to-plugin use is barred. Plugins depend on resource contracts, not on fixed plugin IDs.
- Unload waits for call leases to drain or cancels by policy. Reuse ABI quiescence and safe unload.
- Builder composes definitions. Activation is a separate manager act:

```rust
HarnessBuilder::new().plugin(GraphPlugin).plugin(MemoryPlugin).build()
```

### 3.5 Sections, contracts, coordinator

Each resource has a contract with interface, version, access modes, scope, and merge mode.

```rust
ResourceContract {
    id: "memory.recall",
    version: "1.0",
    interface: MemoryRetriever,
    access: [Read, Invoke],
    composition: Aggregator,
    scope: Session,
}
```

Merge modes:

- `Exclusive`: one active source.
- `MultiProvider`: many sources serve the same contract.
- `Pipeline`: sources run in fixed order.
- `Broadcast`: all receivers get the event.
- `SharedState`: many plugins touch one state face.
- `Aggregator`: many results join to one result.

The section coordinator owns merge, choice, and order. It gives:

- Resource find and resolve.
- Source choice and send.
- Shared event lists.
- Shared state faces.
- Chain run.
- Result join.
- Start and stop order.

Example: `memory.recall(query)` fans out to graph, vector, episodic sources, then joins, drops dups, ranks, and returns one set. After resolve, plain Rust calls serve hot paths. The coordinator need not sit in each call.

Exchange forms:

- Direct call: one plugin calls a typed face from a peer (for example consolidation calls graph recall).
- Event: one plugin posts `memory.stored`; peers catch it (for example vector store builds an embedding).
- Shared state: many plugins touch one logic state (for example one identity and source model).

Graph form: section membership, needs, bindings, and merge rules live apart. YAML and JSON state the same links as RDF. The resolver builds the registry and coordinator from them.

### 3.6 Small coordinated catalog

One ID per power. Ops are calls, not IDs. Many plugins can feed one ID through the merge mode.

- Runtime section: `runtime.context` (SharedState), `runtime.scheduler` (Exclusive), `runtime.audit` (Exclusive write, Broadcast read). Drop `runtime.session/clock/config/lifecycle/cancellation/execution`. They are fields or calls on `runtime.context` and `runtime.scheduler`.
- Identity section: `identity.service` (Exclusive). Drop `user.profile/preferences/permissions/tenant`. They are data on the identity face with own rights checks.
- Conversation section: `conversation.history` (Aggregator). Drop `conversation.service/append/tail/topic`. They are calls or args: append, tail, limit.
- Prompt section: `prompt.assemble` (Aggregator). Drop `context.assembler/window/evidence`. They are calls or args: limit, proof.
- Graph section: `graph.query` (Aggregator), `graph.mutate` (Pipeline: check -> write -> index). Drop `graph.service/transaction/namespace/reasoner/provenance/embedding/index/schema`. They are args or pipeline stages. Keep `graph.schema` as part of mutate check, not a apart ID.
- Memory section: `memory.store` (Broadcast to many stores), `memory.recall` (Aggregator), `memory.policy` (SharedState). Drop `memory.service/associate`. Associate is a recall rank rule. Example bindings: graph store, vector store, episodic store feed recall; consolidation consumes recall and scheduler.
- Agent section: `agent.manage` (Pipeline: make -> send -> watch -> stop). Drop `agent.registry/create/submit/inspect/steer/interrupt/execution/coordination/policy`. Registry is discovery. The rest are calls on manage.
- Model section: `llm.complete` (Aggregator with route), `llm.embeddings` (MultiProvider). Drop `llm.service/registry/routing/streaming/tokens/structured/tools`. Route, stream, token count are call flags.
- Tools section: `tools.execute` (Pipeline: prove -> allow -> run), `capabilities.resolve` (Aggregator). Drop `tools.registry/register/policy/validation`, `capabilities.registry/describe`. Register is a manager act. Prove and allow are pipeline stages.
- Environment section: `environment.files` (routed Exclusive per mount), `environment.exec` (Pipeline). Drop `environment.service/bash/process/container/network/secrets/artifacts`. They are backends or call flags behind exec and files, gated by rights.
- Events (all Broadcast): `session.lifecycle`, `plugin.lifecycle`, `tool.lifecycle`, `agent.lifecycle`, `data.changed`. These five replace the 17 fine events. The prior names map as values: started/ending/ended, loading/loaded/unloading/unloaded/failed, registered/executed, stored, changed.

Keep the six substrate-facing tools unchanged: `context`, `invoke`, `graph`, `topic.refresh`, `agent`, `system`. Plugins feed the substrate. The substrate controls model exposure.

Migrate the eight existing native modules to this API as section members, not as apart services: `identity`, `user`, `conversation`, `memory`, `goals`, `cognition`, `agent`, `capabilities`.

### 3.7 Ownership and permission

Each contract has one typed face and one access rule. Many sources can serve it under the merge mode. Services enforce tenant, session, and op checks on each call. Holding a handle does not grant full rights.

### 3.8 Scopes and lifecycle

Scopes: Process, Persistent, Session, Dynamic.

Lifecycle: DISCOVER -> VALIDATE -> RESOLVE -> PREPARE -> ACTIVATE -> ACTIVE -> DEACTIVATE -> DISPOSE.

Config precedence: session overrides -> persistent -> default. A session never mutates persistent config by changing its own set. A session can use a process plugin without owning its life.

Dynamic change is transactional:

1. Build candidate graph.
2. Validate identity and config.
3. Resolve deps.
4. Check permissions.
5. Prepare registrations.
6. Activate.
7. Publish new registry snapshot atomically.
8. Retire old version and free resources.

Failure keeps the old active set. Denials and permission cuts apply at once. All changes append to the audit graph.

### 3.9 Plugin crates

- `mm-plugin-core`: trait, manifest, context, handle, contracts.
- `mm-plugin-manager`: discovery, activation, leases, teardown.
- `mm-resource-registry`: typed registration and lookup.
- `mm-harness-graph`: canonical model, revisions, snapshots.
- `mm-harness-config`: JSON/YAML and RDF import/export, validation.
- `mm-harness-resolver`: deps, overlays, desired-vs-active diff.

Reuse: `mm-plugin-abi`, `mm-sharedlib`, `mm-substrate`, `mm-context`, `mm-agent-runtime`, `mm-agentstream`, `mm-runtime-environment`. Native ABI stays the load boundary. An ABI adapter exposes the same Plugin semantics.

### 3.10 Final code libraries: core vs heelo

The end state has two loadable code packs. Both are plugins. Config picks one or both.

- `core` library: basic agent loop only. It runs chat turns with no HEELO acts. It serves `runtime.context`, `runtime.scheduler`, `runtime.audit`, `identity.service`, `conversation.history`, `prompt.assemble`, `agent.manage`, `llm.complete`, `llm.embeddings`, `tools.execute` (plain prove -> allow -> run), `capabilities.resolve`, `environment.files`, `environment.exec`. It has no COMPOSE, no VERIFY, no frames, no `primitive.*` events.
- `heelo` library: HEELO primitive pack. When active, it makes the HEELO primitive free. It holds `mm-primitive-core`, `mm-primitive-registry`, `mm-primitive-discovery`, `mm-primitive-messaging`, `mm-primitive-verify`, `mm-primitive-runtime` plus the eight `*-frame` packs (agent, tool, code, math, knowledge, dev, navigation, harness). It feeds `graph.query`, `graph.mutate`, `memory.store`, `memory.recall`, `tools.execute` (model-driven path), and emits `primitive.*` events.

Rules:

- `core` can run alone. The agent works without HEELO.
- `heelo` needs `core`. It adds bindings. It does not replace the loop.
- Drop `heelo` to hide HEELO. The loop stays whole. Calls to HEELO bindings fail as `denied` or `unsupported`, never with a wrong result.
- Add `heelo` to show HEELO. The manager resolves deps, starts frames, and publishes one new snapshot at once.

### 3.11 Frontend binding

Some UI parts link to backend plugins. They show only when their backend binding is active.

- Each plugin manifest can name frontend parts: `frontend.components`, `frontend.events`, `frontend.routes`. Example: `heelo` names `ProcessVisualizer` and `primitive.*` events.
- The backend publishes the active binding set per session. The frontend reads it and mounts or hides linked parts.
- `core` links: `ChatPane`, `TranscriptView`, `Composer`, `agentstream-pane`. These stay on in both modes.
- `heelo` links: `components/primitive/process-visualizer.tsx`, `action-graph-visualizer.tsx`, `action-log-table.tsx`, `selection-detail.tsx`, plus `lib/primitive/process.ts` fold, `lib/wire/agentstream.ts` `primitive.*` types, `lib/transcript/reducer.ts` `primitive-process` item. The chat shows one `ProcessVisualizer` card per turn only when `heelo` is active and the turn has `primitive.*` records.
- When `heelo` is off, the frontend hides HEELO cards and blocks HEELO sends. It does not break chat. It shows a plain note if a saved view asks for missing `primitive.*` data.

## 4. Basic dynamic VFS

### 4.1 Core idea

The filesystem is a projection of a graph, not a store of files. RDF defines nodes, relations, providers, templates, layers, policies. Backends own bytes.

Two models:

- Definition graph: what should exist and how to make it.
- Effective namespace: what one agent sees now.

### 4.2 Node model

Base `VFSNode` with stable URI such as `urn:vfs:node:...`, name, type, parent or entry link, provider binding, template origin, layer origin, access policy, metadata config.

Node kinds in this basic design:

- `StaticDirectory`: explicit children.
- `DynamicDirectory`: children from a provider with list plus targeted lookup.
- `StaticFile`: physical file, embedded content, or snapshot.
- `DynamicFile`: content made on read.
- `ManagedFile`: readable and writable with a clear write policy.
- `Link/Alias`: alternate path or redirect.
- `MetadataDirectory`: exposes `.vfs` views.

Directory membership uses `vfs:Entry` separate from `vfs:Node`. One node can appear in many places with local name, visibility, and layer tag.

Node capabilities: Read, Write, Append, List, Stat, Create, Delete. Watch and Execute exist as reserved flags but have minimal support in basic scope (see section 6).

### 4.3 Basic ontology (VFSO subset)

Namespaces: `vfs`, `vfsp`, `vfstpl`, `vfsl`, `vfsm`, plus `rdf`, `rdfs`, `owl`, `xsd`, `dcterms`, `prov`, `acl`, `sh`.

Core classes: `vfs:Filesystem`, `vfs:Namespace`, `vfs:Node`, `vfs:Directory`, `vfs:File`, `vfs:Mount`, `vfs:Link`, `vfs:Alias`, `vfs:Entry`, `vfs:NodeType`, `vfs:AccessPolicy`, `vfs:Metadata`, `vfs:Snapshot`, `vfs:View`.

Behavior classes: `vfsp:Provider`, `vfsp:DataSource`, `vfsp:ReadOperation`, `vfsp:WriteOperation`, `vfsp:ListOperation`, `vfstpl:Template`, `vfstpl:Parameter`, `vfstpl:Binding`, `vfstpl:Instance`, `vfsl:Layer`, `vfsl:LayerSet`, `vfsl:ConflictPolicy`, `vfsm:MetadataProjection`.

Core relations: `hasRoot`, `contains`, `parent`, `hasEntry`, `entryNode`, `hasMount`, `targets`, `hasType`, `hasProvider`, `hasDataSource`, `hasReadOperation`, `hasWriteOperation`, `hasListOperation`, `hasTemplate`, `hasLayer`, `hasMetadata`, `hasAccessPolicy`.

Datatype fields: `name`, `mediaType`, `readable`, `writable`, `executable`, `dynamic`, `visible`, `cacheTTL`, `createdAt`, `modifiedAt`, `version`.

OWL defines hierarchy and relations. SHACL enforces closed rules: one identity per node, one target per entry, unique names per directory, writable file needs a write path, dynamic directory needs a list path.

Named graphs: `urn:vfs:ontology`, `urn:vfs:types`, `urn:vfs:definitions`, `urn:vfs:instances`, `urn:vfs:templates`, `urn:vfs:layers`, `urn:vfs:metadata`, `urn:vfs:provenance`, `urn:vfs:validation`, plus `urn:vfs:instance:{id}` per runtime.

### 4.4 Rust VFS types

`Vfs`, `VfsInstance`, `NodeId`, `NodePath`, `Node`, `Directory`, `File`, `Entry`, `NodeType`, `Provider`, `DataSource`, `Operation`, `Template`, `TemplateInstance`, `Layer`, `LayerSet`, `MetadataConfig`, `AccessPolicy`, `VfsContext`.

Builders: `filesystem()`, `directory()`, `file()`, `node_type()`, `provider()`, `template()`, `enumerate()`, `generate()`, `mount()`, `layer()`, `metadata()`, `policy()`, `instantiate()`, `compose()`. Builders compile to RDF and validate. Definitions are versioned and immutable. Instances reconcile by policy.

Crates: `vfs-ontology`, `vfs-graph`, `vfs-types`, `vfs-schema`, `vfs-builder`, `vfs-projection`, `vfs-namespace`, `vfs-templates`, `vfs-layers`, `vfs-providers`, `vfs-filesystem`, `vfs-metadata`, `vfs-security`, `vfs-cache`, `vfs-snapshot`, `vfs-bashkit`. Core never depends on FUSE or CLI crates.

### 4.5 Projection and path resolution

Projection builds the effective namespace from active layers, mounts, static entries, and provider registrations.

Resolve one path part at a time against the effective index. Example: `/processes/active/1234/status.json` resolves root, then `processes`, then dynamic `active` by lookup for `1234`, then file by template. Keep node id and provider in the open handle. Do not re-resolve path on each read.

Effective index is a cached view, not a second source of truth. Changes to one layer recompute only affected subtrees.

### 4.6 Provider model

One common contract for all backends.

File ops: `read(ctx, node, range)`, `write(ctx, node, content)`, `append(ctx, node, content)`, `stat(ctx, node)`, `truncate(ctx, node, size)`, `delete(ctx, node)`.

Directory ops: `list(ctx, dir)`, `lookup(ctx, dir, name)`, `refresh(ctx, dir)`, `invalidate(ctx, dir)`. Support targeted lookup and paged or streamed list. Do not force full scan for one file.

Basic provider set:

- `FilesystemProvider`: rooted physical files. Rejects escape, traversal, and bad symlinks.
- `MemoryProvider`: agent memory and runtime state.
- `RdfProvider`: simple Oxigraph-backed reads and queries.
- `ApplicationProvider`: internal service calls.
- `TemplateProvider`: rendered docs and generated text.
- `ProcessProvider`: status, input, output, logs, limited controls.
- `CommandProvider`: registry listing and descriptions.
- `AggregateProvider`: merge sources with order rules (used for `AGENTS.md`, `VFS.md`).

Read forms: direct access, query serialize (JSON/YAML/CSV/text), computed function, template render, aggregate merge. Reads may stream. One open handle gives one consistent read view unless the provider opts into live stream.

Write policies: Replace, Append, Patch, Merge, Command, Transaction. Validate and check rights before backend write. Support version tokens for safe retry. Map errors to a fixed set: not found, denied, unsupported, bad input, validation fail, backend down, version conflict, timeout, too large, provider fault.

### 4.7 Dynamic enumeration rules

Each dynamic directory declares source, optional query, record-to-node map, child template, cache and refresh rules, visibility and error policy.

Derive child node IDs from source id plus template id. Keep IDs stable across lists. A missing source record hides the path. It does not delete backend data.

### 4.8 Basic templates

A template defines reusable subtree: roots, params, nodes, nested dirs, dynamic enumeration hooks, provider bindings, policies, metadata.

Support in basic scope:

- Multi-root template (for example agent env with `agent/`, `memory/`, `processes/`, `commands/`, `workspace/`, `AGENTS.md`).
- Nested templates with typed params: required, optional, default, list, map, resource ref.
- Static plus hybrid expansion. Stable shape builds once. Live leaves resolve on access or list.
- `TemplateContext`: filesystem id, agent id, app id, workspace id, layer set, parent id, source record, bindings, rights, caps. Frozen per expansion.
- Reconciliation flags: preserve data, update shape only, replace made content, merge, need manual fix. Never wipe user data on template update.

### 4.9 Basic layers

A layer holds nodes, entries, templates, providers, metadata and access rules, mount rules, deps, conflict rules. It has id, version, priority, provenance.

Composition merges dirs by default. Files never merge by silence. Conflicts use: `Exclusive`, `Priority`, `Merge` (dirs), `Overlay`, `Fallback`, `Explicit`. Composition builds an effective graph view with mount, precedence, merge, shadow, provider choice, visibility, metadata inherit. Cache it and update in part.

Mount is an attach point. Layer is a content binding. One layer can mount in many places with many contexts.

### 4.10 Basic metadata

Per-node `MetadataConfig`: Disabled, Local, Recursive. Root can allow recursive. Sensitive nodes opt out.

Expose central `/.vfs/` and local `<dir>/.vfs/` with: `node.json`, `entries.json`, `layers.json`, `provider.json`, `template.json`, `provenance.json`, `access.json`, `schema.json`, `graph.ttl`, `graph.jsonld`. All made live from graph plus effective view. Mark `.vfs` as system projection with no self recursion. Same access checks as normal files. Hide secrets, creds, other agents, hidden layers.

### 4.11 Bashkit adapter

Maps shell acts to VFS acts: `ls`->list, `stat`->stat, `cat`/`head`/`tail`->read or range read, `>`->write, `>>`->append, `mkdir`->create dir, `touch`->create or touch, `rm`->delete, `mv`->move, `cp`->read+create/write, `find`->walk, `grep`->read+search.

Unsupported acts return normal file errors. File handles keep node id, provider, context, mode, snapshot or version, offset, provider state.

Include `/dev/stdin`, `/dev/stdout`, `/dev/stderr`, `/dev/null` by a device provider.

### 4.12 Default agent tree

```
/agent/identity.json, configuration.json, status.json, capabilities.json
/memory/working/, long-term/, episodic/, semantic/, conversations/, index.json
/processes/active/, history/, current.json
/commands/available/, installed/, registry.json
/tools/available/, schemas/
/workspace/files/, projects/, artifacts/
/applications/
/AGENTS.md, /VFS.md, /llms.txt
```

Memory items use per-record template: `{id}/content.md, metadata.json, provenance.json`. Process items use: `status.json, command.txt, input.json, output.json, logs/`. Config writes validate by schema and go through service API.

LLM docs (`AGENTS.md`, `VFS.md`, `llms.txt`, plus `TOOLS.md`, `MEMORY.md` if needed) come from an independent aggregation layer with order and source rules. Generator sees only visible and allowed nodes.

### 4.13 Security, cache, mutation

Rights combine node policy, dir inherit, layer policy, agent id, and call caps. Check on resolve and again before provider run. Isolate agents by instance graph plus query scope plus cap set. Writes touch only allowed fields through provider logic.

Limits: max entries, max file size, max template depth and count, provider timeout, query budget, max walk depth, max concurrent provider calls.

Structural edits (nodes, layers, templates, bindings) are atomic graph transactions: stage, validate, check rights, commit, recompute affected view, publish version, clear caches.

Content edits use provider transactions where present, with optimistic version tokens. No shared deal across Oxigraph and outside backends. Use staged acts with retry-safe ids and clear states: prepared, validated, applied, committed, failed, compensated.

Snapshots record layers, membership, template versions and bindings, provider versions, config, source revisions. Live bytes need not copy if the source revision is stored. Providers that can should support revision reads.

Storage: Oxigraph with named graphs behind a store trait. Turtle for humans, JSON-LD for exchange. Export supports full filesystem, one layer, one template tree, one node closure, one namespace snapshot with stable IDs.

## 5. Plugin and VFS integration

- VFS providers, layers, templates, and command entries can come from plugins. A plugin `provides` e.g. `vfs.provider.memory` or `vfs.layer.crm` and registers the Rust impl in `apply`.
- Harness graph tracks which plugin owns which VFS binding. Removing that plugin removes its layer bindings without harming other layers. Provenance on each node and entry makes this safe.
- VFS config can live in the same layered config as plugins: default tree, persistent tweaks, session view.
- VFS access uses plugin identity and permission checks. `environment.files`, `graph.query`, and `graph.mutate` rights gate provider use.
- Audit graph records VFS structural publishes caused by plugin acts.

## 6. Build list for this design

Build all of section 3 (full plugin system).

Build this VFS core from section 4:

- VFSO core classes, relations, fields, named graphs, SHACL closed rules.
- Typed builders, definitions vs instances, versioned templates and layers.
- Projection engine, effective index, path resolver, file and dir handles.
- Explicit entries plus one dynamic provider per directory (query or code provider).
- `list` plus targeted `lookup`, paged/streaming list, stable derived IDs.
- File read/write/append/stat/truncate/delete with policies Replace, Append, Patch, Merge, Command, Transaction.
- Basic eight providers plus aggregate merge.
- Multi-root and nested typed templates, static plus hybrid expansion, reconciliation flags.
- Layer merge for dirs, explicit file conflict rules, mount vs layer split, dep check.
- Central and local `.vfs` with the ten files named above, with rights filtering.
- Bashkit adapter for common shell acts, device nodes, error mapping.
- Default agent tree and LLM aggregation layer.
- Capability checks, agent isolation, limits, atomic structural edits, provider-level content deals, snapshots by revision.
- Oxigraph store trait, Turtle plus JSON-LD, export set.

## 7. Deferred elements with hooks

Do not build these now. Keep the hooks named here so they fit later without rework.

- FUSE adapter, inode registry, mount manager, kernel cache control, UID/GID maps, `allow_other`, multi-mount views, `vfslinux` ontology module. Hook: keep core free of `fuser`. Add later as a thin adapter over the same VFS ops. Reserve `NodeId -> inode` map outside core.
- Full `/rdf` dataset projection: `datasets/`, `graphs/`, `resources/by-id`, `by-class`, `ontology/classes`, `ontology/properties`, `quads/`, search result dirs, `.rdf` meta. Hook: keep `RdfProvider` narrow now. Add `rdf-projection`, term alias registry (`RdfTermId`), and dataset contexts later.
- Virtual CLI apps: `rdf`, `graph`, `dataset`, `sparql`, `owl`, `shacl`, `prefixes`, `rdf-export` as VFS executables. Hook: keep `CommandProvider` read-only listing now. Reserve `Execute` capability and command registry for later CLI binding.
- OWL reasoning, full SHACL suite, materialized vs inferred split, saved SPARQL plus update. Hook: keep `graph.reasoner` and `graph.schema` interfaces stubbed behind the provider trait. Only simple validation now.
- Full-text and vector search indexes, saved query dirs. Hook: provider `list` stays query-backed. Add index providers later without changing enumeration contract.
- Rich file Watch streams, POSIX locks, mmap, xattrs, symlink full form, atomic rename across backends. Hook: reserve op flags. Return `unsupported` now.
- Advanced layer merge: `Coalesce` multi-result merge, cross-layer transactions, deep provenance browser. Hook: keep `ConflictPolicy` enum open for new variants.
- Multi-agent shared mounts with per-mount views and Linux namespaces. Hook: `VfsView` and `Snapshot` types exist now but only one Bashkit view is active.
- Sensor, schema.org, SOSA, VoID full maps and RDF/XML export. Hook: ontology allows subclassing. Add maps later.

Any use of a deferred item must fail with `unsupported` or `denied`, not with a wrong result.
