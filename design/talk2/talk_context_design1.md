# **Compact RLM design: Ogham + RDF + three tools**

The design should be deliberately small: a **4B–9B outer model**, basic tool calling, a compact prompt context, and only three tools:

- `bash` — inspect and operate on the semantic VFS.
- `data` — report and commit newly learned information to the RDF-backed state.
- `request` — delegate a bounded task to a stronger or more specialized LLM and receive a summary.

The outer model remains the only conversational interface. It does not need a sophisticated multi-agent framework, complex planning engine, or large policy ontology. Most of the intelligence comes from good context compilation, stable identifiers, simple tool contracts, and selective escalation.

The central design rule is:

**Compile only the information the model needs to conduct the current interaction. Give it short IDs for updating that information, and let it retrieve deeper details through Bash when necessary.**

## **1. Ogham's role**

Use Ogham as the **conversation-context management layer**, not as the RLM orchestrator or memory database.

Ogham already provides the useful primitives:

- `ContextSession` for incremental conversation compaction.
- Agent-aware handling of old tool results.
- Reversible compression through its CCR store.
- Structured summaries and searchable folded history.
- Token-budget enforcement.
- Stable prompt-prefix planning.

Importantly, Ogham is caller-driven: it does not invoke models, spawn agents, or make network calls. Your Rust harness owns those responsibilities.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+2



Recommended division:

| Component       | Responsibility                         |
| --------------- | -------------------------------------- |
| RDF store       | All persistent semantic data           |
| Prompt compiler | Select RDF data and generate short IDs |
| Ogham           | Compact conversation and tool history  |
| Outer LLM       | Conversation and tool selection        |
| RLM harness     | Tool dispatch and recursive delegation |
| `bash`          | Internal semantic VFS                  |
| `data`          | RDF mutations                          |
| `request`       | Escalation to another LLM              |

Do not use Ogham's CCR store as a replacement for RDF. CCR stores original folded content for conversation recovery; RDF stores durable semantic facts.

## **2. Compact prompt context**

I recommend eight data groups. The first five are mandatory identity and interaction state; the remaining three provide just enough behavioral continuity.

| # | Data group    | Contents                                                | Source      |
| - | ------------- | ------------------------------------------------------- | ----------- |
| 1 | User          | User's name                                             | RDF         |
| 2 | Assistant     | Assistant's name                                        | RDF         |
| 3 | Context       | Current context URI and label                           | RDF         |
| 4 | Topic         | Current topic URI and label                             | RDF         |
| 5 | Activity      | Current activity URI and label                          | RDF         |
| 6 | Personality   | Compact personality kernel and communication principles | RDF         |
| 7 | Continuity    | Short summary of relevant previous interaction          | RDF + Ogham |
| 8 | Active intent | Current objective, if one exists                        | RDF         |

Keep the first five explicitly visible in every outer-model prompt. The other three can be compact.

### **RDF identity model**

Each context, topic, and activity is a proper RDF resource with its own URI. The human-readable name is a separate `rdfs:label` attribute.

For example:

```
@prefix ex:   <urn:agent:> .
@prefix rdf:  <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .

ex:context/rlm-design
    rdf:type ex:Context ;
    rdfs:label "RLM System Design" .

ex:topic/compact-rdf-runtime
    rdf:type ex:Topic ;
    rdfs:label "Compact RDF Runtime" .

ex:activity/architecture-design
    rdf:type ex:Activity ;
    rdfs:label "Architecture Design" .
```

The active state references the resources, rather than copying their labels into the underlying relationship.

This lets the system rename a context without changing its identity.

### **Prompt representation**

The compiler resolves RDF resources and emits a compact representation with randomized short IDs.

```
IDENTITY
User: Mike                  [@U7K]
Assistant: Aisling          [@A2M]

CURRENT
Context: RLM System Design  [@C4P]
Topic: Compact RDF Runtime  [@T8Q]
Activity: Architecture Design [@A6N]

PERSONALITY
Curious, candid, analytical, collaborative.
Be natural, useful, and intellectually honest.
Ask purposeful questions. Explain clearly.

CONTINUITY
Designing a compact recursive conversational agent.
RDF is authoritative; Bash is its semantic interface.

ACTIVE INTENT
Design the minimal RLM architecture for 4B–9B models.

RDF PREFIXES
ag: <urn:agent:>
ctx: <urn:agent:context/>
topic: <urn:agent:topic/>
act: <urn:agent:activity/>
```

