# Substrate security audit (Phase 8)

Audited 2026-11-30 against the Phase 5 tool-schema freeze and the Phase 6
API freeze. Scope: the six LLM tools, the eight native modules, and the
operator HTTP surface. Out of scope (documented): module code is trusted
and runs in-process; the server stays loopback-only.

## 1. Permission matrix (tool × axis × role)

| Tool / operation | LLM role | Operator role (HTTP) | Module code |
|---|---|---|---|
| `context` (any area/operation) | allow (read-only assemble) | allow (`POST /api/context/assemble`) | N/A (provider hook only) |
| `invoke <capability>` | allow (registry resolve; unknown → typed error) | N/A (no HTTP invoke; use enable + turn) | executes, 30 s deadline |
| `graph read` | allow | allow (`POST /api/graph/query`, known graphs only) | scoped read via host callback |
| `graph write` | **deny** unless `confirm:true` | N/A (no HTTP write in v1) | **no `graph_write` in `MmHostApi`** — writes only via the runtime `graph` tool path |
| `topic.refresh` | allow (no args; derived, never LLM-supplied) | read-only `GET /api/topic`; `mm topic refresh` is a typed usage error | `conversation.topic_refresh` impl |
| `agent inspect/submit/steer/interrupt` | allow | N/A | session records in agent graph |
| `agent create` | **deny** unless `confirm:true` | N/A | shape-validated, runtime owns records |
| `system capabilities/module-status` | allow | allow (`GET /api/system/*`) | static design table |
| `system lifecycle` | **deny** (operator API only) | allow via plugin routes (Bearer when configured) | N/A (loader controls never offered) |
| unknown tool | **deny** | 404 | N/A |

Enforcement points (two layers): `SubstratePolicy::check`
(`crates/mm-substrate/src/policy.rs`, unit-tested per axis) and the
coordinator executor gate, so direct executor callers get the same axes.
Every denial emits `internal.action{denied}` on the single agentstream log.

## 2. Bearer-auth coverage

- Management routes (`/api/plugins/*`, `/api/graph/query`,
  `/api/context/assemble`, `/api/topic`, `/api/system/*`) sit behind
  `management_gate`: `MM_API_KEY` wins, else `[server] api_key`, else open
  (loopback-only posture). Tested: `bearer_auth_gates_management_but_not_health`
  (401 wrong/missing, 200 with key), `disabled_plugin_api_forbids_management`
  (403 when off).
- Turn/agentstream/health routes are unchanged (no gate).

## 3. Destructive-confirm coverage

| Action | Gate | Without confirm |
|---|---|---|
| `graph write` (LLM) | `confirm:true` in tool args | denied + journaled (`policy.rs` test) |
| `agent create` (LLM) | `confirm:true` | denied + journaled |
| plugin `disable` core (`capabilities`, `conversation`) | `confirm:true` | 403 (`core_modules_require_confirm_and_unknown_ids_404`) |
| plugin `uninstall` | `confirm:true` | 403 (same test + live round-trip) |
| `mm plugin uninstall / disable-core` | prompt unless `--yes`/non-TTY | CLI aborts (exit 1) |
| `reload --rebuild` | `[plugins] allow_rebuild_via_api = true` | 403 (`rebuilds_are_disabled_by_default`) |

## 4. `unsafe` re-audit (2026-11-30)

`rg 'allow\(unsafe_code\)|unsafe\s*\{|unsafe\s+fn|unsafe\s+extern' crates`
hits only `crates/mm-plugin-abi/*` (validated ptr/len handoff) and
`crates/mm-sharedlib/*` (libloading + lifecycle) — enforced in CI by
`scripts/check-core-only.sh`. No new `unsafe` in Phase 8 (manager, CLI,
benches, and tests are safe Rust).

## 5. ABI boundary fuzz (Phase 8)

- `crates/mm-plugin-abi/tests/fuzz_manifest.rs` (proptest, 256 cases +
  hostile-field cases): arbitrary strings through `validate_manifest`
  never panic; oversized payloads stay typed. Clean 2026-11-30.
- Pre-existing matrix (`manifest_matrix`, bad-ABI install rollback,
  unload-while-busy → `ModuleBusy`, panicking capability → `INTERNAL`)
  unchanged and green.

## 6. Residual risks (accepted)

- Trusted-code assumption: a malicious `.so` runs with process privileges.
  Untrusted modules need process isolation — out of scope, server stays
  loopback-only (design non-goal, reaffirmed).
- `reload --rebuild` shells out: allowlisted `^[a-z0-9_]+$` ids, 600 s
  timeout, opt-in flag; runs as a blocking child in the request handler
  (background-job streaming deferred to a later phase).
- No SHACL layer: ontology skeletons are descriptive, not validated;
  enforcement lives in module JSON checks + graph-tool ownership checks.
