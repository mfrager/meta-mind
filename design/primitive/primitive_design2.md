# **Rust design plan: The eight HEELO primitive families**

The implementation should consist of eight distinct primitive families, each with its own resource model, adaptation or execution procedure, discovery interface, and validation strategy:

1. `ToolFrame`
2. `CodeFrame`
3. `MathFrame`
4. `KnowledgeFrame`
5. `AgentFrame`
6. `DevFrame`
7. `NavigationFrame`
8. `HarnessFrame`

I'll use **Frame** consistently for the family-level implementation name. Names such as ToolFace and CodeFace in the paper refer to the underlying libraries/catalogs, not alternative names for the primitive families.

The important architectural point is that these are not eight variations of one generic plugin. Each family solves a different problem:

| Frame             | Owns                                     | Primary operation                                 |
| ----------------- | ---------------------------------------- | ------------------------------------------------- |
| `ToolFrame`       | Tool schema and executable               | Interpret request and invoke tool                 |
| `CodeFrame`       | Reusable code component                  | Adapt component to target repository              |
| `MathFrame`       | Formal proof method                      | Select, instantiate, and prove using method       |
| `KnowledgeFrame`  | Authoritative source model               | Learn, activate, and apply source knowledge       |
| `AgentFrame`      | Reusable multi-agent computation pattern | Compose latent operators                          |
| `DevFrame`        | Repository component or file             | Modify component and coordinate dependent changes |
| `NavigationFrame` | Bounded information-space territory      | Resolve a specific information need               |
| `HarnessFrame`    | Validated control operation              | Compile task-specific harness                     |

The paper defines the common primitive as:

\\[ P_i=(a_i,\mathcal M,d_i) \\]

where \\(a_i\\) is the resource, \\(\mathcal M\\) is the resident LLM or deterministic executor, and \\(d_i\\) is the discovery/invocation interface. Each family implements this differently. The plan below distinguishes the paper's mechanisms from proposed Rust engineering choices.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **1. Shared Rust foundation**

Before implementing the eight families, build a small common substrate. It should provide identity, versioning, model invocation, resource references, messaging, artifact storage, and evidence collection. Family-specific logic should remain outside this layer.

### **1.1 Crate organization**

```
primitive-runtime/
    primitive-core/
    primitive-model/
    primitive-registry/
    primitive-storage/
    primitive-messaging/
    primitive-discovery/
    primitive-validation/

    tool-frame/
    code-frame/
    math-frame/
    knowledge-frame/
    agent-frame/
    dev-frame/
    navigation-frame/
    harness-frame/
```

Each family should be a separate crate implementing the common contracts. Avoid one large `Primitive` enum containing all family-specific logic.

### **1.2 Common primitive identity and descriptor**

```
pub struct PrimitiveId(pub Ulid);

pub struct PrimitiveVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

pub struct PrimitiveDescriptor {
    pub id: PrimitiveId,
    pub name: String,
    pub description: String,
    pub family: PrimitiveFamily,
    pub version: PrimitiveVersion,

    pub interface: InterfaceDescriptor,
    pub dependencies: Vec<PrimitiveDependency>,
    pub constraints: Vec<Constraint>,
    pub validation_profile: ValidationProfile,
}
```

`InterfaceDescriptor` should describe how the primitive is discovered and invoked. It should not contain the full resource. For example, a CodeFrame descriptor exposes its adaptation contract, not all its source files; a KnowledgeFrame descriptor exposes its subject and source scope, not its entire source model.

### **1.3 Common execution contract**

Use asynchronous interfaces because several families need model inference, external processes, concurrent workers, or persistent sessions.

```
#[async_trait]
pub trait PrimitiveExecutor: Send + Sync {
    async fn invoke(
        &self,
        request: PrimitiveRequest,
        context: PrimitiveContext,
    ) -> Result<PrimitiveOutput, PrimitiveError>;
}

pub struct PrimitiveRequest {
    pub task_id: TaskId,
    pub objective: String,
    pub inputs: serde_json::Value,
}

pub struct PrimitiveOutput {
    pub result: ResultEnvelope,
    pub messages: Vec<PrimitiveMessage>,
    pub artifacts: Vec<ArtifactRef>,
    pub evidence: Vec<EvidenceRef>,
}
```

Do not force every family to use JSON internally. This is only the common boundary. Internally, MathFrame should use structured proof goals, DevFrame should use repository artifacts, and NavigationFrame should use information needs.

### **1.4 Shared model interface**

```
#[async_trait]
pub trait ResidentModel: Send + Sync {
    async fn generate(
        &self,
        prompt: ModelPrompt,
    ) -> Result<ModelOutput, ModelError>;
}
```

Use model profiles so each primitive can select an appropriate model. The paper explicitly allows shared base models across primitives, but also demonstrates that model allocation can differ between activation, primitive execution, and diagnosis.

### **1.5 Common messaging**

```
pub struct PrimitiveMessage {
    pub from: PrimitiveId,
    pub to: PrimitiveId,
    pub task_id: TaskId,
    pub kind: MessageKind,
    pub payload: MessagePayload,
}

pub enum MessageKind {
    Result,
    Requirement,
    Context,
    Warning,
    Revision,
}
```

Keep result propagation, directed messages, and latent model-state communication conceptually separate. The first two can use a normal typed message bus. Latent KV-cache exchange belongs to AgentFrame and requires a compatible inference backend.

### **1.6 Storage**

Use a shared artifact store with immutable versions:

```
pub struct ArtifactRef {
    pub id: ArtifactId,
    pub version: u64,
    pub content_hash: [u8; 32],
    pub media_type: String,
}
```

For the library, store descriptors and relationships in a queryable registry and keep large resources in content-addressed storage. For the graph-oriented implementation, RDF/OWL can represent primitive identity, family, provenance, dependency, interface, and validation relationships; keep executable payloads and model tensors outside the RDF store.&#x20;

## **2.&#x20;**`ToolFrame`**&#x20;— natural-language invocation of tools**

Paper implementation: HEART + ToolFace

**Purpose:** Turn an individual tool or API into a resource-owning primitive that can interpret a natural-language request, resolve its arguments, invoke the underlying implementation, and return a structured result.

The central HEELO insight is that the caller should not have to understand and populate every tool schema. The ToolFrame's resident model does that work internally.

The paper represents the underlying catalog as:

\\[ \mathcal T=\\{(s_i,f_i)\\}\_{i=1}^{N} \\]

where \\(s_i\\) is the tool schema and \\(f_i\\) is its executable function. A Tool Primitive wraps one entry, with a shared base LLM conditioned on the particular schema.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **2.1 Resource model**

Build each ToolFrame around a schema-function pair.

```
pub struct ToolResource {
    pub schema: ToolSchema,
    pub implementation: ToolImplementation,
    pub execution_policy: ToolExecutionPolicy,
}

pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: Vec<ToolParameter>,
    pub returns: ReturnSchema,
}

pub struct ToolParameter {
    pub name: String,
    pub value_type: ValueType,
    pub required: bool,
    pub constraints: Vec<ValueConstraint>,
    pub default: Option<serde_json::Value>,
    pub description: String,
}

pub enum ToolImplementation {
    Native(ImplementationRef),
    Http(HttpToolConfig),
    Mcp(McpToolConfig),
    Process(ProcessToolConfig),
    Script(ScriptToolConfig),
}
```

