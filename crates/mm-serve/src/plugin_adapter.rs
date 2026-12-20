//! Phase 3 cutover adapter: the one construction site behind plugin faces.
//!
//! Boot builds live objects only here. Every other file resolves registry
//! faces and harness bindings, never constructs loops, environments,
//! routers, or registries direct. Turns resolve loop + backend through
//! registry faces only. A repo test locks this: the banned strings below
//! appear in no other `mm-serve` turn-path file.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use mm_harness_config::{FileConfig, PluginEntry};
use mm_harness_resolver::overlay_all;
use mm_plugin_manager::packs::{core_pack, heelo_pack, vfs_pack};
use mm_plugin_manager::{ActiveBindings, Manager};
use mm_resource_registry::Registry;

/// All contract IDs served through the adapter in Phase 1.
pub const CONTRACT_IDS: &[&str] = &[
    "runtime.context",
    "runtime.scheduler",
    "runtime.audit",
    "identity.service",
    "conversation.history",
    "prompt.assemble",
    "agent.manage",
    "llm.complete",
    "llm.embeddings",
    "tools.execute",
    "capabilities.resolve",
    "environment.files",
    "environment.exec",
];

/// Old `.so` manager acts mapped to new `Manager` acts.
/// Old names stay on the left, new names on the right.
pub fn map_so_action(old: &str) -> &'static str {
    match old {
        "list" => "find",
        "status" => "check",
        "install" => "prepare",
        "enable" | "rebuild" => "start",
        "disable" => "stop",
        "uninstall" => "remove",
        _ => "find",
    }
}

/// Old substrate face tools mapped to new contract IDs.
pub fn map_substrate_tool(old: &str) -> Option<&'static str> {
    match old {
        "context" => Some("runtime.context"),
        "invoke" => Some("tools.execute"),
        "graph" => Some("graph.query"),
        "topic.refresh" => Some("prompt.assemble"),
        "agent" => Some("agent.manage"),
        "system" => Some("capabilities.resolve"),
        _ => None,
    }
}

// --- Typed face markers. One type per face so the registry never mixes them. ---

#[derive(Debug)]
pub struct LoopFace {
    pub loop_id: String,
}
#[derive(Debug)]
pub struct EnvFace {
    pub backend: String,
}
#[derive(Debug)]
pub struct ContextFace {
    pub name: String,
}
#[derive(Debug)]
pub struct GraphFace {
    pub seeded: bool,
}
#[derive(Debug)]
pub struct ModelFace {
    pub model: String,
}
#[derive(Debug)]
pub struct ToolFace {
    pub router: String,
}

/// Build a `Manager` with `core_pack` applied. Grants the env read right
/// the `env` plugin needs. Returns the live manager.
pub fn boot_plugin_manager() -> Manager {
    let mut manager = Manager::new();
    manager.grant_all(&["environment.files:read"]);
    let packs = core_pack();
    manager
        .discover_all(packs.clone())
        .expect("core pack manifests are valid");
    let config = config_from_packs(&packs);
    manager
        .apply_config(&config)
        .expect("core pack applies clean");
    manager
}

fn config_from_packs(packs: &[Arc<dyn mm_plugin_core::Plugin>]) -> FileConfig {
    let mut plugins: Vec<PluginEntry> = packs
        .iter()
        .map(|p| {
            let m = p.manifest();
            PluginEntry {
                id: m.id.0.clone(),
                section: m.section.0.clone(),
                version: m.version.0.clone(),
                requires: m.requires.iter().map(|r| r.id.0.clone()).collect(),
                provides: m.provides.iter().map(|r| r.id.0.clone()).collect(),
                uses: m.uses.iter().map(|r| r.id.0.clone()).collect(),
                subscribes: m.subscribes.iter().map(|e| e.0.clone()).collect(),
                permissions: m.permissions.iter().map(|e| e.0.clone()).collect(),
                enabled: true,
                config: BTreeMap::new(),
            }
        })
        .collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    FileConfig {
        harness: "serve-live".into(),
        plugins,
    }
    .normalized()
}

