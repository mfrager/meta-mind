The best foundation is likely **a combination of existing knowledge-graph question-answering benchmarks, RDF/SPARQL benchmarks, and GraphRAG-specific datasets**, rather than one dataset.

They test different things:

- KGQA datasets provide questions with answers grounded in graph structure.
- RDF benchmarks provide formal data and query semantics.
- GraphRAG benchmarks test retrieval, multi-hop reasoning, and evidence synthesis over documents and graphs.
- Synthetic graph benchmarks provide controllable scale, structure, and reproducibility.

For your co-evolution framework, I would preserve each dataset's original task and ground truth, then compile it into a common scenario format. That gives you real-world coverage without sacrificing the ability to generate exact, increasingly difficult tests.

## **1. The strongest candidates**

I found several useful families. The most important distinction is whether a dataset supplies **executable formal queries and answers**, **supporting evidence**, or merely **natural-language questions and reference answers**.

For your exact-correctness objective, the first category is substantially more valuable.

Assessment: suitability for the proposed co-evolution framework, not a published benchmark ranking.

| Dataset            | What it provides                                                  | Best use                                |
| ------------------ | ----------------------------------------------------------------- | --------------------------------------- |
| **KQA Pro**        | \~120K questions, KoPL reasoning programs and SPARQL              | Compositional reasoning                 |
| **CFQ**            | Natural-language questions, SPARQL and compositional splits       | Generalization                          |
| **GrailQA**        | 64,331 questions, logical forms, SPARQL and generalization splits | Schema and relation generalization      |
| **LC-QuAD 2.0**    | 30K questions, paraphrases and SPARQL                             | Complex query construction              |
| **QALD-10**        | Multilingual questions and Wikidata queries                       | Real-world RDF question answering       |
| **WatDiv**         | RDF data generator and query generator                            | RDF generation and query stress testing |
| **LUBM**           | OWL ontology, repeatable data generator and 14 queries            | Ontology and reasoning tests            |
| **GraphRAG-Bench** | Document corpora and four levels of GraphRAG questions            | End-to-end GraphRAG evaluation          |
| **STaRK**          | Relational and textual knowledge, human-generated questions       | Hybrid graph/text retrieval             |
| **HotpotQA**       | 113K questions and sentence-level supporting facts                | Multi-hop evidence retrieval            |

The first five are especially useful for converting into a formal RDF query test corpus. The RDF system benchmarks are useful for the data-generation side, while the last three are valuable for GraphRAG retrieval and evidence assembly.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

ACL Anthology+9



## **2. RDF and knowledge-graph question-answering datasets**

### **KQA Pro — probably the best starting point**



Highest priority

\~120K questions