The schema should describe:

- Parameter names and types.
- Required and optional fields.
- Numeric ranges and string formats.
- Enumerated values.
- Defaults.
- Units.
- Return structure.
- Side effects and execution requirements.

The schema should be manually reviewed or generated and validated from a reliable API specification. It should not be inferred from arbitrary tool documentation at invocation time.

### **2.2 ToolFrame invocation pipeline**

Implement a fixed internal procedure:

```
Natural-language request
        |
        v
Load tool schema
        |
        v
Resident model resolves arguments
        |
        v
Structured argument validation
        |
        v
Invoke underlying function
        |
        v
Validate response
        |
        v
Return result + summary + evidence
```

The model receives:

1. The tool's schema.
2. The localized natural-language request.
3. Relevant context from previous primitive results.

It produces structured arguments. The Rust layer then validates them deterministically.

The resolver should handle:

- Type coercion.
- Enum matching.
- Unit conversion.
- Required fields.
- Numeric ranges.
- String formats.
- Defaults.
- Binding values from earlier results.

Do not let the model invent missing values. If a required parameter cannot be grounded in the request or supplied context, return a clarification requirement.

### **2.3 Argument resolution types**

```
pub struct ResolvedArguments {
    pub values: serde_json::Map<String, serde_json::Value>,
    pub provenance: Vec<ArgumentProvenance>,
}

pub struct ArgumentProvenance {
    pub parameter: String,
    pub source: ArgumentSource,
}

pub enum ArgumentSource {
    UserRequest,
    PreviousResult {
        primitive_id: PrimitiveId,
        field_path: String,
    },
    ExplicitDefault,
    UserClarification,
}
```

This provenance is valuable when auditing why an operation used a particular account, identifier, date, or quantity.

### **2.4 Invocation and session state**

Some tools are single-shot. Others require clarification or a multi-step interaction.

```
pub enum ToolStatus {
    Success,
    ClarificationNeeded,
    NeedsAuthorization,
    SchemaResolutionFailure,
    ConstraintViolation,
    RuntimeFailure,
}

pub struct ToolResult {
    pub status: ToolStatus,
    pub arguments: Option<ResolvedArguments>,
    pub data: Option<serde_json::Value>,
    pub session_id: Option<SessionId>,
    pub error: Option<ToolError>,
    pub summary: Option<String>,
}
```

A clarification should create a persistent invocation session. The next request should continue that session rather than silently creating a new invocation.

### **2.5 ToolFace registry**

Call the catalog `ToolFace` internally if you want to retain the paper's terminology. It is not itself the primitive family.

Implement:

- Exact tool lookup.
- Semantic schema search.
- Category filtering.
- Tool versioning.
- Provider and credential requirements.
- Live endpoint health information.
- Schema validation and testing.

Use full-text and vector retrieval to locate candidate tools. Keep schemas private to their ToolFrames; expose only compact descriptors during discovery.

### **2.6 HEART orchestration**

Implement the following as a family-level coordinator:

1. **Request decomposition:** Determine the user's objective, constraints, relevant tool categories, and whether information is sufficient. Ask for clarification when it is not.
2. **Value resolution:** Resolve each step's inputs from the original request, clarifications, and prior results.
3. **Tool invocation:** Invoke the selected ToolFrame with its localized natural-language request.
4. **Result validation:** Verify task completion, argument consistency, execution validity, and constraint satisfaction.
5. **Targeted revision:** On failure, return structured feedback to the coordinator.

The ToolFrame itself should not call other tools, modify the overall plan, or silently recover from failures. These are coordinator responsibilities.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **2.7 Rust crates and acceptance tests**

Suggested dependencies:

- `serde` and `serde_json` for schemas and arguments.
- `jsonschema` for JSON Schema validation.
- `reqwest` for HTTP.
- `tokio` for execution.
- `schemars` where Rust types should generate schemas.

Acceptance tests:

- Correctly ground values from natural language.
- Resolve values from upstream results.
- Reject missing required arguments.
- Reject constraint violations.
- Never silently substitute an ungrounded value.
- Return structured execution failures.
- Preserve clarification state.
- Validate output schemas.

## **3.&#x20;**`CodeFrame`**&#x20;— reusable code components that adapt themselves**

Paper implementation: LEGO + CodeFace

**Purpose:** Reuse existing software components by having the component itself adapt its implementation, interface, dependencies, and tests to the target repository.

This is fundamentally different from retrieving a code snippet and asking a central coding agent to use it. A CodeFrame owns a coherent component and the competence to adapt it.

The paper defines a Code Primitive as:

\\[ P_i=(C_i,I_i,D_i,V_i,X_i,M_i) \\]

where:

- \\(C_i\\): implementation.
- \\(I_i\\): interface contract.
- \\(D_i\\): dependency closure.
- \\(V_i\\): carried tests.
- \\(X_i\\): provenance and supporting information.
- \\(M_i\\): resident model.

The paper's key distinction is that adaptation belongs to the component owner, while cross-component constraints are handled at repository level.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **3.1 Resource model**

```
pub struct CodeResource {
    pub implementation: CodeArtifact,
    pub interface: ComponentContract,
    pub dependencies: DependencyClosure,
    pub tests: Vec<CarriedTest>,
    pub configuration: Vec<ConfigArtifact>,
    pub documentation: Vec<ArtifactRef>,
    pub provenance: Provenance,
}

pub struct ComponentContract {
    pub exports: Vec<ExportedSymbol>,
    pub behavior: Vec<BehavioralRequirement>,
    pub module_path: Option<String>,
}

pub struct DependencyClosure {
    pub internal: Vec<DependencyRef>,
    pub external: Vec<ExternalDependency>,
}
```

The component boundary should follow functional coherence and the dependencies needed for independent execution. It should not simply be one arbitrary file or one arbitrary function.

### **3.2 CodeFrame mining**

Build a mining pipeline that converts existing repositories into reusable components.

**Step A — Parse repository**

Use language-specific parsers and compiler metadata to identify:

- Functions and methods.
- Types and structures.
- Modules.
- Imports.
- Call relationships.
- Data dependencies.
- Configuration references.
- Test associations.

For Rust, use `syn` for syntax-level extraction, `cargo metadata` for package dependencies, and optionally `rust-analyzer` or compiler-generated information for richer semantic relationships.

**Step B — Construct component graph**

Represent program entities as vertices and relationships as edges:

\\[ G_R=(V,E\_{\text{call}}\cup E\_{\text{data}}\cup E\_{\text{struct}}) \\]

**Step C — Identify component boundaries**

Use weighted community detection to propose groups of entities that form coherent capabilities. Then refine those boundaries semantically:

- Merge tightly coupled entities that implement one capability.
- Split independent functionality.
- Internalize local helpers and configuration.
- Record external dependencies.
- Associate tests and documentation.

**Step D — Validate candidates**

Compile and test the extracted component in isolation. Reject candidates whose boundaries omit required dependencies.

This follows the paper's repository graph, community discovery, semantic refinement, and independent candidate validation approach.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **3.3 Assess and adapt are separate operations**

A CodeFrame must have two model operations:

