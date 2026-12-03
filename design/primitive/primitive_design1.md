# **Rust design plan: HEELO primitives with a Freehand-style autonomous runtime**

## **1. Design objective**

Build a Rust agent runtime that combines two complementary ideas:

- **HEELO:** Reusable, resource-owning, agent-native primitives; task-specific composition; directed communication; evidence-based verification; selective revision; and independent validation before publishing reusable capabilities.
- **Freehand:** A minimal harness that gives the model control over strategy, execution granularity, command duration, and working-memory management, while the host provides a general execution environment, resource feedback, and hard security boundaries.

The architectural goal is not to reproduce either paper literally. It is to combine HEELO's reusable capability architecture with Freehand's principle that the model should retain as much runtime decision-making authority as possible.

HEELO's central contribution is that the competence to apply a resource travels with the resource. Freehand's is that the harness should avoid fixing decisions the model can make better at runtime. Together, they suggest a runtime in which primitives are discoverable and callable, but their use is optional; graph composition is available, but not mandatory; and verification is authoritative, but does not dictate a rigid workflow.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+3



**Proposed implementation language:** Rust, with a small asynchronous host runtime, a general shell/sandbox interface, a persistent task workspace, a primitive registry, and a verification subsystem.

## **2. Overall architecture**

Organize the implementation into eight cooperating subsystems.

**Model-facing runtime**

Minimal prompt · general execution interface · editable context · resource meter

**Primitive system**

Registry · discovery · resident competence · invocation

**Execution environment**

Shell · scripts · filesystem · processes · sessions

**Composition and messaging**

Optional task graph · dependencies · directed messages

**Task memory**

Transcript · artifacts · checkpoints · evidence

**Verification and revision**

Evidence collection · diagnostics · failure attribution · selective replanning

**Host security and resource control**

Sandbox · permissions · credentials · limits · audit · isolation

A useful crate layout:

```
agent-runtime/
    runtime/          # observe-reason-act loop
    model/            # model provider and streaming interface
    execution/        # shell, processes, scripts, sessions
    workspace/        # transcript, files, checkpoints
    meter/            # tokens, cost, time, execution budgets
    primitives/       # primitive definitions and registry
    discovery/        # retrieval and relevance assessment
    composition/      # optional directed task graphs
    messaging/        # results, requirements, context messages
    verification/     # evidence, validators, diagnostics
    revision/         # selective replanning
    validation/       # primitive admission and publishing
    sandbox/          # isolated execution and permissions
    persistence/      # task state and library storage
```

This decomposition is an implementation proposal, not a module structure prescribed by either paper. Its separation follows HEELO's distinct composition, execution, revision, and library-validation mechanisms, while retaining Freehand's minimal model-facing control loop.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **3. Build a minimal autonomous agent loop**

The central runtime should be intentionally small. It should not contain a mandatory planner, a mandatory researcher, a mandatory tool selector, or a fixed plan-act-verify sequence.

The basic loop is:

```
1. Construct model context.
2. Send context to model.
3. Receive a response or execution request.
4. Execute the requested operation.
5. Capture observations and resource usage.
6. Append the observation to the working transcript.
7. Repeat until the model returns a final response.
```

The runtime owns the loop mechanics. The model owns the task-solving strategy.

### **3.1 Model interface**

Use a provider-independent trait:

```
#[async_trait]
pub trait ModelBackend: Send + Sync {
    async fn complete(
        &self,
        request: ModelRequest,
    ) -> Result<ModelResponse, ModelError>;
}
```

`ModelRequest` should contain:

- System instructions.
- Conversation messages.
- Available execution interface.
- Model configuration.
- Optional structured output constraints.

`ModelResponse` should represent either a normal response, an execution request, or a provider-specific continuation.

Keep provider-specific tool-call formats inside the backend adapter. The runtime should work with one normalized representation.

### **3.2 Minimal system instructions**

The system prompt should describe:

- What the environment is.
- How to execute commands.
- Where the working transcript is located.
- How primitive discovery and invocation work.
- Where to inspect resource consumption.
- What security restrictions apply.

Avoid prescribing a research-plan-execute workflow, tool preferences, mandatory graph construction, or automatic context-compaction behavior.

Freehand's approximately 200-word runtime description and single Bash interface are the model for this design. Its argument is that strategy, execution choices, and working-memory decisions should be returned to the model rather than encoded in a large collection of instructions.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **3.3 Model-controlled termination**

Allow the model to terminate simply by returning a final response rather than making an execution request.

Do not force a final verification call on every task. Instead, make verification and available evidence accessible so the model can decide when to request them. The host can still enforce mandatory checks for particular high-risk operations.

This preserves autonomy without weakening externally enforced requirements.

## **4. Implement a general execution primitive**

