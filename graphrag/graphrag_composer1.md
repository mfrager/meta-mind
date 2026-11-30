# **A compact Rust framework for implementing multiple RAG architectures**

I would design this as a **small set of orthogonal interfaces with composable retrieval pipelines**, rather than one trait per RAG implementation.

The goal is to reproduce the distinctive algorithms of TrustGraph, HippoRAG 2, KAG, LightRAG, Microsoft GraphRAG, G-Retriever, KG²RAG and RAPTOR without baking any one architecture into the framework.

The key design principle:

**Separate the knowledge representation, retrieval algorithm, context construction, reasoning, and generation.**

This allows:

- HippoRAG to use PPR without requiring an LLM-based retriever.
- G-Retriever to use PCST without requiring a particular graph database.
- KAG to use symbolic reasoning without requiring a specific ontology implementation.
- Microsoft GraphRAG to use hierarchical community summaries.
- RAPTOR to use trees without pretending that they are graphs.
- TrustGraph to use RDF labels, named graphs and provenance.
- LightRAG to combine low-level and high-level retrieval.

I would call the framework `rag-core`.

## **1. Architecture**

**Application / Agent**

Question, conversation, user context

**RAG Orchestrator**

Composable stages, execution state, budgets, tracing

**Retrieval**

Vector, graph traversal, PPR, PCST, SPARQL, hierarchy

**Reasoning**

Ontology, logical forms, rules, symbolic closure

**Ranking**

Cross-encoder, scoring, relevance propagation

**Organization**

Subgraphs, communities, chunks, trees

**Evidence / Context Builder**

Identity, provenance, text rendering, token budget

**Generator / Answer Validator**

LLM, structured answer, citations, verification

The architecture has six conceptual subsystems:

1. Knowledge
2. Indexing
3. Retrieval
4. Reasoning
5. Context
6. Generation

They should not be implemented as six mandatory traits in a fixed inheritance hierarchy. They are independently replaceable capabilities.

## **2. The universal data model**

The most important design decision is to avoid making `Graph` the universal data structure.

RAG systems operate on several fundamentally different structures:

- RDF graphs
- Property graphs
- Document/chunk collections
- Trees
- Communities
- Tables
- Logical expressions
- Connected subgraphs

The framework should support all of them without requiring artificial conversion into triples.

I would use a common evidence model with typed structural payloads.

### **Core types**

```
pub type Id = String;
pub type Score = f32;
pub type TokenCount = u32;

pub struct Query {
    pub id: Id,
    pub text: String,
    pub constraints: QueryConstraints,
    pub intent: Option<QueryIntent>,
}

pub struct QueryConstraints {
    pub max_tokens: Option<TokenCount>,
    pub max_results: Option<usize>,
    pub languages: Vec<String>,
    pub filters: Vec<Filter>,
}

pub enum QueryIntent {
    Local,
    MultiHop,
    Global,
    Analytical,
    Logical,
    Comparative,
    Exploratory,
}

pub struct Candidate {
    pub id: Id,
    pub score: Score,
    pub kind: CandidateKind,
    pub source: Option<Id>,
}

pub enum CandidateKind {
    Node,
    Edge,
    Chunk,
    Document,
    Community,
    TreeNode,
    Record,
    LogicalFact,
}
```

The universal retrieval output is an `EvidenceSet`.

```
pub struct EvidenceSet {
    pub items: Vec<Evidence>,
    pub relations: Vec<EvidenceRelation>,
    pub metadata: Metadata,
}

pub struct Evidence {
    pub id: Id,
    pub content: EvidenceContent,
    pub score: Option<Score>,
    pub provenance: Vec<Provenance>,
    pub metadata: Metadata,
}

pub enum EvidenceContent {
    Text(String),
    Triple(Triple),
    Record(Record),
    TreeNode(TreeNode),
    LogicalForm(LogicalForm),
    Summary(String),
}

pub struct EvidenceRelation {
    pub source: Id,
    pub target: Id,
    pub relation: RelationKind,
}

pub enum RelationKind {
    Supports,
    DerivedFrom,
    ConnectedTo,
    Contains,
    Summarizes,
    Contradicts,
}
```

This model is intentionally not an RDF model.

`Triple` should preserve RDF semantics when the source is RDF, while `TreeNode` should preserve the hierarchy when the source is RAPTOR.

