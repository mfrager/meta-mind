# **A co-evolution loop for RDF generators and RDF GraphRAG systems**

I would design this as a **closed-loop knowledge-system engineering framework** in which RDF data generators and GraphRAG query systems are developed, tested, and improved together.

The central idea is that neither side should evolve independently:

- The **data generator** creates increasingly realistic RDF datasets, ontologies, provenance, contradictions, temporal facts, and edge cases.
- The **query system** learns to answer increasingly complex questions over those datasets.
- The **evaluation system** knows the exact expected answer, the applicable semantics, and the evidence supporting it.
- The **improvement system** uses failures to generate new tests, improve generators, modify query components, and expand the capabilities of both sides.

The loop should never accept a system merely because it produces plausible answers. It should accept it only when its outputs satisfy explicit, executable correctness criteria.

There is one important qualification: universal correctness cannot be guaranteed for arbitrary natural-language questions or arbitrary RDF datasets. But you can guarantee correctness relative to a defined ontology, RDF entailment regime, query interpretation, dataset snapshot, and answer contract. The framework should make those boundaries explicit.

# **1. Overall architecture**

## **Co-evolution engine**

**1. Specification and capability model**

Ontology · RDF semantics · query contracts · complexity levels

**2A. RDF generator**

Data · ontologies · facts · provenance · scenarios

**2B. GraphRAG builder**

Retrievers · planners · traversal · reasoning · synthesis

**3. Executable evaluation laboratory**

Exact answers · semantic checks · provenance · metamorphic tests · adversarial tests

**4. Failure analysis and test expansion**

Classify failures · minimize counterexamples · add permanent regression tests

**5. Controlled evolution**

Improve generators and query components · validate · version · promote

**Repeat with a larger capability envelope**

There are actually two development loops inside this architecture:

1. **Generator evolution:** Can we generate more kinds of RDF structures, data distributions, semantic conditions, and difficult cases while retaining exact ground truth?
2. **Query-system evolution:** Can we answer more kinds of questions correctly, efficiently, and with verifiable evidence over those datasets?

The evaluation laboratory connects them.

# **2. Establish a formal contract before generating anything**

The most important design decision is to make every test case an executable specification.

A test should not just contain an RDF file and a natural-language question. It should define the complete semantic environment in which the answer is correct.

I would introduce a `KnowledgeScenario` as the central unit.

```
pub struct KnowledgeScenario {
    pub id: ScenarioId,
    pub version: Version,

    pub ontology: OntologySnapshot,
    pub dataset: DatasetSnapshot,

    pub entailment: EntailmentProfile,
    pub queries: Vec<QueryCase>,

    pub generator_config: GeneratorConfig,
    pub expected_invariants: Vec<Invariant>,
    pub complexity: ComplexityProfile,
}
```

A query test needs more than an expected string:

```
pub struct QueryCase {
    pub id: QueryId,

    pub question: Question,
    pub interpretation: QueryInterpretation,

    pub expected: ExpectedAnswer,
    pub evidence_contract: EvidenceContract,

    pub required_capabilities: Vec<Capability>,
    pub difficulty: Difficulty,
}
```

The expected answer should be typed:

```
pub enum ExpectedAnswer {
    Boolean(bool),
    Count(u64),
    Entities(Vec<EntityId>),
    Bindings(Vec<Binding>),
    Graph(ExpectedSubgraph),
    Paths(Vec<ExpectedPath>),
    Aggregate(AggregateResult),
    Explanation(StructuredExplanation),
    Abstention(AbstentionReason),
}
```

For example:

**Dataset facts**

- Acme manufactures Widget A.
- Widget A is used by Customer X.
- Customer X belongs to Organization Y.
- Acme is a Manufacturer.
- Manufacturer is a subclass of Organization.

**Question**

"Which organizations manufacture products used by Customer X?"

**Expected result**

\- Acme.

**Required reasoning**

1. Resolve Customer X.
2. Find products used by Customer X.
3. Find manufacturers of those products.
4. Expand Manufacturer to Organization.
5. Return the matching organization.
6. Provide the source facts and the subclass axiom supporting the result.

The evaluator knows the answer independently of the query system.

This is critical: **the system under test must never be allowed to generate its own answer key.**

# **3. Build the RDF generator as a semantic scenario generator**

The generator should not simply produce random triples. Random RDF tends to generate lots of uninteresting data and very few meaningful semantic challenges.

Instead, generate from a hierarchy of increasingly complex semantic building blocks.

## **3.1 Generator layers**

1. **Vocabulary generator**

   Classes, properties, labels, synonyms, abbreviations, identifiers and definitions.