Freehand's most important runtime decision is exposing a general-purpose execution interface instead of a large collection of specialized operations.

Implement one principal model-facing operation:

```
pub struct ExecRequest {
    pub command: String,
    pub timeout: Option<Duration>,
    pub working_dir: Option<PathBuf>,
}

pub struct ExecResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub elapsed: Duration,
    pub timed_out: bool,
}
```

The model can use this interface to:

- Read and write files.
- Search repositories.
- Execute programs.
- Build scripts.
- Run tests.
- Invoke local tools.
- Interact with APIs using installed libraries.
- Create task-specific utilities.
- Run long-lived interactive processes.

The model should select the appropriate abstraction level. A simple operation might be one command; a complex operation might be a Python or Rust script; a specialized capability might be invoked through the primitive registry.

### **4.1 Asynchronous process management**

Implement the execution layer with Tokio:

- Spawn processes asynchronously.
- Stream stdout and stderr.
- Allow caller-selected timeouts.
- Support long-running sessions.
- Expose process IDs or session handles.
- Permit polling, input, and termination.
- Preserve output in files rather than forcing large output into the model context.

Avoid imposing a short global command timeout. Apply a host-enforced maximum where necessary, but let the model choose the requested duration within that limit.

### **4.2 Avoid unnecessary tool fragmentation**

Do not expose separate model-facing operations for every filesystem, search, or process operation if they can be performed through the execution environment.

There is an important qualification: specialized interfaces can still exist internally. For example, a primitive may use a typed API or a deterministic Rust function. The distinction is that these are not necessarily all exposed as mandatory top-level model tools.

Freehand's experiments attribute part of its efficiency advantage to allowing scripts and commands to replace fragmented tool calls and to letting the model choose execution granularity.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **5. Build the agent-native primitive system**

This is where HEELO provides the reusable capability architecture.

A primitive should be modeled as:

\\[ P_i=(a_i,\mathcal{M},d_i) \\]

- \\(a_i\\): owned resource or capability.
- \\(\mathcal M\\): resident model or deterministic executor.
- \\(d_i\\): discovery and invocation interface.

A primitive should not merely be a function wrapped in a JSON schema. It should carry the knowledge required to apply its resource correctly in context, and it should be able to return both a result and messages for other primitives.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **5.1 Primitive data model**

Use a common descriptor, but allow family-specific resource representations.

```
pub struct PrimitiveDescriptor {
    pub id: PrimitiveId,
    pub name: String,
    pub description: String,
    pub family: PrimitiveFamily,
    pub version: Version,
    pub inputs: InterfaceSchema,
    pub outputs: InterfaceSchema,
    pub constraints: Vec<Constraint>,
    pub dependencies: Vec<PrimitiveId>,
    pub validation: ValidationProfile,
}

pub struct Primitive {
    pub descriptor: PrimitiveDescriptor,
    pub resource: ResourceHandle,
    pub executor: ExecutorKind,
    pub provenance: Provenance,
}
```

Possible resource types:

```
pub enum ResourceHandle {
    Tool(ToolResource),
    Code(CodeResource),
    Knowledge(KnowledgeResource),
    Method(MathMethod),
    AgentPattern(AgentPattern),
    RepositoryComponent(RepositoryComponent),
    NavigationTerritory(NavigationTerritory),
    HarnessOperation(HarnessOperation),
    Custom(ArtifactRef),
}
```

The resource should be stored independently of its descriptor. This allows discovery to operate on compact metadata without loading large source trees, documents, or schemas.

### **5.2 Resident competence**

Use two execution modes:

```
pub enum ExecutorKind {
    ModelResident {
        model_profile: ModelProfileId,
        instruction_ref: ArtifactRef,
    },
    Deterministic {
        implementation: ImplementationRef,
    },
}
```

A model-resident primitive receives its resource, localized task, and relevant context. A deterministic primitive executes a known procedure directly.

For example:

- An API primitive can use a resident model to interpret natural-language requests and ground schema arguments.
- A compiler primitive can call the compiler directly.
- A proof primitive can use a resident model to construct a proof and Lean to check it.
- A repository primitive can reason about its own component and its consumers.

HEELO explicitly permits one shared base model to serve as the resident model for many primitives, conditioned on a different resource each time. It also uses deterministic code where an exact procedure exists.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **5.3 Invocation contract**

Normalize primitive invocation around:

```
pub struct PrimitiveRequest {
    pub task: String,
    pub context: Vec<ContextFragment>,
    pub inputs: serde_json::Value,
}

pub struct PrimitiveResponse {
    pub result: ResultEnvelope,
    pub messages: Vec<PrimitiveMessage>,
    pub artifacts: Vec<ArtifactRef>,
    pub evidence: Vec<EvidenceRef>,
}
```

The model-facing interface can be natural language even when the internal implementation uses typed arguments.