```
async fn assess(
    &self,
    requirement: &Requirement,
    context: &ConstructionContext,
) -> Assessment;

async fn adapt(
    &self,
    requirement: &Requirement,
    context: &ConstructionContext,
    diagnostics: &[Diagnostic],
) -> AdaptationResult;
```

`ASSESS` determines whether the component is appropriate. It must not modify the component.

Return `UNSUITABLE` when:

- The component does not provide the requested capability.
- Meeting the requirement would require replacing its fundamental capability.
- Its dependencies or contracts make it incompatible.

`ADAPT` modifies the component while preserving its underlying capability. It can change implementation, exported signatures, representations, dependencies, and configuration.

### **3.4 Strict adaptation prompt contract**

The adapting model should receive exactly the information needed to modify its own component:

1. Its implementation, interface, dependencies, tests, and provenance.
2. The original requirement.
3. A context slice containing the target module path, required exports, and sibling component signatures.
4. Previous diagnostics and incoming messages.

It should not receive the entire repository, native repository test suite, global plan, or central diagnosis. This preserves local ownership and prevents each primitive from becoming a second monolithic repository agent.

The output should contain:

- Complete replacement implementation.
- Updated exported signatures.
- Updated behavioral contract.
- Updated dependencies.
- Outgoing requirements for other components.
- Carried-test disposition.
- Test execution log.

A carried test can be dropped only when it tests donor-specific behavior, not simply because the adapted implementation fails it.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **3.5 Repository-level composition**

The coordinator should:

1. Decompose the construction request into requirements.
2. Retrieve candidate CodeFrames.
3. Ask each candidate to assess relevance.
4. Select a mutually compatible set.
5. Give each selected component its local requirement.
6. Run adaptations.
7. Route cross-component requirements.
8. Assemble the adapted components.
9. Run repository-level build and tests.
10. Diagnose failures and selectively reactivate components.

The paper uses a retrieval-plus-assessment-plus-matching strategy, including retrieving a small number of candidates per requirement and selecting a mutually compatible set.

### **3.6 Test handling**

Implement a test runner that classifies carried tests as:

```
pub enum TestDisposition {
    Retained,
    Rewritten,
    DroppedDonorSpecific,
}
```

Record why every test was rewritten or dropped. Do not allow an LLM to mark a failing test as irrelevant without an explicit explanation and validation.

Run:

- Component-level tests after adaptation.
- Repository-level tests after integration.
- Additional target-specific tests where necessary.

### **3.7 Acceptance criteria**

A CodeFrame is valid only if:

- Its implementation compiles in isolation.
- Its interface contract matches the implementation.
- Its dependency closure is complete.
- Retained tests pass.
- Dropped tests have documented donor-specific justification.
- Its adaptation does not silently replace its original capability.
- The target repository passes the relevant integration checks.

## **4.&#x20;**`MathFrame`**&#x20;— formal proof methods and self-advertised selection**

Paper implementation: Method Contracts + Lean

**Purpose:** Store reusable mathematical proof methods as executable contracts that can assess their applicability to a specific goal, commit to a concrete use, and provide a proof scaffold to a theorem prover.

This family is not simply a theorem database or a vector search over prior proofs. Its core is the **Method Contract**.

The paper separates the selection-facing description from the execution-facing Lean artifact. The selector reads the former; the prover receives the latter.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **4.1 Method Contract**

Represent each method with:

```
pub struct MethodContract {
    pub id: MethodId,
    pub name: String,
    pub description: String,
    pub parameters: Vec<MethodParameter>,

    pub typical_target: String,
    pub applicability: Vec<String>,
    pub exclusions: Vec<String>,

    pub preconditions: Vec<FormalCondition>,
    pub target: FormalStatement,
    pub action: ProofAction,
    pub scaffold: LeanArtifact,
    pub residual_obligations: Vec<FormalObligation>,

    pub verified_material: Vec<ArtifactRef>,
    pub verification_record: VerificationRecord,
}
```

The formal contract should express:

\\[ \operatorname{Pre}\_c(\theta) \land \operatorname{Obl}\_c(\theta) \overset{\operatorname{Action}\_c}{\Longrightarrow} G_c(\theta) \\]

In other words, if the required preconditions and residual obligations are proved, applying the method establishes the target statement.

### **4.2 Two-sided contract representation**

**Selection side**

Contains:

- Method name and explanation.
- Typical target.
- When the method applies.
- When it does not apply.
- Verified-material manifest.
- Contract identifier.

Do not expose the full Lean code to the selector.

**Execution side**

Contains:

- Lean scaffold.
- Compiled worked example.
- Mathlib declarations used.
- Formal preconditions.
- Residual obligations.
- Target statement.
- Verification record.

This separation keeps selection lightweight while ensuring the prover receives executable formal material.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **4.3 Self-advertisement**

Instead of retrieving only the top few methods by similarity, ask each contract to propose how it would apply to the goal.

```
pub struct MethodProposal {
    pub method_id: MethodId,
    pub target_instance: String,
    pub action: String,
    pub required_facts: Vec<String>,
    pub supporting_evidence: Vec<ArtifactRef>,
    pub offers: bool,
    pub role: MethodRole,
    pub score: i32,
}

pub enum MethodRole {
    Main,
    Support,
}
```

A proposal must make a concrete commitment:

- Which target in the current goal does the method address?
- What action would be performed?
- Which facts must be established first?
- What verified material supports the proposal?

### **4.4 Commitment gate**

A proposal should not be accepted merely because the model says the method is relevant.

Implement a deterministic gate requiring:

1. The contract offers itself.
2. The proposed target is grounded in the actual goal.
3. The proposed action names a concrete mathematical operation.
4. The proposal cites verified material.

A main nomination failing the gate is demoted to supporting status. Then rank contracts lexicographically by role tier and applicability score, using a stable identifier as the tie-breaker.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **4.5 Selection and runoff**

Implement:

```
pub struct MethodRanking {
    pub ordered: Vec<MethodProposal>,
    pub runoff_performed: bool,
}
```

An optional runoff compares neighboring contracts near the top of the ranking. The lower-ranked contract is reconsidered against the one above it, and they swap if the lower contract proposes a better fit.

This is useful when several methods have close scores and the main selector needs a more discriminating comparison.

### **4.6 Lean execution**

Use Lean as the proof authority.

A proof attempt should:

1. Load the selected method's execution-side scaffold.
2. Instantiate its parameters.
3. Establish preconditions.
4. Generate the proof.
5. Compile the complete proof.
6. Feed compiler errors into proof repair.
7. Stop on successful compilation or exhausted budget.

```
pub struct ProofAttempt {
    pub goal: LeanGoal,
    pub method: Option<MethodId>,
    pub source: ArtifactRef,
    pub compiler_output: String,
    pub succeeded: bool,
}
```

The paper uses a whole-proof repair loop with a budget of ten Lean compilations per problem in its described setup. Make that a configurable policy rather than hardcoding it.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **4.7 Rust integration**

Use a Rust service to manage Lean processes and artifacts:

- Generate Lean files.
- Run Lean compiler.
- Capture diagnostics.
- Map compiler errors to proof locations.
- Persist successful proof artifacts.
- Verify method contracts independently.

Do not try to implement proof checking in Rust. Rust should orchestrate Lean, not replace its kernel.

