# Plugin Catalog

This file lists the small coordinated set.
It comes from `vfs_plugin_architecture.md` sections 3.4 to 3.6.

One ID stands for one power.
Small acts are calls, not IDs.
Many plugins can feed one ID.

## Sections

- `runtime`
- `identity`
- `conversation`
- `prompt`
- `graph`
- `memory`
- `agent`
- `model`
- `tools`
- `environment`

## Runtime

- `runtime.context` — SharedState
- `runtime.scheduler` — Exclusive
- `runtime.audit` — Exclusive write, Broadcast read

Dropped as IDs: `runtime.session`, `runtime.clock`, `runtime.config`, `runtime.lifecycle`, `runtime.cancellation`, `runtime.execution`. They are fields or calls.

## Identity

- `identity.service` — Exclusive

Dropped as IDs: `user.profile`, `user.preferences`, `user.permissions`, `user.tenant`. They are data on the identity face.

## Conversation

- `conversation.history` — Aggregator

Dropped as IDs: `conversation.service`, `conversation.append`, `conversation.tail`, `conversation.topic`. They are calls or call args.

## Prompt

- `prompt.assemble` — Aggregator

Dropped as IDs: `context.assembler`, `context.window`, `context.evidence`. They are calls or call args.

## Graph

- `graph.query` — Aggregator
- `graph.mutate` — Pipeline (check, write, index)

Dropped as IDs: `graph.service`, `graph.schema`, `graph.transaction`, `graph.namespace`, `graph.reasoner`, `graph.provenance`, `graph.embedding`, `graph.index`. They are args or pipeline stages.

## Memory

- `memory.store` — Broadcast to many stores
- `memory.recall` — Aggregator
- `memory.policy` — SharedState

Dropped as ID: `memory.service`, `memory.associate`. Associate is a rank rule in recall.

Example: graph store, vector store, and episodic store give `memory.recall`. Consolidation takes recall plus `runtime.scheduler`.

## Agent

- `agent.manage` — Pipeline (make, send, watch, stop)

Dropped as IDs: `agent.registry`, `agent.create`, `agent.submit`, `agent.inspect`, `agent.steer`, `agent.interrupt`, `agent.execution`, `agent.coordination`, `agent.policy`. They are calls or find acts.

## Model

- `llm.complete` — Aggregator with route
- `llm.embeddings` — MultiProvider

Dropped as IDs: `llm.service`, `llm.registry`, `llm.routing`, `llm.streaming`, `llm.tokens`, `llm.structured`, `llm.tools`. They are call flags.

## Tools

- `tools.execute` — Pipeline (prove, allow, run)
- `capabilities.resolve` — Aggregator

Dropped as IDs: `tools.registry`, `tools.register`, `tools.policy`, `tools.validation`, `capabilities.registry`, `capabilities.describe`. Register is a manager act. Prove and allow are pipeline stages.

## Environment

- `environment.files` — routed Exclusive per mount
- `environment.exec` — Pipeline

Dropped as IDs: `environment.service`, `environment.bash`, `environment.process`, `environment.container`, `environment.network`, `environment.secrets`, `environment.artifacts`. They are backends or call flags.

## Events, all Broadcast

- `session.lifecycle` (was started, ending, ended)
- `plugin.lifecycle` (was loading, loaded, unloading, unloaded, failed)
- `tool.lifecycle` (was registered, executed)
- `agent.lifecycle` (was started, completed, failed)
- `data.changed` (was conversation.updated, memory.stored, graph.changed, configuration.changed)

## Substrate-facing tools

These six tools stay unchanged.
Plugins feed them. The substrate controls model exposure.

- `context`
- `invoke`
- `graph`
- `topic.refresh`
- `agent`
- `system`

## Native modules

These eight modules ship in the `core` pack as section members, not as apart services.

- `identity`
- `user`
- `conversation`
- `memory`
- `goals`
- `cognition`
- `agent`
- `capabilities`

The `heelo` pack holds all `mm-primitive-*` plus the eight `*-frame` packs. It needs `core`. See `plugin_build_list.md` for the two final packs and their frontend links.

## Merge modes

- `Exclusive`: one active source
- `MultiProvider`: many sources serve the same face
- `Pipeline`: sources run in fixed order
- `Broadcast`: all receivers get the event
- `SharedState`: many plugins touch one state face
- `Aggregator`: many results join to one result