A primitive should be able to report:

- Success with a result.
- Clarification required.
- Authentication required.
- Structured execution failure.
- Partial completion.
- Requirements imposed on other primitives.

### **5.4 Keep family-specific behavior**

Do not force every primitive into one universal resource schema.

Implement family-specific adapters for:

- Tools: schema-function pairs.
- Code: implementation, contract, dependencies, tests, provenance.
- Math: method preconditions, action, and residual obligations.
- Knowledge: source models and source-grounded entities.
- Agents: reusable multi-agent computation patterns.
- Dev: repository components and dependency relationships.
- Navigation: information-space territories and unresolved needs.
- Harness: deterministic control operations and composition contracts.

The shared primitive interface should unify discovery and invocation, not erase differences in how resources work.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **6. Implement a primitive registry and discovery layer**

The registry should be a library of capabilities, not a list of tools automatically injected into every model request.

### **6.1 Registry responsibilities**

Implement:

```
pub trait PrimitiveRegistry: Send + Sync {
    async fn get(
        &self,
        id: &PrimitiveId,
    ) -> Result<Option<PrimitiveDescriptor>, RegistryError>;

    async fn search(
        &self,
        query: &DiscoveryQuery,
    ) -> Result<Vec<PrimitiveDescriptor>, RegistryError>;

    async fn load(
        &self,
        id: &PrimitiveId,
    ) -> Result<Primitive, RegistryError>;
}
```

The registry should support:

- Exact ID lookup.
- Text and semantic search.
- Family filtering.
- Capability and constraint filtering.
- Version selection.
- Dependency resolution.
- Loading the actual resource only when necessary.

For a large library, use a retrieval index over descriptions and contracts. Keep the full resource in object storage, a filesystem, or a database.

### **6.2 Relevance assessment**

Similarity retrieval is not enough. A primitive should be able to assess whether it actually applies to a particular request.

Use a small assessment request:

```
pub struct RelevanceAssessment {
    pub primitive_id: PrimitiveId,
    pub applicable: bool,
    pub proposed_use: String,
    pub prerequisites: Vec<String>,
    pub expected_outputs: Vec<String>,
    pub uncertainty: f32,
}
```

The assessment can be performed by the primitive's resident model or by a shared assessment model.

The important point is that the primitive's assessment is a proposal, not an automatic activation decision. The model remains free to invoke, reject, or investigate it.

HEELO uses relevance assessment to distinguish actual applicability from surface-level similarity, and its composition process can use either retrieval or direct interface inspection.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **6.3 Avoid a catalog explosion in the prompt**

Do not load every descriptor into the static system prompt.

Expose discovery through the general execution environment or a small registry query interface. Return only the most relevant metadata, then load the full primitive contract on demand.

This combines HEELO's large reusable library with Freehand's goal of keeping the model-facing surface small.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **7. Make task graphs optional and model-controlled**

HEELO's composition graph is valuable, but it should be an available representation rather than an obligatory stage of every task.

A simple task can be solved directly with shell execution or one primitive. A complex task can use a graph when explicit dependencies, parallel work, or coordinated revision become useful.

### **7.1 Graph representation**

Represent a graph as activations and directed dependencies:

\\[ \Pi_t=(A_t,E_t) \\]

Each activation has a primitive ID and a localized request. Each edge identifies a dependency and the channels through which information travels.

```
pub struct TaskGraph {
    pub id: GraphId,
    pub task_id: TaskId,
    pub nodes: HashMap<NodeId, Activation>,
    pub edges: Vec<Dependency>,
}

pub struct Activation {
    pub id: NodeId,
    pub primitive_id: PrimitiveId,
    pub request: String,
    pub state: ActivationState,
}

pub struct Dependency {
    pub from: NodeId,
    pub to: NodeId,
    pub channels: ChannelSet,
}
```

A graph is a task-local execution structure, not a permanent workflow template.

### **7.2 Let the model build and edit the graph**

The model should be able to:

- Create a graph.
- Add or remove nodes.
- Add or remove edges.
- Change a node's localized request.
- Inspect current node states.
- Run a node.
- Execute independent nodes concurrently.
- Inspect intermediate outputs.
- Abandon the graph and use direct execution instead.

Do not force a planner to construct a complete graph before any work begins.

### **7.3 Incremental composition**

Use the following process when the model chooses graph composition:

1. Identify a requirement that benefits from a reusable primitive.
2. Discover possible primitives.
3. Inspect their interfaces.
4. Select one or more candidates.
5. Create localized requests.
6. Add dependencies where results or requirements must flow.
7. Execute the graph.
8. Add new nodes as additional needs become apparent.

The model can compose a graph progressively as it discovers the task's structure.

