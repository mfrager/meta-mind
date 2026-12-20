# Plugin Cutover Plan — 3 Phases

Goal: run the whole system through the plugin system. Remove all direct code paths.

Sources: `design/planning/vfs_plugin_architecture.md`, `plugin_catalog.md`, `plugin_build_list.md`, `vfs_plugin_implementation_plan.md`.

Rule: one live path only. A turn uses one registry snapshot. Fail keeps the old set.

## Direct paths that must go

- `crates/mm-serve/src/state.rs`: `coordinator_for` builds `YoagentLoop`, `BashkitManager`, `ContainerManager`, `SubstratePolicy`, `ServeContext`, and `InMemoryArtifacts` direct.
- `crates/mm-serve/src/state.rs`: `build` makes `ToolRouter`, `RegistryBackend`, and `mm_substrate::PluginManager` direct.
- `crates/mm-substrate`: `router.rs`, `manager.rs`, `sessions.rs`, `tools.rs`, `policy.rs`, `prompt.rs`, and `shell_cli.rs` as direct dispatch.
- `crates/mm-sharedlib` plus `crates/mm-plugin-abi`: old `.so` load path. Keep only one load boundary, behind the new plugin API.
- `crates/mm-agent-runtime`: `AgentLoopRegistry` plus `EnvironmentRegistry` filled by hand in `mm-serve`. They must come from resolved plugin bindings.
- Direct use of `GraphEngine`, `LlmClient`, `ContextService`, prompt assembler, and runtime environments outside plugin `apply`.
- `frontend`: any direct fetch of chat, primitive, or VFS data that skips the active binding set.

## Phase 1 — Put plugins in the live path

Goal: serve traffic through plugin faces. Keep old code as fallback. Add proof that both paths match.

Build:
- Add an adapter in `mm-serve`. It wraps each live object as a plugin binding: loop, environment, context, graph, model, tools, VFS.
- Boot still builds old objects. Then it registers them in `mm-resource-registry` through `core_pack` shapes.
- Route one turn through `RunCoordinator` with registry faces only. Keep old direct call for compare in tests, not in prod routes.
- Map old substrate tools to new contract IDs: `runtime.context`, `runtime.scheduler`, `runtime.audit`, `identity.service`, `conversation.history`, `prompt.assemble`, `agent.manage`, `llm.complete`, `llm.embeddings`, `tools.execute`, `capabilities.resolve`, `environment.files`, `environment.exec`.
- Map old `.so` manager acts to new `Manager` acts: find, check, prepare, start, stop, remove. Log both to audit.
- Add `active_bindings` to session state. Send it to the frontend. Do not hide UI yet.
- Add dual-run tests: same input through old path and plugin path gives same output. Add audit tests: each act lands once.

Exit:
- All turns run through registry faces in tests.
- Dual-run tests pass.
- No prod route calls old objects direct. Only the adapter builds them.
- Old code still exists, but only behind the adapter.

## Phase 2 — Move native powers to plugins — DONE

Status: all exit proofs hold. Tests plus live routes back each proof.

- Server boots from harness config with no hand-made loop or env names in boot. Names come from the harness wish. Test: `harness_boot_core_only_has_no_primitive`.
- Core-only boot has no `primitive.*`. Test: `active_bindings_have_no_primitive_in_core`.
- Core plus `heelo` shows visualizer parts. Tests: `harness_boot_heelo_shows_primitive_and_drop_keeps_peers`, frontend note plus hook tests.
- VFS paths resolve from plugin bindings only. Tests: `vfs_swap_rolls_back_on_missing_provider`, `vfs_paths_resolve_from_plugin_bindings_only`. Route: `/api/bindings` carries `vfs_bindings`.
- Rights cuts for files, graph query, and graph mutate each drop the binding at once. Tests: `rights_cut_for_files_drops_env_at_once`, `rights_cut_for_graph_query_drops_heelo_at_once`, `rights_cut_for_graph_mutate_drops_heelo_at_once`.
- Config keeps three layers. Session view never writes stored files. Test: `session_view_never_writes_stored_files`.
- Saved views with missing data show a plain note. Test: `missing-bindings-note.test.tsx`.
- Hook fetches the live set and exposes `hasPrimitive` plus components. Test: `use-bindings.test.tsx`.
- Pack count: `core` stays 12 plugins. New `vfs` pack holds 2 plugins. Catalog grows 18 to 20 resources for the 2 VFS bindings.
- UI change was not viewed in a browser. Check the transcript note and the gating by hand.

Goal: boot from harness config. No hand-built registries. VFS comes from plugins.

