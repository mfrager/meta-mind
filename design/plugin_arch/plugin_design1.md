# **MetaMind plugin and harness architecture — revised design**

I would build this around a **declarative RDF plugin graph**, a small typed plugin runtime, and a compositional Rust API for constructing and modifying graphs.

The RDF graph should be the authoritative representation of the desired harness configuration. The runtime maintains a resolved, active view of that graph. Plugins, tools, services, hooks, and dependencies are all represented as graph resources.

This gives MetaMind four distinct operating levels: a default system configuration, user customization, session-specific configuration, and controlled changes during an active session.

The important architectural principle is that the graph describes *what should be active*, while the runtime manages *how it becomes active*.

## **1. Overall architecture**

**Default Harness Graph**

Built-in plugins, services, tools, hooks and policies

**Customization Graph**

Overrides, additions, exclusions and configuration

**Session Graph**

Session-specific plugin activation and configuration

**Graph Resolver and Validator**

Dependencies, conflicts, permissions, versions and lifecycle

**Active Harness**

Loaded plugins, registered services, tools, hooks and providers

I would preserve the existing `RunCoordinator`, `AgentLoop`, `EnvironmentManager`, native ABI and Agentstream architecture. The new graph-based harness sits above them and resolves the runtime composition before execution.

## **2. RDF model: the plugin graph**

I would introduce a dedicated RDF vocabulary, provisionally `mm:`.

The central resources are `Harness`, `Plugin`, `PluginInstance`, `Capability`, `Tool`, `Service`, `Hook`, `Dependency`, `Session`, `Activation` and `Configuration`.

An important distinction: a plugin definition is not an active plugin. A plugin can be installed but inactive, or active globally but disabled for a particular session.

I would represent activation explicitly using an `Activation` resource rather than simply adding `mm:active true` to a plugin. This allows activation to have a scope, lifecycle, version, origin and status.

### **Core graph relationships**

| Subject    | Predicate          | Object                      |
| ---------- | ------------------ | --------------------------- |
| Harness    | `mm:hasPlugin`     | Plugin                      |
| Harness    | `mm:hasActivation` | Activation                  |
| Activation | `mm:plugin`        | Plugin                      |
| Activation | `mm:scope`         | Global / Session            |
| Activation | `mm:session`       | Session                     |
| Activation | `mm:state`         | Active / Disabled / Pending |
| Plugin     | `mm:provides`      | Capability                  |
| Plugin     | `mm:requires`      | Capability                  |
| Plugin     | `mm:exposes`       | Tool                        |
| Plugin     | `mm:registers`     | Hook                        |
| Tool       | `mm:invokes`       | Capability                  |
| Service    | `mm:implements`    | Capability                  |
| Harness    | `mm:extends`       | Harness                     |

This gives us a graph that represents both the plugin catalog and the actual runtime composition.

### **2.1 Separate named graphs for configuration and runtime state**

I would use RDF named graphs rather than put everything into one graph.

| Named graph        | Contents                             | Mutability       |
| ------------------ | ------------------------------------ | ---------------- |
| `mm:defaults`      | Built-in harness definition          | Read-only        |
| `mm:customization` | User-defined changes                 | Persistent       |
| `mm:session/{id}`  | Session-specific changes             | Session lifetime |
| `mm:active/{id}`   | Resolved active runtime state        | Runtime-managed  |
| `mm:audit/{id}`    | Activation and configuration history | Append-only      |

The first four represent different stages of configuration. The audit graph records what actually happened.

The active graph is derived, not independently edited by users. This prevents the desired configuration and actual runtime state from silently diverging.

### **2.2 Example RDF representation**

Here is an illustrative Turtle representation:

```
@prefix mm:   <https://metamind.dev/ontology/harness#> .
@prefix xsd:  <http://www.w3.org/2001/XMLSchema#> .

mm:default a mm:Harness ;
    mm:hasPlugin mm:memory, mm:graph, mm:agent .

mm:memory a mm:Plugin ;
    mm:version "1.2.0" ;
    mm:provides mm:MemoryService ;
    mm:exposes mm:memoryRecall, mm:memoryStore .

mm:graph a mm:Plugin ;
    mm:version "1.0.0" ;
    mm:provides mm:GraphService ;
    mm:requires mm:MemoryService ;
    mm:exposes mm:graphQuery .

mm:agent a mm:Plugin ;
    mm:version "1.0.0" ;
    mm:provides mm:AgentService .

mm:memoryRecall a mm:Tool ;
    mm:toolName "memory_recall" ;
    mm:invokes mm:MemoryService ;
    mm:permission mm:ReadMemory .

mm:memoryStore a mm:Tool ;
    mm:toolName "memory_store" ;
    mm:invokes mm:MemoryService ;
    mm:permission mm:WriteMemory .

mm:graphQuery a mm:Tool ;
    mm:toolName "graph_query" ;
    mm:invokes mm:GraphService ;
    mm:permission mm:ReadGraph .
```

An activation belongs to a particular scope:

```
mm:activation-memory-default
    a mm:Activation ;
    mm:plugin mm:memory ;
    mm:scope mm:Global ;
    mm:state mm:Active .

mm:activation-graph-default
    a mm:Activation ;
    mm:plugin mm:graph ;
    mm:scope mm:Global ;
    mm:state mm:Active .
```

A session can override that composition:

```
mm:session-123 a mm:Session ;
    mm:inherits mm:default .

mm:activation-python-session-123
    a mm:Activation ;
    mm:plugin mm:python ;
    mm:scope mm:Session ;
    mm:session mm:session-123 ;
    mm:state mm:Active .

mm:activation-graph-session-123
    a mm:Activation ;
    mm:plugin mm:graph ;
    mm:scope mm:Session ;
    mm:session mm:session-123 ;
    mm:state mm:Disabled .
```

The session therefore gets Python but not the graph plugin, even though the default harness enables graph.

I would define explicit precedence:

**Session configuration > user customization > defaults.**

A session may inherit a global plugin activation, override its configuration, or explicitly disable it. A session override should not modify the persistent default or customization graph.

One further refinement: distinguish `Disabled` from `Removed`. Disabled means the definition remains available but isn't loaded; removed means the configuration no longer references it. This matters for dependency resolution and reproducibility.

## **3. A functional RDF graph-building API**

I would make graph construction feel like building a typed value rather than manipulating RDF triples manually.

The desired style is declarative, composable and chainable, with validation returning `Result` at every stage.

I would introduce:

`mm-harness-graph`

The API should provide a small number of primitives: `graph`, `plugin`, `service`, `tool`, `hook`, `requires`, `provides`, `activate`, `disable`, `configure` and `build`.

### **3.1 Simple fluent construction**

An example of the intended Rust API:

```
let harness = graph("default")
    .plugin("memory")
        .version("1.2.0")
        .provides("MemoryService")
        .tool("memory.recall")
            .description("Recall relevant memories")
            .permission("memory.read")
        .end()
        .tool("memory.store")
            .description("Store a memory")
            .permission("memory.write")
        .end()
    .end()

    .plugin("graph")
        .version("1.0.0")
        .requires("MemoryService")
        .provides("GraphService")
        .tool("graph.query")
            .permission("graph.read")
        .end()
    .end()

    .activate("memory")
    .activate("graph")

    .build()?;
```

The API constructs RDF resources and relationships internally. The caller doesn't need to know about RDF subjects, predicates, blank nodes, or serialization.

### **3.2 Monadic composition**

I would also expose a functional form, which is especially useful for composing independently defined plugin groups.

Conceptually:

```
let harness = graph("research")
    .and_then(add_core_plugins)
    .and_then(add_memory_plugins)
    .and_then(add_research_plugins)
    .and_then(add_security_policies)
    .and_then(validate_dependencies)
    .and_then(validate_permissions)
    .and_then(resolve_activations)
    .and_then(build);
```