2. **Ontology generator**

   Subclass hierarchies, domains, ranges, restrictions, inverse properties, disjointness and equivalence.
3. **Instance generator**

   Individuals, types, literal values, object references, identity and relationships.
4. **Fact generator**

   Asserted facts, derived facts, temporal facts, conflicting facts and uncertain observations.
5. **Provenance generator**

   Source documents, extraction records, authorship, confidence, timestamps and derivation chains.
6. **Scenario generator**

   Combinations of the preceding elements designed to test specific query capabilities.

Each generator should have a deterministic seed and produce a reproducible artifact.

```
pub trait ScenarioGenerator {
    async fn generate(
        &self,
        config: &GeneratorConfig,
        seed: Seed,
    ) -> Result<KnowledgeScenario>;
}
```

A generated scenario should include:

- RDF dataset.
- Ontology snapshot.
- Expected entailments under a specified profile.
- Expected query answers.
- Provenance.
- Generation parameters.
- Semantic invariants.
- A reproducibility manifest.

## **3.2 Generate semantic structures, not just triple counts**

The generator should have composable operators.

| Generator operator         | What it creates                         |
| -------------------------- | --------------------------------------- |
| `SubclassChain`            | A → B → C                               |
| `MultipleInheritance`      | A → B and A → C                         |
| `InverseRelation`          | Parent/child relationship               |
| `PropertyChain`            | Multi-step inferred relationship        |
| `EquivalentClasses`        | Two equivalent class descriptions       |
| `DisjointClasses`          | Mutually incompatible types             |
| `Cardinality`              | Exactly, at least, or at most N values  |
| `Identity`                 | Same and different individuals          |
| `TemporalChange`           | Facts that change over time             |
| `ContradictoryObservation` | Conflicting source assertions           |
| `ProvenanceChain`          | Derived fact with supporting sources    |
| `AmbiguousLabel`           | Multiple concepts sharing a label       |
| `SparseGraph`              | Disconnected or weakly connected graph  |
| `HubGraph`                 | High-degree nodes                       |
| `NoisyGraph`               | Distracting but plausible relationships |

The generator should also create *negative examples*.

For example:

- An organization that does not manufacture anything.
- A product that has never been associated with a customer.
- Two similarly named organizations that are different entities.
- A fact that is true in 2024 but not in 2025.
- A relationship that exists in the source data but is not logically implied by the ontology.

Negative examples are especially important. Otherwise, a query system can appear competent by returning every vaguely related entity.

## **3.3 Use controlled difficulty parameters**

Each scenario should have a complexity profile:

```
pub struct ComplexityProfile {
    pub entities: u32,
    pub triples: u64,
    pub ontology_depth: u16,
    pub inheritance_width: u16,
    pub max_relation_hops: u16,
    pub ambiguity_count: u32,
    pub provenance_depth: u16,
    pub temporal_versions: u16,
    pub noise_ratio: f32,
    pub contradiction_count: u32,
}
```

These parameters make it possible to generate progressively harder tests without changing the fundamental semantic question.

For example, take a question involving one relationship and increase:

- Graph size from 10 to 10 million triples.
- Relationship depth from 1 to 8 hops.
- Ontology depth from 1 to 10.
- Number of similarly named entities from 0 to 100.
- Number of distractor edges from 0 to 10,000.

The correct answer should remain unchanged unless the scenario deliberately changes its semantics.

# **4. Build the query system from small exact capabilities**

I would avoid initially building a large autonomous GraphRAG agent.

Instead, build a collection of independently testable query capabilities and progressively compose them.

Each capability should have:

- Explicit inputs.
- Explicit outputs.
- Defined semantics.
- Preconditions.
- Postconditions.
- An independent test suite.

## **4.1 Query capability ladder**

This is the order I would use.

| Level | Capability               | Example question                                                              |
| ----- | ------------------------ | ----------------------------------------------------------------------------- |
| 0     | Exact lookup             | What is Acme's identifier?                                                    |
| 1     | Type lookup              | Which entities are manufacturers?                                             |
| 2     | Direct relation          | What does Acme manufacture?                                                   |
| 3     | Filtered query           | Which products does Acme manufacture after 2024?                              |
| 4     | Taxonomy expansion       | Which organizations manufacture products?                                     |
| 5     | Multi-hop traversal      | Which customers use products made by Acme?                                    |
| 6     | Conjunctive reasoning    | Which manufacturers supply products used by customers in Europe?              |
| 7     | Aggregation              | How many customers use products made by each manufacturer?                    |
| 8     | Temporal reasoning       | Which manufacturer supplied the product when the contract was active?         |
| 9     | Provenance reasoning     | Which sources support this answer?                                            |
| 10    | Contradiction handling   | Which claims about the supplier conflict?                                     |
| 11    | Ontology-aware inference | Which relationships follow from the ontology but are not explicitly asserted? |
| 12    | Complex GraphRAG         | Explain the supplier network and identify supporting paths.                   |