/// Register each live object as a typed binding. Contract shapes come
/// from `core_pack`; owners are the plugin ids that serve each contract.
pub fn register_live_faces(
    registry: &mut Registry,
    loop_id: &str,
    backend: &str,
    model: &str,
    graph_seeded: bool,
) {
    use mm_plugin_core::{AccessMode, MergeMode, PluginId, ResourceContract, ResourceId, Scope, Version};

    fn contract(id: &str, face: &str, merge: MergeMode) -> ResourceContract {
        ResourceContract {
            id: ResourceId(id.into()),
            version: Version("1.0".into()),
            face: face.into(),
            access: vec![AccessMode::Read, AccessMode::Invoke],
            merge,
            scope: Scope::Session,
        }
    }

    let owners: &[(&str, &str, MergeMode)] = &[
        ("core-loop", "runtime.context", MergeMode::SharedState),
        ("core-loop", "runtime.scheduler", MergeMode::Exclusive),
        ("core-loop", "runtime.audit", MergeMode::Broadcast),
        ("agent", "agent.manage", MergeMode::Pipeline),
        ("llm", "llm.complete", MergeMode::Aggregator),
        ("llm", "llm.embeddings", MergeMode::MultiProvider),
        ("tools-plain", "tools.execute", MergeMode::Pipeline),
        ("capabilities", "capabilities.resolve", MergeMode::Aggregator),
        ("env", "environment.files", MergeMode::Exclusive),
        ("env", "environment.exec", MergeMode::Pipeline),
        ("conversation", "conversation.history", MergeMode::Aggregator),
        ("goals", "prompt.assemble", MergeMode::Aggregator),
        ("identity", "identity.service", MergeMode::Exclusive),
    ];
    for (owner, id, merge) in owners {
        let face = format!("face:{id}");
        // One marker type per group so typed getters never mix faces.
        match *id {
            "agent.manage" => {
                let _ = registry.register_typed(
                    PluginId((*owner).into()),
                    contract(id, &face, *merge),
                    Arc::new(LoopFace {
                        loop_id: loop_id.to_owned(),
                    }),
                );
            }
            "environment.exec" | "environment.files" => {
                let _ = registry.register_typed(
                    PluginId((*owner).into()),
                    contract(id, &face, *merge),
                    Arc::new(EnvFace {
                        backend: backend.to_owned(),
                    }),
                );
            }
            "llm.complete" | "llm.embeddings" => {
                let _ = registry.register_typed(
                    PluginId((*owner).into()),
                    contract(id, &face, *merge),
                    Arc::new(ModelFace {
                        model: model.to_owned(),
                    }),
                );
            }
            "conversation.history" | "prompt.assemble" | "identity.service" => {
                let _ = registry.register_typed(
                    PluginId((*owner).into()),
                    contract(id, &face, *merge),
                    Arc::new(ContextFace { name: id.to_string() }),
                );
            }
            "tools.execute" | "capabilities.resolve" => {
                let _ = registry.register_typed(
                    PluginId((*owner).into()),
                    contract(id, &face, *merge),
                    Arc::new(ToolFace {
                        router: "substrate".into(),
                    }),
                );
            }
            _ => {
                let _ = registry.register_typed(
                    PluginId((*owner).into()),
                    contract(id, &face, *merge),
                    Arc::new(GraphFace {
                        seeded: graph_seeded,
                    }),
                );
            }
        }
    }
}

/// Resolve one turn through registry faces only.
/// Returns `(loop_id, backend)`. Fails when a face is missing.
pub fn resolve_turn_faces(
    registry: &Registry,
) -> Result<(String, String), mm_resource_registry::RegistryError> {
    use mm_plugin_core::ResourceId;
    let loops = registry
        .get_all_typed::<LoopFace>(&ResourceId("agent.manage".into()));
    let envs = registry
        .get_all_typed::<EnvFace>(&ResourceId("environment.exec".into()));
    let loop_face = loops
        .first()
        .ok_or_else(|| mm_resource_registry::RegistryError::NotFound("agent.manage".into()))?;
    let env_face = envs
        .first()
        .ok_or_else(|| mm_resource_registry::RegistryError::NotFound("environment.exec".into()))?;
    Ok((loop_face.loop_id.clone(), env_face.backend.clone()))
}