The `EvidenceRelation` layer is for relationships between retrieved evidence items, not a replacement for the original knowledge graph.

### **RDF types**

Keep RDF as a separate domain-specific representation.

```
pub struct Triple {
    pub subject: Term,
    pub predicate: Term,
    pub object: Term,
    pub graph: Option<Term>,
}

pub enum Term {
    Iri(String),
    BlankNode(String),
    Literal {
        value: String,
        datatype: Option<String>,
        language: Option<String>,
    },
}

pub struct Provenance {
    pub source_id: Id,
    pub document_uri: Option<String>,
    pub location: Option<String>,
    pub derived_from: Vec<Id>,
}
```

For an RDF-first implementation, I would also retain the original graph identifier and source statement identity. Do not rely on a hash of the rendered triple as the permanent identity: two identical triples can have different provenance or occur in different named graphs.

## **3. The essential abstract interfaces**

I would use eight primary traits. Everything else should be an optional capability or a concrete implementation.

### **3.1 KnowledgeStore**

Provides access to the underlying knowledge structures.

```
#[async_trait]
pub trait KnowledgeStore: Send + Sync {
    async fn get(
        &self,
        id: &Id,
    ) -> Result<Option<KnowledgeObject>>;

    async fn query(
        &self,
        query: StoreQuery,
    ) -> Result<Vec<KnowledgeObject>>;

    async fn put(
        &self,
        objects: Vec<KnowledgeObject>,
    ) -> Result<()>;
}
```

`KnowledgeObject` is a tagged representation:

```
pub enum KnowledgeObject {
    Node(Node),
    Edge(Edge),
    Chunk(Chunk),
    Document(Document),
    Community(Community),
    TreeNode(TreeNode),
    Record(Record),
    Fact(Fact),
}
```

You do not need every store to implement every object type. A capability declaration can specify which structures it supports.

For RDF, implement an `RdfStore` that additionally exposes:

```
#[async_trait]
pub trait RdfStore: KnowledgeStore {
    async fn triples(
        &self,
        pattern: TriplePattern,
        limit: usize,
    ) -> Result<Vec<Triple>>;

    async fn sparql(
        &self,
        query: &str,
    ) -> Result<QueryResult>;
}
```

This keeps SPARQL and RDF-specific functionality out of the general interface.

### **3.2 Indexer**

Handles ingestion and index construction.

```
#[async_trait]
pub trait Indexer: Send + Sync {
    async fn index(
        &self,
        input: IndexInput,
        ctx: &IndexContext,
    ) -> Result<IndexOutput>;

    async fn update(
        &self,
        change: IndexChange,
        ctx: &IndexContext,
    ) -> Result<IndexOutput>;

    async fn delete(
        &self,
        id: &Id,
        ctx: &IndexContext,
    ) -> Result<()>;
}
```

The indexer can perform:

- Entity extraction.
- Relationship extraction.
- Embedding generation.
- Community construction.
- Hierarchical clustering.
- Graph construction.
- Chunk linking.
- Ontology alignment.

These are implementation choices, not mandatory operations.

For example, RAPTOR's indexer creates a hierarchy. HippoRAG's indexer creates an associative knowledge graph. Microsoft's GraphRAG indexer creates graph communities and summaries.

### **3.3 Retriever**

This is the central interface.

```
#[async_trait]
pub trait Retriever: Send + Sync {
    async fn retrieve(
        &self,
        query: &Query,
        ctx: &RetrievalContext,
    ) -> Result<EvidenceSet>;
}
```

A retriever can be implemented as:

- Vector search.
- RDF/SPARQL.
- Graph traversal.
- PPR.
- PCST.
- Community search.
- Tree search.
- Hybrid retrieval.

The important point is that the retriever returns evidence, not a finished LLM prompt.

### **3.4 Ranker**

Ranking should be independently composable.

```
#[async_trait]
pub trait Ranker: Send + Sync {
    async fn rank(
        &self,
        query: &Query,
        evidence: EvidenceSet,
        ctx: &RetrievalContext,
    ) -> Result<EvidenceSet>;
}
```

Possible implementations:

| Ranker            | Use                               |
| ----------------- | --------------------------------- |
| Vector similarity | Semantic relevance                |
| Cross-encoder     | Pairwise query/evidence relevance |
| PPR               | Graph relevance propagation       |
| BM25              | Lexical relevance                 |
| Learned scorer    | Neural relevance                  |
| Rule-based        | Ontology and domain constraints   |
| Fusion            | Combine multiple ranking signals  |

