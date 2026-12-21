# **Ogham Prompting Strategy: Accumulation, Compaction, and Context Compilation**

The cleanest design is to treat Ogham as a **conversation-history manager between the Rust runtime and the outer LLM**, not as the prompt compiler or the persistent memory system.

There are three distinct responsibilities:

1. **Context compiler:** Builds the stable system prompt and injects the current RDF-derived identity, personality, context, topic, activity, and relevant knowledge.
2. **Ogham:** Accumulates conversation messages, manages token budgets, folds older conversation content, and preserves recoverable history.
3. **Inference runtime:** Decides when to invoke the model, when to compact, and how to assemble the final message sequence.

The important separation is that **RDF supplies the current semantic truth, while Ogham manages the conversational history that led to the current turn.** Compaction must never silently replace or overwrite the authoritative RDF knowledge graph.

## **1. Overall architecture**

**RDF / Oxigraph**

Identity · Personality · Policies · Current state · Knowledge

**Original Context Compiler**

Resolve RDF · Select relevant data · Compile system prompt

**Prompt Assembly**

Compiled system context + Ogham conversation history + current turn

**Outer LLM**

Reason · Respond · Call tools

**Ogham ContextSession**

Accumulate messages · Track tokens · Compact at thresholds · Preserve history

The runtime coordinates the loop. Ogham manages conversational context; RDF remains the durable knowledge source.

There is one important refinement: Ogham should not be treated as a one-way output stage after inference. It must receive the messages as they happen, including tool calls and tool results, so its context state is continuously maintained.

## **2. The context compiler: preserve the original design**

The original context compiler remains responsible for translating the RDF world model into a compact model-facing system context. Ogham does not replace it.

The compiler runs at conversation initialization and whenever relevant semantic state changes.

### **Compiler inputs**

| Source                                  | Compiled output          |
| --------------------------------------- | ------------------------ |
| `user.name`                             | User identity            |
| `assistant.name`                        | Assistant identity       |
| `personality.*`                         | Personality instructions |
| `behavior.*`                            | Core behavioral policies |
| `conversation.context`                  | Current context          |
| `conversation.topic`                    | Current topic            |
| `conversation.activity`                 | Current activity         |
| `goals.active`                          | Active objective         |
| Relevant project and relationship paths | Task-specific context    |

### **Compiler output**

The compiler produces one stable system message:

```
# Identity

You are Aisling, speaking with Mike.

Be natural, curious, candid, helpful, and collaborative.
Maintain a consistent personality.

# Current State

Context: RLM Design
Topic: Ogham Prompt Management
Activity: Architecture Design

# Behavioral Rules

- Understand the user's intent.
- Use persistent knowledge when relevant.
- Save meaningful new information.
- Use tools when they materially improve the result.
- Maintain continuity across turns.

# Tool Instructions

bash: Discover and read the semantic VFS.
data: Create, update, or delete persistent data.
request: Delegate complex work to another model.

# Conversation Continuity

You are continuing an existing conversation.
Use the conversation history to understand prior decisions,
questions, and unresolved work.
```

This is a template, not a fixed prompt. The compiler fills it using RDF queries and selects only the relevant behavioral instructions and context.

### **Important compiler rule**

The compiler must distinguish between:

- **Stable instructions:** identity, personality, fundamental behavior, tool usage.
- **Dynamic context:** current topic, activity, active objective, relevant project details.

Stable instructions should remain byte-identical across turns whenever possible. Dynamic context should only be refreshed when its source data changes or the conversation context materially changes.

This preserves provider prompt caching and avoids repeatedly changing the beginning of the prompt.

## **3. Ogham session configuration**

Create one `ContextSession` per conversation.

Use its append-only model: new messages are pushed into the session, and previously folded messages remain frozen. This avoids repeatedly compacting the entire conversation.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://docs.rs\&sz=32)

Rust+1



Recommended initial configuration:

**Example token thresholds**

Normal accumulation

**0–64%**

Soft compaction trigger

**65%**

Hard compaction threshold

**80%**

Maximum permitted prompt

**85%**

Illustrative policy for a model's usable context budget, not Ogham's built-in default thresholds.

I recommend three configurable values:

| Setting          | Default | Purpose                                   |
| ---------------- | ------- | ----------------------------------------- |
| `compact_at`     | 65%     | Start normal compaction                   |
| `compact_target` | 50%     | Desired usage after compaction            |
| `hard_limit`     | 85%     | Force budget enforcement before inference |