Each level should have a clear acceptance threshold.

For example, level 5 should not be considered complete just because the system can solve one multi-hop question. It should solve a growing family of multi-hop questions, including cases with:

- Multiple valid paths.
- Cycles.
- Dead ends.
- Duplicate edges.
- Missing intermediate entities.
- Incorrectly typed intermediate entities.
- High-degree nodes.

## **4.2 Decompose query execution into verifiable components**

Use a query DAG:

```
Question
   |
   v
Intent / Question Classification
   |
   v
Entity and Term Resolution
   |
   v
Ontology-Aware Query Planning
   |
   v
Candidate Retrieval
   |
   v
Graph Traversal / SPARQL / Reasoning
   |
   v
Evidence Assembly
   |
   v
Answer Construction
   |
   v
Answer Verification
```

Each node should produce a typed intermediate result.

For example:

```
pub struct QueryPlan {
    pub resolved_entities: Vec<EntityRef>,
    pub resolved_concepts: Vec<TermRef>,
    pub operations: Vec<QueryOperation>,
    pub entailment_profile: EntailmentProfile,
    pub expected_answer_type: AnswerType,
}
```

The important architectural choice is that the natural-language model should not be responsible for all correctness.

It may interpret a question, propose a query plan, or explain a result. But deterministic components should execute and verify the operations wherever possible.

# **5. Make the evaluator independent and exact**

This is the most important subsystem.

A query system cannot reliably evaluate itself. It needs an independent oracle.

I would build an `EvaluationOracle` with several layers.

## **5.1 Exact semantic oracle**

For every generated dataset, create a reference implementation that computes the expected results independently.

For RDF, the reference path might use:

- A trusted SPARQL engine for supported SPARQL semantics.
- A separate OWL reasoner for the chosen OWL profile.
- A deterministic reference implementation for custom temporal and provenance semantics.
- Direct graph algorithms for traversal and path questions.

The query system and oracle should not share the same query planner or execution implementation. Otherwise, they may share bugs.

For example:

```
System under test:
Natural language -> custom planner -> FalkorDB traversal

Reference:
Canonical RDF dataset -> reference SPARQL/reasoner -> expected bindings
```

The evaluator compares the two.

## **5.2 Exact answer comparison**

Different answer types need different comparison rules.

| Answer type     | Correctness test                                                  |
| --------------- | ----------------------------------------------------------------- |
| Boolean         | Exact equality                                                    |
| Entity set      | Exact set equality                                                |
| Count           | Exact integer equality                                            |
| SPARQL bindings | Exact multiset equality, unless DISTINCT is specified             |
| Graph           | Expected node/edge and attribute equality                         |
| Paths           | Exact path semantics, including direction and predicates          |
| Temporal answer | Correct valid-time and observation-time interpretation            |
| Provenance      | Every required support reference present and valid                |
| Explanation     | Claims individually supported by evidence                         |
| Abstention      | Correctly abstains when the question is ambiguous or unanswerable |

An important detail: SPARQL result semantics are not always set semantics. Duplicate solution mappings can matter. The evaluator must preserve bag/multiset semantics where appropriate.

## **5.3 Evidence verification**

A correct answer must be supported by the correct evidence.

I would give every answer a machine-verifiable evidence structure:

```
pub struct VerifiedAnswer {
    pub answer: StructuredAnswer,
    pub evidence: Vec<EvidenceItem>,
    pub derivation: Option<DerivationTrace>,
    pub verification: VerificationReport,
}

pub struct EvidenceItem {
    pub fact_id: FactId,
    pub source_id: SourceId,
    pub role: EvidenceRole,
}
```

For an inferred relationship, the derivation trace should identify:

1. The asserted facts used.
2. The ontology axioms applied.
3. The inference rules used.
4. The resulting conclusion.

This lets the evaluator check not only that the answer is right, but that the system did not arrive at it through an invalid inference.

## **5.4 Exactness must include abstention**

There are questions for which the data does not support a unique answer.

Examples:

- "Who is the supplier?" when three suppliers exist.
- "Which organization owns this product?" when ownership is unknown.
- "Are these two entities the same?" when their identifiers conflict.
- "Which source is correct?" when contradictory observations have no resolution rule.