[KQA Pro paper and dataset](https://aclanthology.org/2022.acl-long.422/?utm_source=chatgpt.com)

KQA Pro was explicitly designed for complex knowledge-base question answering. It supplies:

- Natural-language questions.
- Answers.
- Executable compositional programs in KoPL.
- Corresponding SPARQL queries.
- Multiple reasoning skills, including multi-hop inference, comparisons and set operations.

The KoPL program is particularly useful. It gives you a structured description of the intended computation, not merely a reference answer.

For example, you can interpret a program as a sequence of operations:

```
Find entity
  -> Find relation
  -> Filter by attribute
  -> Traverse another relation
  -> Compare
  -> Return answer
```

**How I would use it:**

1. Import the original knowledge-base data and schema.
2. Preserve the supplied SPARQL as the reference query.
3. Parse KoPL into your own typed query-operation IR.
4. Execute both the reference query and the candidate GraphRAG plan.
5. Compare the resulting answer sets.
6. Use the KoPL structure to generate new query variants.

This is unusually close to the test-case architecture we discussed.

One caveat: preserve the original KB version and entity mappings. A SPARQL query against a different Wikidata or Freebase snapshot can produce different answers.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

ACL Anthology



### **CFQ — compositional generalization**

Highest priority

[Google Research CFQ repository](https://github.com/google-research/google-research/tree/master/cfq?utm_source=chatgpt.com)

CFQ (Compositional Freebase Questions) is particularly important for evaluating whether the query system has actually learned compositional operations rather than memorized familiar questions.

It provides:

- Natural-language questions.
- Corresponding SPARQL queries.
- Freebase-based knowledge.
- MCD compositional splits designed to test generalization to new combinations of familiar components.

The MCD splits are especially valuable because they expose a weakness in many question-answering systems: they can perform familiar individual operations but fail when those operations are composed in unfamiliar ways.

**How I would use it:**

- Treat each SPARQL query as a formal execution contract.
- Extract the operators and graph patterns from each query.
- Build a capability taxonomy from those operators.
- Generate unseen combinations of those operators.
- Keep MCD-style splits for generalization testing.

It is an excellent foundation for growing from simple to complex query plans.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub



### **GrailQA — schema and relation generalization**

[GrailQA dataset and evaluation](https://dki-lab.github.io/GrailQA/?utm_source=chatgpt.com)

GrailQA has 64,331 questions and corresponding logical forms, including SPARQL and S-expression representations.

Its major strength is its three generalization settings:

- IID.
- Compositional.
- Zero-shot.

It covers 3,720 Freebase relations and 86 domains. Questions can contain up to four relations and may include counting, superlatives and comparisons.

**How I would use it:**

- Test relation discovery and predicate selection.
- Test query construction when a relation combination is unfamiliar.
- Test whether the ontology-aware planner can handle unseen schema elements.
- Measure whether the system generalizes to new classes and properties.

It is especially useful for testing the boundary between vocabulary resolution and query planning.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://dki-lab.github.io\&sz=32)

dki-lab.github.io



### **LC-QuAD 2.0 — broad complex SPARQL coverage**

[LC-QuAD 2.0 paper](https://jens-lehmann.org/files/2019/iswc_lcquad2.pdf?utm_source=chatgpt.com)

LC-QuAD 2.0 provides 30,000 questions, paraphrases and associated SPARQL queries, targeting DBpedia and Wikidata 2018.

Its value is breadth: it supplies many natural-language formulations and corresponding formal queries.

I would use it to test:

- Entity and predicate linking.
- Question paraphrase robustness.
- Optional graph patterns.
- Multi-relation queries.
- Filters and aggregations.
- Differences between DBpedia and Wikidata schemas.

A particularly useful experiment would be to translate the same question between DBpedia and Wikidata while checking semantic equivalence.

**Important:** its 2018 knowledge-base target means you should preserve a matching snapshot or explicitly account for changed facts and identifiers.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://jens-lehmann.org\&sz=32)

Prof. Dr. Jens Lehmann+1



### **QALD — manually curated linked-data questions**

[QALD-10 repository](https://github.com/KGQA/QALD-10?utm_source=chatgpt.com) · [QALD-10 paper](https://journals.sagepub.com/doi/10.3233/SW-233471?utm_source=chatgpt.com)

QALD is a family of linked-data question-answering challenges. QALD-10 is particularly interesting because it targets Wikidata and provides a Wikidata dump and a maintained SPARQL endpoint to improve reproducibility.

It has:

- Real-life questions.
- Manually created and maintained queries.
- Multiple languages.
- RDF and Wikidata-specific semantics.
- A relatively compact evaluation set.

QALD is more useful as a high-quality manually curated validation suite than as a large synthetic training corpus.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://journals.sagepub.com\&sz=32)

Sage Journals+1



### **Other worthwhile KGQA datasets**

| Dataset             | Why it is useful                                                | Main limitation                               |
| ------------------- | --------------------------------------------------------------- | --------------------------------------------- |
| WebQSP              | Freebase questions with executable query structures             | Older KB and narrower question distribution   |
| ComplexWebQuestions | Compositional questions, often involving question decomposition | Requires auditing and KB snapshot control     |
| GraphQuestions      | Diverse graph query structures                                  | Older Freebase representation                 |
| MetaQA              | 1-, 2- and 3-hop question progression                           | Movie-domain-specific and template-driven     |
| Mintaka             | 20K multilingual Wikidata questions                             | Less explicit formal query supervision        |
| QALD-9-Plus         | Multilingual linked-data questions                              | Coverage differs between DBpedia and Wikidata |

A caution here: a 2025 NeurIPS study, *Diagnosing and Addressing Pitfalls in KG-RAG Datasets*, manually inspected over 1,000 questions sampled from 16 widely used datasets and reported an average factual correctness rate of only 57%. Its sample included WebQSP, ComplexWebQuestions, QALD, LC-QuAD, CFQ, GrailQA and KQA-Pro.

That finding is important for your architecture: **never assume an existing benchmark's answer key is ground truth simply because it is published.** Audit it against the exact KB snapshot and formal query semantics before admitting it into the trusted evaluation corpus.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://neurips.cc\&sz=32)

NeurIPS



## **3. RDF data generators and SPARQL benchmarks**

These are especially relevant because they already combine generated RDF datasets with query workloads.

### **WatDiv — the closest match to your generator concept**

Highest priority

[WatDiv official project](https://dsg-uwaterloo.github.io/watdiv/?utm_source=chatgpt.com)

WatDiv is an RDF benchmark with two generators:

1. A data generator that produces RDF datasets at a specified scale.
2. A query and query-template generator that produces SPARQL workloads.

It was designed to exercise diverse query structures and selectivity classes. It provides 10-million, 100-million and 1-billion-triple datasets, among other workloads.

This is probably the closest existing project to your proposed *RDF generator plus query generator*.

However, it is primarily a database performance benchmark, not a semantic QA benchmark.

**What I would reuse:**

- Reproducible data generation.
- Dataset size controls.
- Query templates.
- Selectivity controls.
- Query workload generation.
- Scale-based evaluation.

**What I would extend:**

- Ontology axioms.
- Logical entailment.
- Provenance.
- Temporal facts.
- Contradictions.
- Natural-language questions.
- Exact answer keys.
- Multi-hop reasoning contracts.

[image](https://www.google.com/s2/favicons?domain=https://dsg-uwaterloo.github.io\&sz=32)

dsg-uwaterloo.github.io

### **LUBM — ontology-aware synthetic generation**

Highest priority

[Lehigh University Benchmark](https://swat.cse.lehigh.edu/projects/lubm/?utm_source=chatgpt.com)

LUBM uses the Univ-Bench OWL ontology and a repeatable, customizable synthetic data generator.

It provides 14 test queries and allows the generated dataset to be varied by university count and random seed.

This makes it useful for testing:

- OWL class hierarchies.
- Ontology-driven data generation.
- Type-based query execution.
- Repeatability.
- Data loading and reasoning workloads.

LUBM is especially valuable for your ontology-generation subsystem because it has an explicit OWL ontology, unlike some RDF performance benchmarks.

Its weakness is that its academic-university domain is relatively narrow, and its query set is small.

I would use its architecture as a model for your own semantic scenario generator.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://swat.cse.lehigh.edu\&sz=32)

SWAT



### **SP2Bench — structured RDF generation and query patterns**

[SP²Bench official project](https://dbis.informatik.uni-freiburg.de/forschung/projekte/SP2B/?utm_source=chatgpt.com)

SP2Bench generates arbitrarily large DBLP-like RDF datasets and supplies SPARQL queries covering a variety of operators and access patterns.

It is particularly useful for testing:

- RDF serialization and loading.
- Joins.
- Optional patterns.
- Query selectivity.
- Large literal values.
- Academic entity and relationship structures.

It also provides a realistic-ish schema involving authors, publications, journals, conferences and related entities.

This is a good source of relationship patterns that can be transformed into natural-language questions.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://arxiv.org\&sz=32)

arXiv+1



### **Berlin SPARQL Benchmark (BSBM)**

[BSBM overview](https://benchmark.agnos.ai/benchmarks/bsbm/?utm_source=chatgpt.com) · [BSBM v3.1 generated files](https://doi.org/10.5281/zenodo.12663333?utm_source=chatgpt.com)

BSBM models an e-commerce scenario involving products, vendors, consumers and reviews. It has a data generator and several query workloads, including exploration, updates and business intelligence.

It is useful for:

- Product and organization graphs.
- CRUD operations.
- Update workloads.
- Query planning.
- Aggregate queries.
- Realistic application-oriented graph patterns.

One limitation: the benchmark does not supply an ontology or require reasoning. It is best treated as an instance/fact generator, with your framework adding an OWL/SKOS model on top.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://benchmark.agnos.ai\&sz=32)

Knowledge Graph Benchmarking+1



The four RDF benchmarks complement one another: LUBM supplies ontology-oriented structure; WatDiv supplies query diversity and scale; SP2Bench supplies DBLP-like relational structure; BSBM supplies application-oriented updates and business queries.

## **4. GraphRAG datasets that can be converted into RDF**

These datasets are not originally RDF knowledge bases. Their value is that they provide questions, supporting evidence, and document collections from which you can construct an RDF graph.

The conversion process is important: preserve the original corpus and annotations, then generate a graph as an additional representation. Do not discard the original evidence.

### **GraphRAG-Bench — best direct GraphRAG evaluation candidate**

Highest priority for GraphRAG

[GraphRAG-Bench project](https://graphrag-bench.github.io/?utm_source=chatgpt.com) · [Dataset](https://huggingface.co/datasets/GraphRAG-Bench/GraphRAG-Bench?utm_source=chatgpt.com) · [Source repository](https://github.com/GraphRAG-Bench/GraphRAG-Benchmark?utm_source=chatgpt.com)

GraphRAG-Bench evaluates the entire GraphRAG pipeline, rather than just the final answer.

Its task categories are:

1. Fact retrieval.
2. Complex reasoning.
3. Contextual summarization.
4. Creative generation.

It has two notable subsets:

- A novel/fictional-content corpus with multiple documents and entity-rich relationships.
- A medical corpus with domain-specific information.

The published dataset description includes 2,010 questions for the novel subset and 2,062 for the medical subset. The project also provides evaluation code and graph construction/retrieval experiments.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://huggingface.co\&sz=32)

Datasets at Hugging Face+2



**Conversion to your framework:**

```
Original documents
      |
      v
Entity / relation extraction
      |
      v
Canonical RDF entities
      |
      v
RDF relationships + provenance
      |
      v
GraphRAG indexes
      |
      v
Original questions
      |
      v
Evaluate answer + evidence
```

For each extracted relationship, retain:

- Subject and predicate.
- Object.
- Source document.
- Source passage or sentence.
- Extraction method.
- Extraction confidence.
- Whether the fact is asserted or inferred.

This dataset is particularly useful for testing whether different GraphRAG algorithms produce useful evidence graphs from the same document corpus.

**Important limitation:** the benchmark's generative tasks and evaluator metrics are not equivalent to exact SPARQL answer evaluation. Use it for end-to-end retrieval and synthesis quality, but do not treat an LLM-judged explanation as proof of logical correctness.

### **Microsoft GraphRAG benchmark datasets**

[Microsoft GraphRAG benchmarking datasets](https://github.com/microsoft/graphrag-benchmarking-datasets?utm_source=chatgpt.com)

This repository contains datasets used in the Microsoft GraphRAG research, including:

- HotpotQA.
- Kevin Scott podcast interviews.
- Open-ended multi-document questions.

The podcast benchmark is particularly interesting because it has 125 thematic questions across interviews with technology leaders. It is intended to test multi-document, query-focused summarization rather than simple fact lookup.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub



**Conversion:**

- Speakers become `Person` instances.
- Companies become `Organization` instances.
- Products, technologies and events become typed entities.
- Statements become provenance-linked observations.
- Relationships between people, organizations and technologies become RDF predicates.
- Questions become query cases.

You can then test both local graph retrieval and global community-level retrieval.

The podcast data is useful for evaluating entity resolution, relationship discovery and source-aware synthesis.

### **STaRK — excellent for hybrid structured/text retrieval**

High priority

[STaRK datasets and benchmark](https://stark.stanford.edu/datasets.html?utm_source=chatgpt.com)

STaRK provides three structured knowledge-base retrieval datasets:

- STaRK-Amazon.
- STaRK-MAG.
- STaRK-Prime.

They cover product search, academic paper search and biomedical inquiries.

The datasets contain semi-structured knowledge bases with both relational information and textual descriptions. Their queries include human-generated examples and synthesized train/validation/test sets, with approximately 9K–14K queries per dataset.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://stark.stanford.edu\&sz=32)

Stark



This is especially relevant to your architecture because it tests a capability that pure SPARQL benchmarks do not:

**Combining structured graph constraints with unstructured textual evidence.**

For example:

- Find academic papers about a topic.
- Restrict to papers by a particular researcher.
- Require a particular property or publication attribute.
- Rank using textual relevance.

**Conversion strategy:**

- Convert entity and relationship fields into RDF.
- Preserve textual descriptions as literals or linked document resources.
- Generate vector indexes for text.
- Keep original relevance labels and retrieval targets.
- Add SPARQL-executable subquestions where possible.

STaRK is a good test of the boundary between your graph retriever and semantic search subsystem.

### **HotpotQA — supporting-fact supervision**

[HotpotQA official dataset](https://hotpotqa.github.io/?utm_source=chatgpt.com) · [Original paper](https://aclanthology.org/D18-1259/?utm_source=chatgpt.com)

HotpotQA contains approximately 113K Wikipedia-based questions, with supporting facts annotated at sentence level.

It also includes comparison questions, which require comparing information found in different parts of the corpus.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://hotpotqa.github.io\&sz=32)

hotpotqa.github.io+1



This is useful for:

- Multi-hop retrieval.
- Bridge entity identification.
- Supporting-fact recall.
- Evidence completeness.
- Comparison and aggregation.
- Retrieval versus reasoning diagnostics.

I would convert the supporting facts into a provenance graph, rather than treating every extracted sentence as an unquestioned truth.

The original dataset also has distractor and full-wiki settings, which are useful for separating retrieval quality from answer construction.

### **2WikiMultiHopQA — explicit reasoning paths**

[2WikiMultiHopQA paper](https://aclanthology.org/2020.coling-main.580/?utm_source=chatgpt.com)

This is particularly interesting because it uses both structured and unstructured data.

Its evidence annotations include reasoning paths. The authors specifically designed questions to require multi-hop reasoning and used Wikidata structure and logical rules to construct questions.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

ACL Anthology



I would use it to generate:

- RDF relationship chains.
- Question decomposition traces.
- Expected intermediate entities.
- Expected evidence paths.
- Multi-hop retrieval tests.

This is a strong candidate for verifying whether the query system actually traverses the intended relationships, rather than simply guessing the final answer.

### **MuSiQue — increasingly complex compositional reasoning**

MuSiQue is another valuable multi-hop QA dataset. It was designed to make questions genuinely compositional, avoiding the problem where an ostensibly multi-hop question can be answered using a single paragraph.

A recent benchmark description identifies its answerable subset as containing 24,814 questions, with 2-, 3- and 4-hop settings, supporting paragraphs and hard distractors.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://aclanthology.org\&sz=32)

ACL Anthology+1



Use it to test:

- Query decomposition.
- Relationship chaining.
- Intermediate answer dependencies.
- Retrieval under distractors.
- Increasing hop complexity.

Unlike the formal KGQA datasets, it does not provide a complete RDF/SPARQL answer contract. You would need to construct and validate the graph and its evidence mappings.

## **5. What each dataset contributes to the co-evolution process**

This is how I would allocate them to your generator and query-system development.

| Dataset                     | RDF generator | Ontology  | Query planner | Graph retrieval | Evidence/provenance |
| --------------------------- | ------------- | --------- | ------------- | --------------- | ------------------- |
| KQA Pro                     | Medium        | Medium    | Excellent     | Medium          | Medium              |
| CFQ                         | Medium        | Medium    | Excellent     | Low             | Low                 |
| GrailQA                     | Medium        | High      | Excellent     | Medium          | Medium              |
| LC-QuAD 2.0                 | Medium        | Medium    | Excellent     | Medium          | Low                 |
| QALD                        | Low           | High      | Excellent     | Medium          | Medium              |
| LUBM                        | Excellent     | Excellent | Good          | Low             | Low                 |
| WatDiv                      | Excellent     | Low       | Excellent     | Medium          | Low                 |
| SP2Bench                    | Excellent     | Medium    | Excellent     | Medium          | Low                 |
| BSBM                        | Excellent     | Low       | Good          | Medium          | Medium              |
| GraphRAG-Bench              | Medium        | Medium    | Medium        | Excellent       | Good                |
| Microsoft GraphRAG datasets | Medium        | Medium    | Medium        | Excellent       | Excellent           |
| STaRK                       | Medium        | Medium    | Good          | Excellent       | Good                |
| HotpotQA                    | Medium        | Low       | Medium        | Excellent       | Excellent           |
| 2WikiMultiHopQA             | Medium        | Medium    | Excellent     | Excellent       | Excellent           |
| MuSiQue                     | Medium        | Low       | Good          | Excellent       | Excellent           |

These are my suitability assessments, not measured results.

The key insight is that **the formal KGQA datasets and the document-oriented GraphRAG datasets should not be forced into the same evaluation metric**.

For example:

- CFQ should be evaluated primarily on exact query and answer correctness.
- WatDiv should be evaluated on generated RDF properties, query semantics and performance.
- STaRK should be evaluated on retrieval relevance and structured/textual constraint satisfaction.
- HotpotQA should be evaluated on answer and supporting-fact correctness.
- GraphRAG-Bench should be evaluated on end-to-end pipeline behavior and synthesis quality.

## **6. A major opportunity: combine the datasets into a single scenario compiler**

I would avoid building separate adapters that directly feed each benchmark into your query engine.

Instead, create one canonical import pipeline:

**External benchmark sources**

**Formal KGQA**

KQA Pro · CFQ · GrailQA · QALD · LC-QuAD

**RDF generation**

LUBM · WatDiv · SP2Bench · BSBM

**GraphRAG**

GraphRAG-Bench · Microsoft datasets · STaRK

**Multi-hop QA**

HotpotQA · 2Wiki · MuSiQue

**Benchmark adapters**

Normalize identifiers · schemas · questions · answers · evidence · snapshots

**Canonical KnowledgeScenario IR**

RDF · ontology · question · expected answer · derivation · evidence contract

**Co-evolution evaluation corpus**

Golden tests · generated tests · metamorphic tests · regression tests

I would make every adapter implement a common interface:

```
#[async_trait]
pub trait BenchmarkAdapter {
    async fn import(
        &self,
        source: BenchmarkSource,
        config: ImportConfig,
    ) -> Result<ImportedBenchmark>;

    async fn compile_scenario(
        &self,
        item: ImportedItem,
    ) -> Result<KnowledgeScenario>;

    async fn validate_ground_truth(
        &self,
        scenario: &KnowledgeScenario,
        reference: &ReferenceEnvironment,
    ) -> Result<GroundTruthReport>;
}
```

An important additional field is `ground_truth_status`:

```
pub enum GroundTruthStatus {
    OriginalGoldUnverified,
    SnapshotVerified,
    QueryVerified,
    EvidenceVerified,
    ManuallyAudited,
}
```

This would prevent questionable imported answer keys from silently entering the trusted corpus.

## **7. The conversion process I would actually implement**

There are three levels of conversion, and I would keep them separate.

### **Level A — Direct conversion**

For KQA Pro, CFQ, GrailQA, LC-QuAD and QALD:

- Import the original graph or matching RDF dump.
- Preserve the original entity and property identifiers.
- Preserve the original SPARQL query.
- Execute it against a pinned reference dataset.
- Save the result as the expected answer.
- Convert the query into your internal query-operation representation.

This is the strongest path to exact correctness.

### **Level B — Evidence graph conversion**

For HotpotQA, 2WikiMultiHopQA, MuSiQue and Microsoft GraphRAG datasets:

- Import the original documents.
- Preserve paragraph and sentence identifiers.
- Import supporting-fact annotations.
- Extract candidate entities and relationships.
- Link every extracted fact to its originating passage.
- Build RDF named graphs.
- Generate expected evidence paths from the original annotations.

The critical distinction is that extracted RDF facts are not automatically authoritative. The original text and evidence annotation remain the reference.

### **Level C — Synthetic RDF conversion**

For LUBM, WatDiv, SP2Bench and BSBM:

- Preserve the original generator and query workload.
- Import generated RDF.
- Add your own semantic scenario annotations.
- Generate natural-language questions from the SPARQL queries.
- Create controlled ontology extensions.
- Generate metamorphic variants.
- Test both correctness and performance.

Here you can safely generate large numbers of new tests because the original data-generation parameters are controlled.

## **8. How I would bootstrap your evaluation corpus**

I would start with a carefully chosen combination rather than attempting to ingest all of these datasets simultaneously.

## **Recommended initial collection**

Phase 1 · Exact semantics

**KQA Pro + CFQ + QALD-10**

Establish executable query correctness, compositionality and real-world RDF question coverage.

Phase 2 · RDF generation

**LUBM + WatDiv + BSBM**

Build reproducible synthetic datasets, ontology-aware generation, CRUD and query workloads.

Phase 3 · GraphRAG retrieval

**STaRK + HotpotQA + 2WikiMultiHopQA**

Add structured/text retrieval, multi-hop paths, supporting facts and distractors.

Phase 4 · End-to-end systems

**GraphRAG-Bench + Microsoft GraphRAG datasets**

Evaluate extraction, graph construction, community retrieval, summarization and answer synthesis.

Phase 5 · Generalization

**GrailQA + LC-QuAD 2.0 + MuSiQue**

Expand unseen schema combinations, query structures and deeper compositional reasoning.

I would also maintain a small, manually audited core suite drawn from every family. The much larger imported and generated corpus can then serve as the development and stress-test population.

## **9. Important implementation details**

There are five things I would enforce from the beginning.

**1. Pin source snapshots.**

A benchmark query is not a permanent answer key if the underlying KB changes. Record the exact RDF dump, graph version, ontology version, endpoint configuration and import date.

QALD-10's provision of a Wikidata dump and maintained endpoint is a useful model.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://journals.sagepub.com\&sz=32)

Sage Journals



**2. Preserve query semantics.**

Do not turn every answer into a simple set of entity IDs. Preserve:

- SPARQL bag semantics.
- `DISTINCT`.
- Optional bindings.
- Unbound variables.
- Literal datatype and language.
- Ordering and limits.
- Aggregations.
- Named graph scope.

**3. Keep original and converted ground truth separately.**

A converted graph may not preserve every semantic detail of its source. Record whether an answer was validated against the original query, converted RDF, or both.

**4. Audit imported benchmarks.**

The NeurIPS KG-RAG dataset study's findings make this essential. An imported test should not be considered verified until its question, answer and source data agree.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://neurips.cc\&sz=32)

NeurIPS



**5. Keep licensing and redistribution metadata.**

Record the original dataset license, attribution requirements, snapshot source and whether the converted artifacts can be redistributed. This matters especially when combining multiple public benchmarks.

## **10. My overall assessment**

The most important discovery is that you do not need to invent the entire data-generation and evaluation methodology yourself.

You can reuse three fairly mature foundations:

- **WatDiv and LUBM** for controlled RDF and ontology generation.
- **KQA Pro, CFQ and GrailQA** for executable semantic reasoning tests.
- **GraphRAG-Bench, STaRK and multi-hop QA datasets** for retrieval and evidence evaluation.

Then your own contribution becomes the machinery that connects them.

I would make one additional design choice: retain the original benchmark query as a *reference execution path*, but also compile it into your own `QueryIR`. That lets you evaluate both:

1. Whether your new query system returns the correct result.
2. Whether its planner has learned to construct the right operations, even when the query is phrased differently.

**The most valuable first milestone would be a KQA Pro + CFQ + LUBM + WatDiv integration.** That combination gives you formal query answers, compositional programs, OWL ontology structure, reproducible RDF generation, and generated SPARQL workloads. It is a strong base for building the rest of the co-evolution engine without depending on LLM-based answer judges.