HEELO's formal composition procedure selects an activation set, assigns localized requests, and creates dependencies. Its graph carries results and messages to their consumers, and only activated primitives run.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **7.4 Avoid cycles and deadlocks**

The papers do not prescribe a universal cycle-resolution or deadlock-prevention algorithm. For a Rust implementation, I would:

- Require acyclic dependencies for ordinary dataflow edges.
- Represent feedback as explicit iteration or revision boundaries.
- Permit message-only communication without automatically blocking node completion.
- Use bounded waits for unresolved dependencies.
- Detect strongly connected components before scheduling.
- Require explicit iteration limits for cyclic workflows.
- Preserve the ability to execute a primitive independently of the graph.

This prevents a model-created graph from accidentally becoming an unbounded execution protocol.

## **8. Implement directed primitive communication**

HEELO's communication model is more expressive than ordinary function chaining.

A primitive can return a result and send directed messages to other primitives. The messages carry requirements or task-relevant information that the recipient needs to act on.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



Implement three basic communication channels.

### **8.1 Result propagation**

A predecessor produces an output that becomes context for its consumer.

Example:

```
Contact lookup
    ↓ contact ID
Email composition
    ↓ email content
Email delivery
```

### **8.2 Directed requirement messages**

A primitive can notify another primitive about a requirement discovered while working.

Example:

```
Repository model primitive
    |
    | Changed user_id from integer to ULID string
    |
    +----> API primitive
    |
    +----> Test primitive
    |
    +----> Migration primitive
```

Each receiving primitive owns and changes its own component.

### **8.3 Shared model state**

Where several agents use the same model parameters and compatible inference infrastructure, consider a latent-state communication channel such as shared KV-cache information.

This is an advanced optimization, not a prerequisite for the first implementation. HEELO describes KV-cache communication between Agent Primitives, including position handling for rotary embeddings. A conventional text-message transport is a much simpler initial implementation.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **8.4 Message structures**

```
pub struct PrimitiveMessage {
    pub id: MessageId,
    pub from: PrimitiveId,
    pub to: PrimitiveId,
    pub kind: MessageKind,
    pub payload: MessagePayload,
    pub correlation_id: Option<TaskId>,
}

pub enum MessageKind {
    Requirement,
    Context,
    ResultReference,
    Warning,
    RevisionRequest,
}

pub enum MessagePayload {
    Text(String),
    Structured(serde_json::Value),
    Artifact(ArtifactRef),
    Evidence(EvidenceRef),
}
```

Use an asynchronous message broker inside the runtime. A Tokio `mpsc` channel is adequate for the first version. Persist important messages to the task event log.

Do not treat every message as a blocking dependency. A recipient should be able to receive a requirement while it is already running, update its local work, and report the change before the execution round ends.

HEELO explicitly describes same-round message delivery and gives each primitive ownership of its own changes.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



## **9. Implement editable working memory**

Freehand treats the conversation transcript as a mutable file in the execution environment. The model can inspect it, prune stale material, summarize completed work, and checkpoint important results. This is more than ordinary conversation history: it gives the model direct control over its working memory.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



Implement this as a persistent task workspace.

### **9.1 Workspace layout**

```
workspace/
    task.json
    transcript.json
    state.json
    artifacts/
    evidence/
    checkpoints/
    scripts/
    logs/
```

- `transcript.json`: model-visible conversation history.
- `state.json`: compact structured task state.
- `task.json`: original task, constraints, and acceptance criteria.
- `artifacts/`: outputs generated during execution.
- `evidence/`: test results, compiler output, traces, and other observations.
- `checkpoints/`: saved snapshots of important state.
- `scripts/`: reusable or task-specific scripts.
- `logs/`: execution and audit records.

### **9.2 Preserve the native message format**

Store the transcript in the provider's native message representation where practical. This avoids lossy conversion of tool calls, structured content, and multimodal blocks.

Use a normalized internal representation only at the runtime boundary. The persisted transcript should retain enough information to reconstruct the original conversation.

### **9.3 Model-controlled memory operations**

The model should be able to:

- Read the transcript.
- Remove obsolete tool outputs.
- Summarize completed subtasks.
- Preserve decisions and unresolved issues.
- Reorganize relevant context.
- Save durable checkpoints.
- Insert references to artifacts instead of repeating their contents.

For safety, keep the original immutable audit log separate from the editable model-facing transcript. The model may rewrite its working copy, but must not be able to rewrite the authoritative execution record or erase evidence.

A useful distinction is:

```
Authoritative event log  → immutable
Working transcript       → editable
Task state               → structured and versioned
Artifacts                → persistent
```

This gives the model freedom to manage context without compromising reproducibility.

### **9.4 Avoid automatic threshold compaction as the default**

Do not automatically summarize whenever the context reaches a fixed percentage of its limit. Report the available context capacity and let the model decide when memory management is worthwhile.