The correct answer may be:

- A set of possible answers.
- A qualified answer.
- An explicit ambiguity.
- An abstention.

A system that confidently returns one arbitrary result should fail.

# **6. Build an ever-growing evaluation corpus**

The test corpus should be append-only in the sense that new discoveries add permanent tests rather than replacing old ones.

However, test versions and expected semantics must remain immutable and reproducible.

I would use six test families.

## **6.1 Golden tests**

Hand-authored scenarios with carefully verified expected answers.

These establish the fundamental correctness requirements.

Examples:

- Basic RDF lookups.
- Class inheritance.
- Inverse properties.
- Multi-hop queries.
- Temporal queries.
- Provenance.
- Ambiguous entities.
- Contradictory facts.

## **6.2 Generated property tests**

Generate hundreds or thousands of random datasets and verify invariants.

Examples:

- Adding an unrelated triple must not change an existing answer.
- Adding an alias must not change entity identity.
- Reordering RDF serialization must not change the result.
- Duplicating an RDF triple must not change graph semantics.
- Adding a subclass axiom must change the answer only where its entailments apply.

Use deterministic seeds so every failure can be reproduced.

## **6.3 Metamorphic tests**

These are particularly valuable because they can test behavior even when generating a complete expected natural-language answer is difficult.

A metamorphic test applies a controlled transformation to a dataset or query and specifies how the result should change.

| Transformation                               | Expected behavior                                        |
| -------------------------------------------- | -------------------------------------------------------- |
| Add irrelevant entity                        | Existing answer unchanged                                |
| Rename an entity, preserve identity          | Answer identity unchanged                                |
| Add equivalent class axiom                   | Answers reflect equivalence                              |
| Add valid subclass                           | Queries over superclass include subclass instances       |
| Reverse inverse relationship                 | Equivalent traversal result                              |
| Add unrelated provenance source              | Answer unchanged, provenance may expand only if relevant |
| Add newer temporal fact                      | Answer changes for applicable time window                |
| Add contradictory assertion                  | Result reflects contradiction policy                     |
| Reorder triples                              | Results unchanged                                        |
| Split one source into two equivalent sources | Factual answer unchanged                                 |

Metamorphic testing is one of the strongest tools for detecting subtle regressions in graph systems.

## **6.4 Differential tests**

Run the same query against multiple independent implementations:

- Custom RDF query engine.
- Oxigraph/SPARQL reference.
- Another SPARQL engine.
- Reference OWL reasoner.
- Custom graph traversal implementation.

Compare results.

This can detect:

- Incorrect property direction.
- Missing subclass expansion.
- Incorrect handling of blank nodes.
- Wrong literal comparison.
- Incorrect duplicate handling.
- Different entailment behavior.
- Incorrect inference closure.

Only compare implementations where their supported semantics overlap. A difference between an OWL reasoner and a simple RDF store may be expected, not a defect.

## **6.5 Adversarial tests**

Deliberately create datasets and questions that are likely to fool the system.

Examples:

- Entity names differing by one character.
- Same label used for different classes.
- Circular relationships.
- Very high-degree nodes.
- Extremely long chains.
- Misleading documents.
- Incorrectly typed facts.
- Multiple conflicting dates.
- Facts supported by low-confidence sources.
- Valid-looking but nonexistent intermediate entities.

These tests should target known failure modes, not just random complexity.

## **6.6 Regression tests from real failures**

Every discovered defect should become a permanent regression test.

This is how the evaluation corpus grows in a useful direction.

A failure should be converted into:

1. A minimal RDF dataset.
2. A minimal question.
3. An exact expected answer.
4. A description of the violated invariant.
5. A test that reproduces the failure.
6. A test that confirms the fix.

This is essentially automated counterexample preservation.

# **7. Let failures improve both the generator and the query system**

This is where the design becomes more interesting.

A typical testing system improves the implementation but leaves the test generator unchanged. That is insufficient here.

A failure can reveal a missing capability in either side.

For example:

**Failure:** The query engine cannot distinguish a product's manufacturer from its distributor.

Possible diagnoses:

- The RDF generator did not generate this distinction.
- The ontology does not define the relevant relationship types.
- The query planner treated both predicates as interchangeable.
- The retrieval stage returned an insufficient subgraph.
- The answer verifier did not check the relationship type.

Each diagnosis should lead to a different improvement.

## **7.1 Failure classification**

