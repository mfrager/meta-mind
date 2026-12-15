# Plugin System and VFS System — Interface and Builder Guide

This guide covers two systems. Part I covers the Plugin System. Part II covers the VFS System. Each system has its own crates. The join crate links them. Read the part you need. Use the recipes to build.

---

# Part I — Plugin System

## What the Plugin System does

The Plugin System runs many plugins per power. It loads code packs. It checks deps. It starts them in order. It stops them clean. It keeps one live set. It audits each act.

The system has two final packs. `core` runs the basic loop. `heelo` adds the HEELO primitive. `core` runs alone. `heelo` needs `core`.

## Crates

Six crates form the system. `mm-plugin-core` defines the API. `mm-resource-registry` holds live faces. `mm-harness-graph` holds the typed model. `mm-harness-config` parses file forms. `mm-harness-resolver` merges and orders. `mm-plugin-manager` runs the lifecycle.

VFS crates stay apart. The join crate `vfs-plugin` links the two. The guard crate `vfs-deferred` holds boundary checks.

## Core API

A plugin is a plain Rust struct. It implements the `Plugin` trait. The trait has two methods. `manifest` describes needs and bindings. `apply` returns a handle.

```rust
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> PluginManifest;
    fn apply(&self, ctx: &PluginContext, section: &SectionContext) -> Result<PluginHandle, PluginError>;
}
```

`PluginManifest` holds id, section, version, requires, optional, provides, uses, subscribes, permissions, frontend parts, config, scope, and enabled flag. `requires` lists must-have resources. `optional` lists nice-to-have resources. `provides` lists made bindings. `uses` says how the plugin touches a resource. `subscribes` lists events. `permissions` lists rights. `frontend` names mounted UI parts.

`PluginContext` carries config. `SectionContext` carries the section id. `PluginHandle` owns contracts and close hooks. The manager owns the handle. The handle owns all registrations. No plugin removes peer bindings.

`validate_manifest` checks ids. It rejects unknown resources. It rejects unknown events. Call it at discover time.

## Contracts

`ResourceContract` defines one power. It holds id, version, face name, access, merge mode, and scope. Face name is docs only. Hot paths use typed getters. They never use the string.

Access modes are read, write, invoke, subscribe, and schedule. Scopes are process, persistent, session, and dynamic. Merge modes decide how many sources serve one id. Exclusive allows one source. MultiProvider allows many. Pipeline runs in fixed order. Broadcast sends to all receivers. SharedState shares one face. Aggregator joins many results into one.

The catalog fixes ids. Examples are `runtime.context`, `identity.service`, `conversation.history`, `prompt.assemble`, `memory.recall`, `agent.manage`, `llm.complete`, `tools.execute`, and `environment.files`. Events are `session.lifecycle`, `plugin.lifecycle`, `tool.lifecycle`, `agent.lifecycle`, and `data.changed`.

## Registry

`Registry` holds live typed faces. It keys by contract id. It stores type-erased Arcs. Typed getters cast back. Hot paths hold `Arc<T>`. They skip string maps.

Use `register_typed` to add one face. It enforces Exclusive at once. Other modes allow many sources. Use `get_one_typed` for Exclusive. Use `get_all_typed` for Aggregator and MultiProvider. Use `owners_of` to list owners. Use `contracts_for` to list contracts. Use `release_owner` to drop one owner. The manager calls release on retire. Peers stay whole.

```rust
let mut reg = Registry::new();
reg.register_typed(owner, contract, Arc::new(Recall { tag: "g".into() })).unwrap();
let one = reg.get_one_typed::<Recall>(&id).unwrap();
reg.release_owner(&owner);
```

String ids may appear in config and resolve. Hot paths must use typed getters. This rule keeps dispatch fast.

## Harness graph

`HarnessGraph` is the typed model. Nodes name forms. Forms are harness, namespace, section, plugin, instance, activation, resource, tool, event, permission, dependency, session, and policy. Edges name links. Links are has plugin, requires, provides, uses, registers, subscribes to, has permission, activates, and belongs to.

Three views split use. Config view holds wish state. Active view holds live state. Audit view holds append-only acts. Only the manager writes the active view. One agent turn pins one snapshot.

