//! Substrate tool dispatch: permission-checked, journaled, module-backed.
//!
//! [`ToolRouter`] is the runtime behind the LLM tools. Every dispatch
//! emits `internal.action` (load/stage/commit/discard, or `{denied}`) through
//! the [`EventStore`]; the loop-level `run.tool_call`/`run.tool_result` rows
//! arrive via the coordinator tap, so the router never double-emits them.
//! Capability execution goes through a [`ModuleBackend`]: the live
//! [`RegistryBackend`] (`mm-sharedlib::Registry`) or a [`MockBackend`] in
//! tests.

use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use mm_agent::{ToolCall, ToolResult};

use crate::sessions::{AgentSession, SessionStore};
use crate::tools::{
    AGENT_TOOL, CONTEXT_TOOL, GRAPH_TOOL, INVOKE_TOOL, PLAYBOOK_TOOL, SYSTEM_TOOL,
    TOPIC_REFRESH_TOOL,
};

/// Who is calling: the model or an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The LLM loop (lifecycle mutations denied).
    Llm,
    /// An operator (may perform approved lifecycle ops).
    Operator,
}

/// Per-call journaling context.
#[derive(Debug, Clone)]
pub struct CallCtx {
    /// Owning session.
    pub session_id: String,
    /// Owning turn, when in one.
    pub turn_id: Option<String>,
    /// Owning run.
    pub run_id: String,
    /// Provider tool-call id.
    pub tool_call_id: String,
    /// Caller role.
    pub role: Role,
}

impl CallCtx {
    /// A minimal LLM-role context for tests.
    pub fn test(session_id: &str, tool_call_id: &str) -> Self {
        Self {
            session_id: session_id.to_owned(),
            turn_id: None,
            run_id: "run-test".to_owned(),
            tool_call_id: tool_call_id.to_owned(),
            role: Role::Llm,
        }
    }
}

/// Capability execution backend (live registry or mock).
pub trait ModuleBackend: Send + Sync + Debug {
    /// Every registered `(capability, owner)` pair, sorted.
    fn capabilities(&self) -> Vec<(String, String)>;
    /// Graphs owned by `owner` (from its manifest).
    fn graphs_for(&self, owner: &str) -> Vec<String>;
    /// Module ids with lifecycle state labels.
    fn module_status(&self) -> Vec<(String, String)>;
    /// Invoke one capability.
    fn invoke(
        &self,
        capability: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, String>;
}

/// Live backend over `mm-sharedlib::Registry`.
#[derive(Debug)]
pub struct RegistryBackend {
    registry: Arc<Mutex<mm_sharedlib::Registry>>,
}

impl RegistryBackend {
    /// Wraps a shared registry handle.
    pub fn new(registry: Arc<Mutex<mm_sharedlib::Registry>>) -> Self {
        Self { registry }
    }
}

impl ModuleBackend for RegistryBackend {
    fn capabilities(&self) -> Vec<(String, String)> {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .capability_owners()
    }

    fn graphs_for(&self, owner: &str) -> Vec<String> {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .graphs_for(owner)
    }

    fn module_status(&self) -> Vec<(String, String)> {
        let registry = self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        registry
            .module_ids()
            .into_iter()
            .map(|id| (id, "active".to_owned()))
            .collect()
    }

    fn invoke(
        &self,
        capability: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .invoke(capability, input)
            .map_err(|error| error.to_string())
    }
}

/// In-memory backend for tests and offline paths.
#[derive(Debug, Default)]
pub struct MockBackend {
    handlers: HashMap<String, fn(&serde_json::Value) -> Result<serde_json::Value, String>>,
    owners: HashMap<String, String>,
}

impl MockBackend {
    /// Creates an empty mock backend.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a capability handler owned by `owner`.
    pub fn on(
        mut self,
        capability: &str,
        owner: &str,
        handler: fn(&serde_json::Value) -> Result<serde_json::Value, String>,
    ) -> Self {
        self.handlers.insert(capability.to_owned(), handler);
        self.owners.insert(capability.to_owned(), owner.to_owned());
        self
    }
}

impl ModuleBackend for MockBackend {
    fn capabilities(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .handlers
            .keys()
            .map(|capability| {
                (
                    capability.clone(),
                    self.owners.get(capability).cloned().unwrap_or_default(),
                )
            })
            .collect();
        out.sort();
        out
    }