```
pub enum FailureClass {
    DataGeneration,
    OntologyModeling,
    EntityResolution,
    QueryInterpretation,
    QueryPlanning,
    RetrievalRecall,
    GraphTraversal,
    LogicalInference,
    TemporalReasoning,
    Provenance,
    AnswerConstruction,
    Verification,
    Performance,
}
```

Each failure should be linked to:

- The component responsible.
- The test that exposed it.
- The semantic requirement violated.
- The minimal counterexample.
- The proposed fix.
- The regression test.

## **7.2 The improvement loop**

**Example: fixing a multi-hop retrieval failure**

1. **Detect**

   A query misses a manufacturer because the correct relationship is three hops away.
2. **Minimize**

   Reduce the dataset to the smallest graph that still reproduces the failure.
3. **Diagnose**

   Discover that the retriever limits traversal to two hops.
4. **Expand tests**

   Add cases for three-hop, four-hop and mixed-predicate traversal.
5. **Improve**

   Modify the query planner to select bounded traversal depth from the question plan.
6. **Validate**

   Re-run old tests, new tests, adversarial tests and performance tests.
7. **Promote**

   Accept the change only if it passes all mandatory gates.

The key is that the failure becomes part of the permanent knowledge base of the engineering process.

## **7.3 Test amplification**

After a failure is fixed, the system should generate related tests.

For example, if an inverse-property bug is found, generate:

- One inverse relationship.
- Multiple inverse relationships.
- Inverse relationships with subclasses.
- Inverse relationships with multiple inheritance.
- Inverse relationships with blank nodes.
- Inverse relationships with temporal qualifiers.
- Inverse relationships with provenance.
- Inverse relationships involving cycles.

This is much more effective than simply adding one regression test.

# **8. Co-evolve the data and query systems through shared capabilities**

I would introduce a `CapabilityRegistry`.

It records what the system claims to support, what has been tested, and what the generator can produce.

```
pub struct Capability {
    pub id: CapabilityId,
    pub prerequisites: Vec<CapabilityId>,
    pub semantics: SemanticContract,
    pub test_suites: Vec<TestSuiteId>,
    pub maturity: CapabilityMaturity,
}

pub enum CapabilityMaturity {
    Experimental,
    PartiallyVerified,
    Verified,
    PerformanceQualified,
}
```

A capability should have two corresponding sides:

| Capability             | Generator requirement                   | Query-system requirement                                     |
| ---------------------- | --------------------------------------- | ------------------------------------------------------------ |
| Taxonomy               | Generate subclass hierarchies           | Expand type-aware queries                                    |
| Inverse properties     | Generate inverse axioms and facts       | Traverse either direction correctly                          |
| Temporal reasoning     | Generate bitemporal facts               | Answer as-of questions correctly                             |
| Entity resolution      | Generate aliases and ambiguous entities | Resolve or abstain correctly                                 |
| Provenance             | Generate derivation chains              | Return verifiable evidence                                   |
| Contradiction handling | Generate conflicting assertions         | Preserve and explain conflicts                               |
| OWL restrictions       | Generate supported restrictions         | Reason correctly under the selected profile                  |
| Community retrieval    | Generate large clustered graphs         | Retrieve relevant communities without losing answer evidence |

A capability is not complete until both sides work.

This prevents a common problem: a query system appears advanced because its test datasets are unrealistically simple, or a data generator becomes sophisticated without producing useful tests for the actual query system.

# **9. Use curriculum learning for query complexity**

The system should progress through a curriculum rather than receive arbitrary mixtures of easy and difficult questions.

I would define five stages.

**Stage 1 — Atomic facts**

Foundation

Exact entities, predicates, literals, types, and direct relations.

**Stage 2 — Structural reasoning**

Taxonomies, multiple inheritance, inverse relationships, constrained graph traversal.

**Stage 3 — Semantic reasoning**

OWL axioms, equivalence, disjointness, restrictions, entity identity, and logical entailment.

**Stage 4 — Contextual reasoning**

Temporal facts, source conflicts, provenance, confidence, document evidence, and multi-source reconciliation.

**Stage 5 — Complex GraphRAG**

Large graph retrieval, communities, query decomposition, multi-hop evidence aggregation, explanation, and hybrid retrieval.

Progression should depend on demonstrated competence, not simply on passing a fixed number of easy tests.

For example, do not move to Stage 3 until Stage 2 has:

- Passed all mandatory semantic tests.
- Passed a sufficiently broad generated test distribution.
- Passed mutation testing.
- Demonstrated stable performance.
- Shown no unresolved critical failure classes.

The curriculum can still include a small number of future-level tests early to detect architectural limitations.

# **10. Reproduce different GraphRAG architectures through the same evaluation system**