Use `add_node` to add one node. It rejects duplicate ids. Use `add_edge` to link nodes. Both ends must exist. Use `nodes_of_kind` and `edges_of_kind` for queries. Use `snapshot` to pin state. Use `same_shape` to compare shape without revision. `AuditLog::push` appends one act with detail. The log never edits. It never drops.

## Config forms

One model has three file forms. Forms are JSON, YAML, and narrow Turtle. Same input gives the same graph. `FileConfig` holds harness plus plugin entries. Each entry holds id, section, version, requires, provides, uses, subscribes, permissions, enabled, and config.

Use `parse_json` and `parse_yaml` to read. Use `to_json` and `to_yaml` to write. Output stays sorted. Round trip must hold.

Turtle uses a narrow profile. One subject per plugin. Allowed predicates are fixed. `owl:` fails as outside profile. Unknown `mm:` predicates fail as lost meaning. Nothing drops in silence.

Use `to_graph` to build a typed graph. Use `from_graph` to build config back. JSON and Turtle must give the same shape.

## Resolver

The resolver merges and orders. `overlay` merges one config over a base. Over wins on flags and values. `overlay_all` merges default, persistent, and session. Session wins.

`resolve_start_order` orders starts. Providers start first. It maps provides to plugins. It maps requires to provider names. It sorts with Kahn sort. Names stay sorted for stable output. Missing providers fail. Cycles fail.

`diff_desired_active` diffs wish versus live. It lists adds and drops. It respects the enabled flag. Phase 2 keeps changed empty. Phase 3 owns the live change.

## Manager

`Manager` runs the lifecycle. Steps are discover, check, resolve, prepare, start, publish, and retire. Change is a deal. Fail keeps the old set.

Use `discover` to add one pack. It validates the manifest. It audits the find. Use `grant` and `revoke` for rights. Use `session_start` and `session_stop` for sessions. Use `apply_config` for the full deal. It builds a test graph first. It never touches live state before checks pass. It checks rights. It resolves order. It starts adds in dep order. It registers each binding. Exclusive clash rolls back the deal. It drains leases on drops. It releases owners. It publishes one snapshot at once.

```rust
let mut m = Manager::new();
m.grant_all(&["environment.files:read"]);
m.discover_all(core_pack()).unwrap();
m.apply_config(&core_config()).unwrap();
m.session_start("s1");
```

Use `live_plugins` to list live ids. Use `owners_of` to list owners of one contract. Use `active_bindings` for the frontend set. It holds bindings, components, and events. `has_primitive` tests for `primitive.*`. Use `active_graph` for the live graph. Use `audit_acts` and `audit_len` for audit. Use `call_acquire` and `call_release` to mark live calls. Unload drains or cancels leases.

Six face tools stay fixed. Names are `context`, `invoke`, `graph`, `topic.refresh`, `agent`, and `system`. Plugins feed them. Plugins never replace them.

## Sections and coordinator

A section groups one power. Many plugins can feed one id. The coordinator owns merge, choice, and order. It offers find, choice, chain run, join, shared state, shared events, and start order. After resolve, plain Rust calls serve hot paths. The coordinator need not sit in each call.

Depend on contracts. Never depend on fixed plugin ids. Direct plugin to plugin use is barred. Exchange forms are direct call, event, and shared state.

## Packs and frontend link

Two packs load through the same API. `core_pack` holds twelve native plugins. It serves the basic loop. It has no `primitive.*`. `heelo_pack` adds the primitive runtime and frames. It serves `graph.query`, `graph.mutate`, `memory` paths, and `primitive.*` events.

Manifests name frontend parts. `core` links chat pane, transcript view, composer, and agentstream pane. `heelo` links process visualizer set, primitive fold, wire types, and transcript item. The backend sends the live set per session. The frontend mounts `core` parts always. It mounts `heelo` parts only when heelo bindings are live.

---

# Part II — VFS System

## What the VFS System does

VFS treats the filesystem as a projection. RDF defines the shape. Backends own the bytes. Code builds a frozen definition. Code then builds a live index. The index serves paths. Providers serve content. Templates grow trees. Layers mix bindings. Rights gate each act.

