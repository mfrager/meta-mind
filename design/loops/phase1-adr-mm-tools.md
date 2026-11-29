# ADR-001: Where the tool registry lives (Phase 1 decision)

Date: 2026-11-29. Status: accepted for Phase 1; revisited in Phase 4.

## Context

The source design (`agent_loops1.md`, §8) calls for a canonical run-scoped
tool registry: native Meta-Mind tools + runtime-contributed tools (first:
`bash`) + project tools, with authorization requirements, environment
requirements, and execution classifications. Today, tool schemas live in two
places: `mm-llm::ToolSchema` (provider shape) and `mm-cme::tools`
(`all_schemas()`, `tools_summary()`, `Approval`, pass-scoped `PassScope`).

## Decision

**Defer the standalone `mm-tools` crate to Phase 4.** Phase 1 defines only
the minimal shapes the contracts need:

- `mm-agent::services`: `ToolCall` (with the `{run_id}:{tool_call_id}`
  idempotency-key rule), `ToolResult` (structured denial, never ambiguous),
  and the `ToolExecutor` / `PolicyGate` capability traits.
- `mm-runtime-environment::tool`: `RuntimeToolDef` (name, description, JSON
  Schema, `requires_env`, `ToolClassification`, `ConcurrencyClass`) plus the
  frozen v1 `bash` tool shape.

No new crate, no migration of `mm-cme::tools`, no behavior change.

## Rationale

1. Phase 1 contracts must compile and test with zero knowledge of tool
   implementations. A full registry (native tools, auth backends, project
   tools) would couple the loop contract to tool implementations — exactly
   what the design warns against.
2. The real registry needs the run coordinator (Phase 4) to exist: run-scoped
   resolution, manager-backed dispatch, artifact spillover, and approval
   flows have nowhere to live until then.
3. Keeping `mm-cme::tools` untouched preserves the "CME keeps working until
   Phase 5" invariant with zero migration risk.

## Consequences

- Phase 4 creates the registry (proposed: new `mm-tools` crate, or the agreed
  location) owning `ToolDef`, `ToolRegistry`, argument validation, the
  idempotency enforcement, and `ConcurrencyClass`-driven sequential-default
  dispatch. It consumes `RuntimeToolDef` from environment backends and
  serves `ToolExecutor` to loops.
- `mm-cme::tools` is deleted with the rest of `mm-cme` in Phase 6, not
  re-exported or wrapped.
- If Phase 4 finds the Phase 1 shapes insufficient (e.g. missing auth or
  env-requirement fields), it extends them with an ADR, keeping
  backward-compatible names.

## Alternatives considered

- **New `mm-tools` now (Option A in the plan).** Rejected: premature without
  the coordinator; risks ossifying the wrong registry API.
- **Registry inside `mm-agent` (Option B).** Rejected: couples loop
  contracts to tool implementations, against the two-abstraction separation.