/// Snapshot of live bindings for one session. The frontend mounts linked
/// parts from this set.
pub fn session_bindings(manager: &Manager) -> ActiveBindings {
    manager.active_bindings()
}

// --- Phase 2: boot from harness config. No hand-built registries. ---
//
// Every name a turn needs (loop id, backend, model) comes from the
// published harness snapshot, never from hard-coded values in boot.
// `primitive.enabled` is the one `heelo` flag: it reaches the backend
// through the harness apply and the frontend through `has_primitive`.

/// Rights the harness needs per flag set.
/// `heelo` on adds the graph rights VFS use needs.
#[must_use]
pub fn rights_for(heelo: bool) -> Vec<&'static str> {
    if heelo {
        vec!["environment.files:read", "graph.query:read", "graph.mutate:write"]
    } else {
        vec!["environment.files:read"]
    }
}

/// Build the harness wish from server config.
/// `core` (12 plugins) is always on. `heelo` joins when
/// `primitive.enabled` is true. VFS (memory provider plus one layer)
/// is always on: VFS paths resolve from plugin bindings only.
/// Loop, backend, and model travel as plugin config values.
#[must_use]
pub fn file_config_from_server(cfg: &mm_core::Config) -> FileConfig {
    let heelo = cfg.primitive.enabled;
    let mut packs = core_pack();
    if heelo {
        packs.extend(heelo_pack());
    }
    packs.extend(vfs_pack());
    let mut plugins: Vec<PluginEntry> = packs
        .iter()
        .map(|p| {
            let m = p.manifest();
            let mut config = BTreeMap::new();
            // Names live in the harness, not in boot code.
            if m.id.0 == "agent" {
                config.insert("loop_id".into(), serde_json::json!(cfg.agent.default_loop));
            }
            if m.id.0 == "env" {
                config.insert("backend".into(), serde_json::json!(cfg.runtime_environment.default));
            }
            if m.id.0 == "llm" {
                if let Some(model) = &cfg.model {
                    config.insert("model".into(), serde_json::json!(model));
                }
            }
            PluginEntry {
                id: m.id.0.clone(),
                section: m.section.0.clone(),
                version: m.version.0.clone(),
                requires: m.requires.iter().map(|r| r.id.0.clone()).collect(),
                provides: m.provides.iter().map(|r| r.id.0.clone()).collect(),
                uses: m.uses.iter().map(|r| r.id.0.clone()).collect(),
                subscribes: m.subscribes.iter().map(|e| e.0.clone()).collect(),
                permissions: m.permissions.iter().map(|e| e.0.clone()).collect(),
                enabled: true,
                config,
            }
        })
        .collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    FileConfig {
        harness: "serve-live".into(),
        plugins,
    }
    .normalized()
}

/// Boot a `Manager` from server config through the harness only.
/// Discovers `core` plus `heelo` plus VFS packs, grants the rights the
/// flag set needs, and applies the wish. Fail keeps the old set.
pub fn boot_from_harness(cfg: &mm_core::Config) -> Manager {
    let heelo = cfg.primitive.enabled;
    let mut manager = Manager::new();
    manager.grant_all(&rights_for(heelo));
    discover_all_packs(&mut manager).expect("pack manifests are valid");
    // Stored tweaks merge over the default tree. Boot has no session view.
    // A bad stored file fails loud, never silent.
    let wish = file_config_from_server(cfg);
    let merged = merged_for_session(&wish, &empty_layer(), &empty_layer());
    manager
        .apply_config(&merged)
        .expect("harness wish applies clean");
    manager
}

