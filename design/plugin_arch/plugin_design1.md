The design I recommend is a **graph-backed plugin system with a very small code-level API, inspired by DeepSeek Harness/Cordis**. The graph is an internal representation and configuration model—not a requirement imposed on every plugin author.

The important separation is:

- **Plugins are ordinary Rust components** that register resources and capabilities through a context.
- **The internal harness is a graph** describing plugins, dependencies, services, tools, events, permissions, and activation.
- **JSON/YAML and RDF/OWL are interchangeable configuration formats** that both compile into that same graph.
- **A plugin manager owns lifecycle and resource cleanup**, including session-scoped plugins and dynamic changes.

Here is the proposed architecture.

# MetaMind Plugin and Harness Architecture

## A simplified, graph-backed design

### 1. Design objectives

MetaMind should adopt a plugin architecture with the simplicity of DeepSeek Harness/Cordis while retaining its Rust runtime, native plugin ABI, substrate, and semantic graph capabilities.

The design has six objectives:

1. Make writing a plugin straightforward: implement a component, declare dependencies, register resources.
2. Represent the complete harness configuration as a graph internally.
3. Support both JSON/YAML and RDF/OWL as equivalent configuration languages.
4. Provide a catalog of standard resources that plugins can consume, provide, extend, or observe.
5. Support process-wide, persistent, and session-specific plugin activation.
6. Allow controlled dynamic changes to the active harness without restarting the process.

The central principle is that **the graph describes the composition of the harness; plugins implement its behavior**.

RDF is not required to implement a plugin. JSON is not required to implement a plugin. A plugin should interact with a typed Rust API.

---

### 2. Overall architecture

The system consists of five layers.

**Configuration layer**

Loads the default configuration, persistent customizations, and session-specific overrides. Supports YAML, JSON, RDF, and OWL.

**Harness graph**

The canonical internal representation of the desired harness. Contains plugin definitions, activation scopes, dependencies, services, tools, events, policies, and configuration.

**Plugin manager**

Resolves dependencies, activates plugins, manages their registrations, handles unloading, and applies runtime changes.

**Resource registry**

Provides the actual typed services, tools, events, capabilities, and other resources that plugins consume or provide.

**MetaMind runtime**

The existing agent runtime, substrate, primitive runtime, environment, and Agentstream infrastructure.

The architecture is:

Configuration files → Configuration compiler → Harness graph → Plugin manager → Resource registry → MetaMind runtime.

The configuration compiler accepts either RDF/OWL or JSON/YAML. Both produce the same graph representation.

---

### 3. Configuration formats and interchangeability

There must be one canonical configuration model and multiple interchangeable serializations.

The system must not have one JSON implementation and a separate RDF implementation with subtly different behavior.

Instead:

- JSON and YAML are parsed into the canonical graph.
- RDF and OWL are parsed into the same canonical graph.
- Both formats are validated against the same configuration schema.
- Both formats can be exported from the canonical graph.
- Semantic equivalence tests ensure that importing either format produces the same graph.

The canonical graph is the authority, not the original file format.

#### 3.1 JSON configuration

A simple JSON configuration could look like this:

```
{
  "harness": {
    "id": "metamind.default",
    "version": "1.0"
  },
  "plugins": [
    {
      "id": "memory",
      "package": "mm.plugin.memory",
      "version": "1.0.0",
      "enabled": true,
      "scope": "process",
      "requires": ["graph", "identity"],
      "provides": [
        "service.memory",
        "tool.memory.recall",
        "tool.memory.store"
      ]
    },
    {
      "id": "research",
      "package": "mm.plugin.research",
      "version": "1.0.0",
      "enabled": true,
      "scope": "session",
      "requires": ["llm", "graph"],
      "provides": [
        "tool.research.search",
        "service.research"
      ]
    }
  ]
}
```

YAML represents precisely the same structure:

```
harness:
  id: metamind.default
  version: "1.0"

plugins:
  - id: memory
    package: mm.plugin.memory
    version: "1.0.0"
    enabled: true
    scope: process
    requires:
      - graph
      - identity
    provides:
      - service.memory
      - tool.memory.recall
      - tool.memory.store

  - id: research
    package: mm.plugin.research
    version: "1.0.0"
    enabled: true
    scope: session
    requires:
      - llm
      - graph
    provides:
      - tool.research.search
      - service.research
```