Each function has the same signature:

```
type GraphTransform =
    fn(HarnessGraph) -> Result<HarnessGraph, GraphError>;
```

This is essentially a `Result`-based composition pipeline. It makes graph transformations testable, reusable, and deterministic.

You can also define ordinary functions:

```
fn add_memory_plugins(
    graph: HarnessGraph
) -> Result<HarnessGraph, GraphError> {
    graph
        .with_plugin(memory_plugin())
        .with_plugin(memory_search_plugin())
}
```

The advantage is that a plugin bundle can be a pure graph transformation. It doesn't load anything or perform side effects. It simply declares the desired composition.

### **3.3 Separate definition from activation**

I would make the distinction explicit in the API:

```
let definition = graph("research")
    .with_plugin(web_search())
    .with_plugin(memory())
    .with_plugin(knowledge_graph())
    .build()?;

let configured = definition
    .activate("web-search")
    .activate("memory")
    .activate("knowledge-graph")
    .build()?;
```

This separation is important because graph construction should never accidentally load native libraries or start external processes.

The graph is declarative. The runtime is responsible for realizing it.

### **3.4 Support graph queries and transformations**

The API should also make it easy to inspect and modify existing graphs.

For example:

```
let research = default_graph
    .select(|p| p.category("knowledge"))
    .and_then(|plugins| plugins.activate_all())
    .and_then(|g| g.require("GraphService"));
```

And:

```
let session_graph = research
    .disable("filesystem.write")
    .configure("memory", |c| {
        c.set("max_results", 12)
    });
```

These are illustrative API semantics, not existing Rust methods.

Internally, I would use immutable graph snapshots and transactional graph updates. A failed transformation should leave the original graph untouched.

## **4. Startup, customization and session lifecycle**

I would implement three distinct lifecycle stages.

### **Startup: load the default harness**

At process startup, MetaMind loads the default RDF graph, discovers available plugin implementations, resolves dependencies and activates the configured global plugins.

This produces a baseline runtime graph.

The default graph should be versioned and stored as a persistent configuration artifact, not reconstructed from scattered hardcoded registration calls every time the process starts.

### **Customization: derive the user harness**

User customization is applied as a graph transformation over the default graph.

This can add plugins, disable defaults, change versions, modify tool permissions, register new services and change hook policies.

The result is a customized persistent harness graph.

The system should validate the entire composition before accepting it. A configuration that disables a required service while retaining a dependent plugin should be rejected or require an explicit cascade.

### **Session creation: resolve a session graph**

At the beginning of a session, MetaMind creates a session-specific graph by inheriting the customized harness and applying session overrides.

It then resolves and activates the required plugin set.

For example, a research session might activate web search, document extraction and knowledge graph access. A coding session might activate filesystem, bash, Git and test execution.

The session graph is isolated from other sessions. Session-only plugins are unloaded when that session terminates, subject to outstanding execution leases and cleanup.

**Session lifecycle**

1. Load persistent customized harness.
2. Clone its configuration into a session graph.
3. Apply session-specific additions and exclusions.
4. Resolve dependencies, versions and permissions.
5. Activate plugins and register tools, services and hooks.
6. Start the agent loop with the resolved toolset.
7. On termination, cancel jobs, release resources and unload session-only plugins.

## **5. Controlled dynamic changes during an active session**

This is a particularly important requirement. I would make the harness mutable during a session, but never allow arbitrary mutation of the running execution environment.

The solution is **transactional graph mutation followed by runtime reconciliation**.

A session can request a change such as adding a plugin, disabling a tool, changing a service configuration, or registering a new hook.

For example:

```
session.update(|g| {
    g.activate("web-search")
     .activate("document-extraction")
     .disable("filesystem.write")
     .configure("memory", |c| {
         c.set("max_results", 20)
     })
})?;
```

The update produces a candidate RDF graph. It does not immediately modify the running harness.

The runtime then performs four operations:

