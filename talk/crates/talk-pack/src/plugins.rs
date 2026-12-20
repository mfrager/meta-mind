//! Talk plugins: RDF, VFS, bash tool, prompt, model, and turn loop.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mm_harness_config::{FileConfig, PluginEntry};
use mm_plugin_core::{
    AccessMode, FrontendBinding, MergeMode, Plugin, PluginContext, PluginError, PluginHandle,
    PluginId, PluginManifest, ResourceContract, ResourceDeclaration, ResourceId,
    ResourceRequirement, ResourceUse, Scope, SectionContext, SectionId, Version,
};
use mm_plugin_manager::Manager;

use crate::agent::AgentService;
use crate::bash::BashTools;
use crate::config::TalkConfig;
use crate::error::TalkError;
use crate::llm::build_llm;
use crate::prompt::PromptService;
use crate::rdf::RdfStore;
use crate::runtime::{EnvironmentExec, TalkRuntimeBuilder, ToolsExecute};
use crate::vfs::VfsFiles;

/// Contracts that must be active after a healthy boot.
pub const CORE_BINDINGS: &[&str] = &[
    "identity.service",
    "conversation.history",
    "vfs.provider.rdf",
    "vfs.layer.talk",
    "environment.files",
    "environment.exec",
    "tools.execute",
    "prompt.assemble",
    "llm.complete",
    "agent.manage",
];

fn contract(id: &str, face: &str, merge: MergeMode) -> ResourceContract {
    ResourceContract {
        id: ResourceId(id.into()),
        version: Version("1.0".into()),
        face: face.into(),
        access: vec![AccessMode::Read, AccessMode::Write, AccessMode::Invoke],
        merge,
        scope: Scope::Session,
    }
}

fn manifest(
    id: &str,
    section: &str,
    provides: &[&str],
    requires: &[&str],
) -> PluginManifest {
    PluginManifest {
        id: PluginId(id.into()),
        section: SectionId(section.into()),
        version: Version("1.0.0".into()),
        requires: requires
            .iter()
            .map(|id| ResourceRequirement {
                id: ResourceId((*id).into()),
            })
            .collect(),
        optional: Vec::new(),
        provides: provides
            .iter()
            .map(|id| ResourceDeclaration {
                id: ResourceId((*id).into()),
            })
            .collect(),
        uses: Vec::<ResourceUse>::new(),
        subscribes: Vec::new(),
        permissions: Vec::new(),
        frontend: FrontendBinding::default(),
        config: HashMap::new(),
        scope: Some("session".into()),
        enabled: true,
    }
}

/// Owns the Talk RDF store and provides identity and history faces.
pub struct RdfPlugin {
    builder: TalkRuntimeBuilder,
    graph_path: PathBuf,
}

impl RdfPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, graph_path: PathBuf) -> Self {
        Self { builder, graph_path }
    }
}

impl Plugin for RdfPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-rdf",
            "graph",
            &["identity.service", "conversation.history"],
            &[],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let store = Arc::new(
            RdfStore::open(&self.graph_path)
                .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        self.builder
            .set_identity(store.clone())
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_history(store)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-rdf".into()),
            vec![
                contract("identity.service", "IdentityService", MergeMode::Exclusive),
                contract("conversation.history", "ConversationHistory", MergeMode::Aggregator),
            ],
        ))
    }
}

/// Builds the VFS tree over the RDF faces.
pub struct VfsPlugin {
    builder: TalkRuntimeBuilder,
}

impl VfsPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder) -> Self {
        Self { builder }
    }
}

impl Plugin for VfsPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-vfs",
            "vfs",
            &["vfs.provider.rdf", "vfs.layer.talk", "environment.files"],
            &["identity.service", "conversation.history"],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let identity = self.builder.identity()?;
        let history = self.builder.history()?;
        let files = Arc::new(
            VfsFiles::new(identity, history)
                .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        self.builder
            .set_files(files)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-vfs".into()),
            vec![
                contract("vfs.provider.rdf", "VfsProviderRdf", MergeMode::Exclusive),
                contract("vfs.layer.talk", "VfsLayerTalk", MergeMode::Exclusive),
                contract("environment.files", "EnvironmentFiles", MergeMode::Exclusive),
            ],
        ))
    }
}

/// Exposes the single bounded `bash` tool and the exec face.
pub struct BashPlugin {
    builder: TalkRuntimeBuilder,
    output_bytes: usize,
}

impl BashPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, output_bytes: usize) -> Self {
        Self {
            builder,
            output_bytes,
        }
    }
}