### **4.8 Acceptance criteria**

- Contract compiles and its worked example is valid.
- Preconditions are explicit.
- Residual obligations are not omitted.
- Selection proposals are grounded in the goal.
- Commitment gate rejects unsupported main nominations.
- The generated proof compiles.
- The validation record is attached to the method version.

## **5.&#x20;**`KnowledgeFrame`**&#x20;— persistent, source-grounded knowledge models**

Paper implementation: SourceLearn

**Purpose:** Give one authoritative source a persistent, revisable knowledge model that captures reusable structure and understanding without replacing the source itself.

This family is particularly important for large documentation sets, standards, codebases, technical manuals, policy repositories, and other information sources that are repeatedly consulted.

A KnowledgeFrame does not simply cache answers or store arbitrary chunks. It learns a structured model of the source, with each reusable semantic commitment linked to evidence in the original source.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **5.1 Resource model**

```
pub struct KnowledgeResource {
    pub source: AuthoritativeSource,
    pub source_model: SourceModel,
    pub source_index: SourceIndex,
    pub learning_history: Vec<LearningRecord>,
}

pub struct SourceModel {
    pub version: u64,
    pub entities: Vec<SourceEntity>,
    pub relations: Vec<SourceRelation>,
    pub regions: Vec<SourceRegion>,
}

pub struct SourceEntity {
    pub id: EntityId,
    pub name: String,
    pub kind: EntityKind,
    pub semantic_units: Vec<SemanticUnit>,
}

pub struct SemanticUnit {
    pub statement: String,
    pub properties: Vec<String>,
    pub mechanisms: Vec<String>,
    pub conditions: Vec<String>,
    pub exceptions: Vec<String>,
    pub relations: Vec<EntityId>,
    pub citations: Vec<SourceCitation>,
}
```

Organize the model around source entities and their:

- Properties.
- Mechanisms.
- Governing conditions.
- Procedures.
- Exceptions.
- Distinctions.
- Relationships.

Each unit should represent one reusable semantic commitment and cite the source elements that support it. Facts that are easy to look up should remain in the authoritative source, rather than being redundantly copied into the model.

### **5.2 Three-stage learning lifecycle**

Implement three stages:

\\[ M_0=\operatorname{Construct}(D) \\]

\\[ M_S=\operatorname{SelfLearn}(D,M_0) \\]

\\[ M_T=\operatorname{TaskLearn}(D,M_S;\mathcal G) \\]

**Stage 1: Initial construction**

- Partition the source into coherent regions.
- Identify major entities.
- Extract relationships and procedures.
- Build a provisional model.
- Attach citations to every semantic unit.

For documents, regions might be sections or chapters. For source code, they might be modules and their dependencies.

**Stage 2: Self-directed learning**

The model studies the source beyond the initial extraction. It should identify important relationships, exceptions, dependencies, and mechanisms that were not adequately represented in the provisional model.

**Stage 3: Task-guided learning**

Use failures and recurring needs from guidance tasks to identify gaps in the source model. The model must then return to the authoritative source and reconstruct the relevant region. It must not simply memorize the failed task's answer.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **5.3 Grounded source reconstruction**

This is the most important correctness mechanism.

A task failure provides a learning signal, not a new fact.

For an affected source region:

```
Learning signal
      |
      v
Inspect authoritative source region
      |
      v
Compare existing source model
      |
      v
Reconstruct proposed semantic units
      |
      v
Check citations and entailment
      |
      v
Check preservation of existing meaning
      |
      v
Commit or reject model update
```

Use:

```
pub struct GroundingDecision {
    pub unit_id: SemanticUnitId,
    pub supported: bool,
    pub citations: Vec<SourceCitation>,
    pub reason: String,
}
```

The grounding gate should verify that cited excerpts support the statement. A negative claim must have a source passage that actually states the denial; lack of evidence is not proof of absence.

Before committing a rewrite, verify that all previously supported meanings remain represented, either directly, by entailment, or through a broader unit. If preservation fails, withhold the update.

This follows the paper's grounded reconstruction and preservation checks.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **5.4 Source activation**

At inference time, combine:

1. Relevant regions of the persistent source model.
2. Directly retrieved evidence from the authoritative source.

The source model supplies reusable understanding; the original source remains authoritative.

```
pub struct ActivatedKnowledge {
    pub model_fragments: Vec<SemanticUnit>,
    pub source_evidence: Vec<SourceCitation>,
    pub unresolved_questions: Vec<String>,
}
```

Apply a token budget. If the whole source model fits, provide it; otherwise activate relevant regions while preserving their internal structure.

### **5.5 Storage and graph representation**

This family is a natural fit for an RDF-backed knowledge graph:

- Entities become RDF resources.
- Semantic units become versioned claims.
- Source citations become provenance relationships.
- Relationships become typed edges.
- Learning revisions become immutable graph versions.

A practical implementation could store the source model in Oxigraph and retain source documents in object storage. Keep the original source accessible for retrieval and audit.

### **5.6 Acceptance criteria**

- Every semantic unit has citations.
- Claims pass entailment-based grounding checks.
- Source-model updates preserve previous supported meanings.
- Task-specific answers are not copied into the source model without source support.
- Retrieval can return both learned structure and direct source evidence.
- Model activation respects a configurable context budget.

## **6.&#x20;**`AgentFrame`**&#x20;— reusable latent multi-agent computation patterns**

Paper implementation: Agent Primitives + Knowledge Pool

**Purpose:** Package recurring multi-agent computation structures as reusable operators rather than building a new collection of conversational agents for every task.

The paper's three representative Agent Primitives are:

- `Review`: iterative generation and critique.
- `Voting and Selection`: multiple candidates or solvers followed by selection.
- `Planning and Execution`: decomposition followed by execution.

The important innovation is that these are reusable computation patterns. Their internal communication uses Transformer KV-cache state rather than depending exclusively on natural-language messages.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **6.1 AgentFrame resource model**

```
pub struct AgentResource {
    pub pattern: AgentPattern,
    pub roles: Vec<AgentRole>,
    pub communication: CommunicationMode,
    pub composition_contract: AgentCompositionContract,
}

pub enum AgentPattern {
    Review(ReviewPattern),
    VotingSelection(VotingSelectionPattern),
    PlanningExecution(PlanningExecutionPattern),
    Custom(ArtifactRef),
}
```

Each pattern describes a recurring computational relationship, not a specific task or persona.

For example, a Review primitive contains a solver and critic relationship. The solver produces a candidate; the critic evaluates it; feedback is incorporated into a subsequent attempt.

### **6.2 Review primitive**

Implement a reusable review operator:

```
pub struct ReviewPattern {
    pub solver_role: AgentRoleId,
    pub critic_role: AgentRoleId,
    pub max_iterations: u32,
    pub termination_policy: TerminationPolicy,
}
```

Execution:

1. Solver processes the task.
2. Critic evaluates the candidate.
3. Critic communicates feedback.
4. Solver produces a revised candidate.
5. Repeat until the acceptance condition is satisfied or the iteration limit is reached.

The critic should evaluate the work, not simply generate another independent answer.

### **6.3 Voting and Selection primitive**