One important detail: PPR is technically both a retrieval mechanism and a ranking algorithm, depending on whether its output is used to generate candidates or score already-retrieved candidates. The framework should allow either.

### **3.5 Reasoner**

The reasoner operates on structured evidence and can produce new facts or constraints.

```
#[async_trait]
pub trait Reasoner: Send + Sync {
    async fn reason(
        &self,
        query: &Query,
        evidence: EvidenceSet,
        ctx: &ReasoningContext,
    ) -> Result<ReasoningOutput>;
}

pub struct ReasoningOutput {
    pub evidence: EvidenceSet,
    pub derived_facts: Vec<Fact>,
    pub unresolved: Vec<LogicalForm>,
    pub explanations: Vec<Explanation>,
}
```

Implementations:

- RDF/OWL entailment.
- Datalog.
- Description logic.
- Rule engines.
- SQL execution.
- Logical-form execution.
- Temporal reasoning.
- LLM-assisted reasoning.

Crucially, the reasoner should identify which facts are asserted and which are derived. A derived fact must retain the supporting facts and inference rule.

### **3.6 Organizer**

This interface handles graph and document structure selection.

```
#[async_trait]
pub trait Organizer: Send + Sync {
    async fn organize(
        &self,
        query: &Query,
        evidence: EvidenceSet,
        ctx: &RetrievalContext,
    ) -> Result<EvidenceSet>;
}
```

Examples:

- PCST subgraph extraction.
- Connected component construction.
- Community grouping.
- RAPTOR tree selection.
- Chunk ordering.
- Evidence path construction.

Why separate it from `Ranker`?

Because ranking determines which evidence is relevant; organizing determines how evidence fits together.

A set of individually high-scoring nodes may not form a coherent answer. G-Retriever is a particularly good example.

### **3.7 ContextRenderer**

This is a critical interface for your question about TrustGraph's RDF-to-text transformation.

It converts structured evidence into a representation suitable for an LLM.

```
#[async_trait]
pub trait ContextRenderer: Send + Sync {
    async fn render(
        &self,
        evidence: &EvidenceSet,
        ctx: &RenderContext,
    ) -> Result<RenderedContext>;
}

pub struct RenderedContext {
    pub content: String,
    pub token_count: TokenCount,
    pub citations: Vec<Citation>,
    pub evidence_ids: Vec<Id>,
}
```

Different renderers:

| Renderer              | Output                       |
| --------------------- | ---------------------------- |
| RDF renderer          | Subject / predicate / object |
| Labeled-edge renderer | Human-readable relationships |
| JSON renderer         | Structured JSON              |
| Table renderer        | Rows and columns             |
| Tree renderer         | Hierarchical text            |
| Community renderer    | Summaries by community       |
| Chunk renderer        | Original document text       |
| Logical renderer      | Rules and derived facts      |

I would make rendering a first-class extension point rather than burying it in retrieval.

### **3.8 Generator**

Finally, generation.

```
#[async_trait]
pub trait Generator: Send + Sync {
    async fn generate(
        &self,
        query: &Query,
        context: &RenderedContext,
        ctx: &GenerationContext,
    ) -> Result<GenerationOutput>;
}

pub struct GenerationOutput {
    pub answer: String,
    pub citations: Vec<Citation>,
    pub usage: TokenUsage,
    pub metadata: Metadata,
}
```

This supports normal LLM generation, structured JSON responses, constrained decoding, and deterministic answer generation.

## **4. A small number of supporting interfaces**

The eight main traits are sufficient for the architecture. I would add three optional capabilities, rather than making every implementation depend on them.

**Embedding**

```
#[async_trait]
pub trait Embedder: Send + Sync {
    async fn embed(&self, inputs: &[String]) -> Result<Vec<Vec<f32>>>;
}
```

**LLM**

```
#[async_trait]
pub trait LanguageModel: Send + Sync {
    async fn complete(
        &self,
        request: CompletionRequest,
    ) -> Result<Completion>;
}
```

**Tokenization**

```
pub trait Tokenizer: Send + Sync {
    fn count(&self, text: &str) -> TokenCount;
}
```

I would not create separate traits for every model family, vector database, graph database, reranker, or reasoning engine. Those should be adapters implementing these interfaces.