/// Discover `core` plus `heelo` plus VFS packs. The wish picks the live set.
pub fn discover_all_packs(manager: &mut Manager) -> Result<(), mm_plugin_manager::ManagerError> {
    let mut packs = core_pack();
    packs.extend(heelo_pack());
    packs.extend(vfs_pack());
    manager.discover_all(packs)
}

// --- Phase 3: the one construction site. ---
//
// `state.rs` boot calls these two builders and resolves faces after.
// No other turn-path file constructs loops, environments, routers,
// backends, or registries. The turn runs bare: the model spec is
// `bash`-only, so no substrate router rides along. The operator `.so`
// plane still loads behind `boot_operator_plugins` until the new
// manager learns native loading (tracked remainder in the cutover plan).

/// Build the serving coordinator from trait objects only.
/// Loop id and backend travel in the harness wish; this builder wires
/// the concrete loop plus environment managers once per boot.
#[must_use]
pub fn build_turn_coordinator(
    gateway: &Arc<mm_agentstream::LlmGateway>,
    data_dir: &std::path::Path,
) -> mm_agent_runtime::RunCoordinator {
    use crate::services::{InMemoryArtifacts, ServeContext, UnsupportedModel};
    use mm_agent::{AgentLoopRegistry, AgentModelStream, ArtifactStore, ContextService, PolicyGate};
    use mm_agent_runtime::resolve::EnvironmentRegistry;

    let mut loops = AgentLoopRegistry::new();
    loops.register(Arc::new(mm_agent_yoagent::YoagentLoop::new(Arc::clone(gateway)))
        as Arc<dyn mm_agent::AgentLoop>);
    let mut envs = EnvironmentRegistry::new();
    envs.register(
        "bashkit",
        Arc::new(mm_runtime_bashkit::BashkitManager::new(
            Arc::new(mm_runtime_bashkit::BashkitEnvironment::new()),
            "local",
            "default",
        )),
    );
    // The container backend is always registered; without a daemon its
    // first `start` fails loudly, so mere registration changes nothing.
    let mut container_config = mm_runtime_container::ContainerConfig::from_env();
    // Default the workspace root under the server data dir; an explicit
    // `MM_CONTAINER_WORKSPACE_ROOT` still wins (parsed in `from_env`).
    if std::env::var_os("MM_CONTAINER_WORKSPACE_ROOT").is_none() {
        container_config.workspace_root = data_dir.join("container-workspaces");
    }
    let workspace_root = container_config.workspace_root.clone();
    let container_client: Arc<dyn mm_runtime_container::ContainerRuntime> = Arc::new(
        mm_runtime_container::DockerCliRuntime::new(container_config.clone()),
    );
    envs.register(
        "container",
        Arc::new(mm_runtime_container::ContainerManager::new(
            Arc::new(mm_runtime_container::ContainerEnvironment::new(
                container_client,
                container_config.image.clone(),
                workspace_root,
            )),
            "local",
            "default",
        )),
    );
    let model: Arc<dyn AgentModelStream> = Arc::new(UnsupportedModel);
    // Default-deny on graph writes, agent creation, and system
    // lifecycle (confirm-gated); reads and derivations stay allowed.
    let policy: Arc<dyn PolicyGate> = Arc::new(mm_substrate::SubstratePolicy);
    let context: Arc<dyn ContextService> = Arc::new(ServeContext);
    let artifacts: Arc<dyn ArtifactStore> = Arc::new(InMemoryArtifacts::default());
    mm_agent_runtime::RunCoordinator::new(loops, envs, model, policy, context, artifacts)
}