```
pub struct VotingSelectionPattern {
    pub solver_roles: Vec<AgentRoleId>,
    pub selector_role: AgentRoleId,
    pub candidate_limit: usize,
    pub selection_contract: SelectionContract,
}
```

Execution:

1. Generate candidate solutions.
2. Give the selector access to the candidates.
3. Evaluate candidate quality.
4. Select the strongest candidate or produce a justified consensus.

The paper's selector reads the caches of its solvers. It is not simply a majority-voting implementation.

### **6.4 Planning and Execution primitive**

```
pub struct PlanningExecutionPattern {
    pub planner_role: AgentRoleId,
    pub executor_role: AgentRoleId,
    pub feedback_enabled: bool,
}
```

The planner decomposes the task and produces a plan. The executor works against that plan, and its results can inform subsequent planning or refinement.

Keep the planner and executor roles generic. The primitive should be reusable across different tasks.

### **6.5 KV-cache communication**

This is the technically demanding part of AgentFrame.

For a Transformer with \\(L\\) layers, each agent has a KV cache:

\\[ \mathcal Z_n=\\{(K_n^\ell,V_n^\ell)\\}\_{\ell=1}^{L} \\]

To pass sender \\(A\\)'s state to receiver \\(B\\), the receiver combines its own system-prompt cache with the sender's cache:

\\[ \widetilde K^{B,\ell} = [K\_{n_B}^{B,\ell};K\_{T_A}^{A,\ell}] \\]

\\[ \widetilde V^{B,\ell} = [V\_{n_B}^{B,\ell};V\_{T_A}^{A,\ell}] \\]

The receiver then continues decoding using the combined cache.

**Compatibility requirement:** The agents must share the same model parameters and positional encoding scheme for the paper's stated alignment assumption to hold.

**RoPE requirement:** The sender's keys must be re-indexed to the receiver's new positions. Simply concatenating cached keys without positional correction changes their positional semantics.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **6.6 Rust inference interface**

The Rust runtime should not assume that arbitrary model APIs expose their KV caches. Define an explicit backend capability:

```
pub trait LatentStateBackend: ResidentModel {
    async fn export_cache(
        &self,
        session: &InferenceSession,
    ) -> Result<KvCacheHandle, ModelError>;

    async fn import_cache(
        &self,
        session: &mut InferenceSession,
        cache: KvCacheHandle,
        policy: CachePositionPolicy,
    ) -> Result<(), ModelError>;
}
```

Represent cache handles as backend-specific opaque resources:

```
pub struct KvCacheHandle {
    pub backend_id: String,
    pub model_fingerprint: String,
    pub architecture_fingerprint: String,
    pub token_positions: u64,
    pub storage: CacheStorageRef,
}
```

The backend must verify:

- Model identity and weight revision.
- Layer count.
- Head dimensions.
- KV layout.
- Data type.
- Attention implementation compatibility.
- Positional encoding configuration.
- Cache position and offset.

Do not expose raw tensor manipulation to the generic AgentFrame scheduler.

### **6.7 Knowledge Pool**

The paper also introduces a lightweight Knowledge Pool that records previously observed queries and effective system structures. An Organizer uses it as structural guidance when selecting and composing primitives.

Implement:

```
pub struct KnowledgePoolEntry {
    pub task_signature: TaskSignature,
    pub selected_patterns: Vec<AgentPatternId>,
    pub composition_graph: AgentCompositionGraph,
    pub outcome: OutcomeSummary,
}
```

This is not a collection of full conversation transcripts. It is a compact record of which structures worked for which problem types.

The Organizer should select a composition per query rather than apply one fixed multi-agent architecture to everything.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **6.8 Implementation stages**

Build AgentFrame in three stages:

1. Text-based Review, Voting/Selection, and Planning/Execution.
2. Shared-model sessions and an abstract latent-state interface.
3. Actual KV-cache exchange and positional re-indexing in a compatible local inference backend.

The first stage is useful on any model API. The third requires much tighter control of inference internals. Do not make it a dependency of the entire primitive runtime.

## **7.&#x20;**`DevFrame`**&#x20;— repository components as active software-engineering participants**

Paper implementation: HERMES

**Purpose:** Convert each repository component into an active primitive that owns its artifact, modifies it in response to a local objective, and communicates requirements to other affected components.

CodeFrame and DevFrame may appear similar, but their purposes differ:

- `CodeFrame` adapts reusable components from a library into a target repository.
- `DevFrame` operates on the components already present in a target repository to implement a software change.

The paper's Dev-Primitives are instantiated from repository components, with files as the default granularity. Each primitive modifies its own artifact and sends messages to other components when its changes impose requirements on them.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **7.1 DevFrame resource model**

```
pub struct DevResource {
    pub repository_id: RepositoryId,
    pub component: RepositoryComponent,
    pub artifact: ArtifactRef,
    pub relationships: Vec<ComponentRelationship>,
}

pub struct RepositoryComponent {
    pub path: PathBuf,
    pub language: Option<String>,
    pub symbols: Vec<SymbolRef>,
    pub dependencies: Vec<ComponentId>,
    pub consumers: Vec<ComponentId>,
    pub tests: Vec<ArtifactRef>,
}
```

The component is the primitive's ownership boundary.

Files are the simplest initial implementation, but the boundary can eventually be a module, package, or group of files when those form a coherent component.

### **7.2 Repository indexing**

Build a repository indexer:

1. Enumerate persistent files.
2. Identify source files, configuration, tests, and documentation.
3. Parse source code into symbols.
4. Extract imports and references.
5. Build a dependency graph.
6. Identify likely callers and consumers.
7. Associate tests with components.
8. Register each persistent component as a DevFrame candidate.

For Rust repositories, combine:

- `syn` for parsing.
- `cargo metadata` for package relationships.
- `cargo test` and `cargo check` for validation.
- Compiler diagnostics for source-level feedback.
- `rust-analyzer` information where deeper symbol resolution is needed.

Avoid requiring a perfect whole-repository call graph. The paper dynamically expands from candidate files along dependencies discovered during activation rather than assuming a complete precomputed call graph.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **7.3 Dynamic activation**

The activation model receives the issue and repository access. It performs:

1. Issue analysis.
2. Component localization.
3. Dependency analysis.
4. Task decomposition.
5. Edit planning.

It returns an activation set:

\\[ \mathcal A\subseteq\\{1,\ldots,N\\} \\]

Each activated component receives:

- A local objective.
- Its relevant dependencies.
- Communication targets.
- An expected action: inspect, modify, or validate.
- An execution plan.

Inactive components receive no model calls. This is important: do not instantiate a DevFrame for every file in the repository.

### **7.4 Local modification**

A DevFrame receives:

```
pub struct DevRequest {
    pub objective: String,
    pub component: RepositoryComponent,
    pub incoming_messages: Vec<PrimitiveMessage>,
    pub diagnostics: Vec<Diagnostic>,
}
```

It may:

- Inspect without changing.
- Modify its own artifact.
- Validate its own artifact.
- Return a message to another component.

Its output is:

```
pub struct DevOutput {
    pub updated_artifact: Option<ArtifactRef>,
    pub messages: Vec<PrimitiveMessage>,
    pub local_validation: Vec<EvidenceRef>,
}
```

An important detail from HEELO: a component may participate and send information without changing its own artifact.

### **7.5 Directed collaboration**