impl Plugin for BashPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-bash",
            "tools",
            &["environment.exec", "tools.execute"],
            &["vfs.layer.talk", "environment.files"],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let files = self.builder.files()?;
        let bash = Arc::new(BashTools::new(files, self.output_bytes));
        let exec: Arc<dyn EnvironmentExec> = bash.clone();
        let tools: Arc<dyn ToolsExecute> = bash;
        self.builder
            .set_exec(exec)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_tools(tools)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-bash".into()),
            vec![
                contract("environment.exec", "EnvironmentExec", MergeMode::Pipeline),
                contract("tools.execute", "ToolsExecute", MergeMode::Pipeline),
            ],
        ))
    }
}

/// Loads the system prompt and builds model messages.
pub struct PromptPlugin {
    builder: TalkRuntimeBuilder,
    path: PathBuf,
    max_history_messages: usize,
    max_history_chars: usize,
}

impl PromptPlugin {
    #[must_use]
    pub fn new(
        builder: TalkRuntimeBuilder,
        path: PathBuf,
        max_history_messages: usize,
        max_history_chars: usize,
    ) -> Self {
        Self {
            builder,
            path,
            max_history_messages,
            max_history_chars,
        }
    }
}

impl Plugin for PromptPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-prompt",
            "prompt",
            &["prompt.assemble"],
            &["conversation.history"],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let history = self.builder.history()?;
        let system_prompt = std::fs::read_to_string(&self.path).map_err(|error| {
            PluginError::BadConfig(format!(
                "cannot read system prompt {}: {error}",
                self.path.display()
            ))
        })?;
        if system_prompt.trim().is_empty() {
            return Err(PluginError::BadConfig(format!(
                "system prompt {} is empty",
                self.path.display()
            )));
        }
        let prompt = Arc::new(PromptService::new(
            history,
            system_prompt,
            self.max_history_messages,
            self.max_history_chars,
        ));
        self.builder
            .set_prompt(prompt)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-prompt".into()),
            vec![contract("prompt.assemble", "PromptAssemble", MergeMode::Aggregator)],
        ))
    }
}

/// Builds the OpenAI-compatible LLM face.
pub struct LlmPlugin {
    builder: TalkRuntimeBuilder,
    config: TalkConfig,
}

impl LlmPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: TalkConfig) -> Self {
        Self { builder, config }
    }
}

impl Plugin for LlmPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest("talk-llm", "model", &["llm.complete"], &[])
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let idle_ms = self
            .config
            .llm
            .idle_timeout_seconds
            .saturating_mul(1000)
            .min(u64::from(u32::MAX)) as u32;
        let llm = build_llm(
            self.config.api_base(),
            &self.config.llm.openai.api_key_env,
            idle_ms,
        )
        .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_llm(llm)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-llm".into()),
            vec![contract("llm.complete", "LlmComplete", MergeMode::Aggregator)],
        ))
    }
}

/// Builds the turn loop over prompt, model, tool, and history faces.
pub struct LoopPlugin {
    builder: TalkRuntimeBuilder,
    config: TalkConfig,
}

impl LoopPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: TalkConfig) -> Self {
        Self { builder, config }
    }
}

impl Plugin for LoopPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-loop",
            "agent",
            &["agent.manage"],
            &[
                "prompt.assemble",
                "llm.complete",
                "tools.execute",
                "conversation.history",
            ],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let prompt = self.builder.prompt()?;
        let history = self.builder.history()?;
        let llm = self.builder.llm()?;
        let tools = self.builder.tools()?;
        let agent = Arc::new(AgentService::new(
            prompt,
            history,
            llm,
            tools,
            self.config.llm.model.clone(),
            self.config.agent.max_steps,
            self.config.agent.max_tool_calls,
            Duration::from_secs(self.config.agent.turn_timeout_seconds),
            self.config.llm.max_tokens,
            self.config.llm.temperature,
        ));
        self.builder
            .set_agent(agent)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-loop".into()),
            vec![contract("agent.manage", "AgentManage", MergeMode::Pipeline)],
        ))
    }
}

/// Build the `talk-core` plugin pack.
pub fn talk_core_pack(
    config: &TalkConfig,
    builder: TalkRuntimeBuilder,
) -> Result<Vec<Arc<dyn Plugin>>, TalkError> {
    if config.plugins.pack != "talk-core" {
        return Err(TalkError::Config(format!(
            "unknown plugin pack `{}`; only `talk-core` is available",
            config.plugins.pack
        )));
    }
    Ok(vec![
        Arc::new(RdfPlugin::new(
            builder.clone(),
            config.storage.graph_path.clone(),
        )),
        Arc::new(VfsPlugin::new(builder.clone())),
        Arc::new(BashPlugin::new(
            builder.clone(),
            config.agent.tool_output_bytes,
        )),
        Arc::new(PromptPlugin::new(
            builder.clone(),
            config.prompt.path.clone(),
            config.agent.max_history_messages,
            config.agent.max_history_chars,
        )),
        Arc::new(LlmPlugin::new(builder.clone(), config.clone())),
        Arc::new(LoopPlugin::new(builder, config.clone())),
    ])
}