The Freehand experiments found that context self-management particularly reduced cost on longer tasks, while short tasks often needed no transcript edits at all. Its controlled ablation also found that threshold compaction raised costs without a significant accuracy change in the evaluated settings.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



## **10. Add a resource meter**

The model cannot make sensible resource-allocation decisions if it cannot see the costs of its actions.

Implement a per-turn status report containing:

```
pub struct ResourceSnapshot {
    pub turn: u64,
    pub context_tokens: u64,
    pub input_tokens_total: u64,
    pub output_tokens_total: u64,
    pub cost_estimate: Option<f64>,
    pub elapsed: Duration,
    pub execution_time: Duration,
    pub remaining_time: Option<Duration>,
    pub remaining_cost: Option<f64>,
    pub active_processes: usize,
}
```

Report this as a concise status footer after each turn.

The model should be able to inspect:

- Current context consumption.
- Cumulative input and output tokens.
- Estimated monetary cost.
- Elapsed task time.
- Execution time.
- Remaining task budget.
- Running processes.
- Primitive-specific execution costs, if available.

### **10.1 Separate visibility from enforcement**

The meter informs the model. The host enforces hard ceilings.

For example:

- The model can choose to spend more time on a difficult task.
- The host prevents execution beyond the task's total time limit.
- The model can choose a more expensive primitive.
- The host prevents spending beyond the authorized cost ceiling.

Avoid encoding a fixed strategy for how the model should spend its budget.

Freehand's principle is to give the model a meter rather than rules, with the meter reporting context, token, cost, and elapsed-time information.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **11. Build VERIFY as an independent evidence subsystem**

This is the part of HEELO that should remain explicit and strong even in a minimal Freehand-style runtime.

The model should control how it solves a task. It should not be allowed to redefine whether the task succeeded.

HEELO's verification contract is:

\\[ (v_t,\phi_t)= \operatorname{VERIFY}(q,\Pi_t,S_t,o_t) \\]

where:

\\[ \phi_t=(e_t,I_t,u_t) \\]

- \\(v_t\\): pass or fail.
- \\(e_t\\): observed failures.
- \\(I_t\\): implicated primitive IDs.
- \\(u_t\\): revision guidance.

The verifier evaluates the integrated task result and environmental evidence. A failed build or test forces failure; the model cannot override it.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **11.1 Evidence model**

Use a common evidence abstraction:

```
pub struct Evidence {
    pub id: EvidenceId,
    pub task_id: TaskId,
    pub source: EvidenceSource,
    pub observed_at: DateTime<Utc>,
    pub result: EvidenceResult,
    pub artifacts: Vec<ArtifactRef>,
    pub provenance: Provenance,
}

pub enum EvidenceSource {
    Compiler,
    TestRunner,
    Runtime,
    ExternalService,
    SchemaValidator,
    ModelAssessment,
    HumanApproval,
    Custom(String),
}

pub enum EvidenceResult {
    Pass,
    Fail,
    Warning,
    Inconclusive,
}
```

Every item of evidence should have provenance: which operation produced it, which artifact it concerns, and which task state it evaluated.

### **11.2 Verification profiles**

Do not force all domains through one verifier. Give each task or primitive family a verification profile.

Examples:

| Domain               | Verification mechanism                                    |
| -------------------- | --------------------------------------------------------- |
| Software             | Build, tests, static analysis, runtime behavior           |
| API operation        | Response schema, operation status, actual resource state  |
| Formal mathematics   | Proof checker or Lean compiler                            |
| Research             | Source coverage, evidence consistency, answer constraints |
| Knowledge extraction | Source fidelity and entity/relationship validation        |
| Navigation           | Need resolution and evidence sufficiency                  |
| Workflow             | End-state conditions and action completion                |

The verifier can combine deterministic checks with model-assisted semantic evaluation, but deterministic failures must remain authoritative.

### **11.3 Verification contract in Rust**

```
pub struct VerificationReport {
    pub verdict: Verdict,
    pub failures: Vec<ObservedFailure>,
    pub implicated: Vec<PrimitiveId>,
    pub guidance: Vec<RevisionGuidance>,
    pub evidence: Vec<EvidenceId>,
}

pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}
```

`Inconclusive` is a useful implementation extension: it prevents missing evidence from being treated as either proven success or proven failure. It is not a third verdict in HEELO's formal contract.

### **11.4 Two verification levels**

Implement both:

**Local validation:** A primitive checks its own output before returning. For example, a tool primitive checks arguments and response schema; a code primitive runs carried tests.

**Task-level verification:** The harness checks whether the integrated result satisfies the original task's acceptance criteria.

This distinction matters because an individually successful primitive can still contribute to a failed overall task.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **12. Implement selective revision, not automatic retries**

A failed task should not cause the entire execution trajectory to be repeated.