The bracketed codes are runtime aliases, not RDF identifiers. The URI remains authoritative.

## **3. Short IDs and RDF references**

Use two types of short IDs:

- `@...` identifies an RDF resource.
- `#...` identifies an editable RDF attribute (triple).

For example:

```
RESOURCE ALIASES
@U7K = ag:user/mike
@A2M = ag:assistant/aisling
@C4P = ctx:rlm-design
@T8Q = topic:compact-rdf-runtime
@A6N = act:architecture-design

EDITABLE ATTRIBUTES
#P2D = ag:user/mike rdfs:label "Mike"
#P3F = ag:assistant/aisling rdfs:label "Aisling"
#P4G = ag:currentContext ctx:rlm-design
#P5H = ag:currentTopic topic:compact-rdf-runtime
#P6J = ag:currentActivity act:architecture-design
```

The harness generates these IDs using a random short-code generator when compiling context. They should:

1. Be unique within the current prompt context.
2. Resolve to their exact RDF resource or triple.
3. Be regenerated when the context is recompiled.
4. Never be accepted as authoritative identifiers outside their mapping.
5. Be invalidated when their associated prompt context expires.

I recommend 3–5 random alphanumeric characters, with collision checking.

**Why separate resource and attribute IDs?** Updating a label should not require changing the resource URI. Likewise, creating a new relationship should not require creating a new resource.

## **4. The three tools**

The model sees only three tools. Keep their schemas flat and their operations explicit.

### **Tool 1:&#x20;**`bash`

An internal Bash shell with a custom VFS.

Purpose:

- Read detailed personality information.
- Inspect context, topic, and activity.
- Retrieve RDF resources and relationships.
- Read conversation history.
- Discover capabilities and documentation.
- Access files and other mapped resources.

Example commands:

```
ls /genome
cat /genome/personality
cat /context/current
cat /topic/current
cat /activity/current

rdf get ctx:rlm-design
rdf query "..."
rdf traverse ctx:rlm-design
```

The Bash environment should be sandboxed and have a deliberately limited command set. Its VFS can expose RDF resources as files without making those files a second source of truth.

### **Tool 2:&#x20;**`data`

The only interface for changing persistent RDF state.

Use one flat dictionary schema with a small set of operations:

| Operation | Meaning                          |
| --------- | -------------------------------- |
| `create`  | Create an RDF instance           |
| `add`     | Add an attribute or relationship |
| `set`     | Update an existing attribute     |
| `delete`  | Delete an instance or attribute  |

I would avoid separate tools for every RDF operation. One tool with four operations is easier for small models to learn.

**Proposed flat JSON schema:**

```
{
  "op": "create | add | set | delete",
  "target": "instance | attribute",
  "id": "@A2M",
  "type": "ag:Topic",
  "uri": "ag:topic/new-topic",
  "label": "New Topic",
  "subject": "@C4P",
  "predicate": "ag:relatedTopic",
  "value": "topic:new-topic",
  "value_type": "resource | literal",
  "datatype": "xsd:string"
}
```

All fields are optional except `op`; the harness validates which fields are required for each operation.

**Operation semantics**

**Create an instance**

```
{
  "op": "create",
  "type": "ag:Topic",
  "uri": "ag:topic/new-topic",
  "label": "New Topic"
}
```

The harness creates the RDF resource and its `rdf:type` and `rdfs:label` statements. It returns a new resource alias.

**Add an attribute**

```
{
  "op": "add",
  "subject": "@C4P",
  "predicate": "ag:relatedTopic",
  "value": "topic:new-topic",
  "value_type": "resource"
}
```

**Update an existing attribute**

```
{
  "op": "set",
  "id": "#P2D",
  "value": "Michael"
}
```

**Delete an attribute**

```
{
  "op": "delete",
  "target": "attribute",
  "id": "#P2D"
}
```

**Delete an instance**

```
{
  "op": "delete",
  "target": "instance",
  "id": "@T8Q"
}
```