## **5. The execution pipeline**

A RAG implementation should be defined as an ordered composition of stages.

```
pub enum Stage {
    Retrieve(RetrieverId),
    Rank(RankerId),
    Organize(OrganizerId),
    Reason(ReasonerId),
    Render(RendererId),
    Generate(GeneratorId),
}
```

The execution engine:

```
pub struct RagPipeline {
    pub stages: Vec<Stage>,
    pub registry: ComponentRegistry,
}

impl RagPipeline {
    pub async fn execute(
        &self,
        query: Query,
        ctx: &ExecutionContext,
    ) -> Result<GenerationOutput> {
        // Resolve each stage from registry.
        // Pass the output of one stage to the next.
        // Track budgets, provenance and execution state.
        todo!()
    }
}
```

The actual framework should use typed stage inputs and outputs rather than a single untyped `EvidenceSet` for every operation.

For example:

```
pub enum StageInput {
    Query(Query),
    Evidence(EvidenceSet),
    Rendered(RenderedContext),
    Reasoning(ReasoningOutput),
}

pub enum StageOutput {
    Evidence(EvidenceSet),
    Reasoning(ReasoningOutput),
    Rendered(RenderedContext),
    Generated(GenerationOutput),
}
```

The orchestrator checks that the selected components accept the previous stage's output.

This makes it possible to define a pipeline declaratively while still retaining compile-time type safety inside individual implementations.

## **6. Implementing each research architecture using these interfaces**

The framework should not have a `HippoRag`, `MicrosoftRag`, or `TrustGraphRag` trait.

Instead, each architecture is a particular composition of components.

Here is how I would represent them.

### **TrustGraph**

Semantic graph traversal

```
let trustgraph = RagPipeline::new()
    .retrieve(EntityVectorSearch)
    .retrieve(GraphTraversal)
    .rank(CrossEncoder)
    .render(LabeledRdfRenderer)
    .generate(AnswerLlm);
```

Component responsibilities:

| Component         | Implementation       |
| ----------------- | -------------------- |
| Entity lookup     | Vector Retriever     |
| Graph expansion   | RDF Graph Retriever  |
| Edge selection    | Cross-encoder Ranker |
| URI/label mapping | RDF Context Renderer |
| Provenance        | Evidence metadata    |
| Answer            | LLM Generator        |

The real implementation should permit edge selection at each traversal hop, rather than requiring all graph expansion to finish before ranking.

### **HippoRAG 2**

Associative retrieval

```
let hipporag = RagPipeline::new()
    .retrieve(EntitySeedSearch)
    .retrieve(PprRetriever)
    .rank(PassageRanker)
    .render(PassageRenderer)
    .generate(AnswerLlm);
```

The distinctive component is `PprRetriever`.

Its interface should accept:

```
pub struct PprConfig {
    pub damping: f32,
    pub max_iterations: usize,
    pub tolerance: f32,
    pub top_k: usize,
}
```

The PPR implementation should be independent of the LLM and should support weighted and directed graphs.

For HippoRAG 2 specifically, reproduce its graph construction, passage integration and retrieval scoring rather than assuming that generic PPR alone reproduces the paper.

### **KAG**

Logical and hybrid retrieval

```
let kag = RagPipeline::new()
    .retrieve(HybridRetriever)
    .reason(LogicalFormReasoner)
    .reason(KnowledgeGraphReasoner)
    .organize(EvidenceOrganizer)
    .render(StructuredKnowledgeRenderer)
    .generate(AnswerLlm);
```

The key addition is the ability to represent logical operations independently of text:

```
pub enum LogicalForm {
    And(Vec<LogicalForm>),
    Or(Vec<LogicalForm>),
    Not(Box<LogicalForm>),

    Exists {
        variable: String,
        condition: Box<LogicalForm>,
    },

    TriplePattern(TriplePattern),

    Compare {
        left: Box<LogicalForm>,
        op: CompareOp,
        right: Box<LogicalForm>,
    },
}
```

This lets the framework represent and execute structured queries instead of asking an LLM to reason over a large collection of textual triples.

### **LightRAG**

Dual-level retrieval

```
let lightrag = RagPipeline::new()
    .retrieve(LowLevelEntityRetriever)
    .retrieve(HighLevelConceptRetriever)
    .retrieve(RelationExpansion)
    .rank(FusionRanker)
    .render(GraphContextRenderer)
    .generate(AnswerLlm);
```