These percentages are measured against the usable prompt budget, not the raw context window.

For example, assume a model has a 32,768-token context window:

| Allocation           | Tokens |
| -------------------- | ------ |
| Maximum context      | 32,768 |
| Output reserve       | 4,096  |
| Safety margin        | 1,638  |
| Usable prompt budget | 27,034 |
| Soft trigger (65%)   | 17,572 |
| Target (50%)         | 13,517 |
| Hard limit (85%)     | 22,979 |

The system prompt and compiled RDF context count toward the prompt budget.

### **Why use both thresholds and a target?**

If compaction triggers at 65% and only reduces usage to 63%, the next few turns can trigger another compaction almost immediately.

Instead, compact toward 50%. This creates room for the next several turns and reduces unnecessary processing.

The hard limit is a separate safeguard. It ensures the prompt cannot exceed the available budget, even if one tool result is unexpectedly large.

## **4. What gets accumulated?**

Accumulate the complete conversation in chronological order.

The message sequence should include:

| Message                   | Treatment                            |
| ------------------------- | ------------------------------------ |
| Compiled system prompt    | Protected / pinned                   |
| User messages             | Preserve recent messages             |
| Assistant responses       | Accumulate                           |
| Assistant tool calls      | Preserve structured call information |
| Tool results              | Compress or clear when stale         |
| Tool errors               | Preserve                             |
| Delegated request results | Accumulate as tool results           |
| Latest user message       | Protected                            |
| Latest assistant response | Preserve                             |

For the tool-enabled runtime, prefer Ogham's `RichMessage` / `compact_rich` support when you need to preserve structured tool calls, images, and references. Avoid flattening tool-call structures into ordinary text if the provider expects native tool-call message structures.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://docs.rs\&sz=32)

Rust+1



### **Tool call example**

The runtime receives:

```
USER:
Review the project architecture.

ASSISTANT:
I will inspect the current project details.

ASSISTANT TOOL CALL:
bash("lsinfo /projects")

TOOL:
projects/
  current/
  archived/

ASSISTANT TOOL CALL:
bash("cat /projects/current/architecture")

TOOL:
[Large architecture document]

ASSISTANT:
The architecture uses Oxigraph...
```

All of these messages enter the same conversation session.

Ogham's agent-aware policy can clear stale successful tool results into reversible CCR references, while retaining important errors and protected content.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub



**Important:** Never remove a tool call while retaining a result that no longer has a corresponding call in the provider's required message structure. Preserve valid tool-call/result relationships when compacting rich messages.

## **5. Exact accumulation and compaction process**

The runtime should use a simple event-driven loop.

1. **Initialize conversation**
   - Create the RDF-backed context compiler.
   - Compile the system prompt.
   - Create one Ogham `ContextSession`.
   - Insert the system message as protected context.
   - Initialize the token budget and compaction policy.
2. **Receive user message**
   - Append the user message to Ogham.
   - Count or estimate the current prompt tokens.
   - Check whether the soft threshold has been reached.
3. **Compact if necessary**
   - If usage is below 65%, continue.
   - If usage reaches 65%, call `session.compact()`.
   - Use the configured target to reduce accumulated context.
   - Preserve recent turns and protected content.
   - Record all folds and statistics.
4. **Assemble model prompt**
   - Retrieve the compiled system context.
   - Obtain the current session messages.
   - Append any newly retrieved RDF context.
   - Check the hard token limit.
5. **Call the outer LLM**
   - Send the complete message sequence.
   - Receive an assistant response, tool call, or final answer.
6. **Accumulate response**
   - Push the assistant message into Ogham.
   - If it contains tool calls, execute them.
   - Push tool results and errors.
   - Repeat until the assistant produces its final response.
7. **Finish turn**
   - Preserve the final assistant message.
   - Update the RDF context compiler if semantic state changed.
   - Record the turn and compaction statistics.

### **The key detail: compact before inference, not just after a user message**

A single assistant turn can contain several tool calls and very large tool results.

Therefore, check thresholds after every appended message, especially after tool results. Before every model inference, perform a final budget check.

This prevents a tool-heavy assistant turn from overflowing the context window before the next user message arrives.

## **6. Original context compiler and Ogham working together**