HEELO's revision process feeds structured verification feedback into the next composition round:

\\[ C\_{t+1}=C_t\cup\\{\phi_t\\} \\]

\\[ \Pi\_{t+1}= \operatorname{COMPOSE}(q,C\_{t+1};\mathcal L,\Pi_t,\phi_t) \\]

Only the work implicated by the evidence should be revised; unaffected work is preserved.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **12.1 Revision manager**

Implement a revision subsystem that receives:

- Original task and acceptance criteria.
- Current graph or execution trajectory.
- Verification report.
- Relevant artifacts and evidence.
- Previously successful work.

The revision manager should make this information available to the model, which can decide what to change.

Do not automatically impose a fixed retry strategy. Instead, enforce a maximum revision budget and expose the remaining budget.

### **12.2 Failure attribution**

Failure attribution is one of the most important technical challenges.

For each failure, record:

- The failed acceptance criterion.
- The failed operation or artifact.
- The observed error.
- The primitive that created the artifact.
- Downstream primitives that consumed it.
- The dependencies connecting those primitives.
- Whether the cause is known or uncertain.

The verifier should distinguish direct attribution from suspected attribution. A compiler error in a generated file may directly implicate its producing primitive, but a runtime integration failure may implicate several components.

### **12.3 Preserve unaffected work**

Maintain artifact versions and graph state. A revision should create a new artifact version or modify a specific component, not discard the entire workspace.

For example:

```
Round 1:
  Database primitive       PASS
  Model primitive          PASS
  API primitive            PASS
  Integration test         FAIL

Round 2:
  Database primitive       PRESERVED
  Model primitive          PRESERVED
  API primitive            REVISED
  Integration test         RE-RUN

Round 3:
  Integration test         PASS
```

The example illustrates the intended revision behavior; HEELO specifies selective revision but does not prescribe this exact state machine.

### **12.4 Keep verification separate from primitive publishing**

A primitive that succeeds on a task is not automatically suitable for reuse. Task verification and library validation must be separate operations.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



## **13. Implement primitive validation and evolution**

HEELO separates task execution from library improvement. A successful task may produce a useful new script, component, or procedure, but that artifact should not automatically become a trusted reusable primitive.

Implement a separate publishing pipeline:

```
Task execution
     |
     v
Successful artifact or improvement
     |
     v
Candidate primitive
     |
     v
Independent validation
     |
     +---- FAIL ----> Reject or revise candidate
     |
     v
Versioned primitive library
```

### **13.1 Candidate generation**

Candidates can be extracted from:

- Successful scripts.
- Reusable workflows.
- Modified repository components.
- Validated API integrations.
- Knowledge artifacts.
- Repeated task-solving patterns.

The model can propose a primitive, but the registry should not accept it merely because the model recommends it.

### **13.2 Independent validation**

Define:

```
pub struct ValidationReport {
    pub candidate_id: CandidateId,
    pub verdict: Verdict,
    pub checks: Vec<ValidationCheck>,
    pub provenance: Provenance,
}

pub struct ValidationCheck {
    pub name: String,
    pub result: EvidenceResult,
    pub evidence: Vec<EvidenceId>,
}
```

Validation should be domain-specific:

- Compile code.
- Run carried tests.
- Check schemas.
- Verify dependency closure.
- Test against development tasks.
- Check provenance and licensing.
- Compare behavior with the previous primitive version.

### **13.3 Version and publish**

Keep primitive versions immutable once published. An update should create a new version with a validation report, provenance, and compatibility information.

This provides reproducibility: a historical task can identify the precise primitive version that executed it.

HEELO explicitly describes admitting new or improved primitives only through a separate validation path, using evidence such as tests, compilers, source checks, or matched development runs.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



## **14. Enforce security and resource boundaries outside the model**

This is where Freehand's minimalism must not be confused with unrestricted access.

The model should decide how to solve the task, but it should not decide which security boundaries exist.

Use a layered execution architecture:

```
Model
  |
  v
Runtime API
  |
  v
Authorization and policy layer
  |
  v
Sandbox manager
  |
  v
Execution environment
```

### **14.1 Sandbox**

Use an isolated execution environment with:

- Filesystem namespaces or equivalent isolation.
- Process restrictions.
- Network access policies.
- CPU and memory limits.
- Execution time limits.
- Scoped credentials.
- Separate task workspaces.

A container or VM is a practical initial implementation. For stronger isolation, use a dedicated sandbox runtime or microVM.

### **14.2 Capability-based authorization**

Give each task a permission set rather than exposing global credentials.

```
pub struct CapabilityGrant {
    pub task_id: TaskId,
    pub filesystem: FilesystemPolicy,
    pub network: NetworkPolicy,
    pub secrets: Vec<SecretGrant>,
    pub operations: Vec<OperationPermission>,
}
```