The important capability is retrieval from two distinct levels of the knowledge graph.

I would support weighted fusion:

```
pub struct FusionConfig {
    pub strategies: Vec<WeightedRetriever>,
    pub method: FusionMethod,
}

pub enum FusionMethod {
    WeightedScore,
    ReciprocalRank,
    MaxScore,
}
```

### **Microsoft GraphRAG**

Community-based global retrieval

```
let microsoft = RagPipeline::new()
    .retrieve(CommunityRetriever)
    .retrieve(CommunitySummaryRetriever)
    .rank(CommunityRanker)
    .organize(MapReduceOrganizer)
    .render(CommunityRenderer)
    .generate(AnswerLlm);
```

Its ingestion pipeline needs additional components:

```
let indexer = IndexPipeline::new()
    .extract(EntityExtractor)
    .extract(RelationshipExtractor)
    .organize(LeidenCommunityDetector)
    .summarize(CommunitySummarizer)
    .store(KnowledgeStore);
```

The important distinction is that community detection and community summarization are indexing operations, not necessarily query-time operations.

### **G-Retriever**

Optimization-based subgraph selection

```
let gretriever = RagPipeline::new()
    .retrieve(NodeCandidateRetriever)
    .organize(PcstOptimizer)
    .render(GraphTextRenderer)
    .generate(AnswerLlm);
```

The PCST component:

```
pub struct PcstConfig {
    pub node_prize_weight: f32,
    pub edge_cost_weight: f32,
    pub max_nodes: usize,
    pub max_edges: usize,
}
```

Its algorithm should be a generic graph optimizer, not coupled to an RDF implementation.

### **KG²RAG**

Graph-guided chunk expansion

```
let kg2rag = RagPipeline::new()
    .retrieve(SeedChunkRetriever)
    .retrieve(ChunkGraphExpansion)
    .organize(ChunkOrganizer)
    .render(OriginalTextRenderer)
    .generate(AnswerLlm);
```

The distinction is that the retrieved graph organizes document chunks. The final context consists primarily of original document evidence.

### **RAPTOR**

Hierarchical retrieval

```
let raptor = RagPipeline::new()
    .retrieve(TreeRetriever)
    .rank(TreeNodeRanker)
    .organize(TreeContextOrganizer)
    .render(TreeRenderer)
    .generate(AnswerLlm);
```

Its indexer:

```
let raptor_indexer = IndexPipeline::new()
    .chunk(DocumentChunker)
    .embed(ChunkEmbedder)
    .organize(RecursiveClusterer)
    .summarize(NodeSummarizer)
    .store(KnowledgeStore);
```

This is why the universal data model needs a `TreeNode` rather than pretending all retrieval structures are graphs.

## **7. One important improvement: support retrieval DAGs, not just linear pipelines**

The previous examples show the conceptual stages. However, a real framework needs parallel retrieval and branching.

For example, a query might simultaneously execute:

- Vector entity search.
- SPARQL retrieval.
- PPR retrieval.
- BM25 document retrieval.

Then combine their results, rerank them, and run symbolic reasoning.

A linear pipeline cannot represent this naturally.

I would therefore make the actual execution model a directed acyclic graph.

**Query planner**

**Vector search**

**SPARQL**

**PPR**

**BM25**

**Evidence fusion**

**PCST / reranking**

**Ontology reasoning**

**Context renderer → LLM**

A compact plan representation:

```
pub struct RagPlan {
    pub nodes: Vec<PlanNode>,
    pub outputs: Vec<NodeId>,
}

pub struct PlanNode {
    pub id: NodeId,
    pub component: ComponentId,
    pub inputs: Vec<NodeId>,
    pub config: serde_json::Value,
}
```

The orchestrator should:

1. Validate the graph and component input/output types.
2. Detect cycles.
3. Execute independent nodes concurrently.
4. Pass outputs to dependent nodes.
5. Enforce resource and token budgets.
6. Preserve evidence identities across branches.
7. Support cancellation and partial failures.

This is also how you can implement more advanced agentic retrieval: a planner can choose which retrieval branches to execute based on the query.

I would make the DAG engine deterministic in its execution semantics, even when its components use nondeterministic LLMs.

## **8. Ingestion framework**

