//! Server boot and the shared application state.
//!
//! One process owns `data/core/server.lock`, one JSONL store, one run
//! coordinator, and one gateway-wrapped client. No call can bypass the log.
//! There is exactly one execution path: the coordinator (Phase 6 removed the
//! three-pass pipeline, its flag, and its configuration).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use mm_agentstream::{EventStore, LlmGateway};
use mm_core::Config;
use mm_llm::{LlmClient, LlmConfig, MockClient, OpenAiClient, ScriptedResponse};

use crate::error::AppError;
use crate::metrics::Metrics;
use crate::middleware::{RateLimiter, RATE_LIMIT_PER_MINUTE};

/// Phase 3: the turn path builds through the adapter only. `state.rs`
/// resolves faces and harness bindings, never constructs loops,
/// environments, routers, backends, or registries direct.
///
/// Default LLM configuration.
pub const DEFAULT_LLM_CONFIG: &str = "config/llm.toml";

/// The single-writer lock.
pub struct ServerLock {
    path: std::path::PathBuf,
    _file: File,
}

impl std::fmt::Debug for ServerLock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ServerLock")
            .field("path", &self.path)
            .finish()
    }
}

impl ServerLock {
    /// Acquire `server.lock` in `data_dir`.
    pub fn acquire(data_dir: &Path) -> Result<Self, AppError> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join("server.lock");
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    AppError::Internal(format!(
                        "another server owns {}; remove it only if no server is running",
                        path.display()
                    ))
                } else {
                    AppError::Internal(format!("cannot acquire {}: {error}", path.display()))
                }
            })?;
        writeln!(file, "{}", std::process::id())?;
        file.flush()?;
        Ok(Self { path, _file: file })
    }
}

impl Drop for ServerLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Everything a route needs.
pub struct AppState {
    /// Process configuration.
    pub cfg: Config,
    /// The only durable event log.
    pub store: Arc<EventStore>,
    /// The one run coordinator. Built once in the adapter, resolved
    /// per turn through registry faces.
    pub coordinator: Arc<mm_agent_runtime::RunCoordinator>,
    /// The model gateway (every primitive LLM call journals through it).
    pub gateway: Arc<LlmGateway>,
    /// Resolved turn model (also the primitive model).
    pub model: String,
    /// The Being RDF graph engine (cubecast backend, Phase 1 substrate).
    pub graph: Arc<mm_graph::GraphEngine>,
    /// Live run cancellations by turn id.
    pub runs:
        tokio::sync::Mutex<std::collections::HashMap<String, tokio_util::sync::CancellationToken>>,
    /// Phase 1 primitive execution deps (`None` when `[primitive]` disabled).
    pub primitive: Option<std::sync::Arc<crate::primitive_run::PrimitiveRunDeps>>,
    /// Minimal counters.
    pub metrics: Metrics,
    /// Live operator `.so` lifecycle. The turn path never touches it:
    /// turns resolve the new plugin manager plus registry faces only.
    pub plugins: std::sync::Arc<tokio::sync::RwLock<mm_substrate::PluginManager>>,
    /// Phase 1 cutover: new plugin manager with `core_pack` applied.
    /// Prod turns resolve loop + backend through its faces.
    pub plugin_manager: std::sync::Arc<tokio::sync::RwLock<mm_plugin_manager::Manager>>,
    /// Phase 1 cutover: typed faces for each live object, keyed by contract.
    pub face_registry: std::sync::Arc<std::sync::Mutex<mm_resource_registry::Registry>>,
    /// Phase 2 cutover: true when the harness serves `heelo` (from
    /// `primitive.enabled`). The frontend mounts visualizer parts only then.
    pub heelo_on: bool,
    /// Phase 2 cutover: harness graph revision at boot. Turns use this snapshot.
    pub harness_rev: u64,
    /// Phase 2 cutover: live VFS bindings from plugins. VFS paths resolve
    /// from these bindings only. Rights gate their use.
    pub vfs_bindings: Vec<String>,
    /// Fixed-window gate for the management routes.
    pub limiter: RateLimiter,
    _lock: ServerLock,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppState")
            .field("data_dir", &self.cfg.data_dir)
            .finish_non_exhaustive()
    }
}