Deleting an instance should have an explicit policy for its inbound and outbound triples. Default to rejecting deletion if it has inbound references, unless the caller explicitly requests a supported cascade operation.

### **Prefix and short-ID resolution**

Use standard Turtle-style prefix notation:

```
ag:       <urn:agent:>
ctx:      <urn:agent:context/>
topic:    <urn:agent:topic/>
act:      <urn:agent:activity/>
rdf:      <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
rdfs:     <http://www.w3.org/2000/01/rdf-schema#>
xsd:      <http://www.w3.org/2001/XMLSchema#>
```

The data tool accepts:

- Full URIs.
- Prefixed URIs such as `topic:design`.
- Resource aliases such as `@T8Q`.
- Attribute aliases such as `#P2D`.

The harness resolves aliases before constructing RDF operations.

For `set` and `delete`, an attribute alias resolves to the exact triple, not merely the subject. This is important when a resource has several attributes with the same predicate.

**Important:** `add` and `set` should return the resulting resource and attribute aliases so the model can continue working with newly created data without guessing identifiers.

## **5. Tool 3:&#x20;**`request`

This is the recursive escalation mechanism.

The outer model uses it when a task exceeds its practical reasoning or context capabilities.

Examples:

- Complex technical research.
- Large document analysis.
- Difficult architectural comparisons.
- Multi-step reasoning.
- Complicated planning.
- Tasks that benefit from a stronger model.

Keep the request schema equally simple:

```
{
  "task": "Evaluate the proposed RDF versioning architecture.",
  "context": "The system uses Oxigraph and immutable RDF revisions.",
  "output": "Concise recommendation with tradeoffs.",
  "model": "strong"
}
```

The harness:

1. Receives the request.
2. Builds a bounded context for the delegated model.
3. Includes relevant RDF resources and VFS information.
4. Calls the selected model.
5. Optionally allows bounded recursive delegation.
6. Produces a concise result.
7. Returns the result to the original model.

The inner model does not communicate directly with the user.

I would make the returned result structured but small:

```
REQUEST: completed

SUMMARY:
Use immutable change graphs with parent revision references.

FINDINGS:
- Preserve historical revisions.
- Validate changes before commit.
- Use snapshot reads.

RECOMMENDATION:
Implement a small revision coordinator above Oxigraph.

UNCERTAINTIES:
Merge conflict policy requires further design.
```

The outer model decides how to use this information and communicates the answer.

## **6. Ogham conversation management**

Use one `ContextSession` for each user conversation.

The basic loop:

```
Receive user message
       |
Append to Ogham ContextSession
       |
Compile RDF context
       |
Build model messages
       |
Ogham compaction and budget enforcement
       |
Call outer LLM
       |
     / | \
    /  |  \
 bash data request
    \  |  /
     Tool results
       |
Append tool results to Ogham
       |
Call outer LLM again
       |
Final response
```

Use Ogham's message metadata to classify tool calls and results. Preserve system instructions, the latest user query, errors, and explicitly pinned content. Old successful tool results can be cleared into reversible CCR references.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://raw.githubusercontent.com\&sz=32)

GitHub+1



For this architecture, I would:

- Pin the system prompt and current RDF context.
- Keep the latest user message untouched.
- Preserve tool errors.
- Retain the most recent few tool results.
- Fold older tool results into CCR.
- Use structured summaries for continuity.
- Recompile the RDF state on each new outer-model inference.

Ogham's `ContextSession` is particularly appropriate because it compacts the active conversation tail incrementally rather than repeatedly rebuilding the entire history.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://raw.githubusercontent.com\&sz=32)

GitHub+1



## **7. Compact system prompt template**

This is the actual instruction set I would give the 4B–9B model.

# Identity

You are {ASSISTANT_NAME}. You are speaking with {USER_NAME}.

Be natural, helpful, curious, candid, and collaborative. Maintain a consistent personality. Understand the user's intent and help advance their objectives.

# Current State

- Context: {CONTEXT_LABEL} [{CONTEXT_ID}]
- Topic: {TOPIC_LABEL} [{TOPIC_ID}]
- Activity: {ACTIVITY_LABEL} [{ACTIVITY_ID}]