The framework should not force all GraphRAG systems into one retrieval algorithm.

Instead, give them common input/output contracts and evaluate them against the same scenario corpus.

For example:

| Architecture       | Distinctive capabilities to evaluate                      |
| ------------------ | --------------------------------------------------------- |
| TrustGraph         | RDF-oriented retrieval, entity relationships, provenance  |
| HippoRAG 2         | Associative retrieval, entity-centric multi-hop reasoning |
| KAG                | Ontology-guided retrieval and logical reasoning           |
| LightRAG           | Low-level and high-level entity/concept retrieval         |
| Microsoft GraphRAG | Community detection, summaries, global and local search   |
| G-Retriever        | Subgraph selection and graph-structured evidence          |
| KG²RAG             | Knowledge-guided chunk organization and retrieval         |
| RAPTOR             | Hierarchical document summaries and retrieval             |

The same generated dataset can be used to evaluate multiple implementations.

But each system must receive the same underlying information and be judged against the same answer contract.

For example, a question about a global supplier network might be tested with:

- Exact SPARQL query.
- Local neighborhood traversal.
- PPR retrieval.
- Community retrieval.
- Hierarchical summary retrieval.
- Hybrid GraphRAG retrieval.

The evaluator compares the answers and evidence, not the internal implementation.

This also makes it possible to identify where one architecture is better than another.

# **11. Prevent the evaluation system from becoming gamed**

An evolving system can gradually become optimized for its test corpus rather than for the actual problem.

There are several defenses.

## **11.1 Separate test partitions**

Maintain distinct test sets:

| Partition      | Purpose                       | Used during improvement? |
| -------------- | ----------------------------- | ------------------------ |
| Development    | Frequent feedback             | Yes                      |
| Regression     | Previously discovered defects | Yes                      |
| Validation     | Broader capability evaluation | Limited                  |
| Hidden holdout | Detect overfitting            | No                       |
| Stress         | Scale and performance         | Yes, separately          |
| Mutation       | Detect weak tests             | Yes                      |

Do not allow the automatic improvement process to inspect hidden holdout answers.

## **11.2 Mutation testing**

Deliberately introduce faults into the query system or data pipeline:

- Reverse a relationship.
- Remove subclass expansion.
- Disable inverse-property handling.
- Drop provenance.
- Change temporal comparison.
- Truncate traversal.
- Ignore a query filter.
- Replace exact matching with fuzzy matching.

A useful test suite should detect these mutations.

If it does not, it is not strong enough to justify a correctness claim.

## **11.3 Counterexample-guided test expansion**

Use a process similar to counterexample-guided abstraction refinement:

1. Propose a capability or implementation change.
2. Generate candidate scenarios.
3. Search for a counterexample.
4. Minimize the counterexample.
5. Add it to the permanent suite.
6. Refine the implementation or its specification.
7. Repeat.

This creates a continuously strengthening test corpus.

# **12. Separate correctness from retrieval quality and performance**

A critical distinction: a query can be logically correct but fail because the retrieval system never found the relevant evidence.

And a query can retrieve all the right evidence but construct an incorrect answer.

Measure these independently.

| Metric                     | What it measures                            |
| -------------------------- | ------------------------------------------- |
| Answer exactness           | Final answer matches ground truth           |
| Retrieval recall           | Required evidence was retrieved             |
| Evidence precision         | Retrieved evidence is relevant              |
| Evidence completeness      | All required supporting facts are present   |
| Inference validity         | Conclusions follow from permitted rules     |
| Entity resolution accuracy | Correct entity identities                   |
| Abstention accuracy        | Knows when the answer is unsupported        |
| Provenance completeness    | Supporting sources are correctly identified |
| Latency                    | Execution time                              |
| Resource use               | CPU, memory, storage and model calls        |

I would make the acceptance gates strict:

- **Correctness:** mandatory cases have zero errors.
- **Semantic validity:** no unsupported inferences.
- **Evidence:** all required evidence is present.
- **Robustness:** generated and adversarial tests pass within the defined scope.
- **Performance:** meets a separately defined operational budget.

A weighted average accuracy score should never allow an incorrect logical result to be hidden by many easy correct answers.

# **13. The autonomous build/evaluate/improve pipeline**

The whole system can be represented as a versioned pipeline.