Messages should be sent directly to affected components.

Example:

```
models/user.rs
    |
    | Changes user_id from i64 to ULID
    |
    +----> api/users.rs
    |
    +----> services/auth.rs
    |
    +----> tests/user.rs
    |
    +----> migrations/
```

Messages can describe:

- Interface changes.
- Dependency changes.
- New or removed fields.
- Representation changes.
- Required behavior changes.
- Testing requirements.

The receiving component gets the message verbatim in its communication context. Do not have a central LLM rewrite every message before delivery.

Communication should be interleaved with local modification so a component can revise its own work after receiving a requirement during the same round.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **7.6 Execution environment**

After collaboration, apply the component edits to a working repository snapshot and run:

- Shell commands.
- Build commands.
- Tests.
- Linters.
- Reproduction scripts.
- Runtime checks.

Record stdout, stderr, exit codes, build status, test results, exceptions, logs, and stack traces.

The repository's held-out evaluation tests must remain unavailable to the agent during task execution if the benchmark requires that separation.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **7.7 Bug diagnosis and selective revision**

A diagnosis model receives:

- Original issue.
- Activation plan.
- Modified repository.
- Execution evidence.

It returns:

\\[ \phi=(e,c,u) \\]

where \\(e\\) is the observed failure, \\(c\\) is the suspected cause and implicated components, and \\(u\\) is revision guidance.

The diagnosis model does not modify files. It cannot override failed compilation or task-visible tests.

The next activation round:

- Preserves modifications not contradicted by evidence.
- Updates objectives.
- Removes no-longer-relevant components.
- Activates newly implicated components.
- Repeats execution and diagnosis.

This is the HERMES mechanism that distinguishes DevFrame from a conventional multi-agent coding system.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **7.8 Rust-specific implementation concerns**

Use a transactional repository workspace:

- Every round starts from a known snapshot.
- Component modifications are staged.
- Conflicting modifications are detected.
- The integration layer applies changes.
- Build and tests run against the integrated snapshot.
- Successful artifacts are committed as a new version.

Avoid allowing multiple DevFrames to write concurrently to the same file. Use per-component locks or explicit conflict resolution.

## **8.&#x20;**`NavigationFrame`**&#x20;— need-conditioned search over large information spaces**

Paper implementation: ANTMAN

**Purpose:** Search large information spaces efficiently by activating workers only for unresolved information needs.

A NavigationFrame is not simply a search tool or a general-purpose web agent. It is a scope-specialized worker that searches a bounded territory of a larger information space.

The family has three central structures:

1. A static substrate map.
2. A revisable Need Graph.
3. Need-conditioned routing and recovery.

The key idea is that the information space may grow dramatically while the number of facts needed to answer a particular question stays small. The number of activated workers should therefore follow the unresolved needs, not the size of the corpus.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **8.1 Static substrate map**

First partition the searchable information space into territories:

\\[ \mathcal T=P(\mathcal I)=\\{\tau_1,\ldots,\tau_M\\} \\]

Each territory gets a WorkerCard describing its scope and contents.

```
pub struct Territory {
    pub id: TerritoryId,
    pub scope: TerritoryScope,
    pub resource: InformationResource,
    pub index: TerritoryIndex,
}

pub struct WorkerCard {
    pub territory_id: TerritoryId,
    pub description: String,
    pub content_types: Vec<String>,
    pub topics: Vec<String>,
    pub searchable_entities: Vec<String>,
}
```

A territory can represent:

- A document collection.
- A repository subtree.
- A database region.
- A collection of technical specifications.
- A particular knowledge domain.
- A section of a large web corpus.

The partition should be deterministic and remain fixed during a query. Workers share the same basic search and inspection interface; they differ by the territory they own.

### **8.2 Worker interface**

```
#[async_trait]
pub trait NavigationWorker: Send + Sync {
    async fn search(
        &self,
        need: InformationNeed,
        territory: TerritoryId,
    ) -> Result<WorkerReport, NavigationError>;
}
```

The worker returns:

```
pub struct WorkerReport {
    pub evidence: Vec<SourceEvidence>,
    pub progress: ProgressState,
    pub uncertainty: Vec<String>,
    pub suggested_needs: Vec<InformationNeed>,
}
```

The worker should search only its assigned territory. It may identify missing evidence or propose additional needs, but global coordination remains the responsibility of the Need Graph.

### **8.3 Need Graph**

Represent the user's request as a set of unresolved information requirements:

\\[ G_t=(N_t,\Delta_t) \\]

Each need contains:

- Resolution status.
- Accumulated evidence.
- Attempt history.
- Progress state.
- Dependencies on other needs.

```
pub struct InformationNeed {
    pub id: NeedId,
    pub description: String,
    pub status: NeedStatus,
    pub evidence: Vec<EvidenceRef>,
    pub attempts: Vec<NeedAttempt>,
    pub progress: ProgressState,
    pub dependencies: Vec<NeedId>,
}

pub enum NeedStatus {
    Unresolved,
    Partial,
    Resolved,
}
```

### **8.4 Revising the Need Graph**

After each worker report, update the graph.

The update can:

- Resolve a need.
- Leave it unresolved.
- Refine a partial need into a more specific need.
- Add new needs revealed by evidence.
- Add dependencies.
- Merge overlapping needs.
- Remove redundant needs.

Evidence selection should retain material relevant to the query and discard redundant or unsupported content.

For example, a question about which API callers need a timeout update might initially produce one need for the API definition. Inspecting that definition may reveal separate needs for callers, configuration, and tests.

### **8.5 Routing**

At each step:

\\[ n_t=\operatorname{Select}(G_t) \\]

\\[ i_t=\operatorname{Route}(n_t,G_t,\mathcal C) \\]

\\[ r_t=\operatorname{Exec}(w\_{i_t},n_t,\tau\_{i_t}) \\]

The routing procedure has two stages:

**Stage 1: Non-LLM retrieval**

Rank WorkerCards using:

- Sparse lexical matching.
- Exact-term matching.
- Dense semantic matching.
- Reciprocal-rank fusion.

Return a bounded candidate set.

**Stage 2: Coordinator decision**

An LLM selects the best territory, considering the need's dependencies and the current Need Graph.

This keeps the retrieval operation efficient while allowing the coordinator to reason about which need should be handled next.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **8.6 Recovery**

If repeated attempts produce no progress, invoke recovery:

```
pub enum RecoveryAction {
    Reframe(InformationNeed),
    Reroute(TerritoryId),
    Fallback(FallbackStrategy),
}
```

The worker and static territory map remain unchanged. It is the unresolved need that changes or moves.

### **8.7 Evidence synthesis**

When the required needs are resolved, synthesize the answer from the evidence attached to those resolved needs.

Do not simply concatenate worker reports. The synthesis step should check:

- Which evidence supports each required answer element.
- Whether all dependencies have been satisfied.
- Whether evidence conflicts.
- Whether any need remains unresolved.
- Whether the answer's confidence is justified by its sources.

### **8.8 Scaling and budgets**

Enforce:

- A maximum number of routing attempts per need.
- A total worker-call budget.
- A per-worker action budget.
- A maximum territory size or search depth where appropriate.
- A limit on unresolved need expansion.

