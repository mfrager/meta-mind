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
use crate::config::{ContextConfig, DataConfig, FramesConfig, TalkConfig};
use crate::context::ContextService;
use crate::conversation::FrameService;
use crate::data::store::{DataService, DataSettings};
use crate::error::TalkError;
use crate::llm::build_llm;
use crate::prompt::template::PromptTemplate;
use crate::prompt::PromptService;
use crate::rdf::RdfStore;
use crate::clock::system_clock;
use crate::runtime::{EnvironmentExec, EnvironmentFiles, TalkRuntimeBuilder, ToolsExecute};
use crate::scheduler::{RuntimeScheduleExecutor, SchedulerService};
use crate::tasks::{RequestTool, ShellRunner, TaskRegistry};
use crate::tools::data::DataTools;
use crate::tools::ToolsDispatcher;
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
    "data.store",
    "context.manage",
    "frames.manage",
    "tasks.manage",
    "schedules.manage",
];

/// Contracts in `CORE_BINDINGS` that have no provider in this phase yet.
/// Boot requires every other core binding. Later phases remove one entry each
/// when its provider is added.
pub const NOT_YET_PROVIDED: &[&str] = &[];

/// Core bindings that boot must check in this phase.
#[must_use]
pub fn required_bindings() -> Vec<&'static str> {
    CORE_BINDINGS
        .iter()
        .copied()
        .filter(|binding| !NOT_YET_PROVIDED.contains(binding))
        .collect()
}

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
    data: DataConfig,
    prompt_path: PathBuf,
}

impl RdfPlugin {
    #[must_use]
    pub fn new(
        builder: TalkRuntimeBuilder,
        graph_path: PathBuf,
        data: DataConfig,
        prompt_path: PathBuf,
    ) -> Self {
        Self {
            builder,
            graph_path,
            data,
            prompt_path,
        }
    }
}

impl Plugin for RdfPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-rdf",
            "graph",
            &["identity.service", "conversation.history", "data.store"],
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
        let prompt_text = std::fs::read_to_string(&self.prompt_path).ok();
        let data = Arc::new(
            DataService::open(
                store.clone(),
                DataSettings::from(&self.data),
                prompt_text.as_deref(),
            )
            .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        self.builder
            .set_identity(store.clone())
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_rdf_store(store.clone())
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_history(store)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_data_store(data)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-rdf".into()),
            vec![
                contract("identity.service", "IdentityService", MergeMode::Exclusive),
                contract("conversation.history", "ConversationHistory", MergeMode::Aggregator),
                contract("data.store", "DataStore", MergeMode::Exclusive),
            ],
        ))
    }
}

/// Provides the Ogham conversation context face over RDF history.
pub struct ContextPlugin {
    builder: TalkRuntimeBuilder,
    config: ContextConfig,
    model: String,
}

impl ContextPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: ContextConfig, model: String) -> Self {
        Self {
            builder,
            config,
            model,
        }
    }
}

impl Plugin for ContextPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-context",
            "context",
            &["context.manage"],
            &["conversation.history"],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let rdf = self.builder.rdf_store()?;
        let history = self.builder.history()?;
        let context = Arc::new(
            ContextService::open(rdf, history, &self.config, &self.model, None)
                .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        self.builder
            .set_context(context)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-context".into()),
            vec![contract("context.manage", "ContextManage", MergeMode::Exclusive)],
        ))
    }
}

/// Provides the conversational frame face over RDF frame storage.
pub struct FramePlugin {
    builder: TalkRuntimeBuilder,
    config: FramesConfig,
}

impl FramePlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: FramesConfig) -> Self {
        Self { builder, config }
    }
}

impl Plugin for FramePlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-frames",
            "frames",
            &["frames.manage"],
            &["conversation.history", "data.store", "tasks.manage"],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let rdf = self.builder.rdf_store()?;
        let data = self.builder.data_store()?;
        let history = self.builder.history()?;
        let tasks = self.builder.tasks()?;
        let service = FrameService::open(rdf, &self.config)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?
            .with_sources(Some(data), Some(history))
            .with_tasks(tasks);
        let frames = Arc::new(service);
        self.builder
            .set_frames(frames)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-frames".into()),
            vec![contract("frames.manage", "FramesManage", MergeMode::Exclusive)],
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
            &[
                "identity.service",
                "conversation.history",
                "data.store",
                "context.manage",
                "frames.manage",
                "tasks.manage",
                "schedules.manage",
            ],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let identity = self.builder.identity()?;
        let history = self.builder.history()?;
        let data = self.builder.data_store()?;
        let context = self.builder.context()?;
        let tasks = self.builder.tasks()?;
        let schedules = self.builder.schedules()?;
        let files = Arc::new(
            VfsFiles::with_data(identity, history, data)
                .map_err(|error| PluginError::BadConfig(error.to_string()))?
                .with_context(context)
                .with_frames(self.builder.frames()?)
                .with_tasks(tasks)
                .with_schedules(schedules),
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


/// Provides the shared task registry, process commands, and task history.
pub struct TasksPlugin {
    builder: TalkRuntimeBuilder,
    config: crate::config::TasksConfig,
}

impl TasksPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: crate::config::TasksConfig) -> Self {
        Self { builder, config }
    }
}

