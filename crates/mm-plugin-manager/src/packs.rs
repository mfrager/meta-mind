//! Native section members plus the two final packs.
//!
//! Eight moved modules serve as section members, not apart services.
//! `core` runs the basic loop alone. `heelo` needs `core` and adds
//! the HEELO primitive bindings plus `primitive.*` events.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Arc;

use mm_plugin_core::{
    AccessMode, FrontendBinding, MergeMode, Permission, Plugin, PluginConfig, PluginContext,
    PluginError, PluginHandle, PluginId, PluginManifest, ResourceContract, ResourceDeclaration,
    ResourceId, ResourceRequirement, ResourceUse, Scope, SectionContext, SectionId, Version,
};

fn contract(id: &str, face: &str, access: Vec<AccessMode>, merge: MergeMode, scope: Scope) -> ResourceContract {
    ResourceContract {
        id: ResourceId(id.into()),
        version: Version("1.0".into()),
        face: face.into(),
        access,
        merge,
        scope,
    }
}

fn manifest(
    id: &str,
    section: &str,
    provides: &[&str],
    requires: &[&str],
    uses: &[&str],
    components: &[&str],
    events: &[&str],
) -> PluginManifest {
    PluginManifest {
        id: PluginId(id.into()),
        section: SectionId(section.into()),
        version: Version("1.0.0".into()),
        requires: requires.iter().map(|r| ResourceRequirement { id: ResourceId((*r).into()) }).collect(),
        optional: vec![],
        provides: provides.iter().map(|p| ResourceDeclaration { id: ResourceId((*p).into()) }).collect(),
        uses: uses.iter().map(|u| ResourceUse { id: ResourceId((*u).into()), access: "read".into() }).collect(),
        subscribes: vec![],
        permissions: vec![],
        frontend: FrontendBinding {
            components: components.iter().map(|s| (*s).into()).collect(),
            events: events.iter().map(|s| (*s).into()).collect(),
            routes: vec![],
        },
        config: HashMap::new(),
        scope: Some("session".into()),
        enabled: true,
    }
}

macro_rules! member {
    ($name:ident, $id:expr, $section:expr, $provides:expr, $requires:expr, $uses:expr, $face:expr, $merge:expr, $scope:expr) => {
        #[derive(Debug)]
        pub struct $name;

        impl Plugin for $name {
            fn manifest(&self) -> PluginManifest {
                manifest($id, $section, $provides, $requires, $uses, &["components/chat/chat-pane.tsx"], &[])
            }

            fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
                let contracts = $provides
                    .iter()
                    .map(|id| contract(id, $face, vec![AccessMode::Read, AccessMode::Invoke], $merge, $scope))
                    .collect();
                Ok(PluginHandle::new(PluginId($id.into()), contracts))
            }
        }
    };
}

member!(IdentityPlugin, "identity", "identity", &["identity.service"], &[], &[], "IdentityService", MergeMode::Exclusive, Scope::Session);
member!(UserPlugin, "user", "identity", &["runtime.context"], &["identity.service"], &["identity.service"], "RuntimeContext", MergeMode::SharedState, Scope::Session);
member!(ConversationPlugin, "conversation", "conversation", &["conversation.history"], &[], &[], "ConversationHistory", MergeMode::Aggregator, Scope::Session);
member!(MemoryPlugin, "memory", "memory", &["memory.store", "memory.recall", "memory.policy"], &[], &[], "MemoryFaces", MergeMode::Aggregator, Scope::Session);
member!(GoalsPlugin, "goals", "memory", &["prompt.assemble"], &[], &["memory.recall"], "PromptAssemble", MergeMode::Aggregator, Scope::Session);
member!(CognitionPlugin, "cognition", "cognition", &["prompt.assemble"], &[], &["memory.recall"], "PromptAssemble", MergeMode::Aggregator, Scope::Session);
member!(AgentPlugin, "agent", "agent", &["agent.manage"], &[], &[], "AgentManage", MergeMode::Pipeline, Scope::Session);
member!(CapabilitiesPlugin, "capabilities", "capabilities", &["capabilities.resolve"], &[], &[], "CapabilitiesResolve", MergeMode::Aggregator, Scope::Session);

/// Basic loop bindings: context, schedule, audit.
#[derive(Debug)]
pub struct CoreLoopPlugin;

