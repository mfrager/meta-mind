# Plugin Catalog

This file lists all named resources in the design.
It comes from `vfs_plugin_architecture.md` section 3.5.

The catalog uses stable string IDs for config and discovery.
It uses Rust types for safe use at run time.

## Core

- `runtime.context`
- `runtime.session`
- `runtime.clock`
- `runtime.config`
- `runtime.lifecycle`
- `runtime.scheduler`
- `runtime.cancellation`
- `runtime.execution`
- `runtime.audit`

## Identity and user

- `identity.service`
- `user.profile`
- `user.preferences`
- `user.permissions`
- `user.tenant`

## Conversation and context

- `conversation.service`
- `conversation.history`
- `conversation.append`
- `conversation.tail`
- `conversation.topic`
- `context.assembler`
- `context.window`
- `context.evidence`

## Graph

- `graph.service`
- `graph.query`
- `graph.mutate`
- `graph.schema`
- `graph.transaction`
- `graph.namespace`
- `graph.reasoner`
- `graph.provenance`
- `graph.embedding`
- `graph.index`

## Memory

- `memory.service`
- `memory.store`
- `memory.recall`
- `memory.consolidate`
- `memory.associate`
- `memory.policy`

## Agent

- `agent.registry`
- `agent.create`
- `agent.submit`
- `agent.inspect`
- `agent.steer`
- `agent.interrupt`
- `agent.execution`
- `agent.coordination`
- `agent.policy`

## Model

- `llm.service`
- `llm.registry`
- `llm.routing`
- `llm.streaming`
- `llm.tokens`
- `llm.embeddings`
- `llm.structured`
- `llm.tools`

## Tools and capabilities

- `tools.registry`
- `tools.register`
- `tools.execute`
- `tools.policy`
- `tools.validation`
- `capabilities.registry`
- `capabilities.resolve`
- `capabilities.describe`

## Environment

- `environment.service`
- `environment.bash`
- `environment.files`
- `environment.process`
- `environment.container`
- `environment.network`
- `environment.secrets`
- `environment.artifacts`

## Events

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

These eight modules move to this API with the same names.

- `identity`
- `user`
- `conversation`
- `memory`
- `goals`
- `cognition`
- `agent`
- `capabilities`