Three stages stay apart. Definition is frozen data. Effective index is a cached view. Provider bytes are live state. Changes to one layer patch one subtree. No full rebuild happens per read.

Core never depends on FUSE. The inode map lives outside core. This split keeps the hot path small.

## Base types

`NodeId` wraps a stable string. IDs look like `urn:vfs:node:demo:agent-1`. IDs never change after compose. `NodeKind` names the form. A dir can be static or dynamic. A file stores writable state and media type. A mount points at a target. A link points at a target. An alias points at a target.

`Node` holds id, kind, name, readable, visible, and version. Identity is the id alone. Name can repeat in many dirs. `Entry` links a parent to a target. It holds id, parent, name, target, and layer. Entry stays apart from node. One node can appear in many places. Each place has its own name and layer tag.

`DefSet` holds nodes, entries, write paths, and list paths. Write paths mark writable files. List paths mark dynamic dirs. Closed rules check this set at compose time.

## Builder

Start with `filesystem`. It makes a root dir named `/`. It returns a `Builder`. The builder collects nodes and links. Call `root` to get the root id. All trees hang under root.

```rust
let mut b = vfs_builder::filesystem("demo");
let root = b.root();
let agent = b.directory(&root, "agent", false).unwrap();
let cfg = b.file(&root, "config.json", "application/json", true).unwrap();
b.generate(&cfg, "write");
let live = b.directory(&root, "processes", true).unwrap();
b.enumerate(&live, "process-source");
let def = b.compose().unwrap();
```

Use `directory` for a dir. Pass parent id and name. Set dynamic true for backend-backed dirs. Use `file` for a file. Pass media type. Set writable true for managed files. Each call adds one entry under the parent. Each call returns the new node id.

Use `enumerate` to give a dynamic dir its list path. Compose fails without this path. Use `generate` to give a node its write path. Writable files need this path. Compose fails without this path.

Use `node_type` to name a node type. Use `provider` to bind a backend id and kind. Use `template` to name a reusable template. Use `layer` to add a content binding with priority. Use `metadata` to set the metadata rule. Use `policy` to set the access rule. Use `mount` to attach a mount slot at a path. Use `instantiate` to plan one template grow. It returns an `Instance` with its own graph name.

Call `compose` last. It checks closed rules. It freezes the set. Frozen sets never change. New versions make new sets. Compose also builds RDF quads. Three rules can fail compose. Writable files need a write path. Dynamic dirs need a list path. Names must stay unique per dir.

Export with `to_turtle` for humans. Export with `to_jsonld` for trade. Import with `import_turtle` or `import_jsonld`. Import keeps every id. The round trip preserves nodes and entries.

## Projection index

Build the index from one frozen definition. The index holds nodes plus child maps. Children stay sorted by name. Version starts at one.

```rust
let index = vfs_projection::EffectiveIndex::build(&def);
```

Use `root` to get the root id. Use `node` to fetch one node. Use `children_of` for static children. Use `lookup_child` for targeted find. Targeted find scans one dir only. It never scans the full tree.

Use `patch_subtree` to swap one subtree. Pass parent id, new entries, and new nodes. It bumps version. It records subtree version. Use `remove_entry` to drop one child by name. Use `invalidate_subtree` to clear one cached view. Next read rebuilds that view. Use `subtree_version` to read the mark.

The code keeps `Entry` apart from `Node` here too. The map key is parent id. The value is a sorted entry list. This shape makes lookup cheap. It also makes patch local.

## Resolver

`Resolver` walks paths one part at a time. Each step is one lookup. Static entries win first. Dynamic records fill gaps. Missing sources hide the path. Hiding never deletes backend data.

Bind a dynamic dir first. Give source, template, keys, and files. Keys name live records. Files name template leaves.

```rust
let mut r = Resolver::new(EffectiveIndex::build(&def));
r.add_dynamic(&active_id, DynamicBinding {
    source: "proc-src".into(),
    template: "proc-tpl".into(),
    keys: vec!["1234".into()],
    files: vec![("status.json".into(), "application/json".into())],
});
let hit = r.resolve("/processes/active/1234/status.json").unwrap();
```