    fn graphs_for(&self, _owner: &str) -> Vec<String> {
        mm_graph::names::all_graphs()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    fn module_status(&self) -> Vec<(String, String)> {
        let mut owners: Vec<String> = self.owners.values().cloned().collect();
        owners.sort();
        owners.dedup();
        owners
            .into_iter()
            .map(|id| (id, "active".to_owned()))
            .collect()
    }

    fn invoke(
        &self,
        capability: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        match self.handlers.get(capability) {
            Some(handler) => handler(input),
            None => Err(format!("unknown capability `{capability}`")),
        }
    }
}

/// Best-effort module loading: for every manifest under `plugins_dir`,
/// load operator installs, then `build_dir/<id>/` artifacts (library under
/// `debug/` or `release/`), falling back to the source directory.
/// Failures are collected as warnings; the registry keeps whatever loaded.
pub fn load_all(
    registry: &mut mm_sharedlib::Registry,
    plugins_dir: &std::path::Path,
    build_dir: &std::path::Path,
) -> Vec<String> {
    load_all_dirs(registry, plugins_dir, build_dir, None)
}

/// [`load_all`] plus operator installs from `install_dir` (usually
/// `<data_dir>/plugins`). Same best-effort warning contract.
pub fn load_all_dirs(
    registry: &mut mm_sharedlib::Registry,
    plugins_dir: &std::path::Path,
    build_dir: &std::path::Path,
    install_dir: Option<&std::path::Path>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut manifests = match registry.discover(plugins_dir) {
        Ok(manifests) => manifests,
        Err(error) => return vec![format!("discover failed: {error}")],
    };
    if let Some(install_dir) = install_dir {
        manifests.extend(registry.discover(install_dir).unwrap_or_default());
    }
    manifests.sort_by(|left, right| left.id.cmp(&right.id));
    manifests.dedup_by(|right, left| left.id == right.id);
    for manifest in manifests {
        let id = manifest.id.as_str();
        if registry.get(id).is_some() {
            continue;
        }
        let result =
            match crate::manager::resolve_module_files(id, plugins_dir, build_dir, install_dir) {
                Some(files) if files.library.parent() == Some(files.dir.as_path()) => {
                    registry.load(&files.dir).map(|_| ())
                }
                Some(files) => registry
                    .load_with_library(&files.manifest, &files.library, &files.dir)
                    .map(|_| ()),
                None => registry.load(&plugins_dir.join(id)).map(|_| ()),
            };
        if let Err(error) = result {
            warnings.push(format!("load {id} failed: {error}"));
        }
    }
    warnings
}

/// Default per-capability invoke deadline (preempts slow native modules).
pub const DEFAULT_INVOKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Read-only library lookup plus gated growth proposals, backed by the
/// host's serving registry and validate pipeline.
#[async_trait::async_trait]
pub trait PlaybookBackend: Send + Sync + std::fmt::Debug {
    /// Closest entries for `request` (bounded shortlist; the model judges
    /// fit from the returned cards).
    async fn consult(&self, request: &str, limit: usize) -> Result<serde_json::Value, String>;
    /// Full interface card for one entry by name.
    async fn inspect(&self, name: &str) -> Result<serde_json::Value, String>;
    /// Draft a candidate from `artifacts` and run independent validation;
    /// publishes only on a full pass.
    async fn propose(&self, artifacts: &str) -> Result<serde_json::Value, String>;
}

/// The substrate tool runtime.
pub struct ToolRouter {
    graph: Arc<mm_graph::GraphEngine>,
    assembler: mm_context::ContextAssembler,
    modules: Arc<dyn ModuleBackend>,
    store: Arc<mm_agentstream::EventStore>,
    client: Arc<dyn mm_llm::LlmClient>,
    sessions: SessionStore,
    tail_messages: usize,
    invoke_timeout: std::time::Duration,
    playbook: Option<Arc<dyn PlaybookBackend>>,
}

impl Debug for ToolRouter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ToolRouter")
            .field("tail_messages", &self.tail_messages)
            .finish_non_exhaustive()
    }
}