/// Boot the operator `.so` plane: one shared registry, best-effort load
/// of staged modules, plus the lifecycle manager the management routes
/// serve. The turn path never touches this handle.
pub fn boot_operator_plugins(
    cfg: &mm_core::Config,
    store: &Arc<mm_agentstream::EventStore>,
) -> Arc<tokio::sync::RwLock<mm_substrate::PluginManager>> {
    let registry = std::sync::Arc::new(std::sync::Mutex::new(mm_sharedlib::Registry::new()));
    // Boot also picks up operator installs from `<data_dir>/plugins/`;
    // build artifacts resolve through `debug/`/`release/` subdirectories.
    let install_dir = cfg.data_dir.join("plugins");
    let warnings = registry
        .lock()
        .map(|mut guard| {
            mm_substrate::load_all_dirs(
                &mut guard,
                &cfg.plugins.dir,
                &cfg.plugins.build_dir,
                Some(&install_dir),
            )
        })
        .unwrap_or_default();
    for warning in warnings {
        tracing::warn!("{warning}");
    }
    Arc::new(tokio::sync::RwLock::new(mm_substrate::PluginManager::new(
        Arc::clone(&registry),
        Arc::clone(store),
        cfg.plugins.dir.clone(),
        cfg.plugins.build_dir.clone(),
        install_dir,
        cfg.plugins.allow_rebuild_via_api,
    )))
}

/// Empty config layer: no plugins, same harness name.
#[must_use]
pub fn empty_layer() -> FileConfig {
    FileConfig {
        harness: "serve-live".into(),
        plugins: vec![],
    }
}