impl Plugin for CoreLoopPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "core-loop",
            "loop",
            &["runtime.context", "runtime.scheduler", "runtime.audit"],
            &[],
            &[],
            &["components/chat/chat-pane.tsx", "components/chat/transcript-view.tsx", "components/agentstream/agentstream-pane.tsx"],
            &["session.lifecycle", "plugin.lifecycle"],
        )
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("core-loop".into()),
            vec![
                contract("runtime.context", "RuntimeContext", vec![AccessMode::Read, AccessMode::Write], MergeMode::SharedState, Scope::Process),
                contract("runtime.scheduler", "RuntimeScheduler", vec![AccessMode::Invoke, AccessMode::Subscribe], MergeMode::Exclusive, Scope::Process),
                contract("runtime.audit", "RuntimeAudit", vec![AccessMode::Write, AccessMode::Subscribe], MergeMode::Broadcast, Scope::Process),
            ],
        ))
    }
}

/// Plain model bindings for the basic loop.
#[derive(Debug)]
pub struct LlmPlugin;

impl Plugin for LlmPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest("llm", "model", &["llm.complete", "llm.embeddings"], &[], &[], &["components/chat/chat-pane.tsx"], &[])
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("llm".into()),
            vec![
                contract("llm.complete", "LlmComplete", vec![AccessMode::Invoke], MergeMode::Aggregator, Scope::Session),
                contract("llm.embeddings", "LlmEmbeddings", vec![AccessMode::Invoke], MergeMode::MultiProvider, Scope::Session),
            ],
        ))
    }
}

/// Plain tool path: prove, allow, run.
#[derive(Debug)]
pub struct ToolsPlainPlugin;

impl Plugin for ToolsPlainPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest("tools-plain", "tools", &["tools.execute"], &[], &[], &["components/chat/chat-pane.tsx"], &["tool.lifecycle"])
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("tools-plain".into()),
            vec![contract("tools.execute", "ToolsExecute", vec![AccessMode::Invoke], MergeMode::Pipeline, Scope::Session)],
        ))
    }
}

/// Plain environment bindings.
#[derive(Debug)]
pub struct EnvPlugin;

impl Plugin for EnvPlugin {
    fn manifest(&self) -> PluginManifest {
        let mut m = manifest("env", "environment", &["environment.files", "environment.exec"], &[], &[], &["components/chat/chat-pane.tsx"], &[]);
        m.permissions = vec![Permission("environment.files:read".into())];
        m
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("env".into()),
            vec![
                contract("environment.files", "EnvironmentFiles", vec![AccessMode::Read, AccessMode::Write], MergeMode::Exclusive, Scope::Session),
                contract("environment.exec", "EnvironmentExec", vec![AccessMode::Invoke], MergeMode::Pipeline, Scope::Session),
            ],
        ))
    }
}

/// HEELO primitive pack. Needs `core`. Adds model-driven bindings plus events.
#[derive(Debug)]
pub struct HeeloPlugin;

impl Plugin for HeeloPlugin {
    fn manifest(&self) -> PluginManifest {
        let mut m = manifest(
            "heelo",
            "primitive",
            &["graph.query", "graph.mutate", "memory.store", "memory.recall", "tools.execute"],
            &["prompt.assemble"],
            &["memory.recall"],
            &[
                "components/primitive/process-visualizer.tsx",
                "components/primitive/action-graph-visualizer.tsx",
                "components/primitive/action-log-table.tsx",
                "components/primitive/selection-detail.tsx",
            ],
            &["primitive.*"],
        );
        m.subscribes = vec![mm_plugin_core::EventId("data.changed".into())];
        // VFS use needs graph rights. Revoking either right drops `heelo` at once.
        m.permissions = vec![
            Permission("graph.query:read".into()),
            Permission("graph.mutate:write".into()),
        ];
        m
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("heelo".into()),
            vec![
                contract("graph.query", "GraphQuery", vec![AccessMode::Read, AccessMode::Invoke], MergeMode::Aggregator, Scope::Session),
                contract("graph.mutate", "GraphMutate", vec![AccessMode::Write, AccessMode::Invoke], MergeMode::Pipeline, Scope::Session),
                contract("memory.store", "MemoryStore", vec![AccessMode::Write, AccessMode::Invoke], MergeMode::Broadcast, Scope::Session),
                contract("memory.recall", "MemoryRecall", vec![AccessMode::Read, AccessMode::Invoke], MergeMode::Aggregator, Scope::Session),
                contract("tools.execute", "ToolsExecuteHeelo", vec![AccessMode::Invoke], MergeMode::Pipeline, Scope::Session),
            ],
        ))
    }
}