`resolve` returns a `Resolved` value. It holds node plus source name. Static nodes report source `static`. Made records report their backend source. Use `child_names` for list views. It joins static names and dynamic keys. It also adds template files under made records.

Use `child_id` to make stable ids. It joins source, template, and key. Same inputs give same id. The form is `urn:vfs:node:dyn:{source}:{template}:{key}`. Stable ids keep caches valid across lists.

## Filesystem

`Filesystem` binds the index and the backends. It resolves paths. It keeps backend choice. It keeps caches. It counts resolves for tests.

```rust
let mut fs = vfs_filesystem::Filesystem::new(index);
fs.register_provider(mem.clone());
fs.bind_provider(&note_id, "proc-src");
fs.add_dynamic(&active_id, binding);
fs.set_cache(&active_id, vfs_cache::CacheMode::Cached, 1000);
```

Use `register_provider` to add one backend binding. Use `bind_provider` to say which backend serves one static node. Use `add_dynamic` to bind one dynamic dir. Use `set_cache` to set one dir rule. Modes are snapshot, live, cached, and event-driven.

Use `lookup` for targeted find. It uses lookups only. It never forces a full scan. Use `list` for child names. It takes offset, limit, and now in millis. It pages results. Use `refresh` to clear one dir view. Use `invalidate` to clear one cache entry.

Use `open` to open one file. It resolves once. It returns an `OpenHandle`. The handle keeps node id, source, version, offset, and mode. Use `read` through the handle. Reads move the offset. Reads never re-resolve. This choice makes range reads cheap.

```rust
let mut h = fs.open("/processes/active/1234/status.json", OpenMode::Read).unwrap();
let a = fs.read(&mut h, Some(9)).unwrap();
let b = fs.read(&mut h, Some(100)).unwrap();
```

Use `write` with a `WriteRule`. Rules are replace, append, patch, merge, command, and transaction. Use `append` for `>>` style writes. Use `stat` for size and type. Use `truncate` to cut or grow a file. Use `delete` to drop a file. Delete drops backend bytes. It also detaches the static entry. Missing records hide instead. Hiding keeps backend data whole.

Errors use `VfsError`. The set is fixed. It covers not found, denied, unsupported, bad input, prove fail, backend down, version clash, timeout, too large, and source fault. Code maps each fault to one case. Callers match on the case.

## Providers

`Provider` is the common backend trait. It defines `id`, `lookup`, `list`, `read`, `write`, and `remove`. Defaults return `Unsupported`. Backends opt into what they serve. No backend returns a wrong act.

Eight backends exist now. Each backend counts lookups and lists. Tests use these counts to prove targeted access.

`FilesystemProvider` serves rooted files. Bind each node id to a path under root. It rejects `..`. It rejects escapes. It rejects bad child names. Reads cap at 16 MB. Writes support replace and append. Lists sort by name.

`MemoryProvider` serves process memory. Use `put` to store one file body with a version mark. Use `add_child` to add one child under a dir. Reads support ranges. Writes bump the version. Missing keys miss.

`RdfProvider` serves narrow reads. It holds a `VfsGraph`. Reads return subject quads as text lines. Missing subjects miss. Writes stay unsupported by design.

`ApplicationProvider` serves plain key bindings. Use `publish` to add one binding body. Lookup maps names to file nodes. List returns all bindings sorted.

`TemplateProvider` serves rendered docs. Use `publish` to add one doc. Reads serve markdown bytes. Lists serve names sorted. Writes stay unsupported.

`ProcessProvider` serves process state. Use `put_record` to store one process id with files. Lookup finds process dirs and record files. List shows ids or files. Reads use `pid/file` ids. Writes stay unsupported.

`CommandProvider` serves command help. Use `register` to add one command. Reads serve help text. Lists serve names. Writes and removes stay unsupported.

`AggregateProvider` merges sources. Use `add_source` to add one source. Earlier sources win each name. Lookup tries sources in order. List joins names without dups. Reads try each source and skip not-found. This backend serves join docs like `AGENTS.md` and `VFS.md`.

