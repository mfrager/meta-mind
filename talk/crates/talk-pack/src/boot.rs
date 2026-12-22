//! Talk boot: config -> plugin manager -> frozen runtime snapshot.

use std::sync::Arc;

use mm_plugin_manager::Manager;

use crate::config::TalkConfig;
use crate::error::TalkError;
use crate::plugins::{apply_pack, required_bindings, talk_core_pack};
use crate::runtime::{TalkRuntime, TalkRuntimeBuilder};

/// One booted Talk process with its frozen faces.
pub struct BootedTalk {
    pub config: TalkConfig,
    pub runtime: Arc<TalkRuntime>,
    pub active_bindings: Vec<String>,
    /// Keeps the live plugin handles and registry alive.
    pub manager: Manager,
    /// Shared task registry used by the server lifecycle.
    pub task_registry: Arc<crate::tasks::TaskRegistry>,
    /// Concrete scheduler service for the server lifecycle driver.
    pub scheduler: Option<Arc<crate::scheduler::SchedulerService>>,
}

/// Boot the Talk instance through the plugin manager. Any error leaves no
/// partial runtime for the caller to serve.
pub fn boot(mut config: TalkConfig) -> Result<BootedTalk, TalkError> {
    config.validate()?;
    if config.llm.openai.cache_ip {
        config.llm.openai.host = config.resolved_openai_host()?;
    }
    let builder = TalkRuntimeBuilder::new();
    let plugins = talk_core_pack(&config, builder.clone())?;

    let mut manager = Manager::new();
    let active_bindings = apply_pack(&mut manager, &plugins, &config.plugins.harness)?;
    // Require the active subset of CORE_BINDINGS; pending faces are not providers yet.
    for required in required_bindings() {
        if !active_bindings.iter().any(|id| id == required) {
            return Err(TalkError::Runtime(format!(
                "required binding is not active: {required}"
            )));
        }
        if manager.owners_of(required).is_empty() {
            return Err(TalkError::Runtime(format!(
                "required binding has no live owner: {required}"
            )));
        }
    }

    let task_registry = builder
        .task_registry()
        .map_err(|error| TalkError::Runtime(error.to_string()))?;
    let scheduler = builder.scheduler_service().ok();
    let runtime = Arc::new(builder.freeze(
        config.llm.model.clone(),
        config.display_host(),
        config.storage.graph_path.clone(),
    )?);
    Ok(BootedTalk {
        config,
        runtime,
        active_bindings,
        manager,
        task_registry,
        scheduler,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(dir: &std::path::Path) -> TalkConfig {
        crate::plugins::example_config(dir)
    }

    #[test]
    fn boot_freezes_faces_and_reports_health() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config(dir.path());
        let booted = boot(config).unwrap();
        for required in required_bindings() {
            assert!(booted.active_bindings.iter().any(|id| id == required));
        }
        for pending in crate::plugins::NOT_YET_PROVIDED {
            assert!(!booted.active_bindings.iter().any(|id| id == pending));
        }
        let health = booted.runtime.health();
        assert_eq!(health.model, "ternary-bonsai-2-4b-mlx");
        assert_eq!(health.host, "http://zincbook.local:8000");
        assert_eq!(health.graph_path, dir.path().join("graph"));
        assert!(health.graph_revision > 0);
        assert_eq!(
            booted.manager.live_plugins(),
            vec![
                "talk-context",
                "talk-frames",
                "talk-llm",
                "talk-loop",
                "talk-prompt",
                "talk-rdf",
                "talk-request",
                "talk-scheduler",
                "talk-tasks",
                "talk-tools",
                "talk-vfs"
            ]
        );
    }

    #[test]
    fn boot_caches_openai_host_ip_and_keeps_port() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = test_config(dir.path());
        config.llm.openai.host = "http://localhost:8123/v1".into();
        config.llm.openai.cache_ip = true;
        let booted = boot(config).unwrap();
        let host = booted.runtime.health().host;
        assert!(host.starts_with("http://"), "{host}");
        assert!(host.ends_with(":8123/v1"), "{host}");
        assert!(!host.contains("localhost"), "{host}");
    }

    #[test]
    fn boot_rejects_https_when_cache_ip_is_active() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = test_config(dir.path());
        config.llm.openai.host = "https://example.test:8443/v1".into();
        config.llm.openai.cache_ip = true;
        let error = boot(config).err().expect("boot must fail");
        assert!(error.to_string().contains("only http"), "{error}");
    }

    #[test]
    fn bad_pack_fails_boot_before_any_runtime_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = test_config(dir.path());
        config.plugins.pack = "other".into();
        let error = boot(config).err().expect("boot must fail");
        assert!(error.to_string().contains("talk-core"), "{error}");
    }
}