```
CAPABILITY SPECIFICATION
        |
        v
GENERATE RDF SCENARIOS
        |
        v
GENERATE EXACT ANSWER KEYS
        |
        v
BUILD / MODIFY QUERY SYSTEM
        |
        v
RUN EVALUATION SUITES
        |
        v
       PASS?
      /     \
    NO       YES
    |         |
    v         v
CLASSIFY   RUN STRESS,
FAILURE    MUTATION AND
    |      HOLDOUT TESTS
    v         |
MINIMIZE    PASS?
COUNTEREXAMPLE /  \
    |         NO  YES
    v          |   |
ADD PERMANENT  |   v
REGRESSION     |  VERSION
    |          |  RELEASE
    v          |
IMPROVE DATA  |
GENERATOR AND |
QUERY SYSTEM  |
    |          |
    +----------+
         |
         v
  NEXT CAPABILITY
```

I would implement this as a DAG with explicit artifacts, not as a single autonomous agent that modifies code and decides whether its changes are good.

Every stage should have a reproducible input and output.

## **Suggested Rust interfaces**

```
#[async_trait]
pub trait ScenarioGenerator {
    async fn generate(
        &self,
        config: &GeneratorConfig,
        seed: Seed,
    ) -> Result<KnowledgeScenario>;
}

#[async_trait]
pub trait GroundTruthOracle {
    async fn evaluate(
        &self,
        scenario: &KnowledgeScenario,
        query: &QueryCase,
    ) -> Result<ExpectedAnswer>;
}

#[async_trait]
pub trait GraphRagSystem {
    async fn execute(
        &self,
        scenario: &ScenarioHandle,
        query: &QueryCase,
    ) -> Result<VerifiedAnswer>;
}

#[async_trait]
pub trait Evaluator {
    async fn evaluate(
        &self,
        expected: &ExpectedAnswer,
        actual: &VerifiedAnswer,
        contract: &EvidenceContract,
    ) -> Result<EvaluationReport>;
}

#[async_trait]
pub trait FailureAnalyzer {
    async fn analyze(
        &self,
        failure: &EvaluationFailure,
    ) -> Result<FailureDiagnosis>;
}

#[async_trait]
pub trait TestAmplifier {
    async fn expand(
        &self,
        failure: &EvaluationFailure,
        diagnosis: &FailureDiagnosis,
    ) -> Result<Vec<KnowledgeScenario>>;
}
```

One additional interface is important:

```
#[async_trait]
pub trait ImprovementCandidate {
    async fn propose(
        &self,
        failures: &[EvaluationFailure],
        capabilities: &[Capability],
    ) -> Result<ChangeSet>;

    async fn validate(
        &self,
        change: &ChangeSet,
        suite: &TestSuite,
    ) -> Result<ValidationReport>;
}
```

An improvement candidate can propose code changes, generator changes, query-planner changes, or ontology changes. But it cannot approve its own promotion.

# **14. How I would organize the Rust workspace**

I would add a dedicated co-evolution subsystem to the earlier architecture.

```
rag/
├── rag-core/
│
├── rag-knowledge/
│   ├── vocabulary/
│   ├── taxonomy/
│   ├── ontology/
│   ├── instances/
│   ├── facts/
│   └── provenance/
│
├── rag-index/
│   ├── vector/
│   ├── graph/
│   ├── communities/
│   └── hierarchy/
│
├── rag-query/
│   ├── interpretation/
│   ├── planning/
│   ├── traversal/
│   ├── reasoning/
│   ├── retrieval/
│   └── verification/
│
├── rag-runtime/
│   ├── dag/
│   ├── scheduler/
│   ├── registry/
│   └── tracing/
│
├── rag-evolution/
│   ├── capabilities/
│   ├── curriculum/
│   ├── improvement/
│   ├── failure-analysis/
│   └── promotion/
│
├── rag-synthetic/
│   ├── vocabulary/
│   ├── ontology/
│   ├── instances/
│   ├── facts/
│   ├── provenance/
│   ├── scenarios/
│   └── distributions/
│
├── rag-eval/
│   ├── oracle/
│   ├── golden/
│   ├── property/
│   ├── metamorphic/
│   ├── differential/
│   ├── adversarial/
│   ├── mutation/
│   └── reports/
│
└── rag-integrations/
    ├── oxigraph/
    ├── falkordb/
    ├── postgres/
    ├── reasoners/
    └── llm-providers/
```

The separation between `rag-synthetic`, `rag-eval`, and `rag-evolution` is deliberate.

- `rag-synthetic` creates test worlds.
- `rag-eval` determines whether a system is correct.
- `rag-evolution` decides how to improve it.

None should be allowed to silently assume the responsibilities of another.

# **15. A concrete implementation roadmap**

I would build this in phases, with each phase producing a usable system.

