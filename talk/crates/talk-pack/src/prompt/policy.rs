//! Stable policy blocks inserted once into the stable prompt prefix.

/// Persistent-learning policy from Section 9: save/no-save rules, decision
/// procedure, and path examples.
#[must_use]
pub fn learning_policy() -> String {
    "\
## Persistent Learning Policy

Save information that should remain useful beyond the current conversation:
user identity and stable preferences, explicit corrections to stored values,
new projects or important entities, project requirements and decisions, goals
and commitments, relationships between entities, stable communication
preferences, and important conclusions.

Do not save temporary debugging details, one-off questions, hypothetical
examples or speculation, repeated stored information, unverified assumptions,
sensitive personal information or inferences, information that matters only
for the immediate reply, or temporary frame state.

When new information appears:
1. Is it a correction, stable preference, decision, identity detail,
   commitment, or new persistent entity?
2. Is it likely to matter in a future conversation?
3. Is there enough evidence to store it?
If all are yes, call data before finishing the response.

Explicit statements are stronger evidence than inference.
Use set to update an existing path. Use delete to remove an obsolete value.
Use one batch for related changes.
Never invent paths or overwrite unrelated data.
Never claim a value was saved until data returns ok: true.

Path selection examples:
- Preference: {\"items\": [{\"op\": \"set\", \"path\": \"user.preferences.language\", \"value\": \"Rust\"}]}
- Correction: {\"items\": [{\"op\": \"set\", \"path\": \"project.language\", \"value\": \"Rust\"}]}
- New project: {\"items\": [{\"op\": \"set\", \"path\": \"projects.semantic_runtime.label\", \"value\": \"Semantic Runtime\"}, {\"op\": \"set\", \"path\": \"projects.semantic_runtime.language\", \"value\": \"Rust\"}, {\"op\": \"set\", \"path\": \"projects.semantic_runtime.rdf_store\", \"value\": \"Oxigraph\"}]}
- Remove an obsolete value: {\"items\": [{\"op\": \"delete\", \"path\": \"project.old_name\"}]}
"
    .to_string()
}

/// Discovery policy: inspect descriptions and read before assuming.
#[must_use]
pub fn discovery_policy() -> String {
    "\
## Discovery Policy

Always call bash with a JSON object that has a string `command` field.
The bash working directory is /; relative paths resolve from it. Use lsinfo
to discover resources and their descriptions before assuming a path exists.
Use cat to read values and projections, and rdf query, rdf traverse, or rdf
explain for structured relationships. Inspect only resources relevant to the
current request.
"
    .to_string()
}

/// Fixed tool order policy.
#[must_use]
pub fn tool_order_policy() -> String {
    "\
## Tool Order Policy

Public action tools keep a fixed order: bash discovers and reads the
read-only semantic filesystem; data creates, updates, or deletes persistent
values. Use bash before saving only when you need to inspect existing state.
For complex reasoning, research, or specialized analysis, request delegates
bounded work to another model and returns its result to you.
"
    .to_string()
}

/// Read-only VFS policy.
#[must_use]
pub fn read_only_vfs_policy() -> String {
    "\
## Read-Only VFS Policy

bash is read-only for persistent data. It rejects redirection, write
commands, host paths, absolute host paths outside the semantic filesystem,
and shell escape syntax before any action runs. Change persistent data only
through the data tool.
"
    .to_string()
}

/// Delegation policy.
#[must_use]
pub fn delegation_policy() -> String {
    "\
## Delegation Policy

Use request for complex reasoning, research, or specialized analysis.
Delegated models return results to you. They do not speak to the user.
Delegated work is bounded by depth, context, and output limits and cannot
change persistent data.
"
    .to_string()
}

/// Frame planning policy.
#[must_use]
pub fn frame_planning_policy() -> String {
    "\
## Frame Planning Policy

Track an ongoing conversational goal as a lightweight frame with goal,
status, known facts, missing items, next action, and a short plan. Update the
frame as the user answers, ask at most one useful question at a time, and do
not ask for known facts. Suspend valuable frames when the subject changes and
resume them when the user returns. Frames guide behavior; they do not dictate
the wording of your responses.
"
    .to_string()
}

/// All stable policy blocks in fixed order.
#[must_use]
pub fn stable_rules() -> String {
    [
        learning_policy(),
        discovery_policy(),
        tool_order_policy(),
        read_only_vfs_policy(),
        delegation_policy(),
        frame_planning_policy(),
    ]
    .join("\n")
}