I recommend splitting the compiler output into two parts. This is the most important architectural refinement.

**A. Stable system context**

Compiled once, or when fundamental instructions change:

- Assistant identity.
- User identity.
- Personality.
- Fundamental behavioral rules.
- Tool definitions and instructions.
- VFS discovery instructions.

This is the stable prompt prefix.

**B. Dynamic semantic context**

Compiled from RDF for each inference:

- Current context.
- Current topic.
- Current activity.
- Active goals.
- Relevant project information.
- Relevant user preferences.
- Newly learned facts relevant to the current task.

This is a small context overlay.

The dynamic overlay is not accumulated as another conversation message. The runtime inserts the latest version into the outgoing prompt immediately before inference.

This avoids a common problem: the conversation history might say the current topic is one thing while a newer RDF update says it is something else.

### **Final prompt assembly**

```
[STABLE SYSTEM PROMPT]
  Identity
  Personality
  Behavioral policies
  Tool instructions

[DYNAMIC RDF CONTEXT]
  Current context
  Current topic
  Current activity
  Active objective
  Relevant knowledge

[OGHAM CONVERSATION]
  Earlier folded conversation
  Recent conversation messages
  Latest user message

[INFERENCE]
```

The stable prefix is cache-friendly. The dynamic context remains current. Ogham can compact conversation history without accidentally freezing old RDF state.

## **7. Threshold configuration**

Keep configuration small and independent of the Ogham API.

```
[context]
enabled = true

# Percentage of usable prompt budget
compact_at = 65
compact_target = 50
hard_limit = 85

# Preserve recent conversation
recent_turns = 4

# Context allocation
output_reserve = 4096
safety_margin = 0.05

# Ogham
compression = "safe_agent_default"
reversible = true
retention = "keep_all"
```

`recent_turns` is a desired preservation policy, not a guarantee that Ogham's default age-based rules will preserve exactly four turns. Configure the protected tail through the applicable Ogham policy and verify it with tests.

### **Example threshold behavior**

Assume the usable budget is 27,034 tokens.

| Current usage | Runtime action         |
| ------------- | ---------------------- |
| 8,000         | Accumulate             |
| 12,000        | Accumulate             |
| 17,000        | Accumulate             |
| 17,600        | Trigger compaction     |
| 13,500        | Continue               |
| 20,000        | Accumulate             |
| 23,000        | Hard-limit enforcement |

The host measures usage and decides when to call Ogham. Ogham performs the actual compaction. It does not independently run a background threshold watcher. Its operations are deterministic library calls.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



## **8. Rust runtime pseudocode**

This illustrates the orchestration rather than claiming to be a drop-in implementation for every Ogham 0.4 API detail.

```
struct ConversationRuntime {
    compiler: ContextCompiler,
    session: ContextSession,
    ccr: Arc<dyn CcrStore>,
    config: ContextPolicy,
}

async fn process_message(
    &mut self,
    user_message: Message,
) -> Result<Response> {

    // 1. Accumulate the incoming message.
    self.session.push(user_message);

    // 2. Check the current context size.
    if self.should_compact().await? {
        self.compact().await?;
    }

    loop {
        // 3. Compile the latest RDF context.
        let dynamic_context =
            self.compiler.compile_current().await?;

        // 4. Assemble the prompt.
        let messages = self.assemble_prompt(dynamic_context)?;

        // 5. Enforce the hard budget.
        self.enforce_hard_limit(messages).await?;

        // 6. Invoke the outer model.
        let response = self.model.complete(messages).await?;

        // 7. Accumulate the assistant response.
        self.push_response(&response);

        // 8. Compact if tool results or response caused growth.
        if self.should_compact().await? {
            self.compact().await?;
        }

        // 9. Continue if the assistant requested tools.
        if response.has_tool_calls() {
            let results = self.execute_tools(response).await?;

            for result in results {
                self.session.push(result);
            }

            if self.should_compact().await? {
                self.compact().await?;
            }

            continue;
        }

        // 10. Return final answer.
        return Ok(response.into_final());
    }
}
```

### **Compaction operation**

Conceptually:

```
async fn compact(&mut self) -> Result<()> {
    let step = self.session.compact().await?;

    self.metrics.record_compaction(&step);
    self.fold_ledger.record(step);

    Ok(())
}
```