| Phase | Deliverable                  | Acceptance condition                              |
| ----- | ---------------------------- | ------------------------------------------------- |
| 1     | RDF scenario format          | Reproducible datasets and answer keys             |
| 2     | Basic generator              | Entities, classes, predicates, relationships      |
| 3     | Reference oracle             | Exact SPARQL and graph answers                    |
| 4     | Basic query engine           | Exact lookup and direct relations                 |
| 5     | Test framework               | Golden, property and metamorphic tests            |
| 6     | Ontology generator           | Taxonomies, inverse and subclass axioms           |
| 7     | Reasoning engine             | Verified supported inference profile              |
| 8     | GraphRAG query planner       | Multi-hop, typed traversal and evidence           |
| 9     | Provenance and temporal data | Bitemporal and source-aware answers               |
| 10    | Failure amplification        | Minimized counterexamples become regression tests |
| 11    | Autonomous improvement       | Controlled candidate changes and promotion        |
| 12    | Multi-architecture benchmark | Comparable evaluation of GraphRAG implementations |

I would not start with large synthetic graphs. Start with tiny graphs where the expected answer can be inspected manually. Then scale the same scenarios.

For example, the first 100 tests could be tiny, hand-auditable graphs. The next 1,000 could be generated variants. Later, the same semantic scenarios can be expanded to millions of triples to evaluate retrieval and performance.

# **16. The most important additional idea: make the generator a specification compiler**

There is one design improvement I would strongly recommend.

Instead of generating RDF directly from random parameters, have the generator start with an abstract semantic specification.

For example:

```
pub struct ScenarioSpec {
    pub concepts: Vec<ConceptSpec>,
    pub entities: Vec<EntitySpec>,
    pub facts: Vec<FactSpec>,
    pub rules: Vec<RuleSpec>,
    pub questions: Vec<QuestionSpec>,
    pub transformations: Vec<TransformationSpec>,
}
```

The generator then compiles this specification into multiple artifacts:

**One semantic specification**

**RDF dataset**

Asserted facts, named graphs, instances

**OWL / SKOS**

Classes, properties, axioms, taxonomy

**Ground truth**

Expected answers and entailments

**Natural-language questions**

Paraphrases, ambiguity, complexity

**Provenance**

Sources and derivation traces

**Mutations**

Controlled changes and expected effects

This avoids a dangerous situation in which the generator creates an RDF dataset and then tries to guess what the correct answers should be.

The semantic specification is the source of truth. RDF serialization, expected answers, and test questions are all derived from it.

For logical entailment, the ground-truth compiler should use a separate trusted reasoner or a formally defined supported fragment. It must not merely assume that the generator's intended facts are entailed by whatever axioms it happened to emit.

This also makes it possible to generate multiple equivalent RDF representations of the same semantic world and check that the query system produces equivalent answers.

# **17. What "exactly correct" should mean in this framework**

I would define a formal correctness envelope for every released capability.

A capability is verified only if:

1. **Semantic correctness:** It implements the specified RDF, ontology, and query semantics.
2. **Answer correctness:** Its structured answers match the independent oracle.
3. **Evidence correctness:** Its supporting facts and derivations are valid.
4. **Negative correctness:** It does not return unsupported conclusions.
5. **Ambiguity correctness:** It identifies when an answer is not uniquely determined.
6. **Reproducibility:** Results can be recreated from versioned inputs and seeds.
7. **Regression safety:** Previously verified capabilities remain correct after changes.

There should also be an explicit statement of the supported semantics. For example, an implementation that supports RDFS and a specified OWL 2 RL subset must not claim general OWL 2 DL correctness.

Likewise, if the natural-language interpreter is probabilistic, you can verify the execution after interpretation, but cannot claim that it always interprets every possible human question correctly. You can instead establish a bounded, tested interpretation contract, and require clarification or abstention outside it.

## **My strongest recommendation**

Make the entire system **specification-driven, counterexample-guided, and independently verified**.

The most important architectural relationship is:

- The generator produces a semantic world.
- The oracle establishes what is true in that world.
- The GraphRAG system tries to discover and answer questions about it.
- The evaluator finds discrepancies.
- The improvement engine converts discrepancies into permanent knowledge about how the system must behave.

That gives you something more valuable than a conventional GraphRAG benchmark: an evolving engineering environment in which the data model, ontology, generator, retrieval algorithms, reasoning system, and evaluation corpus improve together.

It also provides a natural path toward your larger objective: a low-LLM or no-LLM RDF reasoning engine where LLMs are used selectively for interpretation and proposal generation, while the actual correctness of the resulting knowledge operations is determined by deterministic semantics, executable contracts, and independent verification.
