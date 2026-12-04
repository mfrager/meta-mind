# Phase 0 — Feasibility Spike Report

**Status:** green. All three smoke tests pass in CI on Linux. No phase
starts until this report is committed (plan §4, Phase 0 hard gate).

**Crate:** `crates/mm-spike` (throwaway; not part of the kept substrate).
Run: `cargo test -p mm-spike` → 4 passed, 0 failed.

**Environment:** Linux blanc 7.0.0-31-generic x86_64, Python 3.14.4,
rustc via workspace `rust-toolchain.toml`.

## (a) cubecast encode → store → query → decode → compare

- API used: `cubecast::rdf::OxigraphStore::in_memory()` with the workspace
  pin (`path = .../cubecast/crates/cubecast`, `default-features = false`,
  `features = ["graph"]`). This exposes `graph` + `storage` only — no
  `Cubecast` application engine, no OWL/SKOS layers.
- Inserted 3 quads modeling one `Primitive` (`toolface-search`), its
  `urn:mm:version "1.2.0"`, and one `urn:mm:dependsOn` edge, all in named
  graph `urn:mm:spike:prim`.
- Verified: full `get(QuadPattern{..})` read-back (3/3), subject-filtered
  read-back (3/3), SPARQL `SELECT ?s ?p ?o WHERE { GRAPH ?g { … } }` (3 rows).
- Export: `dump_to_string(RdfFormat::NQuads)` contains the primitive IRI;
  reloaded into a **fresh** store via `load_from_slice(NQuads, …)` → 3 quads;
  SPARQL re-run on the fresh store returns the same 3 rows.
- Tests: `cubecast_insert_readback`, `cubecast_sparql_and_export_reload`.

## (b) PyO3 embedding of CPython

- Pinned: **pyo3 0.30.1** with `features = ["auto-initialize"]`.
- Smoke: `Python::attach` (0.30 renamed `with_gil` → `attach`; the spike
  pins this call form), `import sys` → non-empty `sys.version`,
  `import json` → `json.dumps({}) == "{}"`.
- Test: `pyo3_embedding_sys_version_and_stdlib`. No interpreter config,
  no sub-interpreter use — full lifecycle semantics (§14) belong to P1's
  `mm-runtime-python` behind `runtime.python.enabled`.

## (c) bashkit custom builtin dispatch

- Pinned: **bashkit 0.22.0** (matches `mm-runtime-bashkit`).
- Smoke: `Bash::builder().builtin("spike-echo", …)` with a `Builtin`
  impl reading `ctx.args` and returning `ExecResult::ok`. Verified:
  `builtin_names()` lists `spike-echo`; `exec("spike-echo hello world")`
  → exit 0, `spike:hello world`; pipe composition
  `spike-echo hello | tr a-z A-Z` → `SPIKE:HELLO`.
- Test: `bashkit_custom_builtin_dispatch`. This is the mechanism P1's
  `primitives`/`python`/`node`/`runtime` shell commands will use — no
  second model tool appears.

## Pinned versions (plan §11.2 note)

- `cubecast`: path dependency, rev `6660668`, features `["graph"]`
  (workspace `Cargo.toml`).
- `pyo3`: `0.30.1`, `auto-initialize`.
- `bashkit`: `0.22.0`.
- `tokio`: `1` (workspace).

## Exit-gate answers (all "yes", so the plan stands)

- (a) works → §13's RDF layer proceeds as written; no re-scope.
- (b) works → P1 ships the real CPython backend behind
  `runtime.python.enabled` as planned; no feature-gate fallback needed.
- (c) works → the single-tool surface stands; no re-evaluation.

No "no" answer was returned, so Phase 0 required no plan change.