impl Plugin for TasksPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-tasks",
            "tasks",
            &["tasks.manage"],
            &["conversation.history"],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let rdf = self.builder.rdf_store()?;
        let registry = Arc::new(
            TaskRegistry::open(rdf, &self.config)
                .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        self.builder
            .set_task_registry(registry.clone())
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_tasks(registry)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-tasks".into()),
            vec![contract("tasks.manage", "TasksManage", MergeMode::Exclusive)],
        ))
    }
}

/// Provides the bounded delegated model request tool and profiles.
pub struct RequestPlugin {
    builder: TalkRuntimeBuilder,
    config: TalkConfig,
}

impl RequestPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: TalkConfig) -> Self {
        Self { builder, config }
    }
}

impl Plugin for RequestPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest("talk-request", "request", &[], &["tasks.manage"])
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let tasks = self.builder.task_registry()?;
        let tool = Arc::new(RequestTool::new(self.config.clone(), tasks));
        self.builder
            .set_request_tool(tool)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-request".into()),
            vec![],
        ))
    }
}

/// Provides schedule persistence, the controlled engine, and command parsing.
pub struct SchedulerPlugin {
    builder: TalkRuntimeBuilder,
    config: TalkConfig,
}

impl SchedulerPlugin {
    #[must_use]
    pub fn new(builder: TalkRuntimeBuilder, config: TalkConfig) -> Self {
        Self { builder, config }
    }
}