The `ContextSession` owns the incremental compaction state. The host owns the trigger policy, metrics, and inference orchestration.

The Ogham README documents this incremental `push` → `compact` → `messages` workflow directly.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



## **9. What happens to compacted messages?**

Ogham provides reversible compaction through its CCR (Context Compression & Retrieval) store.

For example, a large successful tool result can become:

```
[tool:file_read]
Result cleared (2,450 tokens).
Original retrievable via <<ccr:abc123...>>
```

The original content remains available in CCR.

This gives the runtime three levels of context:

| Layer                         | Storage       | Purpose                               |
| ----------------------------- | ------------- | ------------------------------------- |
| Current conversation          | Ogham session | Active prompt context                 |
| Folded conversation           | CCR           | Reversible historical content         |
| Persistent semantic knowledge | Oxigraph      | Durable facts, decisions, preferences |

When the model needs information from an old folded message, the runtime can search Ogham's recall index and retrieve the original content.

I would expose that capability through the existing VFS rather than another model-facing tool:

```
lsinfo /conversation/history
cat /conversation/history/folds
cat /conversation/history/folds/abc123
```

The Rust harness resolves the references and retrieves the original CCR content.

A useful distinction: **CCR retrieval is not the same as semantic memory retrieval.** CCR recovers something that was said or returned earlier. RDF stores information that has been extracted and accepted as durable knowledge.

## **10. Error handling and safeguards**

Keep these rules in the runtime:

1. Never discard the latest user message.
2. Never discard system instructions or active tool-call structure.
3. Preserve tool errors and unresolved work.
4. Preserve recent conversation messages verbatim where possible.
5. Never silently send an oversized prompt.
6. If compaction fails, retain the original messages and report the budget failure.
7. Keep CCR originals available for every live reference.
8. Rebuild dynamic RDF context without duplicating stale context messages.
9. Record compaction statistics and fold records.
10. Never treat a compressed conversation summary as authoritative RDF knowledge.

Ogham already emphasizes fail-closed compaction, protected messages, auditable fold records, and reversible storage.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



One important operational detail: use a persistent CCR backend if conversation recovery must survive process restarts. Ogham 0.4 defaults to in-memory CCR; SQLite and fjall are optional features. Also decide how long folded history should be retained. `KeepAll` is safest for recovery but allows storage growth.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://docs.rs\&sz=32)

Rust+1



## **11. Recommended Rust module structure**

```
src/
├── context/
│   ├── compiler.rs       # RDF -> system context
│   ├── identity.rs       # Identity and personality
│   ├── dynamic.rs        # Current topic/activity/goals
│   ├── policy.rs         # Threshold configuration
│   └── assembly.rs       # Final provider prompt
│
├── conversation/
│   ├── session.rs        # Ogham ContextSession
│   ├── accumulator.rs    # Message accumulation
│   ├── compactor.rs      # Threshold-triggered compaction
│   ├── recall.rs         # CCR retrieval
│   ├── ledger.rs         # Fold records
│   └── metrics.rs        # Token and compaction statistics
│
└── runtime/
    ├── inference.rs      # Model invocation
    ├── tools.rs          # Tool execution
    └── turn.rs           # Turn orchestration
```

## **12. Final recommendation**

**Three independent responsibilities**

Compiler

**What should the model know right now?**

RDF supplies identity, personality, policies, current state, and relevant knowledge.

Ogham

**What has happened in this conversation?**

Ogham accumulates messages, compacts at thresholds, and retains reversible historical content.

Runtime

**When should the model be invoked?**

Rust controls thresholds, assembles prompts, executes tools, and enforces context limits.

The resulting design is intentionally simple:

- One Ogham session per conversation.
- One stable compiled system prompt.
- One freshly compiled RDF context overlay per inference.
- Append every user, assistant, and tool message.
- Compact at 65%, targeting 50%.
- Enforce a hard limit at 85%.
- Keep folded originals in CCR.
- Keep durable knowledge in RDF.

This gives you incremental, reversible conversation compaction without turning Ogham into a second memory system or allowing conversation history to become confused with the current semantic state.

**Useful implementation reference:** [Ogham repository and integration examples](https://github.com/signalbreak-labs/ogham?utm_source=chatgpt.com) · [ContextSession API documentation](https://docs.rs/ogham/latest/ogham/session/index.html?utm_source=chatgpt.com).