#### 3.2 RDF/OWL configuration

The same configuration can be expressed in Turtle:

```
@prefix mm: <https://metamind.dev/ontology/harness#> .

mm:default
    a mm:Harness ;
    mm:version "1.0" ;
    mm:hasPlugin mm:memory, mm:research .

mm:memory
    a mm:Plugin ;
    mm:package "mm.plugin.memory" ;
    mm:version "1.0.0" ;
    mm:enabled true ;
    mm:scope mm:Process ;
    mm:requires mm:graph, mm:identity ;
    mm:provides
        mm:memoryService,
        mm:memoryRecall,
        mm:memoryStore .

mm:research
    a mm:Plugin ;
    mm:package "mm.plugin.research" ;
    mm:version "1.0.0" ;
    mm:enabled true ;
    mm:scope mm:Session ;
    mm:requires mm:llm, mm:graph ;
    mm:provides
        mm:researchSearch,
        mm:researchService .
```

This is not a second configuration system. It is another serialization of the same configuration.

#### 3.3 Interchangeability requirements

The implementation must provide these guarantees:

- Every supported JSON/YAML construct has an RDF equivalent.
- Every supported RDF configuration construct has a JSON/YAML equivalent.
- Resource identifiers, plugin IDs, dependencies, scopes, versions, permissions, and configuration values survive conversion.
- Unknown extension properties are preserved where possible.
- Importing JSON, exporting RDF, and importing that RDF must produce the same canonical graph.
- The reverse conversion must satisfy the same property.

There is one important constraint: arbitrary RDF/OWL can express things that ordinary configuration files cannot, such as unrestricted OWL inference rules and complex class expressions. Those are not automatically part of the harness configuration language.

The solution is to define a **restricted, normative Harness Configuration Profile** of RDF/OWL. It supports the same semantic constructs as the JSON/YAML schema. Arbitrary knowledge-graph data can still exist outside that profile.

The configuration compiler should reject unsupported constructs rather than silently discard their meaning.

---

### 4. Internal graph representation

The internal graph is the canonical representation regardless of the input format.

It should be a typed Rust graph, not a requirement that all runtime objects be RDF triples.

The graph contains nodes representing:

- Harness
- Plugin
- Plugin instance
- Plugin activation
- Service
- Tool
- Event
- Event handler
- Capability
- Configuration
- Permission
- Dependency
- Resource
- Session
- Policy

Edges describe relationships between those nodes.

Examples:

- Harness HAS_PLUGIN Plugin
- Plugin REQUIRES Service
- Plugin PROVIDES Service
- Plugin REGISTERS Tool
- Plugin SUBSCRIBES_TO Event
- Plugin HAS_PERMISSION Permission
- Activation ACTIVATES Plugin
- Activation BELONGS_TO Session
- Tool INVOKES Service
- Service READS Resource
- Service WRITES Resource

A plugin definition is separate from a plugin activation. A plugin can be installed but inactive, or active globally but disabled for a particular session.

The graph should maintain three conceptual views:

**Configuration graph:** What the harness should contain.

**Active graph:** What is actually registered and running.

**Audit graph:** What changed, who initiated the change, and whether it succeeded.

The active graph is generated by the plugin manager. Plugins do not directly edit it.

The audit graph records lifecycle operations and configuration revisions. It should be append-only.

The graph should support immutable snapshots and revisions. An agent turn should use a consistent registry snapshot rather than seeing a partially applied plugin change.

---

### 5. The code-level plugin API

The plugin API should be intentionally small.

A plugin should not need to know about RDF, OWL, JSON, YAML, graph serialization, or the internal dependency resolver.

The basic API should resemble Cordis.

```
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> PluginManifest;

    fn apply(
        &self,
        ctx: &PluginContext,
    ) -> Result<PluginHandle, PluginError>;
}
```

A plugin manifest declares its identity, version, dependencies, and resource contracts.

```
pub struct PluginManifest {
    pub id: PluginId,
    pub version: Version,
    pub requires: Vec<ResourceRequirement>,
    pub provides: Vec<ResourceDeclaration>,
    pub permissions: Vec<Permission>,
}
```

The context exposes resources and registration APIs:

```
pub struct PluginContext {
    pub services: ServiceResolver,
    pub tools: ToolRegistrar,
    pub events: EventBus,
    pub capabilities: CapabilityRegistrar,
    pub config: PluginConfig,
    pub session: Option<SessionContext>,
}
```

A plugin uses these interfaces to obtain dependencies and register its own functionality.

For example:

```
pub struct MemoryPlugin;

impl Plugin for MemoryPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest::new("memory")
            .requires(["graph", "identity"])
            .provides([
                "service.memory",
                "tool.memory.recall",
                "tool.memory.store",
            ])
    }

    fn apply(
        &self,
        ctx: &PluginContext,
    ) -> Result<PluginHandle, PluginError> {
        let graph = ctx.services.require::<GraphService>()?;
        let identity = ctx.services.require::<IdentityService>()?;

        let memory = MemoryService::new(graph, identity);

        let mut handle = PluginHandle::new();

        handle.register_service(memory.clone());

        handle.register_tool(
            "memory.recall",
            MemoryRecallTool::new(memory.clone()),
        )?;

        handle.register_tool(
            "memory.store",
            MemoryStoreTool::new(memory),
        )?;

        Ok(handle)
    }
}
```

This is the essential programming model: declare dependencies, retrieve services, register resources, return a handle.

The plugin manager owns the handle. When the plugin unloads, the handle disposes the resources it registered.

The handle should also own event subscriptions, background tasks, timers, and other resources created by the plugin.

A plugin must not be able to remove resources registered by another plugin.

#### 5.1 Dependency injection

Dependencies should be declared by resource ID and resolved by the plugin manager.

A plugin that requires `graph` is not responsible for finding, loading, or constructing the graph implementation.

The manager ensures that dependencies are active before calling `apply`.

This is preferable to requiring plugins to construct their own dependency graphs.

#### 5.2 Functional composition

The API should support simple functional plugin composition:

```
let harness = HarnessBuilder::new()
    .plugin(GraphPlugin)
    .plugin(IdentityPlugin)
    .plugin(MemoryPlugin)
    .plugin(ConversationPlugin)
    .plugin(GoalsPlugin)
    .build()?;
```

The builder produces a configuration graph. It does not activate the plugins.

Activation is a separate operation performed by the manager.

This separation allows the same plugin definitions to be composed in tests, process-wide harnesses, and individual sessions.

---

### 6. Resource catalog

The resource catalog is the most important shared contract in the system.

Plugins should interact through registered resources, not through direct references to arbitrary internal MetaMind structures.

A resource can be consumed, provided, extended, or observed by a plugin.

The initial catalog should contain the following resource families.

#### 6.1 Core runtime resources

| Resource               | Purpose                       | Typical consumers  |
| ---------------------- | ----------------------------- | ------------------ |
| `runtime.context`      | Current execution context     | All plugins        |
| `runtime.session`      | Session identity and state    | Session plugins    |
| `runtime.clock`        | Time and deadlines            | Scheduler, agents  |
| `runtime.config`       | Configuration access          | All plugins        |
| `runtime.lifecycle`    | Lifecycle notifications       | Plugins            |
| `runtime.scheduler`    | Background and deferred work  | Agents, memory     |
| `runtime.cancellation` | Cancellation tokens           | All async services |
| `runtime.execution`    | Execution identity and limits | Tools, agents      |
| `runtime.audit`        | Structured audit events       | Security, plugins  |

#### 6.2 Identity and user resources

| Resource           | Purpose                         |
| ------------------ | ------------------------------- |
| `identity.service` | Identity inspection and updates |
| `user.profile`     | User profile data               |
| `user.preferences` | User preferences                |
| `user.permissions` | User authorization context      |
| `user.tenant`      | Tenant and isolation context    |

These resources should preserve the existing identity and user functionality.

#### 6.3 Conversation and context resources

| Resource               | Purpose                            |
| ---------------------- | ---------------------------------- |
| `conversation.service` | Conversation operations            |
| `conversation.history` | Conversation history               |
| `conversation.append`  | Append messages or events          |
| `conversation.tail`    | Retrieve recent conversation       |
| `conversation.topic`   | Topic metadata                     |
| `context.assembler`    | Assemble model context             |
| `context.window`       | Context-window management          |
| `context.evidence`     | Evidence and provenance references |

