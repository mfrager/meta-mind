# Future work parking lot (substrate program)

Scope parked during Phases 1–8. Not planned, not promised — captured so
it stops resurfacing mid-phase.

- Planner / cognitive compiler / reasoner framework (arrive as modules,
  never as a seventh tool).
- SHACL validation layer (`owl`/`validate` features or module-level
  rules promoted to shapes).
- `POST /api/graph/update` operator write surface (needs its own
  confirm/audit story; see retrospective §3).
- Server-side rebuild as a tracked background job with streamed logs
  (v1 blocks the request with a timeout; see retrospective §5).
- Remote (non-loopback) bind + multi-operator auth (out of scope by
  design; server stays loopback-only).
- Untrusted-module isolation (process boundary; v1 trusts module code).
- Byte-buffer wire representation for the ABI (v1 is JSON).
- `mm graph import/export`, `graph update` CLI verbs (need server APIs).