A primitive should receive only the credentials and permissions required for its operation.

### **14.3 Irreversible operations**

Require explicit approval for operations that are destructive, financially consequential, or externally irreversible, according to the host's policy.

Do not depend on prompt instructions to enforce this.

Freehand explicitly places permissions, sandboxing, and total budgets at the environment boundary rather than relying on model-facing behavioral rules.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **15. Make autonomy adaptive to model capability**

There is a genuine tension between HEELO's composition mechanisms and Freehand's preference for fewer harness-imposed decisions.

Resolve it by separating **available structure** from **mandatory structure**.

The runtime can provide:

- A primitive library.
- An optional graph representation.
- Optional relevance assessment.
- Optional multi-agent coordination.
- Optional verification profiles.
- A general execution environment.

The model decides when to use these mechanisms. The host only enforces correctness, security, and resource limits.

### **15.1 Model capability profiles**

Implement an optional runtime configuration:

```
pub struct AutonomyProfile {
    pub model_id: String,
    pub reasoning_tier: ReasoningTier,
    pub orchestration_guidance: GuidanceLevel,
}

pub enum GuidanceLevel {
    Minimal,
    Moderate,
    Structured,
}
```

For stronger models, use minimal orchestration guidance. For weaker models, make more scaffolding available: clearer primitive descriptions, guided discovery, more explicit dependency suggestions, and more structured feedback.

Importantly, this should be configurable and empirically evaluated, not determined by an arbitrary model-size threshold.

### **15.2 Learn from execution evidence**

Record:

- Whether the model independently chose appropriate primitives.
- Whether it constructed useful graphs.
- Whether it missed dependencies.
- How often verification caught errors.
- Whether additional guidance improved outcomes.
- Cost and time per successful task.

Use these results to determine whether more or less scaffolding helps a particular model and task class.

Freehand reports that the benefit of reduced harness intervention reverses for lower-tier models, which still benefit from the more prescriptive first-party harnesses. This makes capability-adaptive scaffolding a reasonable design direction, although the paper does not specify a universal adaptive algorithm.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **16. Proposed Rust execution data structures**

The following structures bring the architecture together. They are proposed implementation contracts, not data structures copied from either paper.

```
pub struct Task {
    pub id: TaskId,
    pub request: String,
    pub acceptance: Vec<AcceptanceCriterion>,
    pub workspace: WorkspaceId,
    pub budget: ResourceBudget,
}

pub struct TaskState {
    pub task: Task,
    pub graph: Option<TaskGraph>,
    pub artifacts: Vec<ArtifactRef>,
    pub evidence: Vec<EvidenceId>,
    pub revision: u32,
}

pub struct Runtime {
    pub model: Arc<dyn ModelBackend>,
    pub execution: Arc<dyn ExecutionBackend>,
    pub registry: Arc<dyn PrimitiveRegistry>,
    pub workspace: Arc<dyn WorkspaceStore>,
    pub verifier: Arc<dyn VerificationEngine>,
    pub meter: Arc<dyn ResourceMeter>,
}

#[async_trait]
pub trait VerificationEngine: Send + Sync {
    async fn verify(
        &self,
        task: &Task,
        state: &TaskState,
        evidence: &[Evidence],
    ) -> Result<VerificationReport, VerificationError>;
}
```

The main runtime loop should remain uncomplicated:

```
pub async fn run_task(
    runtime: &Runtime,
    task: Task,
) -> Result<TaskOutcome, RuntimeError> {
    let mut state = initialize_task(task).await?;

    loop {
        let context = runtime.workspace
            .build_model_context(&state)
            .await?;

        let response = runtime.model
            .complete(context)
            .await?;

        match response.action {
            ModelAction::Execute(request) => {
                let result = runtime.execution
                    .execute(request)
                    .await?;

                state.record_execution(result);
            }

            ModelAction::Final(answer) => {
                return Ok(TaskOutcome::Completed {
                    answer,
                    state,
                });
            }
        }

        state.update_resource_meter(runtime.meter.snapshot().await?);
        runtime.workspace.persist(&state).await?;
    }
}
```

This is the Freehand-style base loop. In practice, `ModelAction` should also support primitive invocation, graph editing, context management, and verification requests, either through the execution interface or through a small normalized action protocol. The important design point is that these operations are available to the model without forcing a fixed order of use.

The task graph scheduler, primitive executor, and verification engine should be independently callable services. The main loop should not become a large monolithic orchestrator.

## **17. Implementation sequence**

I would build this incrementally rather than trying to implement all eight HEELO primitive families immediately.