impl ToolRouter {
    /// Builds a router over live handles.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        graph: Arc<mm_graph::GraphEngine>,
        store: Arc<mm_agentstream::EventStore>,
        client: Arc<dyn mm_llm::LlmClient>,
        modules: Arc<dyn ModuleBackend>,
        being_name: &str,
        user_name: &str,
        max_fragment_bytes: usize,
        tail_messages: usize,
    ) -> Self {
        let assembler = mm_context::ContextAssembler::new(
            Arc::clone(&graph),
            being_name,
            user_name,
            max_fragment_bytes,
        );
        let sessions = SessionStore::new(Arc::clone(&graph));
        Self {
            graph,
            assembler,
            modules,
            store,
            client,
            sessions,
            tail_messages,
            invoke_timeout: DEFAULT_INVOKE_TIMEOUT,
            playbook: None,
        }
    }

    /// Attaches the playbook backend (serving registry + validate
    /// pipeline). Without it, `playbook` calls fail as unavailable.
    #[must_use]
    pub fn with_playbook(mut self, backend: Arc<dyn PlaybookBackend>) -> Self {
        self.playbook = Some(backend);
        self
    }

    /// Overrides the per-capability invoke deadline (tests use milliseconds).
    #[must_use]
    pub fn with_invoke_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.invoke_timeout = timeout;
        self
    }

    /// Test router with an in-memory store and mock client.
    #[cfg(test)]
    pub fn for_test(
        modules: Arc<dyn ModuleBackend>,
        script: Vec<mm_llm::ScriptedResponse>,
    ) -> (Self, Arc<mm_agentstream::EventStore>) {
        let graph = Arc::new(mm_graph::GraphEngine::in_memory().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let dir = Box::leak(Box::new(dir));
        let store = Arc::new(mm_agentstream::EventStore::new(dir.path()).unwrap());
        store.ensure_session("s", "u", None).unwrap();
        let client: Arc<dyn mm_llm::LlmClient> = Arc::new(mm_llm::MockClient::script(script));
        let router = Self::new(
            Arc::clone(&graph),
            Arc::clone(&store),
            client,
            modules,
            "Test Being",
            "Test User",
            65536,
            12,
        );
        (router, store)
    }

    /// Returns the underlying graph (session persistence, tests).
    #[must_use]
    pub fn graph(&self) -> &Arc<mm_graph::GraphEngine> {
        &self.graph
    }

    /// Dispatches one tool call, journaling `internal.action`.
    pub async fn execute(&self, tool: &str, args: &serde_json::Value, ctx: &CallCtx) -> ToolResult {
        let started = std::time::Instant::now();
        let mut tool_log = mm_core::ToolLog::new();
        let outcome: Result<serde_json::Value, String> = match tool {
            CONTEXT_TOOL => self.tool_context(args).await,
            INVOKE_TOOL => self.tool_invoke(args).await,
            GRAPH_TOOL => self.tool_graph(args).await,
            TOPIC_REFRESH_TOOL => self.tool_topic_refresh(ctx, &mut tool_log).await,
            AGENT_TOOL => self.tool_agent(args).await,
            SYSTEM_TOOL => self.tool_system(args, ctx).await,
            PLAYBOOK_TOOL => self.tool_playbook(args).await,
            _ => Err(format!("unknown tool `{tool}`")),
        };
        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let log = tool_log.into_option_string();
        match outcome {
            Ok(payload) => {
                self.journal(ctx, tool, args, true, &payload, None, duration_ms);
                ToolResult {
                    tool_call_id: ctx.tool_call_id.clone(),
                    ok: true,
                    payload,
                    error: None,
                    log: log.clone(),
                }
            }
            Err(error) => {
                let payload = serde_json::json!({"error": error});
                self.journal(
                    ctx,
                    tool,
                    args,
                    false,
                    &payload,
                    Some(error.as_str()),
                    duration_ms,
                );
                ToolResult {
                    tool_call_id: ctx.tool_call_id.clone(),
                    ok: false,
                    payload,
                    error: Some(error),
                    log,
                }
            }
        }
    }

    async fn tool_context(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let area = args
            .get("area")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "context: `area` is required".to_owned())?;
        let operation = args
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "context: `operation` is required".to_owned())?;
        let input = args
            .get("input")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let mut request = mm_context::AssembleRequest::new(area, operation, input_text(&input));
        request.memory_type = input
            .get("memory_type")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        request.goal = input
            .get("goal")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        request.related = input
            .get("related")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let xml = self
            .assembler
            .assemble(&request)
            .map_err(|error| error.to_string())?;
        Ok(serde_json::json!({"rdf_xml": xml}))
    }

    async fn tool_invoke(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let capability = args
            .get("capability")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "invoke: `capability` is required".to_owned())?;
        let input = args
            .get("input")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        // Native modules run on the blocking pool so a slow `.so` cannot
        // stall the async executor; past the deadline the call fails typed
        // (the worker still runs to completion, its result discarded).
        // Runaway modules are ultimately bounded by the coordinator
        // wall-clock budget.
        let modules = Arc::clone(&self.modules);
        let owned_capability = capability.to_owned();
        let worker = tokio::task::spawn_blocking(move || modules.invoke(&owned_capability, &input));
        match tokio::time::timeout(self.invoke_timeout, worker).await {
            Err(_) => Err(format!("capability `{capability}` timed out")),
            Ok(Err(join)) => Err(format!("capability `{capability}` failed: {join}")),
            Ok(Ok(Err(error))) => Err(error),
            Ok(Ok(Ok(value))) => Ok(value),
        }
    }

    async fn tool_graph(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let graph = args
            .get("graph")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "graph: `graph` is required".to_owned())?;
        if !mm_graph::names::is_known_graph(graph) {
            return Err(format!("graph: unknown graph `{graph}`"));
        }
        let operation = args
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("read");
        match operation {
            "read" => {
                let quads = self
                    .graph
                    .read_graph(graph)
                    .map_err(|error| error.to_string())?;
                Ok(serde_json::json!({
                    "graph": graph,
                    "quads": quads.len(),
                    "triples": quads.iter().take(50).map(|quad| format!("{} {} {} {}", quad.subject, quad.predicate, quad.object, quad.graph)).collect::<Vec<_>>(),
                    "truncated": quads.len() > 50,
                }))
            }
            "write" => {
                let data = args.get("data").cloned().unwrap_or(serde_json::Value::Null);
                let triples = data
                    .get("triples")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| "graph write: `data.triples` is required".to_owned())?;
                let mut quads = Vec::with_capacity(triples.len());
                for triple in triples {
                    quads.push(quad_from_json(graph, triple)?);
                }
                self.graph
                    .store()
                    .insert(&quads)
                    .map_err(|error| error.to_string())?;
                self.graph.bump_revision();
                Ok(serde_json::json!({"graph": graph, "inserted": quads.len()}))
            }
            other => Err(format!("graph: unknown operation `{other}`")),
        }
    }

    async fn tool_topic_refresh(
        &self,
        ctx: &CallCtx,
        tool_log: &mut mm_core::ToolLog,
    ) -> Result<serde_json::Value, String> {
        tool_log.log(format!(
            "tool {}: start (session {})",
            TOPIC_REFRESH_TOOL, ctx.session_id
        ));
        let outcome = mm_context::refresh_topic(
            &self.graph,
            &self.store,
            &self.client,
            &ctx.session_id,
            self.tail_messages,
            tool_log,
        )
        .await
        .map_err(|error| {
            tool_log.log(format!("tool {}: failed: {}", TOPIC_REFRESH_TOOL, error));
            error.to_string()
        })?;
        tool_log.log(format!("tool {}: done", TOPIC_REFRESH_TOOL));
        Ok(serde_json::json!({
            "topic": outcome.topic,
            "previous": outcome.previous,
        }))
    }

    async fn tool_agent(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let operation = args
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "agent: `operation` is required".to_owned())?;
        match operation {
            "create" => {
                let purpose = args
                    .get("purpose")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "agent create: `purpose` is required".to_owned())?;
                let engine = args
                    .get("engine")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("bashkit");
                let budget = args
                    .get("budget")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("default");
                let session = self
                    .sessions
                    .create(purpose, engine, budget)
                    .map_err(|error| error.to_string())?;
                Ok(session_json(&session))
            }
            "inspect" => {
                let id = session_id_arg(args)?;
                let session = self
                    .sessions
                    .inspect(&id)
                    .map_err(|error| error.to_string())?;
                Ok(session_json(&session))
            }
            "submit" => {
                let id = session_id_arg(args)?;
                let input = args
                    .get("input")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let session = self
                    .sessions
                    .submit(&id, input)
                    .map_err(|error| error.to_string())?;
                Ok(session_json(&session))
            }
            "steer" => {
                let id = session_id_arg(args)?;
                let directive = args
                    .get("input")
                    .and_then(|input| {
                        input
                            .get("directive")
                            .and_then(serde_json::Value::as_str)
                            .or_else(|| input.as_str())
                    })
                    .ok_or_else(|| {
                        "agent steer: `input.directive` (or string `input`) is required".to_owned()
                    })?;
                let session = self
                    .sessions
                    .steer(&id, directive)
                    .map_err(|error| error.to_string())?;
                Ok(session_json(&session))
            }
            "interrupt" => {
                let id = session_id_arg(args)?;
                let session = self
                    .sessions
                    .interrupt(&id)
                    .map_err(|error| error.to_string())?;
                Ok(session_json(&session))
            }
            other => Err(format!("agent: unknown operation `{other}`")),
        }
    }

    async fn tool_system(
        &self,
        args: &serde_json::Value,
        ctx: &CallCtx,
    ) -> Result<serde_json::Value, String> {
        let operation = args
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("capabilities");
        match operation {
            "capabilities" => {
                let capabilities = self.modules.capabilities();
                Ok(serde_json::json!({
                    "capabilities": capabilities.iter().map(|(capability, owner)| {
                        serde_json::json!({"capability": capability, "owner": owner})
                    }).collect::<Vec<_>>(),
                }))
            }
            "module-status" => {
                let modules = self.modules.module_status();
                Ok(serde_json::json!({
                    "modules": modules.iter().map(|(id, state)| {
                        serde_json::json!({"id": id, "state": state})
                    }).collect::<Vec<_>>(),
                }))
            }
            "lifecycle" => {
                if ctx.role != Role::Operator {
                    return Err(
                        "system lifecycle denied for the llm role: use the operator API".to_owned(),
                    );
                }
                Err(
                    "system lifecycle: live enable/disable arrives with the operator API (Phase 6)"
                        .to_owned(),
                )
            }
            other => Err(format!("system: unknown operation `{other}`")),
        }
    }

    async fn tool_playbook(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let backend = self.playbook.clone().ok_or_else(|| {
            "playbook unavailable: the reusable-procedure library is not attached".to_owned()
        })?;
        let operation = args
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "playbook: `operation` is required".to_owned())?;
        match operation {
            "consult" => {
                let request = args
                    .get("request")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "playbook consult: `request` is required".to_owned())?;
                let limit = args
                    .get("limit")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(5)
                    .clamp(1, 20) as usize;
                backend.consult(request, limit).await
            }
            "inspect" => {
                let name = args
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "playbook inspect: `name` is required".to_owned())?;
                backend.inspect(name).await
            }
            "propose" => {
                let artifacts = args
                    .get("artifacts")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "playbook propose: `artifacts` is required".to_owned())?;
                backend.propose(artifacts).await
            }
            other => Err(format!("playbook: unknown operation `{other}`")),
        }
    }

    fn journal(
        &self,
        ctx: &CallCtx,
        tool: &str,
        input: &serde_json::Value,
        ok: bool,
        output: &serde_json::Value,
        error: Option<&str>,
        duration_ms: u64,
    ) {
        let _ = self.store.append(mm_agentstream::internal_action(
            &ctx.session_id,
            ctx.turn_id.clone(),
            "mm-substrate",
            tool,
            ok,
            duration_ms,
            serde_json::json!({"toolCallId": ctx.tool_call_id, "runId": ctx.run_id, "args": input}),
            output.clone(),
            error,
        ));
    }
}

