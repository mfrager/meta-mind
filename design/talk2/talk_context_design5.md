# **RLM Design: Flat, Batch-Oriented Data Interface**

Keep the same simplified architecture, but make `data` accept an array of flat operations. Each array element represents exactly one operation.

This provides batching without introducing nested operation objects or complicated schemas.

## **1. Three model-facing tools**

| Tool      | Purpose                                                 |
| --------- | ------------------------------------------------------- |
| `bash`    | Discover and read information through the semantic VFS. |
| `data`    | Create, update, and delete persistent information.      |
| `request` | Delegate complex work to another LLM.                   |

## **2. Flat&#x20;**`data`**&#x20;tool**

Recommended schema

The tool accepts one required array named `items`.

Each item has three flat fields:

- `op`: `set` or `delete`
- `path`: hierarchical key
- `value`: new value, required for `set`

### **Tool input**

```
{
  "items": [
    {
      "op": "set",
      "path": "conversation.topic",
      "value": "RDF Runtime Design"
    },
    {
      "op": "set",
      "path": "conversation.activity",
      "value": "Architecture Planning"
    },
    {
      "op": "set",
      "path": "project.language",
      "value": "Rust"
    },
    {
      "op": "delete",
      "path": "project.old_name"
    }
  ]
}
```

### **Schema definition**

```
{
  "type": "object",
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "op": {
            "type": "string",
            "enum": ["set", "delete"]
          },
          "path": {
            "type": "string"
          },
          "value": {
            "type": "string"
          }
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

The runtime must additionally enforce that `value` is present for `set` and absent or ignored for `delete`.

## **3. Operation semantics**

| Operation | Behavior                                             |
| --------- | ---------------------------------------------------- |
| `set`     | Create a missing path or replace its existing value. |
| `delete`  | Delete an existing value.                            |

Rules:

- Paths are the identifiers exposed to the model.
- Missing intermediate directories may be created automatically.
- Deleting a non-empty directory is rejected.
- Unknown paths on delete return an error.
- All operations in one batch execute atomically by default.
- Validate the entire batch before committing.
- Reject unauthorized or protected paths.
- Return the resulting status for each operation.

### **Successful response**

```
{
  "ok": true,
  "results": [
    {"op": "set", "path": "conversation.topic", "ok": true},
    {"op": "set", "path": "conversation.activity", "ok": true},
    {"op": "set", "path": "project.language", "ok": true},
    {"op": "delete", "path": "project.old_name", "ok": true}
  ],
  "revision": 142
}
```

### **Failed response**

```
{
  "ok": false,
  "error": "Protected path",
  "failed_index": 2,
  "path": "runtime.system_policy"
}
```

No changes are committed when a batch fails.

## **4. Hierarchical semantic data**

The model sees ordinary key-value paths:

```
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

The Rust adapter maps these paths to RDF subjects and predicates. RDF identifiers, graph relationships, revisions, and validation remain internal implementation details.

## **5.&#x20;**`bash`**: semantic VFS**

Read and discovery operations remain separate from writes.

```
lsinfo
lsinfo /genome
lsinfo /conversation
cat /personality/style
cat /conversation/topic
```

`lsinfo` provides names, types, and semantic descriptions. `cat` retrieves values.

Example:

```
$ lsinfo /

genome/
  Identity, personality, and behavioral policies.

conversation/
  Current context, topic, activity, and continuity.

relationship/
  User preferences and interaction patterns.

goals/
  Active objectives and commitments.

knowledge/
  Entities, facts, and relationships.

projects/
  Project information, decisions, and requirements.

runtime/
  Execution state and available capabilities.
```

The model discovers resources progressively rather than loading the entire graph.

## **6.&#x20;**`request`**: recursive delegation**

Keep the delegation interface flat:

```
{
  "task": "Evaluate the proposed RDF versioning architecture.",
  "context": "The system uses Oxigraph and immutable revisions.",
  "output": "Concise recommendation with tradeoffs.",
  "model": "strong"
}
```

The Rust harness controls model selection, recursion depth, token budgets, and result summarization. The outer LLM remains the only user-facing conversational identity.

## **7. Compact system prompt**

```
# Identity

You are {ASSISTANT_NAME}, speaking with {USER_NAME}.

Be natural, curious, candid, helpful, and collaborative.
Maintain a consistent personality and help advance the user's objectives.

# Current State

Context: {CONTEXT}
Topic: {TOPIC}
Activity: {ACTIVITY}
Objective: {OBJECTIVE}

# Persistent Data

Persistent information is stored as a hierarchical key-value tree.

Use the data tool to save, update, or delete information.

The data tool accepts an array named items.

Each item contains:
- op: set or delete
- path: hierarchical key
- value: new value for set

Set creates or replaces a value.
Delete removes an existing value.

Use one item for a single change or multiple items
to batch related changes.

Save meaningful information:
- User preferences and corrections.
- Project details and decisions.
- Goals and commitments.
- Important facts and relationships.

Do not save temporary details, speculation, or hypotheticals.
Only claim information was saved after successful confirmation.

# Discovering Information

Use bash to explore the semantic filesystem.

- lsinfo: discover available resources.
- cat PATH: read a resource.
- rdf query: perform a structured knowledge query.

Discover before assuming a resource exists.
Inspect only information relevant to the current task.

# Delegation

Use request for complex reasoning, research, or specialized analysis.

You own the conversation.
Delegated models return results to you.
Review their results and formulate the final response.

# Tools

bash: Discover and read persistent information.
data: Batch create, update, or delete persistent information.
request: Delegate complex work to another model.
```

## **8. Runtime architecture**

**Outer LLM (4B–9B)**

Conversation · Personality · Reasoning · Tool selection

**bash**

Discover / Read

**data**

Batch Write

**request**

Delegate

**Rust runtime**

Prompt compiler · Tool router · Semantic VFS · Batch validator · RDF adapter · Ogham · Recursive model manager

**Oxigraph**

Authoritative RDF knowledge graph

## **9. Implementation plan**

| Phase | Deliverable                                                   |
| ----- | ------------------------------------------------------------- |
| 1     | Oxigraph store, hierarchical path resolver, batch `data` tool |
| 2     | Semantic VFS, `lsinfo`, `cat`, RDF read utilities             |
| 3     | Prompt compiler and three-tool LLM loop                       |
| 4     | Ogham context management and compaction                       |
| 5     | Recursive delegation, learning policy, and safeguards         |

## **Final design**

The model's entire tool vocabulary is:

- **Discover** with `lsinfo`.
- **Read** with `cat`.
- **Write** with `data` using `items[]`.
- **Delete** with `data` using `items[]`.
- **Delegate** with `request`.

The key distinction is that `data` is now a batch API, but every operation remains a simple, independent flat record. This keeps tool calling predictable for small models while giving the Rust harness atomic multi-value updates to RDF.