Build:
- Move each native module to a plugin `apply`: `identity`, `user`, `conversation`, `memory`, `goals`, `cognition`, `agent`, `capabilities`, plus `core-loop`, `llm`, `tools-plain`, `env`.
- Move `heelo` frames to `heelo_pack`. It needs `core`. It adds `graph.query`, `graph.mutate`, `memory.store`, `memory.recall`, and `primitive.*` events.
- Change `mm-serve` boot: read `config/server.toml` plus `config/llm.toml` into `FileConfig`. Build harness graph. Call `Manager::apply_config`. Use the published snapshot for the turn.
- Change VFS boot: providers and layers register as `vfs.provider.*` and `vfs.layer.*` bindings. The owner graph tracks each binding. Drop removes only that binding.
- Wire rights: `environment.files`, `graph.query`, and `graph.mutate` gate VFS use. Rights cuts drop bindings at once.
- Wire frontend: mount `core` parts always. Mount `ProcessVisualizer` set and `primitive.*` fold only when `heelo` bindings are live. Saved views with missing data show a plain note.
- Migrate config: default tree, persistent tweaks, and session view merge in the manager. A session never mutates persistent state.
- Add cutover tests: boot `core` alone and chat. Add `heelo` live and see `primitive.*`. Drop `heelo` and peers stay whole. Swap VFS layer live with rollback on missing provider.

Exit:
- Server boots with no hand-made loops or environments.
- `core`-only boot has no `primitive.*`.
- `core` plus `heelo` boot shows visualizer parts.
- VFS paths resolve from plugin bindings only.

## Phase 3 — Delete old paths — TURN PATH DONE, operator plane remains

Status: the turn path runs plugin-only with lock tests. All `mm-serve`
turn-path suites pass (79 lib plus all integration). Workspace suite runs
separately; see log.

Done:
- `coordinator_for` is gone from `state.rs`. The adapter builds the
  coordinator once (`build_turn_coordinator`). No substrate router rides
  along: the model spec is `bash`-only. Test: all turn suites pass bare.
- `ToolRouter::new`, `RegistryBackend::new`, `mm_sharedlib::Registry`,
  and `load_all_dirs` are gone from boot. `.so` preload plus the
  lifecycle manager boot behind `boot_operator_plugins` in the adapter.
- Turns take loop plus backend from registry faces. Faces win over
  config. Test: turn suites pass with faces as the authority.
- Graph, context, export, and being routes resolve faces first. Fail
  loud, never stale. VFS resolves from plugin bindings only.
- Frontend verified: one fetch wrapper, bindings hook, visualizer mounts
  only on `hasPrimitive`. No direct primitive or VFS fetches.
- New lock tests: `turn_path_has_no_banned_constructors`,
  `unknown_plugin_apply_keeps_old_set`,
  `deferred_vfs_acts_fail_clean_never_wrong`.

Remains (operator extension plane, not the turn path):
- `AppState.plugins` plus `/api/plugins` still serve the `.so` plane.
  Remove them only when the new manager learns native loading, with a
  ported route plus test rewrite (`tests/plugins.rs`, `tests/cutover.rs`.
- `modules/`, `scripts/mm-plugin.sh`, `mm-sharedlib`, `mm-plugin-abi`,
  and `mm-substrate` stay as that plane's load path. The adapter is the
  one construction site in `mm-serve`; nothing else builds direct.
- `GraphEngine` stays as the storage behind the `graph.query` face.
  `LlmClient` stays as the model face behind the journaled gateway.

Goal: remove all code outside the plugin system. Lock one path with tests.

Remove:
- Delete `coordinator_for` hand wiring in `mm-serve/src/state.rs`. Delete direct `ToolRouter::new` and `RegistryBackend::new` from boot.
- Delete old `mm_substrate::PluginManager` use from `AppState`. Keep one `mm-plugin-manager::Manager`.
- Delete old registries as live state: hand-filled `AgentLoopRegistry` and `EnvironmentRegistry`. Keep them only as types behind plugin faces, or delete them.
- Delete `mm-sharedlib` and `mm-plugin-abi` as a second load path. Keep one load boundary behind the new plugin API. Remove `modules/`, `target/mm-modules/`, `scripts/mm-plugin.sh`, and `/api/plugins` old acts, or port them to the new manager.
- Delete direct `GraphEngine`, `LlmClient`, prompt, and context use in routes. Routes use registry faces from the turn snapshot.
- Delete VFS direct backends outside plugins. All providers come from `apply`.
- Delete frontend direct data paths. All parts read the active binding set.

Add:
- Add a repo test that fails on banned imports: `mm_substrate::ToolRouter`, `mm_sharedlib::Registry`, `AgentLoopRegistry::new`, and `EnvironmentRegistry::new` in `mm-serve`.
- Add a boot test with unknown plugin ID. It must fail clean and keep the old set.
- Add a test that deferred VFS acts return `unsupported` or `denied`, never a wrong result.
- Run `cargo test` for the full workspace. Run `cargo clippy` with warnings denied for touched crates.

Exit:
- No banned imports remain.
- Server boots from config through the manager only.
- Old crates are gone or are thin shims with no logic.
- All tests pass.
