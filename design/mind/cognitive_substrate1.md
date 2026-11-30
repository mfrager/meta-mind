# **Compact Being Substrate Design**

The simplified design should have one central principle:

**Oxigraph stores the Being's semantic state. Native Rust modules implement its behavior. An LLM controls the system through six tools.**

The system should not be a large collection of hardcoded agent workflows. It should be a small runtime that loads capabilities, exposes narrowly scoped graph context to the LLM, and lets the LLM decide what to do.

## **1. Internal architecture**

**LLM Controller**

Receives context · selects tools · directs execution

Six compact tools

**Context Assembler**

Builds narrow RDF/XML sub-graphs for each operation

**Agent Runtime**

Runs sessions, dispatches capabilities, manages execution

`sharedlib`**&#x20;— Native Plugin System**

Loads, registers, invokes, and unloads independently compiled Rust modules.

**Oxigraph — RDF/OWL Graph Store**

Identity · user · conversation · topic · memory · goals · capabilities · runtime state

There are only five essential runtime parts:

| Part           | Responsibility                                             |
| -------------- | ---------------------------------------------------------- |
| `mm-core`      | IDs, types, configuration, shared contracts                |
| `mm-graph`     | Oxigraph access, RDF/XML serialization, graph transactions |
| `mm-sharedlib` | Native module loading and capability registration          |
| `mm-runtime`   | Tool dispatch, execution, permissions, agent sessions      |
| `mm-context`   | Selects and serializes operation-specific RDF/XML context  |

The LLM is the decision-making controller. Rust is responsible for reliable execution, persistence, permissions, and module lifecycle.

## **2. Essential Being subsystems**

Keep the subsystem model small. Each subsystem owns a specific portion of the graph and provides a small set of capabilities.

| Module         | Essential responsibility                                |
| -------------- | ------------------------------------------------------- |
| `identity`     | The Being's identity, name, attributes, and continuity  |
| `user`         | The user's identity, name, preferences, and known facts |
| `conversation` | Conversation history, current topic, and participants   |
| `memory`       | Store, retrieve, associate, and consolidate memories    |
| `goals`        | Goals, intentions, priorities, and progress             |
| `cognition`    | Reasoning policies, principles, and decision support    |
| `agent`        | Create, control, and observe agent sessions             |
| `capabilities` | Register and resolve available operations               |

These are not separate databases or necessarily separate processes. They are graph namespaces and independently loadable code modules.

Each module has three essential things:

1. An RDF sub-graph describing its data.
2. A native Rust implementation.
3. A capability interface through which the runtime invokes it.

For example, `memory` owns the memory graph and implements `memory.store`, `memory.recall`, and `memory.consolidate`.

## **3. RDF identity and conversation model**

The graph must explicitly distinguish the Being from the user. It should never infer identity from the current LLM, runtime process, or conversation.

Use stable IRIs:

```
being:self
person:user
conversation:current
topic:current
```

### **Identity graph**

The Being has its own identity, name, and attributes.

```
<rdf:RDF>
  <mm:Being rdf:about="urn:mm:being:self">
    <mm:name>Configured Being Name</mm:name>
    <mm:identityStatus>active</mm:identityStatus>
  </mm:Being>
</rdf:RDF>
```

### **User graph**

The user is a distinct person, identified by a configured name.

```
<rdf:RDF>
  <mm:Person rdf:about="urn:mm:person:user">
    <mm:name>Configured User Name</mm:name>
    <mm:role>primary-user</mm:role>
  </mm:Person>
</rdf:RDF>
```

The actual name values should be established through configuration or explicit user-provided identity information, not guessed from an account label.

### **Conversation and topic graph**

The conversation is a persistent object with a separately managed current topic.

