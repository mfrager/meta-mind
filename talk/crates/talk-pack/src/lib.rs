//! `talk-pack` — the Talk plugin pack, config, RDF store, VFS, agent loop, and runtime.

#![forbid(unsafe_code)]

pub mod agent;
pub mod bash;
pub mod boot;
pub mod clock;
pub mod config;
pub mod context;
pub mod conversation;
pub mod data;
pub mod error;
pub mod llm;
pub mod plugins;
pub mod prompt;
pub mod rdf;
pub mod request;
pub mod scheduler;
pub mod tasks;
pub mod runtime;
pub mod timing;
pub mod tools;
pub mod vfs;

pub use agent::AgentService;
pub use bash::{bash_tool_schema, BashTools};
pub use boot::{boot, BootedTalk};
pub use context::{ContextService, FoldSummary};
pub use conversation::{FrameService, ConversationFrame, FrameStatus, NextAction};
pub use config::{resolve_config_path, TalkConfig, DEFAULT_CONFIG_PATH};
pub use data::{DataService, DataSettings};
pub use error::TalkError;
pub use mm_llm::Usage;
pub use plugins::{required_bindings, talk_core_pack, CORE_BINDINGS, NOT_YET_PROVIDED};
pub use tasks::{RequestTool, TaskRegistry};
pub use scheduler::{SchedulerService, SchedulerStopHandle};
pub use request::{resolve_profile, ResolvedProfile};
pub use rdf::RdfStore;
pub use runtime::{
    openai_usage_json, AgentManage, AgentTurnInput, ContextManage, ConversationHistory,
    DataApplyResult, DataBatchItem, DataNode, DataNodeKind, DataPath, DataSnapshot, DataStore,
    DataValue, EnvironmentExec, EnvironmentFiles, FileStat, FrameViewInfo, FramesManage,
    IdentityService,
    LlmComplete, LsInfoOptions, PromptAssemble, PromptMessage, RuntimeHealth, SchedulesManage,
    ShutdownHooks, StoredMessage,
    TalkErrorCode, TalkRuntime, TalkRuntimeBuilder, TaskId, TaskKind, TaskStatus, TaskSummary,
    TasksManage, ToolResult, ToolsExecute, TurnEvent, TurnEventFn,
};
pub use prompt::{compile_prompt, CompiledPrompt, PromptService, PromptTemplate};
pub use tools::{
    data_tool_schema, execute_kill, execute_ps, frame_control_schema, tool_command_summary,
    tool_schemas, DataTools, ToolsDispatcher, PUBLIC_TOOL_ORDER,
};
pub use vfs::tree::{VFS_ROOTS, PROMPT_VFS_ROOTS};
pub use vfs::VfsFiles;
