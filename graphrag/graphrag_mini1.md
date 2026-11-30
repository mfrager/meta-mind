# **Research: Decision models and small LLMs for GraphRAG**

There is a fairly strong body of research supporting a different approach to GraphRAG: **use small models, classifiers, and deterministic algorithms to decide what to retrieve and how to traverse the graph, rather than asking a large LLM to do everything.**

I found several particularly relevant directions:

1. Learned query classifiers that select graph traversal algorithms.
2. Small language models trained specifically for subgraph retrieval.
3. Graph retrieval without any runtime LLM calls.
4. Adaptive routing between vector RAG and GraphRAG.
5. Lightweight extraction and indexing pipelines.
6. Compact domain-adapted models for extraction and synthesis.

The most interesting result is that these approaches are complementary. You could build a GraphRAG system where a small decision model selects among deterministic retrieval operators, while a larger model is an optional fallback rather than a mandatory component.

## **1. Decision models and adaptive query planning**

### **PolyG — adaptive graph traversal**



Very relevant

2025



**Paper:** [PolyG: Effective and Efficient GraphRAG with Adaptive Graph Traversal](https://arxiv.org/abs/2504.02112?utm_source=chatgpt.com)

PolyG is one of the most directly relevant papers to your question.

Its central observation is that different graph questions require different retrieval strategies. A fixed BFS traversal is inefficient and can retrieve irrelevant information.

It defines four query types by treating a question as an incomplete knowledge-graph triple:

| Query type  | Meaning                                     | Retrieval algorithm        |
| ----------- | ------------------------------------------- | -------------------------- |
| `(s, *, *)` | General information about an entity         | BFS neighborhood expansion |
| `(s, p, *)` | Find an object for a specified relationship | Meta-path-guided walks     |
| `(s, *, o)` | Find relationships between two entities     | Top-k shortest paths       |
| `(s, p, o)` | Verify a specified relationship             | Constrained shortest paths |

The original system uses an LLM to classify the question and select the retrieval strategy. However, the classification itself is relatively constrained, making it a good candidate for a small classifier or decision model.

Reported results

- 75% average answer-quality win rate against the compared GraphRAG approaches.
- Up to 4× faster response time.
- Up to 95% lower token consumption.
- Query-planning overhead below 10% of processing time.

The authors also introduce a benchmark based on these four question types. They find that 96.45% of WebQSP questions fall into the `(s,p,*)` category, although this is a finding about that particular benchmark, not a universal distribution.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



**My interpretation:** PolyG provides an excellent initial decision taxonomy for your framework. You can implement the four classes as deterministic query operators and train a small classifier to select among them.

There is also an important extension: add a fifth outcome, `COMPOSED`, for questions that require several operators, and a sixth, `UNKNOWN`, for questions outside the supported capability envelope.

### **EA-GraphRAG — deciding whether GraphRAG is needed at all**



Very relevant

2026



**Paper:** [Use Graph When It Needs: Efficiently and Adaptively Integrating Retrieval-Augmented Generation with Graphs](https://arxiv.org/abs/2602.03578?utm_source=chatgpt.com)

This paper proposes EA-GraphRAG.

Its premise is that using GraphRAG for every query can actually hurt performance.

The system:

1. Extracts syntactic features from the question.
2. Calculates a continuous query-complexity score.
3. Routes simple questions to dense vector retrieval.
4. Routes complex questions to graph retrieval.
5. Uses complexity-aware reciprocal rank fusion for borderline cases.

The important idea is that the router is a lightweight complexity scorer, not necessarily a generative model.

This is exactly the sort of task where a small decision model, gradient-boosted tree, logistic regression model, or compact neural classifier could be sufficient.

The paper reports improved accuracy and latency across a mixed collection of single-hop and multi-hop benchmarks. The retrieved version identifies the paper as under review, so I would treat its reported results as preliminary rather than established comparative evidence.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



**My interpretation:** This is a good model for a first-stage router:

```
Question
   |
   v
Complexity / intent classifier
   |
   +---- Simple ------> Vector / SQL / SPARQL
   |
   +---- Relational --> Graph traversal
   |
   +---- Multi-hop ---> Graph planner
   |
   +---- Global ------> Community / hierarchy retrieval
   |
   +---- Uncertain ---> Hybrid retrieval
```

The classifier need not understand the entire question. It needs to identify the execution strategy that is likely to work.

### **RAP-RAG — adaptive planning with small language models**



Very relevant

2025



**Paper:** [RAP-RAG: A Retrieval-Augmented Generation Framework with Adaptive Retrieval Task Planning](https://www.mdpi.com/2079-9292/14/21/4269?utm_source=chatgpt.com)

RAP-RAG explicitly targets the problem of deploying RAG with small language models.

Its architecture has three main components:

- A heterogeneous weighted graph index combining semantic similarity and structural connectivity.
- Multiple retrieval strategies with different efficiency/reasoning trade-offs.
- An adaptive planner that selects or combines retrieval strategies based on query features.

The paper evaluates on LiHua-World, MultiHop-RAG and Hybrid-SQuAD, and reports improvements over GraphRAG, LightRAG and MiniRAG baselines.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://www.mdpi.com\&sz=32)

MDPI+1



The interesting aspect is not simply that it supports SLMs. It treats retrieval planning as a separate task from answer generation.

That distinction is worth preserving in your architecture:

- A small model chooses a retrieval strategy.
- Deterministic code executes it.
- The result is checked against graph semantics.
- A small or larger model can optionally verbalize the result.

I would investigate RAP-RAG's planner and retrieval strategies as a source of additional operators for your registry.

## **2. Small LLMs specifically trained for graph retrieval**

### **GSR — 220M parameter subgraph retrieval model**



One of the most interesting papers

2024



**Paper:** [Less is More: Making Smaller Language Models Competent Subgraph Retrievers for Multi-hop KGQA](https://aclanthology.org/2024.findings-emnlp.927/?utm_source=chatgpt.com)

This paper demonstrates something important: you do not need a large model to retrieve subgraphs from a knowledge graph.

Instead of asking a language model to generate a long reasoning path, the authors model subgraph retrieval as conditional generation of a sequence of relation identifiers.

The key design:

- Relations are represented as special tokens.
- The model generates a compact subgraph identifier.
- The identifier corresponds to a retrieval structure.
- The graph backend resolves the actual subgraph.

**Reported model sizes**

# **220M**

Base subgraph retriever

# **3B**

Largest retriever evaluated

The 220M model achieves competitive retrieval performance against approaches using 7B parameter models. Their 3B model, combined with an LLM reader, achieves state-of-the-art end-to-end results on WebQSP and ComplexWebQuestions in the reported experiments.

The authors also reduce training data requirements using weakly supervised retrieval data and filtering of uninformative relation sequences.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

ACL Anthology



**Why I think this is especially interesting for your system:**

Instead of training a general language model to reason over RDF, train a small model to select a sequence of graph operators or relation identifiers.

For example:

```
Question:
Which organizations manufacture products used by Customer X?

Output:
[
  USED_BY^-1,
  MANUFACTURED_BY,
  TYPE_EXPANSION
]
```

Your graph runtime executes the sequence and returns the exact results.

This is much more constrained than natural-language generation and could potentially be trained with automatically generated RDF scenarios.

Repository: [GSR source code](https://github.com/hwy9855/GSR?utm_source=chatgpt.com).

### **GRIEVER — multi-hop graph retrieval without runtime LLMs**



Very relevant

2025



**Paper:** [Don't Forget the Base Retriever! A Low-Resource Graph-based Retriever for Multi-hop Question Answering](https://aclanthology.org/2025.emnlp-industry.174/?utm_source=chatgpt.com)

GRIEVER is especially interesting because it removes the need for online LLM calls in the retrieval process.

It combines:

- An index of passages.
- An associated knowledge graph.
- Hybrid retrieval.
- Partial-triple retrieval.
- Synonym expansion.
- Iterative graph-based expansion.
- Aggressive filtering.

Its purpose is to recover relevant passages across distant semantic hops while remaining computationally inexpensive.

No online LLM required for retrieval

Reported results:

- Evaluated on MuSiQue, 2Wiki and HotpotQA.
- Strong passage recall compared with conventional base retrievers.
- In many cases comparable to LLM-based GraphRAG approaches.
- At least an order of magnitude faster.
- Combining it with an agentic framework called GEAR produces reported relative recall gains of up to 4.9%.&#x20;

  [image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

  ACL Anthology+1



This is a very good fit for your low-LLM architecture.

I would pay particular attention to its hybrid index design. It bridges the graph and passage representations instead of requiring a generative model to reconstruct the relationship between them at query time.

Repository and paper artifacts are linked from the [EMNLP publication page](https://aclanthology.org/2025.emnlp-industry.174/?utm_source=chatgpt.com).

### **RAGU — compact domain-adapted extraction model**



Very relevant

2026



**Paper:** [RAGU: A Multi-Step GraphRAG Engine with a Compact Domain-Adapted LLM](https://arxiv.org/abs/2607.11683?utm_source=chatgpt.com)

RAGU takes a different approach: rather than eliminating LLMs, it uses a smaller, specialized model for the language-intensive parts of graph construction.

Its pipeline includes:

1. Two-stage typed entity and relation extraction.
2. DBSCAN-backed entity deduplication.
3. LLM summarization.
4. Leiden community detection.
5. Multi-step graph retrieval.

The paper introduces Meno-Lite-0.1, a 7B model trained to emphasize language skills useful for extraction and contextual reasoning rather than broad world knowledge.

Reported results include:

- 12.5% relative harmonic-mean improvement in KG construction over Qwen2.5-32B.
- Matching Qwen2.5-32B on English GraphRAG tasks.
- GraphRAG-Bench Medical evidence recall up to 0.84.
- Performance exceeding HippoRAG2 on the reported synthesis tasks.

These are the authors' experimental claims, and I would independently reproduce them before relying on them.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



Links: [RAGU repository](https://github.com/RaguTeam/RAGU?utm_source=chatgpt.com) · [Meno-Lite-0.1 model](https://huggingface.co/bond005/meno-lite-0.1?utm_source=chatgpt.com).

**My interpretation:** This is an interesting model specialization strategy. A compact model does not necessarily need to know much about the world if it is given the source material and asked to perform constrained extraction.

That is particularly compatible with your ontology-driven ingestion design.

## **3. GraphRAG without LLMs, or with LLMs only as optional components**

### **GraphRAG Zero — graph-guided retrieval with no LLM calls**



Extremely relevant

2026



**Research:** [The evolution of GraphRAG: Advancing systems and evaluation together](https://www.microsoft.com/en-us/research/story/the-evolution-of-graphrag-advancing-systems-and-evaluation-together/?utm_source=chatgpt.com)

This is an important development from Microsoft Research.

GraphRAG Zero eliminates LLM calls during indexing and can also operate without LLM calls at query time.

Its retrieval is powered by the geometry of text embeddings, providing graph-guided retrieval with sub-second latency.

The progression is worth understanding:

| Generation        | Indexing                         | Query processing                          |
| ----------------- | -------------------------------- | ----------------------------------------- |
| Original GraphRAG | LLM extraction and summaries     | LLM retrieval and synthesis               |
| FastGraphRAG      | NLP extraction and co-occurrence | LLM summaries and answering               |
| LazyGraphRAG      | Lightweight graph                | Generative reasoning deferred until query |
| GraphRAG Zero     | No LLM indexing calls            | Can operate without LLM calls             |

Microsoft reports that LazyGraphRAG reduced indexing cost to 0.1% of full GraphRAG in its evaluation. GraphRAG Zero then takes the cost reduction further by removing LLM calls from retrieval itself.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://www.microsoft.com\&sz=32)

Microsoft Research



There is an especially interesting connection to your decision-model idea.

Microsoft also describes dynamic community selection, where a smaller model evaluates whether a community report is relevant before deeper processing. GPT-4o-mini achieved retrieval rates similar to GPT-4o in the reported experiment, although the additional downstream processing could increase total cost.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://www.microsoft.com\&sz=32)

Microsoft Research



**What I would borrow:**

- Graph-guided retrieval does not inherently require a generative model.
- A geometric/embedding representation can guide retrieval.
- Community selection is a classification task.
- Expensive reasoning can be deferred until there is a demonstrated need.

Useful resources:

- [Microsoft GraphRAG repository](https://github.com/microsoft/graphrag?utm_source=chatgpt.com)
- [Benchmarking datasets](https://github.com/microsoft/graphrag-benchmarking-datasets?utm_source=chatgpt.com)
- [Indexing methods](https://microsoft.github.io/graphrag/index/methods/?utm_source=chatgpt.com)

### **FastGraphRAG — replace extraction with conventional NLP**

This is a particularly practical example because it is already implemented in Microsoft's GraphRAG framework.

Instead of using LLMs for every extraction step, FastGraphRAG:

- Extracts noun phrases using NLTK or spaCy.
- Treats entity co-occurrence within text units as relationships.
- Avoids entity and relationship summarization during indexing.
- Uses the original text associated with entities when generating community reports.

The trade-off is that the resulting graph is noisier and less suitable for precise entity/relationship exploration, but it is cheaper and faster to construct.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://microsoft.github.io\&sz=32)

GraphRAG



I would use this as a baseline for your RDF generator experiments.

However, co-occurrence should not be treated as a semantic RDF assertion. It is better represented as an observed association with source provenance, not automatically as an `owl:ObjectProperty` fact.

### **Efficient Knowledge Graph Construction and Retrieval — dependency parsing instead of LLM extraction**



Very relevant

2025



**Paper:** [Efficient Knowledge Graph Construction and Retrieval from Unstructured Text for Large-Scale RAG Systems](https://arxiv.org/abs/2507.03226?utm_source=chatgpt.com)

This paper proposes a dependency-based construction pipeline using conventional NLP libraries.

It eliminates LLM reliance for entity and relation extraction and uses:

- Dependency parsing.
- Hybrid query-node identification.
- One-hop graph traversal.
- High-recall subgraph extraction.

The authors evaluate on SAP legacy-code migration datasets.

Their reported KG construction score is 61.87%, compared with 65.83% for their LLM-generated KG baseline — approximately 94% of the baseline performance.

They also report improvements over conventional RAG in their evaluation.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



This is especially useful because it demonstrates that a relatively simple NLP pipeline can recover a substantial amount of the value of LLM-based extraction in a specialized domain.

For your system, I would combine this approach with ontology-guided relation typing. Dependency parsing proposes candidate relations; the ontology determines which predicates are legal and which validation checks apply.

## **4. Other research worth examining**

### **GLM-RAG — Graph Language Models as retrievers**

2026

**Paper:** [GLM-RAG: Graph Language Models for Graph-Based Retrieval-Augmented Generation](https://aclanthology.org/2026.aacl-long.204/?utm_source=chatgpt.com)

This research compares graph language model retrievers, graph neural network retrievers and conventional vector retrieval.

Its focus includes:

- Single-hop and multi-hop retrieval.
- Graph structural information.
- Semantic information.
- Transfer to unseen domains.

It is relevant because it explores a middle ground between an ordinary small text model and a specialized graph neural retriever.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

ACL Anthology



I would investigate whether a compact graph model could score candidate nodes, edges or subgraphs, while leaving exact graph traversal to deterministic code.

### **G-Retriever — learned subgraph selection**

2024

**Paper:** [G-Retriever: Retrieval-Augmented Generation for Textual Graph Understanding and Question Answering](https://arxiv.org/abs/2402.07630?utm_source=chatgpt.com)

G-Retriever casts graph retrieval as a Prize-Collecting Steiner Tree (PCST) optimization problem.

Instead of asking an LLM to reason over the entire graph, it selects a compact, relevant subgraph connecting important nodes.

Its method includes:

- Node relevance scores.
- Edge costs.
- A PCST optimization problem.
- A graph-structured context supplied to the answer model.

The paper also introduces a GraphQA benchmark.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv



This is not an SLM-only approach, but the actual subgraph selection can be handled by an optimization algorithm. The LLM is not required to perform the combinatorial search.

For your architecture, PCST should be a retrieval operator, with a small decision model deciding when it is worth using.

### **BYOKG-RAG — graph tools plus model-generated plans**

2025

**Paper:** [BYOKG-RAG: Multi-Strategy Graph Retrieval for Knowledge Graph Question Answering](https://assets.amazon.science/7f/72/6e2273274b8fb56476ba5d1f3783/multi-strategy-graph-retrieval-for-knowledge.pdf?utm_source=chatgpt.com)

BYOKG-RAG combines LLMs with specialized graph tools.

The LLM generates:

- Question entities.
- Candidate answers.
- Reasoning paths.
- OpenCypher queries.

The graph tools then resolve and retrieve actual graph information. The LLM can iteratively refine its linking and retrieval based on the results.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://assets.amazon.science\&sz=32)

assets.amazon.science



This is useful for your design as an optional advanced planner, but I would not make it the default. Its reliance on model-generated graph artifacts makes exactness and validation particularly important.

### **GraphTrace — modularize the reasoning**

2025

**Paper:** [GraphTrace: A Modular Retrieval Framework Combining Knowledge Graphs and Large Language Models for Multi-Hop Question Answering](https://www.mdpi.com/2073-431X/14/9/382?utm_source=chatgpt.com)

GraphTrace separates:

- Entity extraction.
- Path finding.
- Query decomposition.
- Semantic path ranking.
- Context aggregation.
- Answer generation.

It evaluates multi-hop questions, including 5–6-hop cases, and emphasizes the importance of ranking semantically relevant paths rather than blindly expanding the graph.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://www.mdpi.com\&sz=32)

MDPI



This is a useful architectural reference for building replaceable retrieval modules.

## **5. What the research suggests about the role of small models**

I would distinguish four kinds of models rather than treating every small model as a miniature general-purpose LLM.

| Model type       | Responsibility                  | Example                                     |
| ---------------- | ------------------------------- | ------------------------------------------- |
| Decision model   | Choose the next operation       | EA-GraphRAG, PolyG-style classifier         |
| Retrieval model  | Identify relevant graph regions | GSR, GLM-RAG                                |
| Extraction model | Convert text to typed facts     | RAGU, dependency-based extraction           |
| Language model   | Interpret or verbalize results  | Meno-Lite or another compact instruct model |

The first three are much more amenable to narrow training and exact evaluation.

### **Why decision models are particularly promising**

A decision model does not have to generate a correct answer. It has to choose among a finite number of actions.

For example:

```
pub enum RetrievalDecision {
    ExactLookup,
    LexicalSearch,
    SemanticSearch,
    DirectTripleLookup,
    TypeExpansion,
    ConstrainedTraversal,
    ShortestPath,
    Ppr,
    Pcst,
    CommunitySearch,
    HierarchicalSearch,
    TemporalQuery,
    ProvenanceQuery,
    Hybrid,
    Decompose,
    Abstain,
}
```

You can train a model to choose among these using your synthetic RDF scenarios.

More importantly, you can produce training labels automatically:

1. Generate an RDF scenario.
2. Generate questions with known formal query plans.
3. Execute multiple retrieval strategies.
4. Measure evidence recall, precision, latency and resource consumption.
5. Label the best valid strategy.
6. Train a decision model to predict that strategy.

This is a much easier learning problem than training a general LLM to reason over RDF.

One caveat: the best strategy is not necessarily identifiable from the question alone. The model may also need graph statistics, ontology information, available indexes and current retrieval results.

I would therefore train it as a **contextual decision model**, not merely a text classifier.

# **6. Architecture I would build from these findings**

For your Rust GraphRAG framework, I would use a hierarchical decision architecture with three separate decision stages.

## **Small-model GraphRAG architecture**

**1. Query understanding model**

Small classifier or compact encoder

Determines intent, entities, expected answer type, query complexity and constraints.

**2. Strategy decision model**

Decision tree, gradient boosting, or small neural network

Selects retrieval algorithms and query decomposition strategy.

**3. Deterministic query execution**

Rust operators, SPARQL, graph algorithms, SQL

Executes the selected operations and returns typed evidence.

**4. Evidence verification**

Independent validators and semantic oracle

Verifies answer bindings, entailments, provenance, completeness and ambiguity.

**5. Optional answer model**

Small LLM, larger LLM only when needed

Converts verified evidence into a natural-language explanation.

The key is that the decision models do not execute the query themselves. They select an execution plan, which is checked and run by deterministic components.

## **6.1 Give the decision model graph context**

I would provide it with a compact feature representation:

```
pub struct DecisionContext {
    pub question_features: QuestionFeatures,
    pub ontology_features: OntologyFeatures,
    pub graph_features: GraphFeatures,
    pub index_features: IndexFeatures,
    pub budget: ResourceBudget,
}

pub struct QuestionFeatures {
    pub entity_count: u16,
    pub predicate_specificity: f32,
    pub expected_answer_type: AnswerType,
    pub hop_complexity: f32,
    pub has_comparison: bool,
    pub has_aggregation: bool,
    pub has_temporal_constraint: bool,
    pub requires_explanation: bool,
    pub ambiguity_score: f32,
}

pub struct GraphFeatures {
    pub estimated_degree: f32,
    pub relevant_class_count: u32,
    pub estimated_path_count: u64,
    pub graph_density: f32,
    pub component_count: u32,
    pub available_relation_types: u32,
}
```

The model then predicts an action and confidence:

```
pub struct Decision {
    pub strategy: RetrievalDecision,
    pub confidence: f32,
    pub expected_cost: f32,
    pub fallback: Option<RetrievalDecision>,
}
```

I would also record the decision context and outcome. This creates the training data for the next version of the router.

## **6.2 Add a second decision after retrieval**

An especially useful extension is to make retrieval iterative.

After the first execution, the system should decide:

- Is the answer complete?
- Is there enough evidence?
- Are there unresolved entities?
- Are there multiple possible paths?
- Did the traversal reach a dead end?
- Does the question require a different retrieval strategy?

For example:

```
Initial query
    |
    v
Decision model
    |
    v
Execute graph traversal
    |
    v
Evidence assessment
    |
    +---- Complete ---> Verify answer
    |
    +---- Incomplete -> Expand retrieval
    |
    +---- Ambiguous --> Resolve entities
    |
    +---- Complex ----> Decompose query
    |
    +---- Unsupported -> Abstain
```

This gives you an iterative retrieval engine without requiring an autonomous LLM agent.

# **7. How I would train and evaluate the decision models**

This is where the research connects particularly well to your earlier build/evaluate/improve loop.

I would generate a dataset specifically for decision learning.

Each training example would contain:

```
pub struct DecisionTrainingExample {
    pub question: Question,
    pub context: DecisionContext,

    pub candidate_strategies: Vec<StrategyResult>,

    pub optimal_strategy: RetrievalDecision,
    pub acceptable_strategies: Vec<RetrievalDecision>,

    pub expected_evidence: EvidenceContract,
}
```

The critical detail is that the generator can run all candidate retrieval algorithms against the same scenario.

For example:

| Strategy          | Evidence recall | Precision | Latency | Valid answer |
| ----------------- | --------------- | --------- | ------- | ------------ |
| Direct lookup     | 0.20            | 1.00      | 2 ms    | No           |
| One-hop traversal | 0.45            | 0.95      | 5 ms    | No           |
| Bounded BFS       | 1.00            | 0.85      | 14 ms   | Yes          |
| PPR               | 0.90            | 0.70      | 22 ms   | Yes          |
| PCST              | 1.00            | 0.92      | 35 ms   | Yes          |

The optimal strategy depends on the resource budget and the task's requirements.

For example, if the answer requires all supporting evidence, bounded BFS or PCST might be preferable. If a quick answer with a smaller evidence set is sufficient, another strategy could be better.

I would use a cost-sensitive objective:

\\[ J(a)= \lambda_1 E(a)+ \lambda_2 P(a)+ \lambda_3 C(a)+ \lambda_4 L(a) \\]

Where:

- \\(E\\) = evidence completeness.
- \\(P\\) = evidence precision.
- \\(C\\) = computational cost.
- \\(L\\) = latency.

But I would impose correctness constraints separately:

\\[ \text{Valid}(a)= \begin{cases} 1 & \text{if semantic requirements are satisfied}\\\ 0 & \text{otherwise} \end{cases} \\]

The decision model should never learn that an invalid answer is acceptable simply because it is fast.

I would initially use:

1. Rule-based decision policy as a baseline.
2. XGBoost or LightGBM for contextual strategy selection.
3. A compact neural classifier for natural-language features.
4. A 100M–300M specialized model if semantic interpretation proves necessary.

This provides an interpretable baseline before investing in small-model training.

# **8. Which research should you prioritize?**

My ranking for your project:

| Priority | Research                  | What I would take from it                              |
| -------- | ------------------------- | ------------------------------------------------------ |
| 1        | PolyG                     | Query taxonomy and adaptive traversal                  |
| 2        | GSR                       | Small model generating compact retrieval plans         |
| 3        | GRIEVER                   | No-LLM multi-hop retrieval                             |
| 4        | EA-GraphRAG               | Continuous complexity scoring and RAG/GraphRAG routing |
| 5        | GraphRAG Zero             | No-LLM graph-guided retrieval                          |
| 6        | RAP-RAG                   | Adaptive retrieval planning with SLM compatibility     |
| 7        | RAGU                      | Specialized small extraction model                     |
| 8        | Efficient KG Construction | Dependency-based extraction without LLMs               |
| 9        | G-Retriever               | PCST subgraph selection                                |
| 10       | GLM-RAG                   | Learned graph-structure-aware retrieval                |

## **My conclusion**

I think the strongest direction is not to build a small LLM that tries to reproduce a large LLM's reasoning.

Instead, build a **learned decision layer over a library of deterministic graph operations**.

The research gives you three complementary approaches:

- PolyG shows that question types can determine traversal strategies.
- GSR shows that a relatively small model can learn specialized graph retrieval.
- GRIEVER and GraphRAG Zero show that substantial graph retrieval can happen without runtime LLM calls.

I would combine these into a system with:

- A small model for question and intent classification.
- A decision model for choosing among retrieval algorithms.
- An optional compact relation/path selector.
- Deterministic RDF/SPARQL and graph execution.
- A formal answer and evidence verifier.
- An optional small language model for final presentation.

**The most interesting experiment would be to train a 100M–300M decision/retrieval model entirely from your synthetic RDF scenario generator, then test its ability to generalize to KQA Pro, CFQ, GrailQA and real RDF graphs.** The model would learn the selection of graph operations rather than memorizing domain facts. That is a much more tractable and measurable learning objective than training a general-purpose GraphRAG agent.
