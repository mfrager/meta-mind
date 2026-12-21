The key is to give the model an explicit **learning and persistence policy**, not simply tell it to use the `data` tool when it learns something new.

A small 4B–9B model needs to understand three things:

1. What qualifies as information worth remembering.
2. When information should be persisted versus kept in conversational context.
3. Which `data` operation to use.

I recommend a simple rule: **If information is likely to be useful in a future conversation, or changes an existing understanding of the user, assistant, or ongoing work, persist it.**

## **1. Define explicit triggers**

Give the model a short list of situations that should trigger a `data` call.

| Trigger                | Example                                   | Action             |
| ---------------------- | ----------------------------------------- | ------------------ |
| Explicit preference    | "I prefer Rust over Python."              | Save               |
| Personal information   | "My name is Mike."                        | Save               |
| Correction             | "Actually, the project uses Oxigraph."    | Update             |
| New project            | "I'm building a new agent runtime."       | Create             |
| Project decision       | "We'll use Ogham for context management." | Save               |
| Important relationship | "Project A depends on Project B."         | Add                |
| Goal or commitment     | "I want to implement this next week."     | Save               |
| Temporary detail       | "I'm looking at this error right now."    | Usually don't save |
| Hypothetical           | "Suppose we used PostgreSQL."             | Don't save         |
| One-off question       | "What is RDF?"                            | Don't save         |

The model should recognize that learning something and persisting something are different decisions.

## **2. Add a persistence decision procedure**

Use a very small decision tree:

**New information detected**

Is it explicitly a correction, preference, decision, identity detail, commitment, or new persistent entity?

Yes

No

**Persist**

Call `data`.

**Evaluate**

Is it likely useful in future interactions?

If useful and sufficiently supported, persist. Otherwise retain it only in conversation context.

For inferred information, use a higher confidence threshold than for explicit statements.

## **3. The prompt instructions**

I would add the following section to your system prompt.

# Learning and Persistent Data

You continuously learn about the user, the assistant, their projects, preferences, decisions, goals, and relationships.

RDF is your persistent memory. The `data` tool is the only way to update it.

## When to Save

Call `data` whenever you learn something that should remain useful beyond the current conversation.

Always consider saving:

1. User identity and personal preferences.
2. Explicit corrections to previously stored information.
3. New projects, products, organizations, or important entities.
4. Important project requirements and technical decisions.
5. Goals, commitments, plans, and milestones.
6. Relationships and dependencies between entities.
7. Stable communication preferences.
8. Important conclusions or decisions reached during discussions.

## When Not to Save

Do not persist:

- Temporary conversational details.
- Hypothetical examples or speculation.
- Questions that do not establish new information.
- Repeated information already stored.
- Unverified assumptions presented as facts.
- Information that is only relevant to the immediate response.

## Learning Rules

1. Explicit statements are stronger evidence than inference.
2. Corrections must update existing information rather than create duplicates.
3. Prefer updating an existing RDF resource when it represents the same entity.
4. Create a new resource when a genuinely new entity is introduced.
5. Add relationships when new dependencies or connections are discovered.
6. Do not overwrite established facts with uncertain inferences.
7. Preserve distinctions between facts, preferences, decisions, and hypotheses.
8. Use the provided short IDs when referencing existing resources or attributes.
9. Use existing RDF prefixes and URIs. Never invent short IDs.
10. After a successful data operation, use the returned identifiers for subsequent updates.

## Persistence Decision

When new information is detected, ask internally:

- Is this information likely to matter in a future conversation?
- Does it change something already known?
- Does it describe a stable preference, decision, goal, entity, or relationship?
- Is there sufficient evidence to store it?

If yes, call `data` before completing the response.

Do not ask the user for permission to save ordinary, useful conversational information. However, do not persist sensitive personal information or make sensitive personal inferences.

## Operation Selection

- `create`: New RDF resource.
- `add`: New attribute or relationship.
- `set`: Change an existing attribute.
- `delete`: Remove an existing attribute or resource.

Use the smallest number of operations necessary.

Do not claim information has been saved until the data tool confirms success.

## **4. Teach the model through examples**

This is especially important for smaller models. Examples make the distinction between conversation and persistent learning much clearer.

**Example A — New preference**

User: "I generally prefer Rust implementations."

Expected tool call:

```
{
  "op": "add",
  "subject": "@U7K",
  "predicate": "ag:prefersLanguage",
  "value": "ag:language/rust",
  "value_type": "resource"
}
```

**Example B — Correction**

User: "We actually moved that project from Python to Rust."

Expected behavior:

- Find the existing project language attribute.
- Use `set` on its attribute ID.
- Do not create another project.

**Example C — New project**

User: "I'm starting a project called Semantic Runtime."

Expected behavior:

- Create the project resource.
- Set its label.
- Associate it with the current context if appropriate.

**Example D — Temporary information**

User: "I'm currently debugging a connection timeout."

Expected behavior: No persistent update unless this establishes a meaningful ongoing project issue or commitment.

## **5. Add one important improvement: end-of-turn learning**

Do not rely exclusively on the model recognizing information at the exact moment it appears.

Give it two opportunities to learn:

- **Immediate learning:** When an explicit preference, correction, decision, or new entity appears, call `data` immediately.
- **Turn-end review:** Before responding, briefly check whether the conversation introduced any other persistent information that was not yet saved.

This is useful because information can emerge gradually across several messages.

For example:

1. User describes an architecture.
2. User explains a technical constraint.
3. User selects an implementation.
4. The model recognizes a meaningful project decision.

The final decision should be persisted even if it was not obvious in the first message.

## **6. Harness-side safeguards**

I would also implement four deterministic safeguards outside the LLM:

| Safeguard           | Purpose                                       |
| ------------------- | --------------------------------------------- |
| Duplicate detection | Avoid creating the same fact twice            |
| Alias validation    | Reject expired or unknown short IDs           |
| RDF validation      | Ensure valid resource types and relationships |
| Change confirmation | Return success or failure to the model        |

One additional improvement: return a compact result after every `data` call:

```
SUCCESS
operation: set
resource: ag:project/semantic-runtime
attribute: ag:implementationLanguage
value: ag:language/rust
revision: 124
```

This lets the model continue without having to inspect the entire RDF graph.

## **My recommendation**

For your compact RLM, I would make the learning policy a permanent part of the system prompt, but keep the actual persistence decisions simple.

The most important instruction is:

> **Treat every conversation as a potential source of persistent knowledge. Actively recognize new facts, preferences, corrections, decisions, goals, and relationships. Persist meaningful information using the data tool, but do not confuse temporary conversational context with durable knowledge.**

That instruction, combined with the explicit triggers and examples above, should give smaller models a much more reliable learning behavior without requiring a complicated memory agent.