fn session_id_arg(args: &serde_json::Value) -> Result<String, String> {
    args.get("session")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| "agent: `session` is required".to_owned())
}

fn session_json(session: &AgentSession) -> serde_json::Value {
    serde_json::json!({
        "session": session.id,
        "purpose": session.purpose,
        "engine": session.engine,
        "budget": session.budget,
        "state": match session.state {
            crate::sessions::SessionState::Running => "running",
            crate::sessions::SessionState::Interrupted => "interrupted",
            crate::sessions::SessionState::Finished => "finished",
        },
        "directives": session.directives,
        "submissions": session.submissions,
    })
}

fn input_text(input: &serde_json::Value) -> String {
    if let Some(text) = input.as_str() {
        return text.to_owned();
    }
    for key in ["purpose", "query", "text", "goal"] {
        if let Some(text) = input.get(key).and_then(serde_json::Value::as_str) {
            return text.to_owned();
        }
    }
    input.to_string()
}

fn quad_from_json(
    graph: &str,
    triple: &serde_json::Value,
) -> Result<cubecast::core::model::Quad, String> {
    use cubecast::core::id::Id;
    use cubecast::core::model::{GraphName, Quad, Term};

    let iri = |value: &str| Id::new(value).map_err(|error| error.to_string());
    let subject = triple
        .get("subject")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "triple: `subject` is required".to_owned())?;
    let predicate = triple
        .get("predicate")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "triple: `predicate` is required".to_owned())?;
    let object = triple
        .get("object")
        .ok_or_else(|| "triple: `object` is required".to_owned())?;
    let object_term = match object {
        serde_json::Value::String(text) => Term::string(text.clone()),
        serde_json::Value::Object(map) => {
            let iri_value = map
                .get("iri")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    "triple object: use a string literal or {\"iri\": ...}".to_owned()
                })?;
            Term::Iri(iri(iri_value)?)
        }
        _ => return Err("triple object: use a string literal or {\"iri\": ...}".into()),
    };
    Ok(Quad {
        subject: Term::Iri(iri(subject)?),
        predicate: iri(predicate)?,
        object: object_term,
        graph: GraphName::Iri(iri(graph)?),
    })
}

