# Ontology releases

Versioned releases use immutable version IRIs
`urn:mm:ontology:<name>:<ver>` (mirrors the cubecast registry pattern).
This file is the release log; the Turtle skeletons are the source of truth
until SHACL validation rules land (deferred: module-level checks in v1).

## 0.1.0 — 2026-11-30 (substrate skeleton, Phase 8)

- `urn:mm:ontology:core:0.1.0` — `core.rdf`: Being, Person, Conversation,
  Topic, name/participant/currentTopic/label/identityStatus/role.
- `urn:mm:ontology:identity:0.1.0` — `identity.rdf` (Phase 1).
- `urn:mm:ontology:conversation:0.1.0` — `conversation.rdf` (Phase 1).
- `urn:mm:ontology:memory:0.1.0` — `memory.rdf` (Phase 1): Memory,
  MemoryContext, memoryType, content.
- `urn:mm:ontology:user:0.1.0` — `user.rdf`: Preference, preference
  key/value, preference link (backs `user.preferences`).
- `urn:mm:ontology:goals:0.1.0` — `goals.rdf`: Goal, goalState, priority,
  dependsOn (backs `goals.create/complete/prioritize/progress`).
- `urn:mm:ontology:cognition:0.1.0` — `cognition.rdf`: Principle,
  Evaluation, evidence, assumption (backs `cognition.evaluate/principles`).
- `urn:mm:ontology:agent:0.1.0` — `agent.rdf`: AgentSession, purpose,
  sessionState, budget (backs `agent.create/submit/inspect/steer/interrupt`).
- `urn:mm:ontology:capabilities:0.1.0` — `capabilities.rdf`: Capability,
  capabilityId, ownedBy (backs `capabilities.list/resolve/describe`).

Validation rules: module-level checks in v1 (each module validates its JSON
in/out; the graph tool enforces manifest ownership). SHACL-style
declarations remain future work — do not mistake these skeletons for a
validated OWL release.