This makes coordination demand-driven instead of activating every worker as the information space grows.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **9.&#x20;**`HarnessFrame`**&#x20;— reusable control operations for task-specific harnesses**

Paper implementation: STITCH

**Purpose:** Build task-specific agent harnesses by composing previously implemented and validated control operations.

This is distinct from the other seven families. HarnessFrame does not primarily own a domain resource such as a tool, source, proof method, or repository component. It owns a reusable operation that changes how an actor interacts with its environment.

Examples from the paper include:

- `State Guard`: protects source files from accidental modification.
- `Check Replay`: supports replay of checks.
- `First-Failure Localizer`: identifies the first failing operation.
- `Contract-Case Explorer`: explores contract cases.
- `Discriminating-Oracle Runner`: runs checks that distinguish competing hypotheses.
- `Domain-Trace Template`: supplies domain-specific tracing.
- `Environment-Capability Runner`: checks or exercises environment capabilities.

The important distinction is that these operations are implemented and validated during development, then selected and composed at task time. The system should not generate arbitrary harness control code for every task.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **9.1 HarnessFrame resource model**

```
pub struct HarnessResource {
    pub operation: HarnessOperation,
    pub scope: ApplicationScope,
    pub contract: CompositionContract,
    pub implementation: ImplementationRef,
    pub tests: Vec<HarnessTest>,
    pub validation: ValidationRecord,
}

pub struct ApplicationScope {
    pub positive_conditions: Vec<String>,
    pub exclusion_conditions: Vec<String>,
    pub expected_effects: Vec<String>,
}

pub struct CompositionContract {
    pub inputs: Vec<ContractField>,
    pub outputs: Vec<ContractField>,
    pub environment_setup: Vec<SetupRequirement>,
    pub dependencies: Vec<HarnessDependency>,
}
```

Every HarnessFrame needs two things:

**Application scope:** When is this operation useful, and when might its overhead or behavior be harmful?

**Composition contract:** What does it consume, what does it produce, what environment setup does it need, and which other operations must run before or after it?

These contracts guide selection and compilation.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **9.2 Harness library development**

The library should grow from recurring failures in actual agent trajectories.

Implement an offline development pipeline:

1. Run an actor using a baseline harness on development tasks.
2. Collect failed trajectories.
3. Group recurring failures into deficiencies.
4. Propose a control mechanism to address a deficiency.
5. Implement the mechanism as a deterministic or otherwise validated operation.
6. Write mechanism tests.
7. Run matched development tasks with and without the candidate.
8. Admit the candidate only if it improves task success and passes its tests.
9. Assign an application scope and composition contract.

A HarnessFrame should not enter the library just because it seems useful. It needs both behavioral tests and evidence that it improves outcomes in its intended application scope.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **9.3 Task-specific composition**

Before the actor starts, a composer reads:

- Task requirements.
- Execution specification.
- Step budget.
- Default harness workflow.
- Available HarnessFrame interfaces.

It produces a composition intent. A deterministic compiler turns that intent into an executable graph.

This is an important division of responsibility:

- The model chooses which mechanisms appear useful.
- The compiler checks contracts and wires the actual control flow.
- The actor executes under the compiled harness.

### **9.4 Harness graph**

```
pub struct HarnessGraph {
    pub nodes: Vec<HarnessNode>,
    pub edges: Vec<HarnessEdge>,
    pub entry: NodeId,
    pub termination: NodeId,
}

pub struct HarnessNode {
    pub id: NodeId,
    pub primitive_id: PrimitiveId,
    pub operation: String,
    pub configuration: serde_json::Value,
}

pub enum HarnessEdgeCondition {
    Always,
    OnSuccess,
    OnFailure,
    Predicate(PredicateRef),
}
```

Edges describe execution order and conditional branches. Operations communicate through shared execution state, which holds interaction history and intermediate results.

### **9.5 Deterministic compiler**

Implement a compiler with these stages:

**1. Resolve operations**

Check that every selected primitive exists and is compatible with the target environment.

**2. Validate contracts**

Check required inputs, outputs, environment setup, and dependencies.

**3. Wire graph**

Construct execution edges and conditional branches.

**4. Check control flow**

Verify:

- All nodes are reachable where required.
- Termination is reachable.
- No unsupported operation exists.
- No unbounded loop exists.
- Dependencies are satisfied.
- Every branch has a valid continuation or termination.

**5. Produce executable harness**

Compile the graph into a typed Rust execution plan.

**6. Validate execution plan**

Run structural validation before starting the actor.

If compilation fails, the composition intent can be revised within a bounded number of attempts. If it still fails, use the default seed harness rather than running invalid control code.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



### **9.6 Example: State Guard**

A State Guard protects files that the actor needs to preserve.

Its contract might be:

```
pub struct StateGuardConfig {
    pub protected_paths: Vec<PathBuf>,
    pub permitted_output_paths: Vec<PathBuf>,
}

pub struct StateGuardResult {
    pub integrity_ok: bool,
    pub changed_paths: Vec<PathBuf>,
    pub restored_paths: Vec<PathBuf>,
}
```

Its control flow:

```
Before actor action:
    Snapshot protected files

After actor action:
    Check original files

If protected files changed:
    Restore originals
    Report changed paths to actor

Before termination:
    Run final integrity check
```

The scope should select it when source files are irreplaceable, actions could plausibly modify them, and outputs can be placed elsewhere. It should not be applied when the task requires modifying those files in place.

This is the type of precise scope/contract relationship that makes HarnessFrame useful.

### **9.7 Runtime isolation**

Harness operations should run outside the actor's ordinary control of the environment where necessary. The actor should not be able to disable a required State Guard simply by editing a script or ignoring an instruction.

The compiler should produce a control plan that the runtime enforces, not merely a prompt telling the actor to behave in a particular way.

### **9.8 Acceptance criteria**

A HarnessFrame should be admitted only if:

- Its operation is implemented.
- Its behavioral tests pass.
- Its scope is documented.
- Its composition contract is complete.
- It improves task outcomes on matched development runs.
- It does not introduce unbounded loops or unreachable termination.
- Its compiled execution plan passes structural validation.

## **10. How the eight Frames should interact**

The families should not be forced into a single common execution pattern. Their interfaces should be compatible, but their domain-specific behavior should remain distinct.

Consider an agent asked to build a software integration that consumes an API, applies a mathematical calculation, documents the result, and tests the implementation.

**Task request**

Acceptance criteria, constraints, target repository

**ToolFrame**

API operations and argument resolution

**MathFrame**

Select and apply formal method

**KnowledgeFrame**

Documentation and source-grounded facts

**CodeFrame**

Adapt reusable integration components

**DevFrame**

Repository-local modifications and cross-component requirements

**HarnessFrame**

Protect files, run checks, control execution

**AgentFrame**

Review, selection, and planning patterns

**Verification and revision**

Builds, tests, proof checking, evidence, diagnosis

NavigationFrame is particularly useful when the task requires discovering information across large repositories, documentation, or external sources. It can identify and resolve information needs before the other families consume the resulting evidence.

The diagram is illustrative, not a prescribed HEELO workflow. The task should activate only the Frames it needs. The paper's experiments emphasize task-conditioned activation and show that excessive activation can actually reduce performance.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



## **11. Cross-family interfaces and boundaries**