/// Memory VFS provider. Serves `vfs.provider.memory` bytes.
#[derive(Debug)]
pub struct VfsMemoryPlugin;

impl Plugin for VfsMemoryPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "vfs-memory",
            "vfs",
            &["vfs.provider.memory"],
            &[],
            &[],
            &["components/chat/chat-pane.tsx"],
            &[],
        )
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("vfs-memory".into()),
            vec![contract(
                "vfs.provider.memory",
                "VfsProviderMemory",
                vec![AccessMode::Read, AccessMode::Write],
                MergeMode::Exclusive,
                Scope::Session,
            )],
        ))
    }
}

/// CRM VFS layer. Needs the memory provider. Serves one subtree.
#[derive(Debug)]
pub struct VfsLayerCrmPlugin;

impl Plugin for VfsLayerCrmPlugin {
    fn manifest(&self) -> PluginManifest {
        manifest(
            "vfs-crm",
            "vfs",
            &["vfs.layer.crm"],
            &["vfs.provider.memory"],
            &[],
            &["components/chat/chat-pane.tsx"],
            &["data.changed"],
        )
    }

    fn apply(&self, _ctx: &PluginContext, _section: &SectionContext) -> Result<PluginHandle, PluginError> {
        Ok(PluginHandle::new(
            PluginId("vfs-crm".into()),
            vec![contract(
                "vfs.layer.crm",
                "VfsLayerCrm",
                vec![AccessMode::Read, AccessMode::Write],
                MergeMode::Exclusive,
                Scope::Session,
            )],
        ))
    }
}

/// All code packs for the basic loop. Runs alone with no `primitive.*`.
#[must_use]
pub fn core_pack() -> Vec<Arc<dyn Plugin>> {
    vec![
        Arc::new(CoreLoopPlugin),
        Arc::new(IdentityPlugin),
        Arc::new(UserPlugin),
        Arc::new(ConversationPlugin),
        Arc::new(MemoryPlugin),
        Arc::new(GoalsPlugin),
        Arc::new(CognitionPlugin),
        Arc::new(AgentPlugin),
        Arc::new(CapabilitiesPlugin),
        Arc::new(LlmPlugin),
        Arc::new(ToolsPlainPlugin),
        Arc::new(EnvPlugin),
    ]
}

/// HEELO pack. Load only with `core`.
#[must_use]
pub fn heelo_pack() -> Vec<Arc<dyn Plugin>> {
    vec![Arc::new(HeeloPlugin)]
}

/// VFS pack. Memory provider plus one layer. Needs `core`.
#[must_use]
pub fn vfs_pack() -> Vec<Arc<dyn Plugin>> {
    vec![Arc::new(VfsMemoryPlugin), Arc::new(VfsLayerCrmPlugin)]
}

/// Empty config hook so unused import stays live for later phases.
#[allow(dead_code)]
pub fn pack_config(_ctx: &PluginConfig) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_plugin_core::plugin::validate_manifest;

    #[test]
    fn core_pack_manifests_are_known() {
        for p in core_pack() {
            validate_manifest(&p.manifest()).unwrap();
            assert!(p.manifest().frontend.components.iter().any(|c| c.contains("chat")));
        }
    }

    #[test]
    fn heelo_needs_core_and_names_primitive_ui() {
        let h = HeeloPlugin;
        let m = h.manifest();
        validate_manifest(&m).unwrap();
        assert!(m.requires.iter().any(|r| r.id.0 == "prompt.assemble"));
        assert!(m.frontend.events.iter().any(|e| e == "primitive.*"));
        assert!(m.frontend.components.iter().any(|c| c.contains("process-visualizer")));
        // VFS use needs graph rights. Revoking either right drops `heelo`.
        assert!(m.permissions.iter().any(|p| p.0 == "graph.query:read"));
        assert!(m.permissions.iter().any(|p| p.0 == "graph.mutate:write"));
    }

    #[test]
    fn vfs_pack_holds_memory_provider_plus_one_layer() {
        let pack = vfs_pack();
        assert_eq!(pack.len(), 2);
        for p in &pack {
            validate_manifest(&p.manifest()).unwrap();
        }
        let layer = VfsLayerCrmPlugin.manifest();
        assert!(layer.requires.iter().any(|r| r.id.0 == "vfs.provider.memory"));
        assert!(layer.provides.iter().any(|r| r.id.0 == "vfs.layer.crm"));
    }
}