The existing `mm-context` functionality belongs in this family.

#### 6.4 Knowledge graph resources

| Resource            | Purpose                      |
| ------------------- | ---------------------------- |
| `graph.service`     | Graph operations             |
| `graph.query`       | Read-only graph queries      |
| `graph.mutate`      | Authorized graph mutations   |
| `graph.schema`      | Ontology and schema access   |
| `graph.transaction` | Transactional graph updates  |
| `graph.namespace`   | Named graph management       |
| `graph.reasoner`    | Reasoning and inference      |
| `graph.provenance`  | Source and evidence tracking |
| `graph.embedding`   | Vector and semantic lookup   |
| `graph.index`       | Index management             |

The graph service is a first-class shared resource. Plugins should not have to depend on a specific graph database implementation.

#### 6.5 Memory resources

| Resource             | Purpose                           |
| -------------------- | --------------------------------- |
| `memory.service`     | Memory operations                 |
| `memory.store`       | Persist memory                    |
| `memory.recall`      | Retrieve memory                   |
| `memory.consolidate` | Consolidate information           |
| `memory.associate`   | Create associations               |
| `memory.policy`      | Memory retention and access rules |

The memory plugin can implement these resources using the graph, external storage, vector retrieval, or a combination.

#### 6.6 Agent resources

| Resource             | Purpose                     |
| -------------------- | --------------------------- |
| `agent.registry`     | Agent discovery             |
| `agent.create`       | Create agents               |
| `agent.submit`       | Submit agent work           |
| `agent.inspect`      | Inspect agent state         |
| `agent.steer`        | Steer running agents        |
| `agent.interrupt`    | Interrupt agents            |
| `agent.execution`    | Agent execution lifecycle   |
| `agent.coordination` | Agent-to-agent coordination |
| `agent.policy`       | Agent execution constraints |

These should integrate with the existing `mm-agent-runtime` and `RunCoordinator`.

#### 6.7 Model and inference resources

| Resource         | Purpose                       |
| ---------------- | ----------------------------- |
| `llm.service`    | Model invocation              |
| `llm.registry`   | Model discovery               |
| `llm.routing`    | Model selection               |
| `llm.streaming`  | Streaming generation          |
| `llm.tokens`     | Token accounting              |
| `llm.embeddings` | Embedding generation          |
| `llm.structured` | Structured output             |
| `llm.tools`      | Model-facing tool integration |

These resources should use the existing Agentstream/model gateway rather than create a parallel model infrastructure.

#### 6.8 Tool and capability resources

| Resource                | Purpose                 |
| ----------------------- | ----------------------- |
| `tools.registry`        | Tool discovery          |
| `tools.register`        | Tool registration       |
| `tools.execute`         | Tool execution          |
| `tools.policy`          | Tool permissions        |
| `tools.validation`      | Input validation        |
| `capabilities.registry` | Capability discovery    |
| `capabilities.resolve`  | Capability resolution   |
| `capabilities.describe` | Capability descriptions |

A tool is a resource registered by a plugin. It is not necessarily a plugin itself.

The existing substrate should remain responsible for model-facing tool exposure and dispatch.

#### 6.9 Environment and execution resources

| Resource                | Purpose                  |
| ----------------------- | ------------------------ |
| `environment.service`   | Environment abstraction  |
| `environment.bash`      | Bash execution           |
| `environment.files`     | File access              |
| `environment.process`   | Process management       |
| `environment.container` | Container execution      |
| `environment.network`   | Network access           |
| `environment.secrets`   | Authorized secret access |
| `environment.artifacts` | Artifact management      |

These resources should integrate with the existing `mm-runtime-environment` backends.

#### 6.10 Event resources

The event bus should provide standardized lifecycle and runtime events.

Examples:

- `session.started`
- `session.ending`
- `session.ended`
- `plugin.loading`
- `plugin.loaded`
- `plugin.unloading`
- `plugin.unloaded`
- `plugin.failed`
- `tool.registered`
- `tool.executed`
- `agent.started`
- `agent.completed`
- `agent.failed`
- `conversation.updated`
- `memory.stored`
- `graph.changed`
- `configuration.changed`

Plugins can subscribe to events and register event handlers. Subscriptions are owned by their plugin handles and automatically removed during unloading.

---

### 7. Resource ownership and permissions