1. **Prepare**

   Construct the candidate graph and calculate the difference from the active graph.
2. **Validate**

   Check dependencies, versions, conflicts, permissions, resource requirements and security policies.
3. **Reconcile**

   Load new plugins, initialize services, register tools and hooks, and prepare removals.
4. **Commit**

   Atomically publish the new active graph and runtime registry snapshot.

If preparation or validation fails, the existing session remains unchanged.

### **5.1 Runtime safety**

I would establish three rules.

**First: registry snapshots.** Each agent turn receives a consistent snapshot of the available tools, services and hooks. A change becomes visible at a defined turn boundary.

**Second: execution leases.** A plugin cannot be unloaded while an active tool invocation or background job is using it. Existing MetaMind's quiescence barrier is a good foundation for this.

**Third: immediate security revocation.** Permission reductions and emergency tool denials must take effect immediately, even if an agent turn is currently running. Security revocation must not wait for the next tool registry snapshot.

This gives you controlled dynamic composition without introducing race conditions or executing against half-updated plugin state.

### **5.2 Dynamic changes should themselves be graph resources**

I would represent changes as first-class RDF resources.

For example:

```
mm:change-42 a mm:HarnessChange ;
    mm:targetSession mm:session-123 ;
    mm:operation mm:Activate ;
    mm:targetPlugin mm:web-search ;
    mm:requestedBy mm:agent ;
    mm:changeState mm:Committed ;
    mm:resultingRevision "18" ;
    mm:timestamp "2026-12-14T17:00:00Z"^^xsd:dateTime .
```

This allows the system to answer:

- Which plugins were active during a particular turn?
- Why was a particular tool available?
- Who requested activation?
- Which dependencies caused another plugin to load?
- What changed between two harness revisions?
- Which plugin was responsible for a particular action?

The audit graph becomes a useful source of provenance, not just logging.

## **6. Final proposed crate organization**

I would keep the new implementation relatively small and build on the existing MetaMind crates.

```
crates/
    mm-harness-graph/       # RDF vocabulary and graph model
    mm-harness-builder/     # Functional / monadic graph API
    mm-harness-resolver/    # Composition and dependency resolution
    mm-harness-runtime/     # Activation and reconciliation
    mm-plugin-core/         # Plugin and service contracts
    mm-tool-registry/       # Model-facing tool registration
    mm-plugin-events/       # Hooks and middleware

    mm-plugin-abi/          # Existing native ABI
    mm-sharedlib/           # Existing dynamic loader
    mm-substrate/           # Existing capability substrate
    mm-primitive-registry/  # Existing primitive registry
    mm-primitive-runtime/   # Existing task graph runtime
    mm-agent-runtime/       # Existing coordinator
    mm-agentstream/         # Existing event infrastructure
```

I would use an RDF store with named-graph support for the configuration model, and keep runtime handles, locks, futures and loaded-library references in ordinary Rust structures. RDF should represent the declarative configuration and provenance, not become a replacement for the runtime's in-memory execution machinery.

## **7. The central design decision**

There are really two graphs:

Declarative

**Harness Configuration Graph**

Describes plugins, dependencies, services, tools, policies, activation scopes and desired configuration.

Operational

**Active Runtime Graph**

Describes what is actually loaded, initialized, registered, available and executing.

**Reconciliation Engine**

Computes the difference between the two graphs and safely brings the runtime into the desired state.

This separation is the most important architectural decision.

It makes the RDF graph the source of truth for harness composition, supports reusable functional graph construction, enables different harnesses per session, and provides a principled way to modify the harness while an agent is running.

It also preserves MetaMind's existing primitive architecture: plugins provide capabilities, RDF describes their composition, and the primitive runtime can discover and orchestrate those capabilities.

**My recommendation is to implement the RDF vocabulary and functional graph builder first, followed by the resolver and transactional runtime reconciler.** Once those exist, tool registration, session-specific plugins and dynamic harness changes become relatively straightforward extensions rather than separate architectural projects.