Retrieval is only half of a RAG system. Each research architecture also has its own indexing strategy.

I would give ingestion a separate composable pipeline.

```
pub trait Transform<I, O>: Send + Sync {
    async fn execute(
        &self,
        input: I,
        ctx: &IndexContext,
    ) -> Result<O>;
}
```

Conceptually, its stages are:

```
Document
   |
   v
Chunking
   |
   v
Extraction
   |
   v
Normalization
   |
   +----> Embedding
   |
   +----> Knowledge graph construction
   |
   +----> Hierarchical clustering
   |
   +----> Community detection
   |
   v
Index persistence
```

The indexing system should support independent transformations and multiple output stores.

For example, the same document can produce:

- Original document chunks.
- RDF triples.
- Entity embeddings.
- Relation embeddings.
- Provenance records.
- Community summaries.
- A RAPTOR hierarchy.

This is especially useful because you should not need to re-extract all knowledge whenever you want to experiment with a different retrieval algorithm.

### **Indexing-specific components**

| Component           | Research implementation        |
| ------------------- | ------------------------------ |
| EntityExtractor     | TrustGraph, HippoRAG, LightRAG |
| OntologyExtractor   | TrustGraph, KAG                |
| Chunker             | TrustGraph, KG²RAG, RAPTOR     |
| RelationExtractor   | TrustGraph, HippoRAG, LightRAG |
| CommunityDetector   | Microsoft GraphRAG             |
| RecursiveClusterer  | RAPTOR                         |
| PassageLinker       | HippoRAG                       |
| ChunkGraphBuilder   | KG²RAG                         |
| GraphNormalizer     | RDF/OWL pipelines              |
| CommunitySummarizer | Microsoft GraphRAG             |

## **9. Recommended Rust crate structure**

I would keep the framework relatively small and split implementations into optional crates.

```
rag/
│
├── rag-core/
│   ├── query.rs
│   ├── evidence.rs
│   ├── knowledge.rs
│   ├── provenance.rs
│   ├── context.rs
│   ├── error.rs
│   └── metadata.rs
│
├── rag-components/
│   ├── retriever.rs
│   ├── ranker.rs
│   ├── organizer.rs
│   ├── reasoner.rs
│   ├── renderer.rs
│   ├── generator.rs
│   └── indexer.rs
│
├── rag-runtime/
│   ├── pipeline.rs
│   ├── dag.rs
│   ├── registry.rs
│   ├── scheduler.rs
│   ├── budget.rs
│   └── tracing.rs
│
├── rag-graph/
│   ├── traversal.rs
│   ├── ppr.rs
│   ├── pcst.rs
│   ├── fusion.rs
│   └── subgraph.rs
│
├── rag-rdf/
│   ├── triple.rs
│   ├── ontology.rs
│   ├── sparql.rs
│   ├── labels.rs
│   ├── inference.rs
│   └── renderer.rs
│
├── rag-document/
│   ├── chunk.rs
│   ├── tree.rs
│   ├── community.rs
│   └── summarization.rs
│
├── rag-llm/
│   ├── provider.rs
│   ├── embedding.rs
│   ├── completion.rs
│   └── reranking.rs
│
└── rag-integrations/
    ├── trustgraph/
    ├── hipporag/
    ├── kag/
    ├── lightrag/
    ├── graphrag/
    ├── gretriever/
    ├── kg2rag/
    └── raptor/
```

The integration crates should contain configurations and algorithm implementations, not forks of the original systems' entire data layers.

### **Suggested dependencies**

| Requirement          | Rust ecosystem                            |
| -------------------- | ----------------------------------------- |
| Async execution      | Tokio                                     |
| Async trait objects  | `async-trait`                             |
| Serialization        | Serde                                     |
| RDF model            | `oxrdf`                                   |
| RDF parsing          | `oxttl`                                   |
| SPARQL               | `spargebra` / `oxigraph`                  |
| Embeddings           | `fastembed` or provider adapter           |
| Vector storage       | `lancedb` or pluggable backend            |
| Graph algorithms     | Custom adjacency representation initially |
| Numerical operations | `ndarray` where appropriate               |
| Errors               | `thiserror`                               |
| Tracing              | `tracing`                                 |
| Configuration        | `figment` or Serde                        |

I would avoid introducing a heavyweight graph framework just to implement PPR and PCST. A compact adjacency representation is sufficient for the initial implementation.

