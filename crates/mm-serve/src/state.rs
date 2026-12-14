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

use mm_agent::{AgentLoopRegistry, AgentModelStream, ArtifactStore, ContextService, PolicyGate};
use mm_agent_runtime::resolve::EnvironmentRegistry;
use mm_agent_runtime::RunCoordinator;
use mm_agent_yoagent::YoagentLoop;
use mm_agentstream::{EventStore, LlmGateway};
use mm_core::Config;
use mm_llm::{LlmClient, LlmConfig, MockClient, OpenAiClient, ScriptedResponse};
use mm_runtime_bashkit::{BashkitEnvironment, BashkitManager};

use crate::error::AppError;
use crate::metrics::Metrics;
use crate::middleware::{RateLimiter, RATE_LIMIT_PER_MINUTE};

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
    /// The one run coordinator.
    pub coordinator: Arc<RunCoordinator>,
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
    /// Live plugin lifecycle (shares the registry the loop dispatches through).
    pub plugins: std::sync::Arc<tokio::sync::RwLock<mm_substrate::PluginManager>>,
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
        // Phase 5 substrate: best-effort module load (empty registry when
        // nothing is built yet) + substrate router on the same graph/store.
        let registry = std::sync::Arc::new(std::sync::Mutex::new(mm_sharedlib::Registry::new()));
        // Phase 6: boot also picks up operator installs from
        // `<data_dir>/plugins/`; build artifacts resolve through
        // `debug/`/`release/` subdirectories (see PluginManager).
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
        let modules: std::sync::Arc<dyn mm_substrate::ModuleBackend> = std::sync::Arc::new(
            mm_substrate::RegistryBackend::new(std::sync::Arc::clone(&registry)),
        );
        // Primitive deps first: the playbook tool backend reads the serving
        // registry, and the router needs it attached at build. Built only
        // when `[primitive]` enabled.
        // The gateway (journaled) client serves COMPOSE/resident calls.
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
        let mut router = mm_substrate::ToolRouter::new(
            Arc::clone(&graph),
            Arc::clone(&store),
            gateway.clone(),
            modules,
            &cfg.being.being_name,
            &cfg.being.user_name,
            cfg.graph.max_fragment_bytes,
            cfg.graph.tail_messages,
        );
        if let Some(deps) = primitive.clone() {
            router = router.with_playbook(Arc::new(crate::playbook::Playbook::new(
                Arc::clone(&deps.registry),
                gateway.clone() as Arc<dyn LlmClient>,
                primitive_model.clone(),
            )));
        }
        let router = std::sync::Arc::new(router);
        // The manager shares the registry handle the loop dispatches
        // through: enable/disable is visible to the next `invoke`.
        let plugins = Arc::new(tokio::sync::RwLock::new(mm_substrate::PluginManager::new(
            Arc::clone(&registry),
            Arc::clone(&store),
            cfg.plugins.dir.clone(),
            cfg.plugins.build_dir.clone(),
            install_dir,
            cfg.plugins.allow_rebuild_via_api,
        )));
        let coordinator = Arc::new(coordinator_for(&gateway, &cfg.data_dir).with_substrate(router));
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
            limiter: RateLimiter::new(rate_limit),
            _lock: lock,
        })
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

/// Build the single-serving coordinator: yoagent loop, bashkit + container
/// environments, serve-owned Meta-Mind services. Backends arrive only as
/// trait objects — adding one touches this registry and the spec builder,
/// never the loop or coordinator core.
fn coordinator_for(gateway: &Arc<LlmGateway>, data_dir: &std::path::Path) -> RunCoordinator {
    use crate::services::{InMemoryArtifacts, ServeContext, UnsupportedModel};

    let mut loops = AgentLoopRegistry::new();
    loops.register(Arc::new(YoagentLoop::new(Arc::clone(gateway))) as Arc<dyn mm_agent::AgentLoop>);
    let mut envs = EnvironmentRegistry::new();
    envs.register(
        "bashkit",
        Arc::new(BashkitManager::new(
            Arc::new(BashkitEnvironment::new()),
            "local",
            "default",
        )),
    );
    // The container backend is always registered; without a daemon its
    // first `start` fails loudly, so mere registration changes nothing.
    let mut container_config = mm_runtime_container::ContainerConfig::from_env();
    // Default the workspace root under the server data dir; an explicit
    // MM_CONTAINER_WORKSPACE_ROOT still wins (parsed in `from_env`).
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
    // Phase 5: default-deny on graph writes, agent creation, and system
    // lifecycle (confirm-gated); reads and derivations stay allowed.
    let policy: Arc<dyn PolicyGate> = Arc::new(mm_substrate::SubstratePolicy);
    let context: Arc<dyn ContextService> = Arc::new(ServeContext);
    let artifacts: Arc<dyn ArtifactStore> = Arc::new(InMemoryArtifacts::default());
    RunCoordinator::new(loops, envs, model, policy, context, artifacts)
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