Every resource has an owner, a type, an interface, and an access policy.

For example:

- The graph plugin owns `graph.service`.
- The memory plugin owns `memory.service`.
- The agent runtime owns `agent.execution`.
- The model gateway owns `llm.service`.
- A research plugin can consume `llm.service` and `graph.query`, then provide `research.search`.

A plugin can declare:

- `requires`: resources it must consume.
- `optional`: resources it can use if available.
- `provides`: resources it registers.
- `subscribes`: events it observes.
- `permissions`: operations it is authorized to perform.

The plugin manager checks resource availability and permissions before activation.

A plugin should not automatically receive unrestricted access simply because it can obtain a service handle. The service API must enforce tenant, session, and operation-level permissions.

---

### 8. Plugin lifecycle

The plugin manager should support four activation scopes:

**Process:** Loaded once for the lifetime of the MetaMind process.

**Persistent:** Installed and enabled across process restarts, with activation determined at startup.

**Session:** Loaded when a session begins and unloaded when that session ends.

**Dynamic:** Created or changed during an active session, subject to policy and approval.

The lifecycle is:

DISCOVER → VALIDATE → RESOLVE DEPENDENCIES → PREPARE → ACTIVATE → ACTIVE → DEACTIVATE → DISPOSE.

A plugin's `apply` method returns a handle. The manager owns that handle and uses it to dispose all registrations and resources.

A plugin should not be unloaded while it has active calls or background jobs. The manager waits for execution leases to drain or cancels them according to policy.

The existing native module loader's ABI validation, quiescence barrier, and safe unload behavior should be reused.

---

### 9. Default, persistent, and session configurations

The configuration model should use layered overlays.

**Default configuration**

Loaded at process startup. Defines MetaMind's built-in plugin composition.

**Persistent configuration**

User or administrator customization. Adds plugins, changes configuration, or disables optional plugins.

**Session configuration**

Derived when a session starts. Can add session-only plugins, override permitted settings, and disable selected plugins for that session.

Precedence:

Session overrides → Persistent configuration → Default configuration.

A session must not mutate the persistent configuration simply by changing its active plugin set.

A session can inherit a process-wide plugin without owning its lifetime.

For example, memory can be process-wide, while a research plugin can be session-specific.

---

### 10. Dynamic changes during a session

Dynamic changes should be transactional.

The session manager accepts operations such as:

```
session.plugins().activate("research").await?;
session.plugins().deactivate("research").await?;
session.plugins().update("research", new_version).await?;
session.plugins().configure("research", config).await?;
```

The manager performs these steps:

1. Build a candidate configuration graph.
2. Validate plugin identity and configuration.
3. Resolve dependencies.
4. Check permissions.
5. Prepare the new plugin registrations.
6. Activate the new plugin.
7. Atomically publish the new registry snapshot.
8. Retire the old plugin and release its resources.

If preparation or activation fails, the previous active configuration remains in effect.

Permission reductions and emergency denials should take effect immediately rather than waiting for an ordinary turn boundary.

Every successful or failed change should be recorded in the audit graph.

---

### 11. The existing MetaMind plugin catalog

The current native plugin catalog should be preserved and implemented against the simplified API.

| Plugin         | Resources provided                                                                                  |
| -------------- | --------------------------------------------------------------------------------------------------- |
| `identity`     | `identity.service`, `identity.inspect`, `identity.update`                                           |
| `user`         | `user.profile`, `user.preferences`                                                                  |
| `conversation` | `conversation.service`, `conversation.append`, `conversation.tail`, `conversation.topic`            |
| `memory`       | `memory.service`, `memory.store`, `memory.recall`, `memory.consolidate`, `memory.associate`         |
| `goals`        | `goals.service`, `goals.create`, `goals.complete`, `goals.prioritize`, `goals.progress`             |
| `cognition`    | `cognition.evaluate`, `cognition.principles`                                                        |
| `agent`        | `agent.registry`, `agent.create`, `agent.submit`, `agent.inspect`, `agent.steer`, `agent.interrupt` |
| `capabilities` | `capabilities.registry`, `capabilities.list`, `capabilities.resolve`, `capabilities.describe`       |

These are the existing functional domains, not eight new infrastructure projects.

The six current substrate-facing tools remain:

- `context`
- `invoke`
- `graph`
- `topic.refresh`
- `agent`
- `system`

They are the model-facing interface to the substrate. They should not be confused with plugin registrations.

Plugins register tools and services; the substrate decides which of those are exposed to the model, under what names, and with what policies.

---

### 12. Proposed crate structure

The design should reuse existing crates wherever possible.

New or revised crates:

**`mm-plugin-core`**

Plugin trait, manifest, context, handle, resource contracts, and lifecycle types.

**`mm-plugin-manager`**

Plugin discovery, dependency injection, activation, deactivation, dynamic updates, and execution leases.

**`mm-resource-registry`**

Typed service, tool, event, and capability registration and resolution.

**`mm-harness-graph`**

Canonical graph data model, graph revisions, and configuration representation.

**`mm-harness-config`**

JSON/YAML and RDF/OWL import/export, validation, and canonicalization.

**`mm-harness-resolver`**

Dependency resolution, configuration overlays, and desired-versus-active reconciliation.

Existing crates retained:

- `mm-plugin-abi`
- `mm-sharedlib`
- `mm-substrate`
- `mm-context`
- `mm-primitive-registry`
- `mm-primitive-discovery`
- `mm-primitive-core`
- `mm-primitive-runtime`
- `mm-agent-runtime`
- `mm-agentstream`
- `mm-runtime-environment`

The native ABI remains the boundary for dynamically loaded native modules. The new plugin API is the higher-level programming interface. A native ABI adapter can implement the same Plugin and PluginHandle semantics.

---

### 13. Implementation sequence

**Phase 1: Plugin core**

Implement `Plugin`, `PluginManifest`, `PluginContext`, `PluginHandle`, and typed resource registration.

**Phase 2: Resource catalog**

Define stable resource IDs, interfaces, ownership, permissions, and dependency contracts.

**Phase 3: Plugin manager**

Implement discovery, dependency resolution, activation, disposal, and execution leases.

**Phase 4: Configuration graph**

Implement the canonical harness graph and JSON/YAML serialization.

**Phase 5: RDF/OWL interoperability**

Define the Harness Configuration Profile and implement RDF import/export. Add round-trip equivalence tests between JSON, YAML, and RDF.

**Phase 6: Session manager**

Add session inheritance, scoped plugins, and session teardown.

**Phase 7: Dynamic plugins**

Add transactional activation, updates, rollback, and audit history.

**Phase 8: Migrate existing plugins**

Convert the eight existing native modules to the new higher-level plugin interface while preserving their existing capability names and behavior.

---

### 14. Final architectural decision

MetaMind should use a small, conventional plugin programming model:

- A plugin declares its dependencies.
- A plugin receives a context.
- A plugin registers services, tools, events, and capabilities.
- A plugin returns a handle that owns its registrations.
- A plugin manager resolves dependencies and controls lifecycle.

The harness itself is represented internally as a typed graph.

JSON/YAML and RDF/OWL are alternative, semantically equivalent ways to configure that graph.

The graph is useful because it gives MetaMind a unified representation of composition, dependencies, permissions, resource ownership, session scope, and provenance. But plugin authors should not have to manipulate that graph directly.

**The most important simplification is to make the graph an implementation and configuration concern, not the plugin programming model.**

## **A few architectural decisions I would treat as non-negotiable**

1. **One canonical model:** JSON, YAML, and RDF/OWL must compile to the same graph. No format-specific runtime behavior.
2. **Typed resource interfaces:** A plugin consumes `GraphService`, not an untyped graph node or arbitrary string lookup. Stable resource IDs are for configuration and discovery; Rust types are for safe execution.
3. **Registration ownership:** Every registration belongs to a plugin handle. Unloading a plugin disposes its registrations and subscriptions.
4. **Desired versus active state:** The graph describes desired configuration; the manager controls actual activation.
5. **Keep the substrate:** Don't replace MetaMind's existing model-facing tools or capability dispatch. Make the plugin manager feed them.

One particularly important design choice is that RDF/OWL should be a *configuration vocabulary*, not the runtime execution engine. That avoids turning every service lookup, plugin activation, or tool call into an ontology query.

The next useful implementation artifact would be the actual Rust type definitions and crate interfaces for `mm-plugin-core`, `mm-plugin-manager`, and `mm-harness-config`.