A common recipe builds process state. It uses memory plus a dynamic binding plus a filesystem handle. It adds a record node and a status file. It binds the dir. It resolves the deep path. Lookup proves no list call ran.

## Templates

`TemplateDef` defines one reusable subtree. It holds id, version, roots, dirs, files, nested uses, and params. `TemplateFile` holds path, media type, body, user flag, and merge flag. A set body means static. An empty body means hybrid. Hybrid leaves land on access. `TemplateDir` holds path and dynamic flag. `NestedUse` grows another template at a path with its own params.

Params use `ParamKind`. Required must exist. Optional may miss. WithDefault may fall back. List must be an array. Map must be an object. ResourceLink must name a resource.

Freeze values with `TemplateContext::new`. It checks each param. Missing required fails. Bad link fails. Bad list or map fails. The context never changes after `new`. This freeze keeps grows stable.

Grow with `grow`. Pass def, context, and registry. Nested grows get their own frozen values. Depth caps at eight. Paths stay sorted and unique.

```rust
let def = vfs_templates::agent_env_template();
let ctx = TemplateContext::new(&def, BTreeMap::from([
    ("agent".to_string(), serde_json::json!("a1")),
])).unwrap();
let tree = vfs_templates::grow(&def, &ctx, &BTreeMap::new()).unwrap();
```

The standard agent template grows six roots. Roots are `agent`, `memory`, `processes`, `commands`, `workspace`, and `AGENTS.md`. Static leaves fill `{{name}}` marks from context. Unknown marks stay as-is. The `AGENTS.md` leaf is hybrid. It is not live at grow time. It lands on access or list.

Plan updates with `reconcile`. It compares an old tree and a new def. It returns one `FixAct` per path. Rules are keep data, fix shape only, replace made content, merge, and need manual fix. User data never drops in silence. Dropped paths need a manual choice. Merge marks join files like `AGENTS.md`.

## Layers

`LayerContent` holds one binding. It holds id, version, priority, nodes, entries, mounts, deps, and clash rule. Higher priority wins file clashes. Use `LayerContent::new` to start. Push nodes, entries, mounts, and deps by hand.

`MountSlot` holds slot plus layer. One layer can fill many slots. `LayerSet` holds bindings sorted by priority. Use `add` to add one binding. It sorts by priority. Use `ids` to list bindings. Use `mounts` to list all slots. Use `slots_for` to list slots of one binding.

Compose with `compose`. Pass explicit winners for explicit mode. Deps must exist or compose fails. Dirs join by default. Files get one winner each. Clash modes are exclusive, priority, merge, overlay, fallback, and explicit. Exclusive fails loud on clash. Explicit needs a winner map. Priority, merge, overlay, and fallback pick the top priority. The enum stays open for later coalesce.

```rust
let mut set = LayerSet::new();
set.add(base);
set.add(custom);
let view = set.compose(&BTreeMap::new()).unwrap();
let win = view.files.get("/AGENTS.md").unwrap();
```

`ComposedView` holds dirs and files. Dirs map dir path to child names. Files map file path to a `FileWin`. Each win holds layer plus node. Paths derive from entries per layer. Root is `/`. Children land under dir paths. Bare dirs still show.

## Metadata

Every dir exposes a `.vfs` view. Central `/.vfs/` covers root. Local `<dir>/.vfs/` covers that dir. Ten files serve each view. Names are `node.json`, `entries.json`, `layers.json`, `provider.json`, `template.json`, `provenance.json`, `access.json`, `schema.json`, `graph.ttl`, and `graph.jsonld`.

Use `is_meta_path` to test a view path. Use `meta_dir_of` to find the owning dir. It returns `None` for `.vfs` inside `.vfs`. This rule stops self loops. Use `meta_file_of` to get the file name.

Build context with `context_for`. Pass index, dir id, entries, layers, and facts. The context pulls node id and name from the same index the resolver sees. This keeps `.vfs` aligned with resolve results.

Render with `render`. Pass context, rights, dir, and file. Rights run first. Hidden paths miss. Denied paths fail loud. Unknown files miss. JSON files encode facts. Turtle and JSON-LD return graph text. Use `Rights` to list hidden and denied prefixes. Hidden wins over denied.