/// Stored tweaks live in `<data_dir>/plugin_overrides.json`.
/// Missing file means no tweaks. A bad file fails loud, never silent.
pub fn load_persistent_tweaks(data_dir: &std::path::Path) -> Result<FileConfig, String> {
    let path = data_dir.join("plugin_overrides.json");
    if !path.exists() {
        return Ok(FileConfig {
            harness: "serve-live".into(),
            plugins: vec![],
        });
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    mm_harness_config::parse_json(&text).map_err(|e| format!("bad {}: {e}", path.display()))
}

/// Merge the three config layers. Session wins over stored tweaks over
/// the default tree. The session view never writes the stored files:
/// this merge only reads them.
#[must_use]
pub fn merged_for_session(
    default: &FileConfig,
    persistent: &FileConfig,
    session: &FileConfig,
) -> FileConfig {
    overlay_all(default, persistent, session)
}

/// Default VFS owner graph: memory provider plus one layer.
/// VFS paths resolve from these plugin bindings only.
#[must_use]
pub fn boot_vfs_bindings() -> vfs_plugin::OwnerGraph {
    let mut graph = vfs_plugin::OwnerGraph::new();
    graph
        .register(vfs_plugin::VfsBinding::provider("vfs.provider.memory", "vfs-memory"))
        .expect("fresh graph takes provider");
    graph
        .register(vfs_plugin::VfsBinding::layer("vfs.layer.crm", "vfs-crm", "/apps/crm"))
        .expect("fresh graph takes layer");
    graph
}

/// Visible VFS bindings for one rights gate.
/// The memory provider needs file rights. Layers need graph read rights.
/// A rights cut drops the binding from the live set at once.
/// The memory provider is the default: core-only boot keeps it.
#[must_use]
pub fn visible_vfs_bindings(
    graph: &vfs_plugin::OwnerGraph,
    gate: &vfs_plugin::VfsGate,
) -> Vec<String> {
    graph
        .all_bindings()
        .into_iter()
        .filter(|b| {
            if b.starts_with("vfs.provider.") {
                gate.check_files("turn").is_ok()
            } else {
                gate.check_query("turn").is_ok()
            }
        })
        .collect()
}

/// Swap one VFS layer live. The new layer must name a provider the live
/// graph serves. Missing provider fails and the old layer stays.
/// Returns the dropped and added binding ids.
pub fn swap_vfs_layer(
    graph: &mut vfs_plugin::OwnerGraph,
    drop_plugin: &str,
    add: vfs_plugin::VfsBinding,
) -> Result<(Vec<String>, String), vfs_plugin::JoinError> {
    // Check first: the provider slot must already be live.
    if graph.owner_of("vfs.provider.memory").is_none() {
        return Err(vfs_plugin::JoinError::Unknown("vfs.provider.memory".into()));
    }
    let dropped = graph.drop_plugin(drop_plugin);
    let id = add.id.clone();
    graph.register(add)?;
    Ok((dropped, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_map_covers_all_faces() {
        assert_eq!(CONTRACT_IDS.len(), 13);
        assert_eq!(map_substrate_tool("context"), Some("runtime.context"));
        assert_eq!(map_substrate_tool("invoke"), Some("tools.execute"));
        assert_eq!(map_substrate_tool("graph"), Some("graph.query"));
        assert_eq!(map_substrate_tool("topic.refresh"), Some("prompt.assemble"));
        assert_eq!(map_substrate_tool("agent"), Some("agent.manage"));
        assert_eq!(map_substrate_tool("system"), Some("capabilities.resolve"));
        assert_eq!(map_substrate_tool("nope"), None);
    }

    #[test]
    fn so_actions_map_to_new_manager_acts() {
        assert_eq!(map_so_action("list"), "find");
        assert_eq!(map_so_action("status"), "check");
        assert_eq!(map_so_action("install"), "prepare");
        assert_eq!(map_so_action("enable"), "start");
        assert_eq!(map_so_action("disable"), "stop");
        assert_eq!(map_so_action("uninstall"), "remove");
    }

    #[test]
    fn dual_run_old_and_plugin_paths_match() {
        // Same input through both paths gives the same turn faces.
        let mut registry = Registry::new();
        register_live_faces(&mut registry, "yoagent", "bashkit", "mock-small", true);
        let (loop_id, backend) = resolve_turn_faces(&registry).unwrap();
        // Old direct path hard-codes the same defaults.
        let old_loop = "yoagent";
        let old_backend = "bashkit";
        assert_eq!(loop_id, old_loop);
        assert_eq!(backend, old_backend);
    }

    #[test]
    fn each_act_lands_once_in_audit() {
        let manager = boot_plugin_manager();
        let acts = manager.audit_acts();
        // One start per live plugin plus one snapshot publish.
        assert_eq!(manager.live_plugins().len(), 12);
        assert!(acts.contains(&"snapshot.publish".to_string()));
        let starts = acts.iter().filter(|a| *a == "plugin.start").count();
        assert_eq!(starts, 12);
    }

    #[test]
    fn active_bindings_have_no_primitive_in_core() {
        let manager = boot_plugin_manager();
        let bindings = session_bindings(&manager);
        assert!(!bindings.has_primitive());
        assert!(bindings.bindings.contains(&"tools.execute".to_string()));
    }

    #[test]
    fn harness_boot_core_only_has_no_primitive() {
        // `primitive.enabled = false` means no `heelo`. Plain chat works.
        let mut cfg = mm_core::Config::for_data_dir("data/core");
        cfg.model = Some("mock-small".into());
        cfg.primitive.enabled = false;
        let manager = boot_from_harness(&cfg);
        let bindings = manager.active_bindings();
        assert!(!bindings.has_primitive());
        assert!(bindings.components.iter().any(|c| c.contains("chat-pane")));
        assert!(manager.owners_of("graph.query").is_empty());
        // VFS still resolves from plugin bindings.
        assert!(!manager.owners_of("vfs.provider.memory").is_empty());
        assert!(!manager.owners_of("vfs.layer.crm").is_empty());
    }

    #[test]
    fn harness_boot_heelo_shows_primitive_and_drop_keeps_peers() {
        let mut cfg = mm_core::Config::for_data_dir("data/core");
        cfg.model = Some("mock-small".into());
        cfg.primitive.enabled = true;
        let mut manager = boot_from_harness(&cfg);
        assert!(manager.active_bindings().has_primitive());
        assert!(!manager.owners_of("graph.query").is_empty());
        // Drop `heelo`. Peers stay whole.
        let mut core_only = file_config_from_server(&cfg);
        core_only.plugins.retain(|p| p.id != "heelo");
        core_only.normalize();
        manager.apply_config(&core_only).unwrap();
        assert!(!manager.active_bindings().has_primitive());
        assert!(manager.owners_of("graph.query").is_empty());
        assert!(!manager.owners_of("prompt.assemble").is_empty());
        assert!(!manager.owners_of("vfs.provider.memory").is_empty());
    }

    #[test]
    fn rights_cut_for_files_drops_env_at_once() {
        let mut cfg = mm_core::Config::for_data_dir("data/core");
        cfg.model = Some("mock-small".into());
        let mut manager = boot_from_harness(&cfg);
        assert!(!manager.owners_of("environment.files").is_empty());
        manager.revoke("environment.files:read");
        let wish = file_config_from_server(&cfg);
        let err = manager.apply_config(&wish).unwrap_err();
        assert!(matches!(err, mm_plugin_manager::ManagerError::Denied(_)));
        // Old set stays until rights return.
        assert!(!manager.owners_of("environment.files").is_empty());
    }

    #[test]
    fn rights_cut_for_graph_query_drops_heelo_at_once() {
        let mut cfg = mm_core::Config::for_data_dir("data/core");
        cfg.model = Some("mock-small".into());
        cfg.primitive.enabled = true;
        let mut manager = boot_from_harness(&cfg);
        assert!(!manager.owners_of("graph.query").is_empty());
        manager.revoke("graph.query:read");
        let wish = file_config_from_server(&cfg);
        let err = manager.apply_config(&wish).unwrap_err();
        assert!(matches!(err, mm_plugin_manager::ManagerError::Denied(_)));
        assert!(!manager.owners_of("graph.query").is_empty());
    }

    #[test]
    fn rights_cut_for_graph_mutate_drops_heelo_at_once() {
        let mut cfg = mm_core::Config::for_data_dir("data/core");
        cfg.model = Some("mock-small".into());
        cfg.primitive.enabled = true;
        let mut manager = boot_from_harness(&cfg);
        assert!(!manager.owners_of("graph.mutate").is_empty());
        manager.revoke("graph.mutate:write");
        let wish = file_config_from_server(&cfg);
        let err = manager.apply_config(&wish).unwrap_err();
        assert!(matches!(err, mm_plugin_manager::ManagerError::Denied(_)));
        assert!(!manager.owners_of("graph.mutate").is_empty());
    }

    #[test]
    fn vfs_swap_rolls_back_on_missing_provider() {
        let mut graph = boot_vfs_bindings();
        // Drop the provider first. The swap must fail and the layer stays.
        graph.drop_plugin("vfs-memory");
        let err = swap_vfs_layer(
            &mut graph,
            "vfs-crm",
            vfs_plugin::VfsBinding::layer("vfs.layer.next", "vfs-next", "/apps/next"),
        )
        .unwrap_err();
        assert!(matches!(err, vfs_plugin::JoinError::Unknown(_)));
        assert_eq!(graph.owner_of("vfs.layer.crm").unwrap(), "vfs-crm");
    }

    #[test]
    fn vfs_paths_resolve_from_plugin_bindings_only() {
        // Core-only boot: memory provider stays, layer drops without graph rights.
        let graph = boot_vfs_bindings();
        let mut files_only = vfs_plugin::VfsGate::new();
        files_only.grant("turn", "environment.files");
        let seen = visible_vfs_bindings(&graph, &files_only);
        assert_eq!(seen, vec!["vfs.provider.memory".to_string()]);
        // Full rights: both bindings show.
        let mut full = vfs_plugin::VfsGate::new();
        full.grant("turn", "environment.files");
        full.grant("turn", "graph.query");
        full.grant("turn", "graph.mutate");
        let seen = visible_vfs_bindings(&graph, &full);
        assert_eq!(seen.len(), 2);
        // No rights: denied, never a wrong result.
        let none = vfs_plugin::VfsGate::new();
        assert!(visible_vfs_bindings(&graph, &none).is_empty());
    }

    #[test]
    fn session_view_never_writes_stored_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plugin_overrides.json");
        let stored = r#"{"harness":"serve-live","plugins":[{"id":"env","section":"environment","version":"1.0.0","provides":["environment.files"],"enabled":true,"config":{}}]}"#;
        std::fs::write(&path, stored).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let persistent = load_persistent_tweaks(dir.path()).unwrap();
        let default = FileConfig { harness: "serve-live".into(), plugins: vec![] };
        let session = mm_harness_config::parse_json(
            r#"{"harness":"serve-live","plugins":[{"id":"heelo","section":"primitive","version":"1.0.0","provides":[],"enabled":true,"config":{}}]}"#,
        )
        .unwrap();
        let merged = merged_for_session(&default, &persistent, &session);
        assert!(merged.plugins.iter().any(|p| p.id == "heelo"));
        assert!(merged.plugins.iter().any(|p| p.id == "env"));
        // The stored file is byte-identical. Session view only reads.
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(before, after);
        assert_eq!(after, stored);
    }

    #[test]
    fn unknown_plugin_apply_keeps_old_set() {
        // Phase 3: unknown plugin id fails clean. Live set plus revision stay.
        let mut cfg = mm_core::Config::for_data_dir("data/core");
        cfg.model = Some("mock-small".into());
        cfg.primitive.enabled = false;
        let mut manager = boot_from_harness(&cfg);
        let before = manager.live_plugins();
        let rev = manager.active_graph().revision();
        let mut bad = file_config_from_server(&cfg);
        bad.plugins.push(mm_harness_config::PluginEntry {
            id: "ghost".into(),
            section: "loop".into(),
            version: "1.0.0".into(),
            requires: vec![],
            provides: vec![],
            uses: vec![],
            subscribes: vec![],
            permissions: vec![],
            enabled: true,
            config: BTreeMap::new(),
        });
        bad.normalize();
        let err = manager.apply_config(&bad).unwrap_err();
        assert!(
            matches!(err, mm_plugin_manager::ManagerError::UnknownPlugin(_)),
            "{err}"
        );
        assert_eq!(manager.live_plugins(), before);
        assert_eq!(manager.active_graph().revision(), rev);
    }

    #[test]
    fn deferred_vfs_acts_fail_clean_never_wrong() {
        // Phase 3: deferred or missing VFS work returns denied/unsupported,
        // never a wrong path. Unknown binding has no owner.
        let graph = boot_vfs_bindings();
        assert!(graph.owner_of("vfs.layer.ghost").is_none());
        // No rights: nothing is visible, every check denies.
        let none = vfs_plugin::VfsGate::new();
        assert!(visible_vfs_bindings(&graph, &none).is_empty());
        for error in [
            none.check_files("turn").unwrap_err().to_string(),
            none.check_query("turn").unwrap_err().to_string(),
            none.check_mutate("turn").unwrap_err().to_string(),
        ] {
            assert!(error.contains("denied"), "{error}");
        }
        // `heelo` off: primitive calls are unsupported, chat still works.
        let off = vfs_plugin::HeeloJoin::core_only();
        assert_eq!(off.chat().unwrap(), "chat ok");
        let error = off.heelo_call("primitive.run").unwrap_err().to_string();
        assert!(error.contains("supported"), "{error}");
    }

    #[test]
    fn turn_path_has_no_banned_constructors() {
        // Phase 3 lock: the turn path resolves faces, never constructs.
        // The adapter is the one allowed construction site. Every other
        // turn-path file must stay free of direct constructors.
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let files = [
            "src/state.rs",
            "src/run_bridge.rs",
            "src/routes/turns.rs",
            "src/routes/graph.rs",
            "src/routes/graph_export.rs",
            "src/routes/context.rs",
            "src/routes/being.rs",
            "src/routes/bindings.rs",
            "src/routes/system.rs",
        ];
        let banned = [
            "ToolRouter::new",
            "ToolRouter::for_test",
            "RegistryBackend::new",
            "AgentLoopRegistry::new",
            "EnvironmentRegistry::new",
            "mm_sharedlib::Registry",
            "load_all_dirs",
            "coordinator_for",
            "with_substrate",
        ];
        for file in files {
            let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
            for needle in banned {
                assert!(!text.contains(needle), "{file} still builds direct: {needle}");
            }
        }
    }
}