impl Plugin for SchedulerPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-scheduler",
            "scheduler",
            &["schedules.manage"],
            &[
                "tasks.manage",
                "identity.service",
                "conversation.history",
                "data.store",
            ],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let rdf = self.builder.rdf_store()?;
        let tasks = self.builder.task_registry()?;
        let identity = self.builder.identity()?;
        let history = self.builder.history()?;
        let data = self.builder.data_store()?;
        let files: Arc<dyn EnvironmentFiles> = Arc::new(
            VfsFiles::with_data(identity, history, data)
                .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        let request_tool = self.builder.request_tool()?;
        let bash = Arc::new(BashTools::new(
            files.clone(),
            self.config.agent.tool_output_bytes,
        ));
        let shell = Arc::new(ShellRunner::new(
            files.clone(),
            bash,
            tasks.clone(),
            self.config.agent.tool_output_bytes,
            Duration::from_secs(self.config.tasks.shell_timeout_seconds),
        ));
        let executor = Arc::new(RuntimeScheduleExecutor::new(
            files.clone(),
            shell,
            Some(request_tool),
        ));
        let scheduler = Arc::new(
            SchedulerService::open_with_clock(
                rdf,
                tasks,
                &self.config.scheduler,
                &self.config.tasks,
                Some(files),
                system_clock(),
                Some(executor),
            )
            .map_err(|error| PluginError::BadConfig(error.to_string()))?,
        );
        self.builder
            .set_scheduler_service(scheduler.clone())
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_schedules(scheduler)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-scheduler".into()),
            vec![contract("schedules.manage", "SchedulesManage", MergeMode::Exclusive)],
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
            "talk-tools",
            "tools",
            &["environment.exec", "tools.execute"],
            &[
                "vfs.layer.talk",
                "environment.files",
                "data.store",
                "tasks.manage",
                "schedules.manage",
            ],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let files = self.builder.files()?;
        let data_store = self.builder.data_store()?;
        let tasks = self.builder.tasks()?;
        let schedules = self.builder.schedules()?;
        let request_tool = self.builder.request_tool()?;
        let bash = Arc::new(
            BashTools::new(files, self.output_bytes)
                .with_tasks(tasks)
                .with_schedules(schedules),
        );
        let data = Arc::new(DataTools::new(data_store));
        let dispatcher = Arc::new(ToolsDispatcher::new(bash.clone(), data).with_request(request_tool));
        let exec: Arc<dyn EnvironmentExec> = bash;
        let tools: Arc<dyn ToolsExecute> = dispatcher;
        self.builder
            .set_exec(exec)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        self.builder
            .set_tools(tools)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        Ok(PluginHandle::new(
            PluginId("talk-tools".into()),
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
    context_enabled: bool,
}

impl PromptPlugin {
    #[must_use]
    pub fn new(
        builder: TalkRuntimeBuilder,
        path: PathBuf,
        max_history_messages: usize,
        max_history_chars: usize,
        context_enabled: bool,
    ) -> Self {
        Self {
            builder,
            path,
            max_history_messages,
            max_history_chars,
            context_enabled,
        }
    }
}

impl Plugin for PromptPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "talk-prompt",
            "prompt",
            &["prompt.assemble"],
            &[
                "conversation.history",
                "data.store",
                "context.manage",
                "frames.manage",
                "tasks.manage",
                "schedules.manage",
            ],
        )
    }

    fn apply(
        &self,
        _ctx: &PluginContext,
        _section: &SectionContext,
    ) -> Result<PluginHandle, PluginError> {
        let history = self.builder.history()?;
        let data = self.builder.data_store()?;
        let template = PromptTemplate::from_file(&self.path)
            .map_err(|error| PluginError::BadConfig(error.to_string()))?;
        let mut prompt = PromptService::new(
            history,
            Some(data),
            template,
            self.max_history_messages,
            self.max_history_chars,
        );
        if self.context_enabled {
            prompt = prompt.with_context(self.builder.context()?);
        }
        prompt = prompt.with_frames(self.builder.frames()?);
        let prompt = Arc::new(prompt);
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
                "context.manage",
                "frames.manage",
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
        let mut agent = AgentService::new(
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
        );
        if self.config.context.enabled {
            agent = agent.with_context(self.builder.context()?);
        }
        agent = agent.with_frames(self.builder.frames()?);
        agent = agent
            .with_tasks(self.builder.task_registry()?)
            .with_tool_result_chars(self.config.agent.max_tool_result_chars);
        let agent = Arc::new(agent);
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
        // Section 16.2 order: RDF, context, frames, VFS, tools, tasks,
        // scheduler, request, prompt, LLM, loop. The plugin manager starts
        // providers before consumers from the declared requirement edges.
        Arc::new(RdfPlugin::new(
            builder.clone(),
            config.storage.graph_path.clone(),
            config.data.clone(),
            config.prompt.path.clone(),
        )),
        Arc::new(ContextPlugin::new(
            builder.clone(),
            config.context.clone(),
            config.llm.model.clone(),
        )),
        Arc::new(FramePlugin::new(
            builder.clone(),
            config.frames.clone(),
        )),
        Arc::new(VfsPlugin::new(builder.clone())),
        Arc::new(BashPlugin::new(
            builder.clone(),
            config.agent.tool_output_bytes,
        )),
        Arc::new(TasksPlugin::new(
            builder.clone(),
            config.tasks.clone(),
        )),
        Arc::new(SchedulerPlugin::new(builder.clone(), config.clone())),
        Arc::new(RequestPlugin::new(builder.clone(), config.clone())),
        Arc::new(PromptPlugin::new(
            builder.clone(),
            config.prompt.path.clone(),
            config.agent.max_history_messages,
            config.agent.max_history_chars,
            config.context.enabled,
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
    config.context.ccr_path = dir.join("ccr.sqlite");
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
        for required in required_bindings() {
            assert!(bindings.iter().any(|id| id == required), "{required}");
        }
        for pending in NOT_YET_PROVIDED {
            assert!(!bindings.iter().any(|id| id == pending), "{pending}");
        }
        assert_eq!(
            manager.live_plugins(),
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
        assert_eq!(manager.owners_of("vfs.layer.talk"), vec!["talk-vfs"]);
        assert_eq!(manager.owners_of("identity.service"), vec!["talk-rdf"]);
        assert_eq!(manager.owners_of("agent.manage"), vec!["talk-loop"]);
        assert_eq!(manager.owners_of("tools.execute"), vec!["talk-tools"]);
        assert_eq!(manager.owners_of("data.store"), vec!["talk-rdf"]);

        let runtime = builder
            .freeze("m".into(), "http://host".into(), config.storage.graph_path.clone())
            .unwrap();
        assert_eq!(runtime.identity.read_name().unwrap(), None);
        let applied = runtime
            .data
            .apply(&[crate::runtime::DataBatchItem::Set {
                key: "user.name".into(),
                value: "Ada".into(),
            }])
            .unwrap();
        assert!(applied.ok);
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
    fn talk_core_pack_declares_section_16_2_plugin_order() {
        let dir = tempfile::tempdir().unwrap();
        let config = example_config(dir.path());
        let plugins = talk_core_pack(&config, TalkRuntimeBuilder::new()).unwrap();
        let ids: Vec<String> = plugins
            .iter()
            .map(|plugin| plugin.manifest().id.0)
            .collect();
        assert_eq!(
            ids,
            vec![
                "talk-rdf",
                "talk-context",
                "talk-frames",
                "talk-vfs",
                "talk-tools",
                "talk-tasks",
                "talk-scheduler",
                "talk-request",
                "talk-prompt",
                "talk-llm",
                "talk-loop",
            ]
        );
        // Every required contract has a provider and no plugin requires its
        // own contract without another provider.
        let provided: Vec<String> = plugins
            .iter()
            .flat_map(|plugin| plugin.manifest().provides)
            .map(|resource| resource.id.0)
            .collect();
        for plugin in &plugins {
            for requirement in &plugin.manifest().requires {
                assert!(
                    provided.contains(&requirement.id.0),
                    "{} requires missing {}",
                    plugin.manifest().id.0,
                    requirement.id.0
                );
            }
        }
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