## **10. Design decisions that will matter later**

There are five things I would make explicit from the beginning.

**A. Evidence identity must be stable**

Do not identify evidence solely through its textual content or rendered representation.

Use immutable IDs that point back to the underlying record, triple, document or tree node.

**B. Scores must be typed by meaning**

PPR scores, cosine similarities, cross-encoder scores and PCST prizes are not interchangeable.

I would eventually introduce:

```
pub enum ScoreKind {
    Similarity,
    Relevance,
    Propagation,
    Confidence,
    Prize,
    Cost,
}
```

Keep raw scores and their provenance instead of overwriting them during fusion.

**C. Provenance must survive every stage**

A derived fact should identify its supporting facts, and an answer citation should identify the evidence that supports it.

**D. Context generation must be independent**

The same evidence graph should be renderable as:

- RDF/Turtle.
- Human-readable triples.
- JSON.
- Compact relation lists.
- Tables.
- Natural-language summaries.

This lets you evaluate different LLM input formats without changing retrieval.

**E. LLM calls should be optional at every stage**

An LLM should not be required for:

- Entity lookup.
- Graph traversal.
- PPR.
- PCST.
- SPARQL.
- Ontology reasoning.
- Evidence fusion.
- Context rendering.

It should be possible to run a complete retrieval and reasoning pipeline with no LLM calls.

## **11. The minimum implementation I would build first**

I would resist implementing all eight architectures immediately.

Start with a small set of primitives that can reproduce the distinctive algorithms.

## **Implementation roadmap**

1. **Phase 1 — Core abstractions**
   - Evidence model
   - KnowledgeStore
   - Retriever
   - Ranker
   - Organizer
   - Reasoner
   - ContextRenderer
   - Generator
   - DAG runtime
2. **Phase 2 — Retrieval algorithms**
   - Vector search
   - Graph traversal
   - PPR
   - Reciprocal-rank fusion
   - Cross-encoder reranking
   - PCST
3. **Phase 3 — RDF and symbolic reasoning**
   - RDF store adapter
   - SPARQL
   - Label resolution
   - Provenance
   - OWL/RDFS inference
   - Logical-form execution
4. **Phase 4 — Document structures**
   - Chunk graph
   - Community hierarchy
   - Recursive summary tree
   - Original-text linking
5. **Phase 5 — Reproduce research systems**
   - TrustGraph
   - HippoRAG 2
   - G-Retriever
   - KAG
   - LightRAG
   - Microsoft GraphRAG
   - KG²RAG
   - RAPTOR

## **12. The most important architectural choice**

I would actually make one refinement to the eight-trait design:

**Separate algorithms from orchestration, and make algorithms operate on common evidence interfaces rather than concrete databases.**

For example:

```
pub trait GraphView: Send + Sync {
    fn nodes(&self) -> NodeIterator<'_>;
    fn edges(&self, node: NodeId) -> EdgeIterator<'_>;
    fn node(&self, id: NodeId) -> Option<&Node>;
    fn edge(&self, id: EdgeId) -> Option<&Edge>;
}
```

Then:

```
pub trait GraphAlgorithm: Send + Sync {
    async fn execute(
        &self,
        graph: &dyn GraphView,
        seeds: &[Candidate],
        config: &AlgorithmConfig,
    ) -> Result<Vec<Candidate>>;
}
```

PPR, graph traversal, connected-component discovery and other graph algorithms can share this abstraction.

PCST can use the same graph view with its own optimization parameters.

An RDF adapter can expose an RDF graph through `GraphView`, while preserving the original RDF statement IDs and provenance.

This avoids tying your algorithms to Oxigraph, Neo4j, FalkorDB, or a custom Rust graph implementation.

## **Final recommendation**

Recommended architecture

I would build this as a **component-based RAG execution framework with a typed evidence IR and a DAG runtime**.

The three most important abstractions are:

1. **Evidence IR:** universal representation of retrieved information, including structure, identity and provenance.
2. **Composable algorithms:** retrieval, ranking, organization and reasoning are independent operations.
3. **DAG execution:** architectures can combine and parallelize operations without requiring a fixed sequence.

This is compact enough to implement in Rust without building an entire agent framework, but complete enough to reproduce the fundamentally different retrieval approaches in all eight systems.

Most importantly, it lets you experiment with entirely new combinations without changing the framework itself.