/// Build the desired `FileConfig` from a plugin pack.
pub fn config_from_pack(plugins: &[Arc<dyn Plugin>], harness: &str) -> FileConfig {
    let entries = plugins
        .iter()
        .map(|plugin| {
            let m = plugin.manifest();
            PluginEntry {
                id: m.id.0.clone(),
                section: m.section.0.clone(),
                version: m.version.0.clone(),
                requires: m.requires.iter().map(|r| r.id.0.clone()).collect(),
                provides: m.provides.iter().map(|r| r.id.0.clone()).collect(),
                uses: m.uses.iter().map(|r| r.id.0.clone()).collect(),
                subscribes: m.subscribes.iter().map(|e| e.0.clone()).collect(),
                permissions: m.permissions.iter().map(|p| p.0.clone()).collect(),
                enabled: m.enabled,
                config: Default::default(),
            }
        })
        .collect();
    FileConfig {
        harness: harness.to_string(),
        plugins: entries,
    }
    .normalized()
}

/// Discover, apply, and return the active bindings for a plugin pack.
pub fn apply_pack(
    manager: &mut Manager,
    plugins: &[Arc<dyn Plugin>],
    harness: &str,
) -> Result<Vec<String>, TalkError> {
    manager
        .discover_all(plugins.to_vec())
        .map_err(|error| TalkError::Plugin(error.to_string()))?;
    manager
        .apply_config(&config_from_pack(plugins, harness))
        .map_err(|error| TalkError::Plugin(error.to_string()))?;
    Ok(manager.active_bindings().bindings)
}

#[cfg(test)]
pub(crate) fn example_config(dir: &std::path::Path) -> TalkConfig {
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = dir.join("graph");
    config.prompt.path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    config.llm.openai.cache_ip = false;
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talk_core_pack_boots_with_expected_bindings() {
        let dir = tempfile::tempdir().unwrap();
        let config = example_config(dir.path());
        let builder = TalkRuntimeBuilder::new();
        let plugins = talk_core_pack(&config, builder.clone()).unwrap();
        let mut manager = Manager::new();
        let bindings = apply_pack(&mut manager, &plugins, &config.plugins.harness).unwrap();
        for required in CORE_BINDINGS {
            assert!(bindings.iter().any(|id| id == required), "{required}");
        }
        assert_eq!(
            manager.live_plugins(),
            vec![
                "talk-bash",
                "talk-llm",
                "talk-loop",
                "talk-prompt",
                "talk-rdf",
                "talk-vfs"
            ]
        );
        assert_eq!(manager.owners_of("vfs.layer.talk"), vec!["talk-vfs"]);
        assert_eq!(manager.owners_of("identity.service"), vec!["talk-rdf"]);
        assert_eq!(manager.owners_of("agent.manage"), vec!["talk-loop"]);
        assert_eq!(manager.owners_of("tools.execute"), vec!["talk-bash"]);

        let runtime = builder
            .freeze("m".into(), "http://host".into(), config.storage.graph_path.clone())
            .unwrap();
        assert_eq!(runtime.identity.read_name().unwrap(), None);
        runtime.files.write("/user/name.txt", b"Ada").unwrap();
        assert_eq!(
            runtime.files.read("/user/name.txt").unwrap(),
            b"The user's name is: Ada"
        );
        let session = runtime.history.create_session().unwrap();
        runtime
            .history
            .append_message(&session, "user", "hi", None, None)
            .unwrap();
        assert_eq!(runtime.history.recent_messages(&session, 5).unwrap().len(), 1);
    }

    #[test]
    fn vfs_requires_rdf_faces_in_apply() {
        let builder = TalkRuntimeBuilder::new();
        let plugin = VfsPlugin::new(builder);
        let error = plugin
            .apply(&PluginContext::default(), &SectionContext::new(SectionId("vfs".into())))
            .err()
            .expect("apply must fail without faces");
        assert!(matches!(error, PluginError::MissingRequirement(_)));
    }

    #[test]
    fn missing_provider_stops_apply_and_leaves_no_live_plugin() {
        let mut manager = Manager::new();
        let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(VfsPlugin::new(TalkRuntimeBuilder::new()))];
        manager.discover_all(plugins.clone()).unwrap();
        let error = manager
            .apply_config(&config_from_pack(&plugins, "talk"))
            .unwrap_err();
        assert!(matches!(error, mm_plugin_manager::ManagerError::MissingProvider(_)));
        assert!(manager.live_plugins().is_empty());
        assert!(manager.owners_of("vfs.layer.talk").is_empty());
    }
}