```
<rdf:RDF>
  <mm:Conversation rdf:about="urn:mm:conversation:current">
    <mm:participant rdf:resource="urn:mm:being:self"/>
    <mm:participant rdf:resource="urn:mm:person:user"/>
    <mm:currentTopic rdf:resource="urn:mm:topic:current"/>
  </mm:Conversation>

  <mm:Topic rdf:about="urn:mm:topic:current">
    <mm:label>Being Substrate architecture</mm:label>
  </mm:Topic>
</rdf:RDF>
```

When there is no topic, the runtime should represent it as an explicit empty state, not as an invented topic:

```
Current Topic: <None>
```

`<None>` is a controller-level sentinel, not an RDF resource or literal that must be persisted as a topic.

## **4. The conversation topic interface**

This deserves its own mechanism because the topic is important context for every subsequent operation.

The LLM should receive the current topic in its prompt on every turn. It should not need to retrieve the conversation history just to know what the conversation is about.

### **Topic update protocol**

1. The runtime injects the current topic into the LLM context.
2. The LLM recognizes that the conversation has moved to a different subject, or that no topic has yet been established.
3. Before doing other work, it calls `topic.refresh`.
4. The tool independently retrieves the recent conversation log tail.
5. The tool makes a separate structured-output LLM request to determine the topic.
6. The tool validates and stores the result in the conversation graph.
7. The updated topic is returned to the controller.

Crucially, the LLM does not supply the topic string as an argument. The tool derives it from the actual conversation log, reducing the chance of stale or fabricated topic values.

### `topic.refresh`**&#x20;implementation**

**Input**

```
{}
```

**Internal operation**

```
1. Read last N conversation messages
2. Include previous topic as context
3. Submit separate LLM structured-output request
4. Validate short topic string
5. Update conversation:current
6. Return new topic
```

**Structured output schema**

```
{
  "type": "object",
  "properties": {
    "topic": {
      "type": ["string", "null"]
    }
  },
  "required": ["topic"],
  "additionalProperties": false
}
```

**Example result**

```
{
  "topic": "RDF-backed Being Substrate design"
}
```

If the conversation has no identifiable topic, the result is `null`, which the runtime normalizes to `<None>`.

Recommended initial settings:

- Conversation tail: last 12 messages, subject to a token limit.
- Topic length: approximately 3–12 words.
- Structured output: required, no free-form response.
- Topic history: retain previous topic and timestamp for continuity.
- Model call: through the standard LLM interface, with tools disabled for this secondary request.

The topic should describe the main subject, not the latest individual question. A follow-up question about a detail of the same design should not cause unnecessary topic changes.

### **Controller instruction**

Put this rule directly into the system prompt:

> You are provided with the current conversation topic. If the current user message changes the subject, or the topic is `<None>` and a topic can now be established, call `topic.refresh` before performing any other work. Do not supply a topic yourself. The tool derives it from the conversation history. Continue using the returned topic as the current topic.

This gives the LLM a simple, explicit responsibility without making topic classification part of every ordinary response.

## **5. Native plugin system:&#x20;**`sharedlib`

Use independently compiled native Rust shared libraries as the plugin mechanism.

**Example module directory**

```
modules/
  identity/
    identity.so
    manifest.json

  user/
    user.so
    manifest.json

  memory/
    memory.so
    manifest.json

  goals/
    goals.so
    manifest.json

  cognition/
    cognition.so
    manifest.json

  agent/
    agent.so
    manifest.json
```

Use `.dylib` on macOS and `.dll` on Windows.

Each module is independently compiled and can be installed, enabled, disabled, replaced, or loaded at runtime without rebuilding the main application.

### **Plugin manifest**

```
{
  "id": "memory",
  "version": "1.0.0",
  "abi_version": 1,
  "library": "memory.so",
  "capabilities": [
    "memory.store",
    "memory.recall",
    "memory.consolidate"
  ],
  "graphs": [
    "urn:mm:graph:memory"
  ]
}
```

### **Plugin interface**

Use a versioned C ABI boundary. Rust's native ABI is not stable, so do not expose Rust trait objects, `String`, `Vec`, or Rust-owned structures directly across independently compiled library boundaries.

A minimal conceptual interface:

```
#[repr(C)]
pub struct MmPluginApi {
    pub abi_version: u32,

    pub initialize: extern "C" fn(
        host: *const MmHostApi
    ) -> i32,

    pub invoke: extern "C" fn(
        request: *const MmRequest,
        response: *mut MmResponse
    ) -> i32,

    pub shutdown: extern "C" fn(),
}

#[no_mangle]
pub extern "C" fn mm_plugin_entry() -> *const MmPluginApi {
    // Return static plugin API table
}
```

`MmRequest` and `MmResponse` should use a defined wire representation, such as versioned JSON or a compact byte buffer, with explicit ownership and release functions.

The host API exposes only approved services:

- Scoped graph access.
- Capability registration.
- Logging.
- Event publication.
- Agent session creation.
- Configuration access.

### **Module lifecycle**

```
DISCOVER
   ↓
LOAD
   ↓
VALIDATE ABI + MANIFEST
   ↓
INITIALIZE
   ↓
REGISTER CAPABILITIES
   ↓
ACTIVE
   ↓
DEACTIVATE
   ↓
UNLOAD
```

Use `libloading` or an equivalent shared-library loader behind the `sharedlib` abstraction. Treat native modules as trusted code: they execute with process privileges. Untrusted modules require process isolation.

Also, do not unload a library while any function pointer, callback, or executing request still references it. The runtime must quiesce active calls before unloading.

## **6. Six LLM tools**

The LLM should have a very small interface. It should not be given arbitrary SPARQL, direct filesystem access, plugin loader controls, or low-level runtime APIs.

Six tools are enough:

**1.&#x20;**`context`

Read

Retrieve a narrowly scoped RDF/XML sub-graph for an operation.

```
{
  "area": "memory",
  "operation": "recall",
  "input": "previous discussions about graph architecture"
}
```

Returns the relevant RDF/XML context, not the whole graph.

**2.&#x20;**`invoke`

Execute

Invoke a registered subsystem capability.

```
{
  "capability": "memory.store",
  "input": {
    "content": "..."
  }
}
```

The runtime resolves and invokes the module implementation.

**3.&#x20;**`graph`

Read / write

Perform controlled RDF operations for explicit graph changes.

```
{
  "operation": "update",
  "graph": "urn:mm:graph:goals",
  "data": {}
}
```

The runtime validates ownership, permissions, and graph constraints.

**4.&#x20;**`topic.refresh`

Conversation

Determine and persist the current conversation topic. No arguments. Reads the conversation log tail and runs a separate structured-output request.

**5.&#x20;**`agent`

Delegate

Create or control an agent session.

```
{
  "operation": "create",
  "engine": "rlm",
  "purpose": "Analyze the supplied architecture"
}
```

Also supports submit, inspect, steer, and interrupt through the same tool.

**6.&#x20;**`system`

Runtime

Inspect available capabilities and perform controlled runtime operations.

```
{
  "operation": "capabilities"
}
```

Also exposes module status and approved lifecycle operations.

These are the LLM-facing tools. Internally, each can dispatch to many module-specific functions.

For example, the LLM does not need separate tools for `memory.recall`, `memory.store`, `goals.create`, `goals.complete`, and `identity.inspect`. It uses `invoke` with the relevant capability.

## **7. RDF/XML as operation-specific prompt context**

This is an important design decision: **never dump the entire graph into the LLM prompt.**

The runtime should construct a small RDF/XML sub-graph specifically for the next operation.

For example, when the LLM is preparing to store a memory, it might receive:

```
<rdf:RDF>
  <mm:Being rdf:about="urn:mm:being:self">
    <mm:name>Configured Being Name</mm:name>
  </mm:Being>

  <mm:Person rdf:about="urn:mm:person:user">
    <mm:name>Configured User Name</mm:name>
  </mm:Person>

  <mm:Topic rdf:about="urn:mm:topic:current">
    <mm:label>Being Substrate architecture</mm:label>
  </mm:Topic>

  <mm:MemoryContext>
    <mm:purpose>Store a relevant architectural decision</mm:purpose>
    <mm:memoryType>episodic</mm:memoryType>
  </mm:MemoryContext>
</rdf:RDF>
```