impl AppState {
    /// Boot over a real provider.
    pub fn boot(cfg: Config) -> Result<Self, AppError> {
        let llm_config = LlmConfig::load_or_default(Path::new(DEFAULT_LLM_CONFIG))?;
        let model = cfg
            .model
            .clone()
            .or_else(|| llm_config.defaults.default_model.clone())
            .ok_or_else(|| {
                AppError::BadRequest(
                    "no turn model: set `model` in config/server.toml or `default_model` in config/llm.toml"
                        .into(),
                )
            })?;
        let client: Arc<dyn LlmClient> = Arc::new(OpenAiClient::new(&llm_config)?);
        Self::build(cfg, client, model, RATE_LIMIT_PER_MINUTE)
    }

    /// Boot over a scripted mock. Used by the route tests and by local smoke runs.
    pub fn for_test(cfg: Config, script: Vec<ScriptedResponse>) -> Result<Self, AppError> {
        Self::for_test_with_rate_limit(cfg, script, RATE_LIMIT_PER_MINUTE)
    }

    /// Test boot with an explicit management rate limit (429-path tests
    /// use a tiny budget without hammering the default 600/minute).
    pub fn for_test_with_rate_limit(
        cfg: Config,
        script: Vec<ScriptedResponse>,
        rate_limit: u64,
    ) -> Result<Self, AppError> {
        let client: Arc<dyn LlmClient> = Arc::new(MockClient::script(script));
        // The spec builder reads the model from server config, so the test
        // model goes there too (production boot already requires it).
        let mut cfg = cfg;
        cfg.model = Some("mock-small".to_owned());
        Self::build(cfg, client, "mock-small".to_owned(), rate_limit)
    }

    fn build(
        mut cfg: Config,
        client: Arc<dyn LlmClient>,
        model: String,
        rate_limit: u64,
    ) -> Result<Self, AppError> {
        // Retired configuration never fails silently: a repo that still sets
        // the old three-pass override, or disables the agentstream the runs
        // are journaled through, gets a loud error pointing at the migration.
        guard_retired_config(
            std::env::var_os("MM_THREE_PASS_CONFIG").is_some(),
            cfg.agentstream.enabled,
        )?;
        // Blank `[being]` names are auto-filled with `fake-rs` names so
        // boot never fails on a missing name. The filled values seed the
        // RDF graph below and `main.rs` persists them to server.toml.
        cfg.ensure_being_names();
        let lock = ServerLock::acquire(&cfg.data_dir)?;
        let store = Arc::new(EventStore::new(&cfg.data_dir)?);
        // Phase 1 substrate: one cubecast engine per process, seeded from
        // `[being]`. `graph.in_memory = true` keeps route tests hermetic.
        let graph = Arc::new(
            mm_graph::GraphEngine::from_mm_config(
                &cfg,
                &cfg.being.being_name,
                &cfg.being.user_name,
                &cfg.being.user_role,
            )
            .map_err(AppError::from)?,
        );
        // The concrete gateway feeds the yoagent loop. One journal, one consumer.
        let gateway = Arc::new(LlmGateway::new(client, store.clone()));
        // Phase 3: the turn coordinator comes from the adapter only.
        // No substrate router rides along: the model spec is `bash`-only.
        let coordinator =
            Arc::new(crate::plugin_adapter::build_turn_coordinator(&gateway, &cfg.data_dir));
        // Operator `.so` plane boots behind the adapter too. The turn
        // path never touches this handle; turns resolve the harness
        // manager plus registry faces only.
        let plugins = crate::plugin_adapter::boot_operator_plugins(&cfg, &store);
        // Primitive deps: the playbook tool backend reads the serving
        // registry. Built only when `[primitive]` enabled.
        let primitive_model = model.clone();
        let primitive = if cfg.primitive.enabled {
            Some(Arc::new(
                crate::primitive_run::PrimitiveRunDeps::from_config(
                    &cfg.primitive,
                    gateway.clone() as Arc<dyn LlmClient>,
                    model.clone(),
                ),
            ))
        } else {
            None
        };
        // Phase 3: boot reads the harness, not hand-made registries.
        // Every name the turn needs comes from the harness snapshot below.
        let mut plugin_manager = mm_plugin_manager::Manager::new();
        plugin_manager.grant_all(&crate::plugin_adapter::rights_for(cfg.primitive.enabled));
        crate::plugin_adapter::discover_all_packs(&mut plugin_manager)
            .map_err(|e| AppError::Internal(format!("pack discover failed: {e}")))?;
        let default_tree = crate::plugin_adapter::file_config_from_server(&cfg);
        let persistent = crate::plugin_adapter::load_persistent_tweaks(&cfg.data_dir)
            .map_err(AppError::Internal)?;
        let wish = crate::plugin_adapter::merged_for_session(
            &default_tree,
            &persistent,
            &crate::plugin_adapter::empty_layer(),
        );
        plugin_manager
            .apply_config(&wish)
            .map_err(|e| AppError::Internal(format!("harness apply failed: {e}")))?;
        let harness_rev = plugin_manager.active_graph().revision();
        let heelo_on = plugin_manager
            .active_bindings()
            .events
            .iter()
            .any(|e| e.starts_with("primitive."));
        let plugin_manager = Arc::new(tokio::sync::RwLock::new(plugin_manager));
        // Turn faces come from the harness wish values, never hard-coded here.
        let loop_id = wish
            .plugins
            .iter()
            .find(|p| p.id == "agent")
            .and_then(|p| p.config.get("loop_id"))
            .and_then(|v| v.as_str())
            .unwrap_or(&cfg.agent.default_loop)
            .to_owned();
        let backend = wish
            .plugins
            .iter()
            .find(|p| p.id == "env")
            .and_then(|p| p.config.get("backend"))
            .and_then(|v| v.as_str())
            .unwrap_or(&cfg.runtime_environment.default)
            .to_owned();
        let mut faces = mm_resource_registry::Registry::new();
        crate::plugin_adapter::register_live_faces(
            &mut faces,
            &loop_id,
            &backend,
            &primitive_model,
            graph.is_seeded(),
        );
        let face_registry = Arc::new(std::sync::Mutex::new(faces));
        // VFS bindings come from plugins. The owner graph tracks each one.
        // Rights gate VFS use: the provider needs file rights, layers need
        // graph rights. A rights cut drops the binding from the live set.
        let vfs_graph = crate::plugin_adapter::boot_vfs_bindings();
        let vfs_gate = {
            let mut gate = vfs_plugin::VfsGate::new();
            gate.grant("turn", "environment.files");
            if heelo_on {
                gate.grant("turn", "graph.query");
                gate.grant("turn", "graph.mutate");
            }
            gate
        };
        let vfs_bindings = crate::plugin_adapter::visible_vfs_bindings(&vfs_graph, &vfs_gate);
        Ok(Self {
            cfg,
            store,
            coordinator,
            gateway,
            model: primitive_model,
            graph,
            runs: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            primitive,
            metrics: Metrics::default(),
            plugins,
            plugin_manager,
            face_registry,
            heelo_on,
            harness_rev,
            vfs_bindings,
            limiter: RateLimiter::new(rate_limit),
            _lock: lock,
        })
    }