| Phase | Deliverable                 | Main acceptance criterion                                  |
| ----- | --------------------------- | ---------------------------------------------------------- |
| 1     | Minimal model loop          | Model can execute commands and terminate                   |
| 2     | Async execution environment | Long-running commands, sessions, streaming output          |
| 3     | Persistent workspace        | Editable transcript and durable artifacts                  |
| 4     | Resource meter              | Accurate per-turn and cumulative measurements              |
| 5     | Primitive abstraction       | Load and invoke a resource-owning primitive                |
| 6     | Primitive registry          | Discover, inspect, and version primitives                  |
| 7     | Messaging                   | Directed requirements and result propagation               |
| 8     | Optional task graph         | Model can construct and execute dependencies               |
| 9     | Verification                | Evidence-backed task-level pass/fail                       |
| 10    | Selective revision          | Repair implicated work without losing successful artifacts |
| 11    | Validation and publishing   | Independently validate and publish primitives              |
| 12    | Adaptive autonomy           | Evaluate scaffolding against model capability              |

### **Suggested first primitive families**

Start with three families:

1. **Tool primitives:** Useful for testing resident competence, schema grounding, structured results, and natural-language invocation.
2. **Code primitives:** Useful for testing resource ownership, adaptation, carried tests, and reusable components.
3. **Dev primitives:** Useful for testing repository-local changes, directed requirement messages, dependency propagation, and evidence-based diagnosis.

These three provide a useful cross-section of HEELO's core mechanisms without requiring a large primitive catalog.

Then add knowledge primitives, agent patterns, formal methods, and navigation as independent extensions. HEELO's eight families are domain-specific implementations of a common architecture, not a requirement that all families be built before the runtime is useful.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **18. How to evaluate the combined architecture**

The two papers suggest different things to measure:

- HEELO: whether reusable primitives improve task completion, composition, communication, and selective revision.
- Freehand: whether reducing externally imposed decisions improves performance, cost, and speed.

You should test the combined system with controlled ablations rather than assuming that combining both designs automatically improves results.

| Configuration                                  | What it tests                                |
| ---------------------------------------------- | -------------------------------------------- |
| General execution only                         | Freehand-style baseline                      |
| Execution + primitive library                  | Value of reusable competence                 |
| Execution + mandatory graph composition        | Cost of prescribed composition               |
| Execution + model-controlled graph composition | Value of optional composition                |
| Above + directed messaging                     | Value of primitive-to-primitive coordination |
| Above + evidence-based revision                | Value of selective diagnosis                 |
| Above + editable working memory                | Long-horizon context efficiency              |
| Above + adaptive scaffolding                   | Model capability interaction                 |

Measure:

- Task completion rate.
- Acceptance-criterion pass rate.
- Cost per successful task.
- Wall-clock time.
- Model tokens per task.
- Primitive activation count.
- Number of unnecessary primitive activations.
- Verification false-positive and false-negative rates.
- Revision success rate.
- Amount of work preserved across revisions.
- Primitive reuse across tasks.
- Context-management overhead.

A particularly important comparison is mandatory graph composition versus model-selected graph composition. It directly tests whether HEELO's graph mechanisms add value when the model chooses to use them, rather than having composition imposed on every task.

Freehand's ablations show why this matters: reintroducing prescribed prompts and specialized tools reduced performance and increased cost in its evaluated frontier-model settings, while removing memory self-management increased cost on longer tasks.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **19. Final architectural recommendation**

The most important design decision is to **avoid making HEELO itself the mandatory outer agent loop**.

Instead:

- Use Freehand's minimal observe–reason–act loop as the runtime foundation.
- Implement HEELO primitives as independently discoverable, reusable capabilities.
- Make graph composition a model-controlled mechanism for complex tasks.
- Allow direct shell execution and task-specific scripting whenever they are simpler.
- Let primitives communicate through typed results and directed messages.
- Make task verification independent, evidence-based, and authoritative.
- Let the model decide how to revise work, while preserving verified artifacts.
- Keep primitive publishing behind an independent validation pipeline.
- Enforce security and resource ceilings in Rust, outside the model.

This produces a runtime that is structurally capable without being procedurally prescriptive.

The model can operate like a general autonomous coding agent when that is sufficient, become a HEELO-style composition engine when the task needs reusable capabilities, and use a hybrid of both when it needs to improvise around gaps in the primitive library.

**The target is not an agent that always uses primitives or always constructs graphs. It is an agent that can choose the least complicated execution strategy that reliably satisfies the task's acceptance criteria.**

### **Primary papers**

1. Jin et al., *The Last Mile to the Real World: Agent-Native Primitives as Reusable Building Blocks for Solving Real-World Tasks* (HEELO). [Read paper](https://arxiv.org/html/2611.07461?utm_source=chatgpt.com).
2. Zeng et al., *Freehand: The Bitter Lesson Comes to Agent Harnesses*. [Read paper](https://arxiv.org/html/2612.02442v1?utm_source=chatgpt.com).
