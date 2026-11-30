# Substrate retrospective (Phase 8 exit)

What diverged from `design/mind/cognitive_substrate1.md` and why. The
design stands unless noted here.

## Kept as designed

- Six LLM tools, narrow scope, no raw SPARQL/filesystem/loader controls
  for the model (test-enforced in `tools.rs`).
- C-ABI-only module boundary, frozen `ABI_VERSION = 1`, JSON wire in v1.
- Quiesce-before-unload, stage-then-activate installs, `internal.action`
  journaling on the single agentstream log.
- `onto`-mirrored operator mechanics: profiles, `--dry-run`, `--output`,
  `confirm()` with `--yes`/non-TTY auto-allow.

## Divergences

1. **Management HTTP shape.** The plan's `POST /api/plugins/install`
   coexists with `POST /api/plugins` (alias); both are live and both are
   in the OpenAPI snapshot. Rationale: the alias satisfies the plan's
   canonical path without breaking the route the Phase 6 tests codified.
2. **`url` installs.** The plan lists `{path|url}` install sources. v1
   accepts the `url` key but rejects it with a typed 400 server-side;
   `mm plugin install --url` downloads client-side into a temp dir and
   installs by path. Rationale: the loopback server must not fetch remote
   bytes; no HTTP client belongs in the install path. Revisit if a
   content-hash + signature story lands.
3. **No `graph update` over HTTP.** The API↔CLI map lists
   `POST /api/graph/update`; v1 ships scoped read only
   (`POST /api/graph/query`). Writes stay inside the LLM `graph` tool
   (confirm-gated) and native seed paths. Rationale: an operator write
   endpoint needs its own confirm/audit story; the LLM path already
   covers writes with policy + journaling. `mm graph` is query-only until
   that story is written.
4. **`topic refresh` has no HTTP endpoint.** The CLI maps `topic show` to
   `GET /api/topic`; `topic refresh` is a typed usage error pointing at
   the in-loop tool. Rationale: derivation requires the loop's tail +
   secondary model call; exposing it as a stateless POST would invite
   callers to supply topic strings, which the design forbids.
5. **Server-side rebuild blocks the request.** The plan's
   `reload --rebuild` runs as a tracked background job; v1 runs
   `scripts/mm-plugin.sh build` as a blocking child with a 600 s timeout
   (default refused). Rationale: correct and simple for a loopback
   operator; streaming build logs as jobs is deferred work, recorded in
   `infodocs/security-audit.md` §6.
6. **Validation is module-level, not SHACL.** The ontology skeletons are
   descriptive; enforcement lives in module JSON checks + graph-tool
   ownership checks. Rationale: no cubecast `owl`/`validate` layer is
   wired in (the workspace pins only the `graph` feature). SHACL stays
   future work; `ontology/CHANGELOG.md` versions the skeletons meanwhile.
7. **`mm` reuses its historical name.** The guard script's retired-name
   pattern dropped `mm_cli` (as it earlier dropped the reused `mm-agent`):
   the Phase 7 CLI is the kept `mm-cli` crate.

## Non-goals held

No planner, cognitive compiler, or reasoner framework; no changes to the
frozen `archive/legacy/` tree; no remote (non-loopback) bind. Parked
scope lives in `design/mind/future.md`.