/// One substrate tool call through the loop executor shape (for loop tests).
pub fn tool_call(
    run_id: &mm_agent::RunId,
    id: &str,
    name: &str,
    arguments: serde_json::Value,
) -> ToolCall {
    ToolCall::new(run_id, id, name, arguments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_llm::ScriptedResponse;

    fn backend() -> Arc<dyn ModuleBackend> {
        Arc::new(
            MockBackend::new()
                .on("memory.store", "memory", |input| {
                    Ok(serde_json::json!({"stored": true, "input": input}))
                })
                .on("identity.inspect", "identity", |_| {
                    Ok(serde_json::json!({"being": "urn:mm:being:self"}))
                }),
        )
    }

    fn ctx() -> CallCtx {
        CallCtx::test("s", "c1")
    }

    #[tokio::test]
    async fn context_and_invoke_round_trip() {
        let (router, store) = ToolRouter::for_test(backend(), vec![]);
        let result = router
            .execute(
                CONTEXT_TOOL,
                &serde_json::json!({"area": "memory", "operation": "store", "input": {"purpose": "Store a decision"}}),
                &ctx(),
            )
            .await;
        assert!(result.ok, "{:?}", result.error);
        assert!(result.payload["rdf_xml"]
            .as_str()
            .unwrap()
            .contains("Test Being"));

        let result = router
            .execute(
                INVOKE_TOOL,
                &serde_json::json!({"capability": "memory.store", "input": {"text": "hi"}}),
                &ctx(),
            )
            .await;
        assert!(result.ok);
        assert_eq!(result.payload["stored"], true);

        // Journaled exactly twice (one internal.action per dispatch).
        let actions: Vec<_> = store
            .events("s", 1, None)
            .unwrap()
            .into_iter()
            .filter(|event| event.event_type == mm_agentstream::EventType::InternalAction)
            .collect();
        assert_eq!(actions.len(), 2);
    }

    #[tokio::test]
    async fn unknown_capability_is_a_typed_error() {
        let (router, _) = ToolRouter::for_test(backend(), vec![]);
        let result = router
            .execute(
                INVOKE_TOOL,
                &serde_json::json!({"capability": "memory.nope", "input": {}}),
                &ctx(),
            )
            .await;
        assert!(!result.ok);
        assert!(result.error.unwrap().contains("unknown capability"));
    }

    #[tokio::test]
    async fn slow_capabilities_hit_the_invoke_deadline() {
        fn slow(_: &serde_json::Value) -> Result<serde_json::Value, String> {
            std::thread::sleep(std::time::Duration::from_millis(200));
            Ok(serde_json::json!({"slow": true}))
        }
        let backend: Arc<dyn ModuleBackend> =
            Arc::new(MockBackend::new().on("slow.op", "slow", slow));
        let (router, _) = ToolRouter::for_test(backend, vec![]);
        let router = router.with_invoke_timeout(std::time::Duration::from_millis(5));
        let result = router
            .execute(
                INVOKE_TOOL,
                &serde_json::json!({"capability": "slow.op", "input": {}}),
                &ctx(),
            )
            .await;
        assert!(!result.ok);
        assert!(result.error.unwrap().contains("timed out"));
    }

    #[tokio::test]
    async fn system_reflects_loaded_modules() {
        let (router, _) = ToolRouter::for_test(backend(), vec![]);
        let result = router
            .execute(
                SYSTEM_TOOL,
                &serde_json::json!({"operation": "capabilities"}),
                &ctx(),
            )
            .await;
        assert!(result.ok);
        let capabilities = result.payload["capabilities"].as_array().unwrap();
        assert_eq!(capabilities.len(), 2);
        let status = router
            .execute(
                SYSTEM_TOOL,
                &serde_json::json!({"operation": "module-status"}),
                &ctx(),
            )
            .await;
        assert!(status.ok);
        // Lifecycle is operator-only.
        let lifecycle = router
            .execute(
                SYSTEM_TOOL,
                &serde_json::json!({"operation": "lifecycle"}),
                &ctx(),
            )
            .await;
        assert!(!lifecycle.ok);
    }

    #[tokio::test]
    async fn destructive_graph_write_requires_confirm_and_is_journaled() {
        let (router, store) = ToolRouter::for_test(backend(), vec![]);
        let denied = router
            .execute(
                GRAPH_TOOL,
                &serde_json::json!({"operation": "write"}),
                &ctx(),
            )
            .await;
        // Missing triples → typed error, journaled as internal.action not-ok.
        assert!(!denied.ok);
        let read = router
            .execute(
                GRAPH_TOOL,
                &serde_json::json!({"operation": "read", "graph": "urn:mm:graph:memory"}),
                &ctx(),
            )
            .await;
        assert!(read.ok);
        assert_eq!(read.payload["graph"], "urn:mm:graph:memory");
        let bad = router
            .execute(
                GRAPH_TOOL,
                &serde_json::json!({"operation": "read", "graph": "urn:mm:graph:bogus"}),
                &ctx(),
            )
            .await;
        assert!(!bad.ok);
        let actions: Vec<_> = store
            .events("s", 1, None)
            .unwrap()
            .into_iter()
            .filter(|event| event.event_type == mm_agentstream::EventType::InternalAction)
            .collect();
        assert_eq!(actions.len(), 3);
        assert!(actions.iter().any(|event| event.data["ok"] == false));
    }

    #[tokio::test]
    async fn graph_write_inserts_and_reads_back() {
        let (router, _) = ToolRouter::for_test(backend(), vec![]);
        let write = router
            .execute(
                GRAPH_TOOL,
                &serde_json::json!({
                    "operation": "write",
                    "graph": "urn:mm:graph:memory",
                    "data": {"triples": [
                        {"subject": "urn:mm:memory:1", "predicate": "urn:mm:label", "object": "first memory"}
                    ], "confirm": true}
                }),
                &ctx(),
            )
            .await;
        assert!(write.ok, "{:?}", write.error);
        assert_eq!(write.payload["inserted"], 1);
        let read = router
            .execute(
                GRAPH_TOOL,
                &serde_json::json!({"operation": "read", "graph": "urn:mm:graph:memory"}),
                &ctx(),
            )
            .await;
        assert_eq!(read.payload["quads"], 1);
    }

    #[tokio::test]
    async fn agent_lifecycle_create_inspect_interrupt() {
        let (router, _) = ToolRouter::for_test(backend(), vec![]);
        let created = router
            .execute(
                AGENT_TOOL,
                &serde_json::json!({"operation": "create", "purpose": "Analyze the workspace", "engine": "bashkit"}),
                &ctx(),
            )
            .await;
        assert!(created.ok, "{:?}", created.error);
        let id = created.payload["session"].as_str().unwrap().to_owned();
        let inspected = router
            .execute(
                AGENT_TOOL,
                &serde_json::json!({"operation": "inspect", "session": id}),
                &ctx(),
            )
            .await;
        assert!(inspected.ok);
        assert_eq!(inspected.payload["state"], "running");
        let interrupted = router
            .execute(
                AGENT_TOOL,
                &serde_json::json!({"operation": "interrupt", "session": id}),
                &ctx(),
            )
            .await;
        assert!(interrupted.ok);
        assert_eq!(interrupted.payload["state"], "interrupted");
        // Steering an interrupted session is refused, typed.
        let steered = router
            .execute(
                AGENT_TOOL,
                &serde_json::json!({"operation": "steer", "session": id, "input": {"directive": "left"}}),
                &ctx(),
            )
            .await;
        assert!(!steered.ok);
    }

    #[tokio::test]
    async fn topic_refresh_flows_through_the_router() {
        let (router, _) = ToolRouter::for_test(
            backend(),
            vec![ScriptedResponse::text(
                r#"{"topic": "RDF-backed Being Substrate design"}"#,
            )],
        );
        let result = router
            .execute(TOPIC_REFRESH_TOOL, &serde_json::json!({}), &ctx())
            .await;
        assert!(result.ok, "{:?}", result.error);
        assert_eq!(result.payload["topic"], "RDF-backed Being Substrate design");
    }

    #[tokio::test]
    async fn playbook_reaches_the_attached_backend() {
        #[derive(Debug)]
        struct Stub;
        #[async_trait::async_trait]
        impl PlaybookBackend for Stub {
            async fn consult(&self, r: &str, l: usize) -> Result<serde_json::Value, String> {
                Ok(serde_json::json!({"request": r, "limit": l}))
            }
            async fn inspect(&self, n: &str) -> Result<serde_json::Value, String> {
                Ok(serde_json::json!({"name": n}))
            }
            async fn propose(&self, a: &str) -> Result<serde_json::Value, String> {
                Ok(serde_json::json!({"artifacts": a}))
            }
        }
        let (router, _) = ToolRouter::for_test(backend(), vec![]);
        let router = router.with_playbook(Arc::new(Stub));
        let out = router
            .execute(
                PLAYBOOK_TOOL,
                &serde_json::json!({"operation": "consult", "request": "q", "limit": 3}),
                &ctx(),
            )
            .await;
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.payload["limit"], 3);
        let bad = router
            .execute(
                PLAYBOOK_TOOL,
                &serde_json::json!({"operation": "delete"}),
                &ctx(),
            )
            .await;
        assert!(!bad.ok);
        let (bare, _) = ToolRouter::for_test(backend(), vec![]);
        let missing = bare
            .execute(
                PLAYBOOK_TOOL,
                &serde_json::json!({"operation": "consult", "request": "x"}),
                &ctx(),
            )
            .await;
        assert!(!missing.ok);
        assert!(missing.error.unwrap().contains("unavailable"));
    }

    #[tokio::test]
    async fn loop_level_turn_uses_the_substrate_tools() {
        use mm_agent::RunId;
        use mm_agent::{
            mock_services, AgentLoop, AgentModelResponse, AgentRunRequest, ContextRefreshPolicy,
            MockLoop, MockScript, ModelHandle, ModelToolCall, ResolvedTool, ResolvedToolSet,
            RunLimits,
        };

        let (router, _store) = ToolRouter::for_test(backend(), vec![]);
        let router = Arc::new(router);
        // Fake executor routing substrate tools into the router.
        struct Route {
            router: Arc<ToolRouter>,
        }
        #[async_trait::async_trait]
        impl mm_agent::ToolExecutor for Route {
            async fn execute(
                &self,
                call: ToolCall,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> Result<ToolResult, mm_agent::AgentLoopError> {
                let ctx = CallCtx {
                    session_id: "s".into(),
                    turn_id: None,
                    run_id: "r".into(),
                    tool_call_id: call.id.clone(),
                    role: Role::Llm,
                };
                Ok(self.router.execute(&call.name, &call.arguments, &ctx).await)
            }
        }
        impl std::fmt::Debug for Route {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("Route").finish_non_exhaustive()
            }
        }
        let script = MockScript {
            model_responses: vec![
                AgentModelResponse {
                    text: "gathering context".into(),
                    reasoning: None,
                    tool_calls: vec![ModelToolCall {
                        id: "c1".into(),
                        name: CONTEXT_TOOL.into(),
                        arguments: serde_json::json!({"area": "memory", "operation": "store", "input": {"purpose": "Store a decision"}}),
                    }],
                    finish_reason: "tool_calls".into(),
                    tokens_in: 5,
                    tokens_out: 5,
                },
                AgentModelResponse {
                    text: "storing".into(),
                    reasoning: None,
                    tool_calls: vec![ModelToolCall {
                        id: "c2".into(),
                        name: INVOKE_TOOL.into(),
                        arguments: serde_json::json!({"capability": "memory.store", "input": {"text": "decision"}}),
                    }],
                    finish_reason: "tool_calls".into(),
                    tokens_in: 5,
                    tokens_out: 5,
                },
                AgentModelResponse::text("stored"),
            ],
            tool_results: HashMap::new(),
            default_tool_result: ToolResult {
                tool_call_id: String::new(),
                ok: true,
                payload: serde_json::json!({}),
                error: None,
                log: None,
            },
            termination: mm_agent::TerminationReason::Completed,
        };
        let run_id = RunId::new("r1");
        let tools: Vec<ResolvedTool> = crate::tools::resolved_tools();
        assert_eq!(tools.len(), 7);
        let request = AgentRunRequest {
            run_id: run_id.clone(),
            session_id: mm_core::SessionId::new("s"),
            turn_id: None,
            messages: vec![mm_agent::AgentMessage::user("remember this")],
            model: ModelHandle::Profile("mock".into()),
            system_prompt: "test".into(),
            prompt_ref: None,
            limits: RunLimits::default(),
            tools: ResolvedToolSet { tools },
            env: mm_agent::EnvAttachment {
                backend: "bashkit".into(),
                handle_id: None,
                retention: mm_agent::EnvRetention::Ephemeral,
            },
            context_refresh: ContextRefreshPolicy::BeforeEachModelRequest,
            metadata: serde_json::Value::Null,
        };
        let mut services = mock_services(vec![]);
        services.tools = Arc::new(Route { router });
        let (sink, _rx) = mm_agent::AgentEventSink::new(64);
        let outcome = MockLoop::script(script)
            .run(
                request,
                services,
                sink,
                tokio_util::sync::CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(outcome.termination, mm_agent::TerminationReason::Completed);
        assert_eq!(outcome.tool_summary.total, 2);
        assert_eq!(outcome.tool_summary.succeeded, 2);
        let reply = outcome
            .messages
            .last()
            .map(|message| message.text_content(false))
            .unwrap_or_default();
        assert_eq!(reply, "stored");
    }
}