## Cache

`Cache` stores one value with one rule. Caller passes time as millis. Tests stay fixed with no clock. Modes are snapshot, live, cached, and event-driven. Snapshot freezes once. Live always fetches. Cached stores until TTL passes. Event-driven stores until `invalidate`.

Use `get` with now and a fetch closure. It fetches only when the rule says so. It counts fetches for tests. Use `invalidate` to clear the value. Use `fetches` and `is_fresh` in tests.

Set one rule per dynamic dir in `Filesystem::set_cache`. Lists then reuse cached names. Refresh clears the view. Next list refetches.

## Security

`RightsStore` holds node rules, parents, layer rules, owners, and caps. `NodeRule` holds optional read and write flags. Empty fields inherit from the parent dir. `LayerRule` applies when no node rule sets a value. Owners mark agent subtrees. Caps grant call rights per agent.

Use `set_parent` to link a node to its parent. Use `set_rule` to set one node rule. Use `add_layer` to add one layer rule. Use `set_owner` to mark one subtree root. Use `grant` to give one cap to one agent.

Check with `check_resolve` at resolve time. Check again with `check_source` before the source runs. Both use the same logic. Hidden-from-other-agent reads miss. Same-agent denied reads fail loud. Writes need the write flag. `check_fields` limits writes to allowed fields. Unknown fields fail as denied.

`Limits` caps calls and trees. Defaults allow 10k entries, 16 MB files, depth 8 templates, 256 templates, walk depth 32, 128 calls, cost 10k, and 5s timeout. Use `check_entries`, `check_file`, `check_template`, and `check_run`. Map faults with `to_vfs`. Size faults map to too large. Time faults map to timeout. Other faults map to bad input.

Apply structural edits with `commit_edit`. Pass rights, agent, staged edit, path set, and version. It needs a non-empty proof. It checks write rights for adds and drops. It then commits all at once. It bumps version. Empty proof fails before any change. This gives atomic shape edits.

## Snapshots

`LiveView` holds the live shape. Fields are layers, membership, template versions, bindings, source versions, config, revisions, and version. `Snapshot` stores the same fields as plain data. It derives JSON traits for trade or disk.

Use `Snapshots::save` with id, live view, and proof. Proof must be non-empty. Use `restore` to swap all fields at once. Live backend bytes stay where they are. Only the view swaps. Use `ids` to list saves. Use `to_json` and `from_json` for trade. Errors are unknown id and missing proof. They map to `VfsError` not found and prove fail.

## Shell

`Shell` wraps one `Filesystem` with one memory backend. Build it with seed paths. It makes dirs as needed. It stores each file body in memory. It binds each file to memory.

```rust
let mut sh = Shell::new(vec![
    ("/agent/status.json".into(), br#"{"state":"run"}"#.to_vec()),
]);
let kids = sh.ls("/agent").unwrap();
let body = sh.cat("/agent/status.json").unwrap();
```

Use `ls` for list. Use `stat` for size and type. Use `cat` for full read. Use `head` and `tail` for line ranges. Use `write_truncate` for `>` writes. Use `append` for `>>` writes. Use `mkdir` to prove a parent dir. Use `touch` to seed an empty file when the parent exists. Use `rm` to delete. Use `mv` to move bytes then drop source. It proves target parent first. Use `cp` to copy bytes. Use `find` to walk names to a depth. Use `grep` to keep matching lines.

Handles mirror open files. Use `open` to hold a file. It returns a handle id. Use `read_handle` with a length. Reads move the offset. Use `close` to drop the handle. Bad handles fail as bad input.

Devices work in memory. `/dev/null` drops writes and reads empty. `/dev/stdin` reads fed input. `/dev/stdout` and `/dev/stderr` store writes for tests. `execute` and `watch` stay reserved. They return a reserved error. They never run.

## Plugin join

`VfsBinding` names one backend binding. Provider bindings serve bytes. Layer bindings serve one subtree. Use `VfsBinding::provider` with binding id and plugin id. Use `VfsBinding::layer` with binding id, plugin id, and slot. Slots are mount paths like `/apps/crm`.