That is enough for the operation. It doesn't need every memory, every goal, the entire identity graph, or the complete conversation history.

### **Context assembly process**

```
LLM calls context
       ↓
Context Assembler
       ↓
Resolve subsystem + operation
       ↓
Read permitted graph scope
       ↓
Select relevant RDF resources
       ↓
Add required identity + topic context
       ↓
Validate and serialize RDF/XML
       ↓
Return compact context to LLM
```

Each module should be able to define its own context provider.

For example:

| Operation            | Context provided                                         |
| -------------------- | -------------------------------------------------------- |
| `memory.store`       | Self, user, topic, memory type, related memories         |
| `memory.recall`      | Query, related memory nodes, relevance metadata          |
| `goals.create`       | Self, user, current goals, priorities                    |
| `goals.complete`     | Goal, completion criteria, dependent goals               |
| `cognition.evaluate` | Relevant principles, evidence, assumptions               |
| `agent.create`       | Purpose, context handles, budget, available capabilities |

The context provider should return only the relevant graph fragment, not arbitrary serialized data from its entire namespace.

**Important:** Context returned to the LLM is a read-only snapshot. The LLM changes persistent graph state through the `graph` or `invoke` tools, never by editing the prompt context.

## **8. The LLM control loop**

The complete interaction model can be kept very simple:

**User sends message**

**LLM receives prompt context**

Identity · user name · current topic · available tools

**Topic changed?**

If yes, call `topic.refresh` first

**LLM selects operation**

Request context · invoke capability · modify graph · start agent

**Rust runtime executes**

Module dispatch · graph transaction · result · event

**LLM continues or responds**

Tool results return to the same conversation

The LLM can make multiple tool calls in one turn. Every result is returned to the LLM, which decides whether to continue, invoke another capability, delegate to an agent session, or produce a response.

The runtime should enforce tool permissions and execution limits independently of the LLM.

## **9. Compact project layout**

```
meta-mind/
├── crates/
│   ├── mm-core/
│   ├── mm-graph/
│   ├── mm-sharedlib/
│   ├── mm-runtime/
│   └── mm-context/
│
├── modules/
│   ├── identity/
│   ├── user/
│   ├── conversation/
│   ├── memory/
│   ├── goals/
│   ├── cognition/
│   ├── agent/
│   └── capabilities/
│
├── ontology/
│   ├── core.rdf
│   ├── identity.rdf
│   ├── conversation.rdf
│   └── memory.rdf
│
├── config/
│   ├── being.json
│   └── modules.json
│
└── app/
    └── main.rs
```

Each directory under `modules/` is independently buildable and produces a native shared library. It need not be a member of the main Cargo workspace.

## **10. The resulting design**

The essential system is:

| Concern                        | Mechanism                    |
| ------------------------------ | ---------------------------- |
| What the Being is              | Identity RDF graph           |
| Who the user is                | User RDF graph               |
| What they are discussing       | Conversation/topic RDF graph |
| What the Being knows           | Memory and cognition graphs  |
| What the Being wants           | Goals graph                  |
| How the Being acts             | Native Rust modules          |
| How modules are installed      | `sharedlib`                  |
| How the LLM sees information   | Narrow RDF/XML context       |
| How the LLM controls the Being | Six tools                    |
| How complex work is delegated  | Agent sessions               |

I would deliberately leave out a separate planner, cognitive compiler, elaborate ontology reasoner, and multi-layer orchestration framework in the initial implementation. Those can emerge as modules later, rather than being prerequisites for the substrate.

**The most important architectural boundary:** RDF describes the Being and its state; native modules make that state operational; the LLM decides which operation to perform; the runtime controls how it is executed.

This produces a small system that can grow substantially without changing its basic control interface.&#x20;
