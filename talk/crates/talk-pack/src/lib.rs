//! `talk-pack` — the Talk plugin pack, config, RDF store, VFS, agent loop, and runtime.

#![forbid(unsafe_code)]

pub mod agent;
pub mod bash;
pub mod boot;
pub mod config;
pub mod error;
pub mod llm;
pub mod plugins;
pub mod prompt;
pub mod rdf;
pub mod runtime;
pub mod timing;
pub mod vfs;

pub use agent::AgentService;
pub use bash::{bash_tool_schema, BashTools};
pub use boot::{boot, BootedTalk};
pub use config::{resolve_config_path, TalkConfig, DEFAULT_CONFIG_PATH};
pub use error::TalkError;
pub use mm_llm::Usage;
pub use plugins::{talk_core_pack, CORE_BINDINGS};
pub use rdf::RdfStore;
pub use runtime::{
    openai_usage_json, AgentManage, AgentTurnInput, ConversationHistory, EnvironmentExec,
    EnvironmentFiles, FileStat, IdentityService, LlmComplete, PromptAssemble, PromptMessage,
    RuntimeHealth, StoredMessage, TalkRuntime, TalkRuntimeBuilder, ToolResult, ToolsExecute,
    TurnEvent, TurnEventFn,
};
pub use vfs::VfsFiles;