The most important implementation rule is to avoid turning the shared primitive interface into a lowest-common-denominator abstraction that strips away the capabilities of each family.

I recommend the following division:

| Concern                         | Owner                                  |
| ------------------------------- | -------------------------------------- |
| Discovering primitives          | Registry and family-specific discovery |
| Determining applicability       | Primitive assessment                   |
| Applying a resource             | Its owning Frame                       |
| Passing results                 | Common result channel                  |
| Passing requirements            | Directed message bus                   |
| Coordinating repository changes | DevFrame coordinator                   |
| Resolving information gaps      | NavigationFrame coordinator            |
| Selecting proof methods         | MathFrame selector                     |
| Composing latent operators      | AgentFrame Organizer                   |
| Compiling control mechanisms    | HarnessFrame compiler                  |
| Checking task success           | Independent verification engine        |
| Publishing reusable resources   | Validation and library service         |

In particular:

- A ToolFrame should not decide which other tools to invoke.
- A CodeFrame should not modify sibling components directly.
- A DevFrame should not rewrite the repository-level plan.
- A NavigationFrame worker should not manage global information needs.
- A MathFrame method should not claim a proof succeeded without Lean verification.
- A HarnessFrame should not accept arbitrary unvalidated control code.
- An AgentFrame should not assume all models support latent cache exchange.

These boundaries preserve the resource ownership and family-specific execution models described by HEELO.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+4



## **12. Recommended implementation order**

I would not implement all eight families in parallel. Some provide infrastructure required by the others, and some have substantially higher engineering costs.

1. **Foundation: primitive core and registry**

   Build identity, descriptors, resource references, versioning, model interface, storage, messaging, and evidence contracts.

   Deliverable: a working primitive can be registered, discovered, loaded, invoked, and versioned.
2. **ToolFrame**

   This is the simplest complete demonstration of resident competence: schema interpretation, typed argument grounding, execution, and structured results.

   Deliverable: natural-language invocation of real tools with deterministic validation.
3. **DevFrame**

   Build repository indexing, component ownership, local modification, directed messages, execution, and diagnosis.

   Deliverable: multiple component-local agents can coordinate a repository change.
4. **CodeFrame**

   Add repository mining, component boundaries, dependency closure, carried tests, adaptation, and compatibility matching.

   Deliverable: reusable code can be adapted into an existing repository rather than merely retrieved.
5. **KnowledgeFrame**

   Build source models, citations, grounded reconstruction, preservation checks, and task-conditioned activation.

   Deliverable: authoritative sources produce persistent, reusable, auditable knowledge.
6. **NavigationFrame**

   Add territory partitioning, WorkerCards, Need Graphs, retrieval routing, and recovery.

   Deliverable: large information spaces can be searched in response to evolving information needs.
7. **MathFrame**

   Build Method Contracts, self-advertisement, commitment gating, ranking, Lean integration, and proof repair.

   Deliverable: proof methods can be selected and instantiated based on their formal applicability.
8. **HarnessFrame**

   Build operation scopes, composition contracts, deterministic compilation, control-flow validation, and development-time admission.

   Deliverable: validated control operations can be composed into task-specific execution harnesses.
9. **AgentFrame**

   First implement text-based reusable patterns, then add a shared-model KV-cache backend.

   Deliverable: reusable latent multi-agent computation operators with a compatible inference backend.

AgentFrame comes last because genuine KV-cache communication requires inference-backend control that the other families do not need. You can still implement and use its text-based patterns earlier.

## **13. Suggested repository structure**

A more complete Rust workspace could look like this:

```
heelo-rs/
├── Cargo.toml
├── crates/
│   ├── primitive-core/
│   ├── primitive-registry/
│   ├── primitive-storage/
│   ├── primitive-messaging/
│   ├── primitive-model/
│   ├── primitive-evidence/
│   ├── primitive-validation/
│   │
│   ├── tool-frame/
│   │   ├── schema/
│   │   ├── resolver/
│   │   ├── executor/
│   │   ├── sessions/
│   │   └── heart/
│   │
│   ├── code-frame/
│   │   ├── mining/
│   │   ├── components/
│   │   ├── adaptation/
│   │   ├── matching/
│   │   └── tests/
│   │
│   ├── math-frame/
│   │   ├── contracts/
│   │   ├── advertisement/
│   │   ├── ranking/
│   │   ├── lean/
│   │   └── repair/
│   │
│   ├── knowledge-frame/
│   │   ├── source/
│   │   ├── modeling/
│   │   ├── grounding/
│   │   ├── learning/
│   │   └── activation/
│   │
│   ├── agent-frame/
│   │   ├── patterns/
│   │   ├── organizer/
│   │   ├── knowledge-pool/
│   │   ├── latent/
│   │   └── cache-backend/
│   │
│   ├── dev-frame/
│   │   ├── repository/
│   │   ├── indexing/
│   │   ├── activation/
│   │   ├── collaboration/
│   │   └── diagnosis/
│   │
│   ├── navigation-frame/
│   │   ├── territories/
│   │   ├── worker-cards/
│   │   ├── need-graph/
│   │   ├── routing/
│   │   └── recovery/
│   │
│   └── harness-frame/
│       ├── operations/
│       ├── scopes/
│       ├── contracts/
│       ├── composer/
│       ├── compiler/
│       └── validation/
│
├── runtime/
│   ├── execution/
│   ├── composition/
│   ├── verification/
│   ├── revision/
│   └── workspace/
│
└── tests/
    ├── tool-frame/
    ├── code-frame/
    ├── math-frame/
    ├── knowledge-frame/
    ├── agent-frame/
    ├── dev-frame/
    ├── navigation-frame/
    └── harness-frame/
```

## **14. Final design recommendations**

There are four architectural decisions I would consider especially important.

**First: Keep resource ownership inside each Frame.** A primitive should not be a thin wrapper around a resource that the central agent still has to understand. Its resident competence, contracts, and adaptation logic should travel with the resource.

**Second: Do not unify the eight families' internal algorithms.** Unify identity, discovery, invocation, evidence, versioning, and messaging. Preserve the different algorithms for tool argument grounding, code adaptation, formal method selection, source learning, latent coordination, repository modification, information-need routing, and harness compilation.

**Third: Treat validation as a first-class lifecycle.** A task can succeed without producing a reusable primitive. A primitive can be useful on one task without being sufficiently reliable for the library. Require independent validation before publishing or upgrading library resources.

**Fourth: Build the families as independently deployable Rust components.** Some should be local libraries, some asynchronous services, and some external execution backends. MathFrame can supervise Lean; ToolFrame can invoke remote APIs; AgentFrame can use a specialized inference server. They should not all need to run in the same process.

The HEELO paper provides the family-specific methods, but it does not prescribe Rust crate boundaries, storage engines, exact serialization formats, or a universal scheduler. Those are implementation decisions. The architecture above keeps the paper's essential distinctions while giving each family a practical Rust implementation path.

### **Primary source**

Jin et al., *The Last Mile to the Real World: Agent-Native Primitives as Reusable Building Blocks for Solving Real-World Tasks*, especially Appendix B, which contains the detailed implementations of all eight families.

[Read the HEELO paper](https://arxiv.org/html/2611.07461?utm_source=chatgpt.com).
