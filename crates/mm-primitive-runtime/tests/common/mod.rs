//! Shared P5 fixtures: registry, composer, fixture executor, graph builders.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mm_primitive_core::{
    ChannelSet, MessageId, MessageKind, MessagePayload, NodeId, PrimitiveId, PrimitiveMessage,
    PrimitiveOutput, ResultEnvelope, TaskId, UsageRecord,
};
use mm_primitive_messaging::MessageBus;
use mm_primitive_registry::artifact::ArtifactStore;
use mm_primitive_registry::registry::PrimitiveRegistry;
use mm_primitive_runtime::{
    ComposeHelper, GraphConfig, GraphStore, NodeContext, NodeExecutor, Scheduler,
};

/// Registry with the three P2 fixtures.
pub fn fixture_registry() -> (
    Arc<ArtifactStore>,
    PrimitiveRegistry,
    Vec<mm_primitive_core::PrimitiveDescriptor>,
) {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    let descriptors = mm_primitive_registry::fixtures::register_fixtures(&registry, &store);
    (store, registry, descriptors)
}

/// Store + composer over the fixture library.
pub fn fixture_stack() -> (
    GraphStore,
    ComposeHelper,
    Vec<mm_primitive_core::PrimitiveDescriptor>,
) {
    let (_, _, descriptors) = fixture_registry();
    let helper = ComposeHelper::new(GraphConfig::default(), descriptors.clone());
    (GraphStore::new(), helper, descriptors)
}

/// Primitive ids by fixture name (echo, schema-ground, always-fails).
pub fn fixture_ids(
    descriptors: &[mm_primitive_core::PrimitiveDescriptor],
) -> HashMap<String, PrimitiveId> {
    descriptors
        .iter()
        .map(|descriptor| (descriptor.name.clone(), descriptor.id))
        .collect()
}

/// Executor behavior keyed by primitive id.
#[derive(Debug, Clone)]
pub enum Behavior {
    /// Succeed with a summary.
    Succeed(String),
    /// Fail with evidence text.
    Fail(String),
    /// Succeed and emit a requirement to `to`.
    Require { to: PrimitiveId, text: String },
    /// Succeed; embed received inbound message payloads in the summary.
    ApplyInbound,
    /// Sleep (parallelism probe).
    Sleep(u64),
}

/// Fixture executor: deterministic behaviors + call log.
#[derive(Debug, Default)]
pub struct FixtureExecutor {
    behaviors: Mutex<HashMap<String, Behavior>>,
    calls: Mutex<Vec<NodeId>>,
    concurrent: Mutex<u32>,
    max_concurrent: Mutex<u32>,
}

impl FixtureExecutor {
    /// Empty executor.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Behavior for one primitive.
    pub fn on(self: &Arc<Self>, primitive: PrimitiveId, behavior: Behavior) -> Arc<Self> {
        self.behaviors
            .lock()
            .expect("lock")
            .insert(primitive.as_string(), behavior);
        Arc::clone(self)
    }

    /// Nodes executed, in completion order.
    pub fn calls(&self) -> Vec<NodeId> {
        self.calls.lock().expect("lock").clone()
    }

    /// Max observed concurrency.
    pub fn max_concurrent(&self) -> u32 {
        *self.max_concurrent.lock().expect("lock")
    }
}

fn output_for(producer: PrimitiveId, summary: &str, result: ResultEnvelope) -> PrimitiveOutput {
    PrimitiveOutput {
        result,
        summary: Some(summary.into()),
        messages: vec![],
        artifacts: vec![],
        evidence: vec![],
        usage: UsageRecord::default(),
        session: None,
        producer,
        evidence_records: vec![],
        requested_timeout_ms: None,
    }
}

#[async_trait::async_trait]
impl NodeExecutor for FixtureExecutor {
    async fn execute(
        &self,
        activation: &mm_primitive_core::Activation,
        ctx: NodeContext,
    ) -> PrimitiveOutput {
        {
            let mut concurrent = self.concurrent.lock().expect("lock");
            *concurrent += 1;
            let mut max = self.max_concurrent.lock().expect("lock");
            *max = (*max).max(*concurrent);
        }
        let behavior = self
            .behaviors
            .lock()
            .expect("lock")
            .get(&activation.primitive.as_string())
            .cloned()
            .unwrap_or(Behavior::Succeed("ok".into()));
        let mut output = match behavior {
            Behavior::Succeed(summary) => {
                output_for(activation.primitive, &summary, ResultEnvelope::Success)
            }
            Behavior::Fail(error) => {
                output_for(activation.primitive, &error, ResultEnvelope::Failed)
            }
            Behavior::Require { to, text } => {
                let mut output =
                    output_for(activation.primitive, "required", ResultEnvelope::Success);
                output.messages.push(PrimitiveMessage {
                    id: MessageId::new(),
                    task_id: ctx.task,
                    round: ctx.round,
                    from: activation.primitive,
                    to,
                    kind: MessageKind::Requirement,
                    payload: MessagePayload::Text(text),
                    correlation: Some(activation.node),
                });
                output
            }
            Behavior::ApplyInbound => {
                let inbound: Vec<String> = ctx
                    .inbound
                    .iter()
                    .filter_map(|message| match &message.payload {
                        MessagePayload::Text(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                output_for(
                    activation.primitive,
                    &format!("applied: {}", inbound.join("|")),
                    ResultEnvelope::Success,
                )
            }
            Behavior::Sleep(ms) => {
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                output_for(activation.primitive, "slept", ResultEnvelope::Success)
            }
        };
        // Echo predecessor summaries into ours (data-channel visibility).
        if !ctx.predecessors.is_empty() {
            let mut preds: Vec<String> = ctx
                .predecessors
                .values()
                .filter_map(|output| output.summary.clone())
                .collect();
            preds.sort();
            let summary = output.summary.clone().unwrap_or_default();
            output.summary = Some(format!("{summary} <= {}", preds.join(",")));
        }
        {
            let mut concurrent = self.concurrent.lock().expect("lock");
            *concurrent -= 1;
        }
        self.calls.lock().expect("lock").push(activation.node);
        output
    }
}

/// Build a diamond: root -> left, root -> right, left+right -> join.
pub fn diamond(
    store: &GraphStore,
    ids: &HashMap<String, PrimitiveId>,
    task: TaskId,
) -> (String, NodeId, NodeId, NodeId, NodeId) {
    let graph = store.create(task);
    let echo = ids["echo"];
    let root = store
        .add_node(
            &graph,
            echo,
            "root work".into(),
            "need:root".into(),
            0,
            "echo covers root".into(),
        )
        .expect("root");
    let left = store
        .add_node(
            &graph,
            echo,
            "left work".into(),
            "need:left".into(),
            0,
            "echo covers left".into(),
        )
        .expect("left");
    let right = store
        .add_node(
            &graph,
            echo,
            "right work".into(),
            "need:right".into(),
            0,
            "echo covers right".into(),
        )
        .expect("right");
    let join = store
        .add_node(
            &graph,
            echo,
            "join work".into(),
            "need:join".into(),
            0,
            "echo covers join".into(),
        )
        .expect("join");
    let data = || ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    };
    store.add_edge(&graph, root, left, data()).expect("edge");
    store.add_edge(&graph, root, right, data()).expect("edge");
    store.add_edge(&graph, left, join, data()).expect("edge");
    store.add_edge(&graph, right, join, data()).expect("edge");
    (graph, root, left, right, join)
}

/// Fresh bus + scheduler.
pub fn bus_and_scheduler() -> (MessageBus, Scheduler) {
    (MessageBus::new(), Scheduler::new())
}