These are RDF resources with unique URIs. Their labels are editable attributes.

# Memory and Data

RDF is the authoritative source of persistent information.

The prompt contains selected RDF data, each with a short randomized ID.

- `@ID` identifies an RDF resource.
- `#ID` identifies an editable RDF attribute.
- Turtle-style prefixes identify RDF URIs.
- Use the `data` tool whenever you learn a new persistent fact, preference, decision, relationship, or relevant change.
- Use `set` to update an existing attribute.
- Use `add` to create an attribute or relationship.
- Use `create` to create an instance.
- Use `delete` to remove an instance or attribute.
- Never invent IDs or URIs.
- Do not save temporary conversational details as permanent knowledge.
- Do not silently replace uncertain inferences with established facts.

# Tools

`bash`: Inspect the internal semantic VFS and retrieve additional information.

`data`: Create, update, and delete RDF instances and attributes. Report newly learned information through this tool.

`request`: Delegate complex work to a stronger model. Provide a clear objective, necessary context, and desired output.

# Behavior

Handle straightforward requests directly.

Use Bash when more context is needed. Use Data when persistent information changes. Use Request when deeper reasoning or research is warranted.

You own the user conversation. Delegated models do not communicate with the user. Review their results and formulate your own response.

Keep the conversation focused and avoid unnecessary tool calls.

The harness replaces the template variables and inserts the current RDF data and prefix mappings before inference.

## **8. Recommended Rust implementation**

Keep the runtime small. I would start with these modules:

```
src/
├── main.rs
├── runtime.rs          # Outer LLM loop
├── prompt.rs           # RDF → prompt compiler
├── tools/
│   ├── bash.rs         # Semantic VFS
│   ├── data.rs         # RDF mutations
│   └── request.rs      # Model escalation
├── rdf/
│   ├── store.rs        # Oxigraph
│   ├── aliases.rs      # Short-ID resolution
│   └── prefixes.rs    # Turtle prefix handling
├── context/
│   ├── ogham.rs        # ContextSession integration
│   └── continuity.rs   # Session summaries
└── models/
    └── client.rs       # Outer and delegated LLM clients
```

Suggested dependencies:

- [Ogham](https://github.com/signalbreak-labs/ogham?utm_source=chatgpt.com) — context management.
- [Oxigraph](https://github.com/oxigraph/oxigraph?utm_source=chatgpt.com) — RDF storage and SPARQL.
- [Serde](https://serde.rs/?utm_source=chatgpt.com) — tool arguments and results.
- [Tokio](https://tokio.rs/?utm_source=chatgpt.com) — asynchronous execution.

### **Initial token budget**

For a 4B–9B model, start with a compact, measurable budget rather than trying to fill the context window.

| Prompt component               | Initial target     |
| ------------------------------ | ------------------ |
| System instructions            | 350–500 tokens     |
| Identity and current RDF state | 150–300 tokens     |
| Personality and continuity     | 100–200 tokens     |
| Tool definitions               | 250–450 tokens     |
| Recent conversation            | 1,000–2,000 tokens |
| Output reserve                 | Model-dependent    |

These are starting targets, not fixed model limits. Measure actual tool-schema and tokenizer costs for the selected model.

## **9. The resulting design**

**Outer LLM · 4B–9B**

Personality · Current context · User interaction

**bash**

Read VFS

**data**

Update RDF

**request**

Escalate

**Ogham**

History compaction · CCR · Token budgeting

**RDF / Oxigraph**

Identity · Context · Topic · Activity · Memory · Goals

**My strongest recommendation:** keep the model-facing interface exactly this small. Three tools, eight prompt data groups, two kinds of short IDs, and one RDF store. Let the Rust harness handle alias resolution, validation, context compilation, recursion limits, and Ogham compaction. That shifts complexity out of the small model and into deterministic code, where it is easier to test and maintain.

Repository references: [Ogham](https://github.com/signalbreak-labs/ogham?utm_source=chatgpt.com) · [Oxigraph](https://github.com/oxigraph/oxigraph?utm_source=chatgpt.com) · [Ogham integration guide](https://github.com/signalbreak-labs/ogham/blob/main/docs/integration.md?utm_source=chatgpt.com).