`OwnerGraph` tracks owners. It wraps a `HarnessGraph` plus a binding map. Register in `apply`. Drop on unload. `register` rejects duplicate bindings. It creates plugin and resource nodes as needed. It adds one `REGISTERS` edge. `drop_plugin` removes owned bindings. It rebuilds edges from kept bindings. Peers stay whole. `owner_of`, `bindings_of`, and `all_bindings` query the map. Sorted output keeps tests stable. The code reuses harness node kinds and edge kinds. No second graph type exists.

`VfsConfigLayers` holds default, persistent, and session configs. Each layer is a `FileConfig`. `parse_layer` parses one JSON layer. `merged` calls `overlay_all` from the resolver. Session wins. `merged_json` encodes the merged result. The same order drives plugin config and VFS config.

`VfsGate` gates VFS use. It maps agent to right strings. Use `grant` to add a right. Use `check_files` for file acts. It needs `environment.files`. Use `check_query` for graph reads. It needs `graph.query`. Use `check_mutate` for structural writes. It needs `graph.mutate`. Failures return `Denied` with agent and right named.

`StructuralAudit` records structural acts. It wraps `AuditLog`. Use `post` with gate, agent, and detail. It checks mutate first. It then pushes act `vfs.structural`. Denied posts leave the log intact. Use `acts`, `len`, and `is_empty` to read the log. The log accepts appends only.

`HeeloJoin` models two modes. `core_only` runs chat without heelo. `full` turns both on. `with_heelo` flips the flag. `chat` needs core only. `heelo_call` needs heelo on. `primitive_events` returns three live events with heelo on. It returns empty with heelo off. `visible_components` always lists the chat pane. It adds the process visualizer with heelo on. `hides_heelo` mirrors the flag for UI logic.

`JoinError` covers duplicate, unknown, denied, and bad config. A `From` impl maps each case to `VfsError`. Duplicate and unknown map to not found. Denied maps to denied. Bad config maps to bad input. Join code can return into normal VFS paths with no second error type.

## Boundary helpers

`vfs-deferred` holds small guards and helpers. `DeferredOp` names eleven boundary acts. `guard` takes one op and returns a typed error. Each arm names the correct home. `DeferredError` holds unsupported and denied. A `From` impl maps both to `VfsError`. `core_has_fuser` returns false. Tests assert this value. It records that core carries no `fuser` dep.

`InodeMap` maps node ids to inode numbers. `new` starts empty. `inode_for` returns the same number for the same node. It assigns a fresh number for a new node. `node_for` maps a number back to a node id. It returns `None` for unknown numbers. The map lives in `vfs-deferred`. It stays outside core by placement.

Narrow checks guard wide use. `RdfUse` names subject read, write, and full scan. `rdf_allows` passes subject reads. It routes write and scan to guards. `CommandUse` names read, list, and write. `command_allows` passes read and list. It routes write to the guard. `GraphCheck` names closed shape, full reason, and full schema. `graph_allows` passes closed shape. It routes full checks to guards. `reserved_execute` and `reserved_watch` route to their guards. All failures map to `Unsupported`.

## Error mapping

`VfsError` is the single act error. Join errors map into it. Snapshot errors map into it. Deferred errors map into it. Limit faults map into it with `Limits::to_vfs`. Shell errors wrap it. This keeps call sites uniform. Callers match one enum.

## Test map

The join crate ships twelve tests. Binding tests check one owner per binding and safe peer drops. Config tests check round trip, session win, and rollback on ghost providers. Template tests grow the agent tree. Layer tests check clear winners. Rights tests check denial without rights. Snapshot tests check restore. HEELO tests check both modes and UI flags. Audit tests check mutate gates and log growth.

The boundary crate ships six tests. Core holds no fuser. Outer inode map works. RDF allows subject reads only. Commands allow read and list only. Graph allows closed shape only. Execute and watch stay reserved. Oxigraph direct and coalesce also fail clean.

The full run covers eighteen tests. All eighteen pass. Clippy passes with `-D warnings`. The recipes in this guide mirror those tests. Copy a recipe to start new work.