    /// Live binding set for one session. Same set for all sessions in Phase 1.
    /// The frontend mounts linked parts from this set.
    pub async fn active_bindings(&self) -> mm_plugin_manager::ActiveBindings {
        self.plugin_manager.read().await.active_bindings()
    }

    /// Turn faces from the registry only. Prod routes call this, never old
    /// objects direct. Fails loud when a face is missing.
    pub fn turn_faces(
        &self,
    ) -> Result<(String, String), mm_resource_registry::RegistryError> {
        let guard = self.face_registry.lock().expect("faces lock");
        crate::plugin_adapter::resolve_turn_faces(&guard)
    }
}

/// Loud errors for retired configuration: never fail silently, never fall
/// back to a direct provider. Pure for testability; the env read stays at
/// the call site.
fn guard_retired_config(
    three_pass_override: bool,
    agentstream_enabled: bool,
) -> Result<(), AppError> {
    if three_pass_override {
        return Err(AppError::Internal(
            "MM_THREE_PASS_CONFIG is set but the three-pass pipeline is retired (Phase 6): \
             migrate loop/env budgets to [agent] and [runtime_environment] in \
             config/server.toml (see design/loops/phase5-migration-map.md)"
                .into(),
        ));
    }
    if !agentstream_enabled {
        return Err(AppError::Internal(
            "[agentstream].enabled = false: agent runs fail explicitly rather than \
             falling back to a direct provider"
                .into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_config_fails_loudly() {
        assert!(guard_retired_config(false, true).is_ok());
        let error = guard_retired_config(true, true).unwrap_err().to_string();
        assert!(error.contains("retired"), "{error}");
        assert!(error.contains("phase5-migration-map"), "{error}");
        let error = guard_retired_config(false, false).unwrap_err().to_string();
        assert!(error.contains("agentstream"), "{error}");
        assert!(error.contains("explicitly"), "{error}");
    }
}
