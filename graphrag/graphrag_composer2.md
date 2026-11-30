# **Ontology and Knowledge Graph Construction Framework in Rust**

I would extend the previous `rag-core` design with a second major subsystem: **Knowledge Engineering (KE)**.

Its responsibility is to turn unstructured and semi-structured information into a continuously evolving, validated, queryable knowledge base.

This subsystem should not just extract triples. It should be able to discover the vocabulary of a domain, infer its conceptual structure, construct taxonomies, generate OWL ontologies, align them with existing ontologies, and manage the lifecycle of individual instances.

The goal is to make the resulting knowledge base usable by all eight GraphRAG architectures, without requiring each retrieval implementation to have its own ontology-building process.

There is an important architectural distinction:

- **Ontology engineering:** discovers and defines what kinds of things exist, what properties they have, and what relationships are valid.
- **Knowledge graph engineering:** identifies actual entities and facts, creates instances, and maintains their relationships.
- **Knowledge maintenance:** validates, reconciles, updates, merges and retires both schemas and instances.
- **Retrieval preparation:** builds the indexes and representations required by different GraphRAG algorithms.

I would call this subsystem `rag-knowledge`.

## **1. Overall architecture**

**Source data**

Documents · APIs · CRM · databases · existing RDF · files

**1. Domain discovery**

Term extraction · entity discovery · relation discovery · candidate concepts

**Taxonomy builder**

Clustering · hierarchy inference · classification

**Ontology aligner**

Existing vocabulary matching · equivalence · mapping

**2. Ontology construction**

OWL classes · properties · restrictions · domains · ranges · axioms

**3. Validation and governance**

SHACL · consistency checking · competency questions · versioning · approval

**4. Instance engineering**

Entity resolution · CRUD · relation creation · deduplication · provenance

**5. Knowledge database**

RDF store · indexes · graph projections · materialized inferences

**GraphRAG adapters**

TrustGraph · HippoRAG · KAG · LightRAG · GraphRAG · G-Retriever · KG²RAG · RAPTOR

The central idea is that the ontology and instance database are canonical. The different GraphRAG implementations get specialized projections and indexes derived from that canonical knowledge.

# **2. The central data model**

I would use four distinct data layers.

| Layer      | Contents                             | Example                          |
| ---------- | ------------------------------------ | -------------------------------- |
| Vocabulary | Terms and lexical variants           | Customer, client, account        |
| Ontology   | Classes, properties, axioms          | Customer is a subclass of Person |
| Instances  | Real-world entities and facts        | Acme is a customer               |
| Evidence   | Original observations and provenance | CRM record, email, document      |

Do not collapse these into one RDF graph without preserving their distinctions.

For example, the term `Customer` could exist as:

- A lexical term discovered in documents.
- A proposed ontology class.
- A formally accepted OWL class.
- A classification applied to individual instances.

Those are four different states of knowledge.

## **2.1 Core ontology model**

I would use an intermediate ontology representation (Ontology IR) that is independent of OWL serialization.

This is important because the framework should be able to build an ontology, validate it, compare it, and modify it before committing it to an RDF store.

```
pub struct Ontology {
    pub id: OntologyId,
    pub version: Version,
    pub terms: Vec<TermDefinition>,
    pub classes: Vec<ClassDefinition>,
    pub properties: Vec<PropertyDefinition>,
    pub axioms: Vec<OntologyAxiom>,
    pub mappings: Vec<OntologyMapping>,
}

pub struct ClassDefinition {
    pub id: TermId,
    pub labels: Vec<Label>,
    pub parents: Vec<TermId>,
    pub descriptions: Vec<String>,
}

pub struct PropertyDefinition {
    pub id: TermId,
    pub kind: PropertyKind,
    pub domain: Vec<TermId>,
    pub range: Vec<TermId>,
    pub characteristics: Vec<PropertyCharacteristic>,
}

pub enum PropertyKind {
    Object,
    Datatype,
    Annotation,
}

pub enum PropertyCharacteristic {
    Functional,
    InverseFunctional,
    Transitive,
    Symmetric,
    Asymmetric,
    Reflexive,
    Irreflexive,
}
```

For a complete OWL implementation, add class expressions and property restrictions.

```
pub enum ClassExpression {
    Named(TermId),
    Intersection(Vec<ClassExpression>),
    Union(Vec<ClassExpression>),
    Complement(Box<ClassExpression>),

    Restriction {
        property: TermId,
        kind: RestrictionKind,
    },
}

pub enum RestrictionKind {
    SomeValuesFrom(Box<ClassExpression>),
    AllValuesFrom(Box<ClassExpression>),
    HasValue(RdfValue),
    MinCardinality(u32),
    MaxCardinality(u32),
    ExactCardinality(u32),
}
```

This provides a foundation for OWL class equivalence, disjointness, restrictions, subclass relationships and property axioms.

I would keep the IR open to OWL 2 DL features rather than pretending that a simple class/property model is a complete ontology representation.

## **2.2 Vocabulary model**

Vocabulary discovery deserves its own representation.

```
pub struct TermDefinition {
    pub id: TermId,
    pub canonical_label: String,
    pub labels: Vec<Label>,
    pub variants: Vec<String>,
    pub definitions: Vec<String>,
    pub semantic_type: Option<TermCategory>,
    pub frequency: u64,
    pub confidence: f32,
    pub evidence: Vec<EvidenceRef>,
}

pub struct Label {
    pub value: String,
    pub language: Option<String>,
    pub kind: LabelKind,
}

pub enum LabelKind {
    Preferred,
    Alternative,
    Abbreviation,
    Synonym,
    FormerName,
}
```

This lets you discover that:

```
customer
client
account
buyer
purchaser
```

are potentially related terms without prematurely deciding that they are identical.

That distinction becomes important when constructing domain-specific ontologies.

For example, in CRM, `Account` and `Customer` might overlap but are not necessarily equivalent.

# **3. Automatic term and concept discovery**

This should be a multi-stage process, not a single LLM extraction prompt.

I would implement a `VocabularyDiscovery` subsystem.

## **3.1 Discovery pipeline**

**Input extraction**

Extract noun phrases, named entities, abbreviations, technical expressions, predicates and recurring phrases.

**Normalization**

Lemmatization, case normalization, language detection, acronym expansion and spelling normalization.

**Candidate aggregation**

Combine lexical matches, contextual embeddings, co-occurrence statistics and source metadata.

**Concept disambiguation**

Distinguish homonyms, synonyms, related concepts, instances and generic terms.

**Canonical vocabulary**

Assign stable concept IDs and preserve all lexical variants and evidence.

### **Discovery techniques**

I would combine several algorithms:

| Technique                   | What it discovers                     | LLM required              |
| --------------------------- | ------------------------------------- | ------------------------- |
| Statistical term extraction | Frequent domain phrases               | No                        |
| POS/noun phrase extraction  | Candidate concepts                    | No                        |
| NER                         | Named entity types and mentions       | No, depending on model    |
| TF-IDF / C-value            | Domain-specific terminology           | No                        |
| Embedding clustering        | Semantically similar terms            | No, once embeddings exist |
| Co-occurrence analysis      | Related concepts                      | No                        |
| Predicate extraction        | Candidate relationships               | Usually                   |
| Definition extraction       | Concept definitions                   | Often                     |
| Contextual disambiguation   | Different meanings of identical terms | Sometimes                 |

A useful approach is to treat term extraction and concept identification separately.

For example:

```
"Apple released a new product."
"Apple is a major supplier."
"Apple increased its revenue."
```

The string `Apple` may refer to an organization in all three cases, but the same surface form could also refer to a fruit in other contexts.

You want a canonical concept ID with multiple observed mentions, not one ontology class for every distinct spelling.

## **3.2 Rust interface**

```
#[async_trait]
pub trait VocabularyDiscoverer: Send + Sync {
    async fn discover(
        &self,
        input: &DiscoveryInput,
        ctx: &DiscoveryContext,
    ) -> Result<DiscoveryOutput>;
}

pub struct DiscoveryOutput {
    pub candidates: Vec<TermCandidate>,
    pub relations: Vec<TermRelationCandidate>,
    pub mentions: Vec<TermMention>,
}

pub struct TermCandidate {
    pub label: String,
    pub variants: Vec<String>,
    pub category: Option<TermCategory>,
    pub confidence: f32,
    pub evidence: Vec<EvidenceRef>,
}

pub enum TermCategory {
    EntityType,
    RelationshipType,
    Attribute,
    EventType,
    Process,
    Role,
    Measurement,
    AbstractConcept,
    Unknown,
}
```

I would provide multiple discoverers and combine their results using a `VocabularyMerger`.

## **3.3 Term resolution**

This is where you need a distinct interface.

```
#[async_trait]
pub trait TermResolver: Send + Sync {
    async fn resolve(
        &self,
        candidates: Vec<TermCandidate>,
        ctx: &ResolutionContext,
    ) -> Result<Vec<ResolvedTerm>>;
}
```

Possible resolution methods:

- Exact normalized label matching.
- Synonym dictionaries.
- WordNet synsets.
- Embedding similarity.
- Contextual similarity.
- Existing ontology lookup.
- LLM disambiguation.

The resolver should distinguish these relationships:

```
pub enum TermRelation {
    ExactSynonym,
    NearSynonym,
    BroaderThan,
    NarrowerThan,
    RelatedTo,
    AcronymOf,
    TranslationOf,
    HomonymOf,
}
```

Do not automatically merge `NearSynonym` into `ExactSynonym`.

For example:

```
Customer ≈ Account
Customer ≠ Account
```

Depending on the domain, an account may exist before it becomes a customer.

This distinction prevents destructive ontology construction.

# **4. Automatic taxonomy construction**

After discovering concepts, the framework needs to infer hierarchical relationships.

This should be a separate process from synonym resolution.

A taxonomy represents `is-a` relationships:

```
Organization
    |
    +-- CommercialOrganization
    |       |
    |       +-- Manufacturer
    |       +-- Distributor
    |       +-- Retailer
    |
    +-- NonProfitOrganization
    |
    +-- GovernmentOrganization
```

It should not confuse:

- `is-a`
- `part-of`
- `has-role`
- `related-to`
- `causes`
- `participates-in`

Those are fundamentally different relationships.

## **4.1 Taxonomy inference**

I would use five sources of evidence:

| Method                    | Example                                                      |
| ------------------------- | ------------------------------------------------------------ |
| Lexical hierarchy         | Vehicle → Motor vehicle                                      |
| Definition analysis       | A manufacturer is an organization that manufactures products |
| Distributional similarity | Similar contextual usage                                     |
| Relation extraction       | X is a type of Y                                             |
| Existing ontologies       | WordNet, schema.org, DOLCE                                   |

The most useful non-LLM technique is **distributional inclusion**.

If every context in which `Manufacturer` occurs is largely covered by contexts in which `Organization` occurs, that is evidence for a narrower-than relationship.

You can combine this with explicit hypernym patterns:

```
X is a type of Y
X is a kind of Y
X is a subclass of Y
Y includes several types of X
```

These patterns provide candidate taxonomy edges.

## **4.2 Taxonomy builder interface**

```
#[async_trait]
pub trait TaxonomyBuilder: Send + Sync {
    async fn build(
        &self,
        terms: &[ResolvedTerm],
        relations: &[TermRelationCandidate],
        ctx: &TaxonomyContext,
    ) -> Result<Taxonomy>;
}

pub struct Taxonomy {
    pub concepts: Vec<TermId>,
    pub edges: Vec<TaxonomyEdge>,
}

pub struct TaxonomyEdge {
    pub child: TermId,
    pub parent: TermId,
    pub confidence: f32,
    pub evidence: Vec<EvidenceRef>,
}
```

I would implement:

1. Lexical taxonomy builder.
2. Statistical taxonomy builder.
3. Embedding-based hierarchical clustering.
4. Definition-based taxonomy builder.
5. LLM-assisted taxonomy builder.
6. Taxonomy merger.

The merger should resolve conflicting parent assignments and detect cycles.

A taxonomy can be a DAG rather than a strict tree because multiple inheritance is legitimate.

For example, a `MedicalDeviceManufacturer` can be both a `Manufacturer` and a `HealthcareIndustryOrganization`.

## **4.3 Important distinction: taxonomy versus ontology**

Taxonomy:

```
Manufacturer
    is-a Organization
```

Ontology:

```
Manufacturer
    is-a Organization

Manufacturer
    manufactures some Product

Product
    manufactured_by some Manufacturer

Manufacturer
    has headquarters some Location
```

A taxonomy is only the class hierarchy. The ontology also describes properties, constraints and formal relationships.

The taxonomy builder should therefore produce candidate class hierarchies, not attempt to generate the entire ontology.

# **5. Automatic OWL ontology construction**

This is the most substantial part of the subsystem.

I would create an `OntologyBuilder` that consumes:

- Canonical vocabulary.
- Taxonomies.
- Relationship candidates.
- Extracted definitions.
- Existing ontology mappings.
- Domain constraints.
- Competency questions.

It produces an ontology IR, which is then serialized to OWL/RDF.

## **5.1 Ontology induction**

The process:

**Candidate classes**

Identify entity types, events, roles, processes and abstract concepts.

**Candidate properties**

Extract subject-predicate-object patterns and identify object versus datatype properties.

**Domain and range inference**

Determine expected subject and object types using observed instances and evidence.

**Axiom construction**

Infer subclass, equivalence, disjointness, cardinality, restrictions and property characteristics.

**Formal validation**

Check consistency, satisfiability, SHACL constraints and competency questions.

**Versioned ontology proposal**

Publish an immutable candidate version for approval or controlled deployment.

## **5.2 Additional OWL structures**

The earlier `Ontology IR` needs a few more constructs to cover real OWL ontologies.

```
pub enum OntologyAxiom {
    SubClassOf(ClassExpression, ClassExpression),

    EquivalentClasses(Vec<ClassExpression>),

    DisjointClasses(Vec<ClassExpression>),

    SubPropertyOf(TermId, TermId),

    EquivalentProperties(Vec<TermId>),

    InverseProperties(TermId, TermId),

    Domain(TermId, ClassExpression),

    Range(TermId, ClassExpression),

    PropertyCharacteristic(
        TermId,
        PropertyCharacteristic,
    ),

    SameIndividual(Vec<TermId>),

    DifferentIndividuals(Vec<TermId>),
}
```

I would also support:

- Object property chains.
- Qualified cardinality restrictions.
- Keys.
- Datatype definitions.
- Annotation axioms.
- Negative property assertions.
- All OWL 2 DL class expressions.

The goal should be to preserve the expressivity of OWL 2 DL in the IR, even if the automatic builder initially supports only a subset.

## **5.3 Infer relationships and property types**

Consider the following observed facts:

```
Acme manufactures Widget
Widget is used by Customer
Acme employs Alice
Alice manages Project X
```

The ontology builder should infer candidate properties:

```
manufactures:
    Domain: Organization
    Range: Product
    Type: ObjectProperty

usedBy:
    Domain: Product
    Range: Customer
    Type: ObjectProperty

employs:
    Domain: Organization
    Range: Person
    Type: ObjectProperty

manages:
    Domain: Person
    Range: Project
    Type: ObjectProperty
```

For literal-valued properties:

```
Acme has legal name "Acme Corporation"
Acme has employee count 250
```

Infer:

```
legalName:
    Domain: Organization
    Range: xsd:string
    Type: DatatypeProperty

employeeCount:
    Domain: Organization
    Range: xsd:integer
    Type: DatatypeProperty
```

However, observed domain and range types are hypotheses, not proofs.

A property may have multiple valid domains and ranges. OWL's semantics also make multiple `rdfs:domain` and `rdfs:range` statements conjunctive, which can be surprising.

For operational validation, I would use SHACL shapes separately from OWL axioms.

For example:

```
:OrganizationShape
    a sh:NodeShape ;
    sh:targetClass :Organization ;
    sh:property [
        sh:path :legalName ;
        sh:datatype xsd:string ;
        sh:minCount 1 ;
    ] .
```

OWL expresses logical semantics; SHACL expresses data-quality requirements.

Do not automatically convert every observed cardinality into an OWL cardinality restriction. Observing one email address does not establish that a person can only have one email address.

## **5.4 Competency questions**

This is a particularly important validation mechanism.

For every generated ontology, automatically create questions it should be able to answer.

Examples:

- Which companies manufacture products?
- Which people manage projects?
- Which customers purchased a product?
- Which employees belong to multiple departments?
- Which projects are delayed?

Translate these into SPARQL or another executable representation.

If the ontology cannot express or answer its intended competency questions, the construction process is incomplete.

This gives you a deterministic way to evaluate whether the ontology is useful for GraphRAG rather than merely syntactically valid OWL.

# **6. Existing ontology discovery and alignment**

I would make ontology alignment an independent subsystem.

It should discover existing vocabulary rather than inventing new classes and properties whenever possible.

The main sources I would support are:

| Ontology   | Purpose                                   |
| ---------- | ----------------------------------------- |
| DOLCE      | Foundational conceptual categories        |
| Gist       | General business and information concepts |
| FIBO       | Financial entities and relationships      |
| Schema.org | Web and business concepts                 |
| PROV-O     | Provenance                                |
| SKOS       | Taxonomies and controlled vocabularies    |
| FOAF       | People and organizations                  |
| OWL-Time   | Time and temporal relationships           |
| QUDT       | Units and measurements                    |

The important thing is that ontology alignment must distinguish exact equivalence from weaker associations.

## **6.1 Alignment model**

```
pub struct OntologyMapping {
    pub source: TermId,
    pub target: TermId,
    pub relation: MappingRelation,
    pub confidence: f32,
    pub evidence: Vec<EvidenceRef>,
    pub status: MappingStatus,
}

pub enum MappingRelation {
    EquivalentClass,
    SubClassOf,
    SuperClassOf,
    EquivalentProperty,
    SubPropertyOf,
    ExactMatch,
    CloseMatch,
    RelatedMatch,
}

pub enum MappingStatus {
    Candidate,
    Accepted,
    Rejected,
    Deprecated,
}
```

For actual OWL serialization, mappings should use the correct vocabulary:

| Mapping                     | RDF/OWL representation   |
| --------------------------- | ------------------------ |
| Equivalent classes          | `owl:equivalentClass`    |
| Equivalent properties       | `owl:equivalentProperty` |
| Subclass                    | `rdfs:subClassOf`        |
| Subproperty                 | `rdfs:subPropertyOf`     |
| Exact lexical concept match | `skos:exactMatch`        |
| Close lexical concept match | `skos:closeMatch`        |
| Related concept             | `skos:relatedMatch`      |

These relations are not interchangeable. In particular, `skos:exactMatch` does not have the same logical meaning as `owl:equivalentClass`.

## **6.2 Ontology aligner interface**

```
#[async_trait]
pub trait OntologyAligner: Send + Sync {
    async fn discover(
        &self,
        ontology: &Ontology,
        catalog: &OntologyCatalog,
        ctx: &AlignmentContext,
    ) -> Result<Vec<OntologyMapping>>;

    async fn evaluate(
        &self,
        mappings: &[OntologyMapping],
        ctx: &AlignmentContext,
    ) -> Result<Vec<MappingEvaluation>>;
}
```

The catalog should support:

- Local ontology repositories.
- Downloaded ontology snapshots.
- Versioned ontology packages.
- SPARQL endpoints.
- Search indexes over class/property labels.
- External ontology lookup services.

### **Alignment algorithm**

I would combine:

1. Exact URI and label matching.
2. Synonym and lexical matching.
3. Definition similarity.
4. Structural similarity.
5. Domain/range compatibility.
6. Instance overlap.
7. Embedding similarity.
8. LLM-assisted disambiguation.

An important refinement is to use ontology structure as evidence.

For example, a candidate class may have a very similar label to an existing class, but its parent classes and property restrictions may be incompatible.

A mapping should not be accepted just because its embedding similarity is high.

# **7. Instance engineering: full CRUD and entity resolution**

Once the ontology is constructed, the framework needs to populate and maintain its instances.

I would make this a separate `InstanceManager`.

It should support ordinary CRUD, but also operations that a conventional CRUD interface does not provide:

- Entity resolution.
- Deduplication.
- Identity merging.
- Relationship management.
- Type classification.
- Fact retraction.
- Temporal updates.
- Provenance management.
- Conflict resolution.

## **7.1 Instance model**

```
pub struct Instance {
    pub id: InstanceId,
    pub types: Vec<TermId>,
    pub properties: Vec<InstanceProperty>,
    pub provenance: Vec<EvidenceRef>,
    pub status: InstanceStatus,
}

pub struct InstanceProperty {
    pub predicate: TermId,
    pub values: Vec<InstanceValue>,
}

pub enum InstanceValue {
    Reference(InstanceId),
    Literal(RdfValue),
}

pub enum InstanceStatus {
    Active,
    Deprecated,
    Merged,
    Deleted,
}
```

An instance should have a stable identity independent of its labels.

For example:

```
Instance ID: entity:company:1234

Type:
    Organization
    Manufacturer

Properties:
    legalName = "Acme Corporation"
    headquarters = entity:location:5678
    manufactures = entity:product:9876
```

The reference to another instance should remain a typed relationship, not become an embedded string.

## **7.2 CRUD interface**

```
#[async_trait]
pub trait InstanceManager: Send + Sync {
    async fn create(
        &self,
        input: InstanceInput,
        ctx: &MutationContext,
    ) -> Result<Instance>;

    async fn read(
        &self,
        id: &InstanceId,
        ctx: &ReadContext,
    ) -> Result<Option<Instance>>;

    async fn update(
        &self,
        id: &InstanceId,
        changes: InstancePatch,
        ctx: &MutationContext,
    ) -> Result<Instance>;

    async fn delete(
        &self,
        id: &InstanceId,
        ctx: &MutationContext,
    ) -> Result<MutationReceipt>;
}
```

For production use, I would also expose bulk operations:

```
async fn create_many(
    inputs: Vec<InstanceInput>,
    ctx: &MutationContext,
) -> Result<BulkMutationReceipt>;

async fn update_many(
    changes: Vec<InstancePatch>,
    ctx: &MutationContext,
) -> Result<BulkMutationReceipt>;
```

These should be transactional or explicitly report partial success.

## **7.3 Relationship CRUD**

Relationships should have their own interface.

```
#[async_trait]
pub trait RelationshipManager: Send + Sync {
    async fn create(
        &self,
        relation: RelationInput,
        ctx: &MutationContext,
    ) -> Result<RelationId>;

    async fn read(
        &self,
        id: &RelationId,
    ) -> Result<Option<Relation>>;

    async fn update(
        &self,
        id: &RelationId,
        patch: RelationPatch,
        ctx: &MutationContext,
    ) -> Result<Relation>;

    async fn delete(
        &self,
        id: &RelationId,
        ctx: &MutationContext,
    ) -> Result<MutationReceipt>;
}
```

This distinction matters because a relationship is not just an attribute.

For example:

```
Alice works_for Acme
```

The relationship might have its own properties:

```
start_date = 2023-01-01
end_date = null
employment_type = full_time
source = CRM
confidence = 0.98
```

In RDF, this requires an explicit representation such as a qualified relationship node, RDF-star annotation, or a separate statement/provenance graph. The framework should not silently discard those details when exporting to ordinary triples.

## **7.4 Entity resolution**

This is arguably more important than CRUD itself.

Suppose the source data contains:

```
Acme Corporation
ACME Corp.
Acme
Acme Inc.
```

You want to determine whether these refer to the same organization.

I would create an independent `EntityResolver`:

```
#[async_trait]
pub trait EntityResolver: Send + Sync {
    async fn resolve(
        &self,
        candidate: EntityCandidate,
        ctx: &ResolutionContext,
    ) -> Result<EntityResolution>;
}
```

```
pub enum EntityResolution {
    Existing {
        id: InstanceId,
        confidence: f32,
    },

    New {
        proposed_id: InstanceId,
    },

    Ambiguous {
        candidates: Vec<ResolutionCandidate>,
    },
}
```

Resolution signals:

| Signal               | Example                    |
| -------------------- | -------------------------- |
| Exact identifier     | Tax ID, CRM ID             |
| Normalized name      | ACME Corp.                 |
| Aliases              | Acme Corporation           |
| Address              | Same registered address    |
| Domain               | acme.com                   |
| Relationships        | Same subsidiaries          |
| Embedding similarity | Similar descriptions       |
| Context              | Same industry and location |

Use deterministic identifiers and hard constraints first, then probabilistic matching.

Do not automatically merge entities based on embedding similarity alone.

## **7.5 Merge and split**

Add two operations that are often missing from knowledge graph APIs:

```
async fn merge(
    &self,
    source: InstanceId,
    target: InstanceId,
    ctx: &MutationContext,
) -> Result<MergeReceipt>;

async fn split(
    &self,
    source: InstanceId,
    partition: InstancePartition,
    ctx: &MutationContext,
) -> Result<Vec<InstanceId>>;
```

Merging should preserve aliases, provenance and historical identity references.

Splitting should allow incorrectly merged entities to be separated without losing the source evidence.

For CRM, this is particularly important because an organization can have several accounts, contacts and historical identities.

# **8. Knowledge maintenance and reconciliation**

I would introduce a dedicated `KnowledgeMaintainer`.

Its job is to reconcile new information with existing facts.

Consider:

```
Existing:
    Acme employee_count = 100

New:
    Acme employee_count = 120
```

The system should not simply insert a second fact or silently overwrite the first.

It should understand:

- Whether this is a correction.
- Whether the values refer to different dates.
- Whether the new source is more authoritative.
- Whether both values are legitimate observations.
- Whether the original fact should be retracted.

## **8.1 Fact lifecycle**

```
pub struct Fact {
    pub id: FactId,
    pub subject: InstanceId,
    pub predicate: TermId,
    pub object: InstanceValue,

    pub valid_time: Option<TimeRange>,
    pub observed_time: Timestamp,

    pub provenance: Vec<EvidenceRef>,
    pub confidence: Option<f32>,
    pub status: FactStatus,
}

pub enum FactStatus {
    Proposed,
    Accepted,
    Rejected,
    Superseded,
    Retracted,
}
```

I would use a bitemporal model:

- `valid_time`: when the fact is true in the modeled world.
- `observed_time`: when the system learned or recorded the fact.

This allows historical queries and corrections without deleting history.

For example:

```
Acme employee count = 100
Valid: 2024
Observed: 2024-12-01

Acme employee count = 120
Valid: 2025
Observed: 2025-02-01
```

These are not contradictory.

## **8.2 Reconciliation interface**

```
#[async_trait]
pub trait FactReconciler: Send + Sync {
    async fn reconcile(
        &self,
        incoming: Vec<FactCandidate>,
        existing: Vec<Fact>,
        ctx: &ReconciliationContext,
    ) -> Result<ReconciliationResult>;
}
```

Possible results:

```
pub enum ReconciliationAction {
    Insert(FactCandidate),
    Update(FactId, FactCandidate),
    Supersede(FactId, FactCandidate),
    Retract(FactId),
    Merge(FactId, FactId),
    KeepBoth,
    Reject(FactCandidate),
    NeedsReview(FactCandidate),
}
```

The reconciler can combine deterministic constraints, source authority, temporal reasoning, confidence and LLM assistance.

**Important:** LLM-extracted facts should initially be proposals. A deterministic validation and reconciliation stage should decide whether they become accepted knowledge.

# **9. Ontology governance and evolution**

Ontologies are not static.

As new documents and data sources arrive, the system will discover:

- New classes.
- New relationships.
- New attributes.
- New subtypes.
- Previously unknown synonyms.
- Conflicting definitions.
- Better mappings to existing vocabularies.

I would implement ontology changes as versioned transactions.

## **9.1 Change proposal model**

```
pub struct OntologyChangeSet {
    pub id: ChangeSetId,
    pub base_version: Version,
    pub changes: Vec<OntologyChange>,
    pub evidence: Vec<EvidenceRef>,
    pub confidence: f32,
}

pub enum OntologyChange {
    AddClass(ClassDefinition),
    UpdateClass(ClassDefinition),
    DeprecateClass(TermId),

    AddProperty(PropertyDefinition),
    UpdateProperty(PropertyDefinition),
    DeprecateProperty(TermId),

    AddAxiom(OntologyAxiom),
    RemoveAxiom(OntologyAxiom),

    AddMapping(OntologyMapping),
}
```

The process:

1. Discover candidate concepts.
2. Generate ontology modifications.
3. Compare with the current ontology.
4. Check logical consistency.
5. Validate instance compatibility.
6. Run competency questions.
7. Produce a migration plan.
8. Commit a new ontology version.
9. Update derived indexes.

I would use a two-phase commit conceptually:

- Prepare: validate all changes and build the new version.
- Commit: atomically activate the new version.

Never let an automatically generated ontology modification silently change the semantics of existing instances.

## **9.2 Validation interfaces**

```
#[async_trait]
pub trait OntologyValidator: Send + Sync {
    async fn validate(
        &self,
        ontology: &Ontology,
        ctx: &ValidationContext,
    ) -> Result<ValidationReport>;
}
```

Implement separate validators for:

| Validator       | Responsibility                                       |
| --------------- | ---------------------------------------------------- |
| Structural      | Duplicate IDs, missing references, invalid hierarchy |
| OWL consistency | Logical contradictions and unsatisfiable classes     |
| SHACL           | Instance shape and datatype constraints              |
| Mapping         | Conflicting ontology alignments                      |
| Competency      | Can required queries be answered?                    |
| Migration       | Existing instances remain valid                      |
| Queryability    | Required retrieval indexes can be built              |

One subtle point: OWL's open-world semantics mean missing information is not automatically a violation. SHACL can enforce operational data requirements without incorrectly changing the ontology's logical semantics.

# **10. Graph database architecture and physical storage**

I would not make the ontology builder responsible for choosing one particular graph database.

Instead, introduce a canonical knowledge store with multiple physical projections.

The RDF representation is authoritative, while GraphRAG-specific indexes are derived views.

## **10.1 Recommended named graph organization**

I would separate the knowledge base into named graphs:

| Graph        | Contents                                       |
| ------------ | ---------------------------------------------- |
| `ontology`   | OWL classes, properties and axioms             |
| `vocabulary` | SKOS concepts, labels, synonyms and taxonomies |
| `instances`  | Canonical instance data                        |
| `asserted`   | Facts explicitly extracted or imported         |
| `inferred`   | Facts produced by reasoning                    |
| `provenance` | PROV-O records and source references           |
| `alignment`  | Links to external ontologies                   |
| `proposals`  | Unapproved ontology and fact changes           |
| `history`    | Change events and previous versions            |

These can be separate named graphs in one RDF database or separate physical stores.

For example:

```
GRAPH <urn:kg:ontology> {
    :Manufacturer rdfs:subClassOf :Organization .
}

GRAPH <urn:kg:instances> {
    :Acme rdf:type :Manufacturer .
}

GRAPH <urn:kg:provenance> {
    :Fact123 prov:wasDerivedFrom :Document456 .
}

GRAPH <urn:kg:inferred> {
    :Acme rdf:type :Organization .
}
```

This separation is valuable for:

- Auditing.
- Rebuilding inferred knowledge.
- Reverting ontology changes.
- Distinguishing assertions from deductions.
- Controlling which evidence is available to a particular GraphRAG query.

## **10.2 Storage abstraction**

I would add a `KnowledgeBackend` interface beneath the ontology and instance management APIs.

```
#[async_trait]
pub trait KnowledgeBackend: Send + Sync {
    async fn read(
        &self,
        query: KnowledgeQuery,
    ) -> Result<KnowledgeResult>;

    async fn write(
        &self,
        transaction: KnowledgeTransaction,
    ) -> Result<CommitReceipt>;

    async fn capabilities(
        &self,
    ) -> Result<BackendCapabilities>;
}
```

Capabilities:

```
pub struct BackendCapabilities {
    pub rdf: bool,
    pub sparql: bool,
    pub transactions: bool,
    pub named_graphs: bool,
    pub reasoning: bool,
    pub full_text: bool,
    pub vector_search: bool,
    pub graph_traversal: bool,
    pub temporal_queries: bool,
}
```

This lets the framework support:

- Oxigraph.
- A custom Rust RDF store.
- FalkorDB.
- Neo4j.
- PostgreSQL.
- SQLite.
- Parquet-backed analytical storage.
- Multiple backends simultaneously.

I would not require every backend to implement every capability.

For example, an analytical Parquet backend may support large-scale scans but not transactional graph updates. The capability system should make that explicit.

## **10.3 Graph projections**

A major feature should be a `GraphProjector`.

It creates specialized views of the canonical RDF knowledge base.

```
#[async_trait]
pub trait GraphProjector: Send + Sync {
    async fn project(
        &self,
        source: &KnowledgeBackend,
        config: ProjectionConfig,
    ) -> Result<ProjectionReceipt>;
}
```

Possible projections:

| Projection               | Optimized for                   |
| ------------------------ | ------------------------------- |
| RDF statement index      | SPARQL and exact triples        |
| Property graph           | Fast graph traversal            |
| Entity embedding index   | HippoRAG-style seed retrieval   |
| Relation embedding index | Predicate-aware semantic search |
| PPR adjacency index      | Associative graph retrieval     |
| Community index          | Microsoft GraphRAG              |
| Chunk relationship index | KG²RAG                          |
| Tree index               | RAPTOR                          |
| PCST graph index         | G-Retriever                     |
| Text index               | BM25 and lexical lookup         |

The important idea is that these projections can be regenerated.

They should never become the authoritative source of facts.

# **11. Automatically optimizing the knowledge graph for different RAG algorithms**

I would introduce a `RagIndexPlanner`.

It examines the ontology, instance graph, data characteristics and intended retrieval algorithms, then determines what indexes need to be created.

For example:

| RAG algorithm      | Required graph preparation                                   |
| ------------------ | ------------------------------------------------------------ |
| TrustGraph         | RDF adjacency, entity embeddings, label mappings, provenance |
| HippoRAG 2         | Entity graph, passage links, associative adjacency           |
| KAG                | Ontology/schema indexes, logical query support, text links   |
| LightRAG           | Low-level entity index, high-level concept index             |
| Microsoft GraphRAG | Relationship graph, Leiden communities, community summaries  |
| G-Retriever        | Node scores, weighted adjacency, edge costs                  |
| KG²RAG             | Chunk graph and chunk-to-document mappings                   |
| RAPTOR             | Chunk embeddings, hierarchical cluster tree, summaries       |

A single knowledge base may maintain all these indexes, or only the ones currently needed.

## **11.1 Automatic index selection**

The planner should examine:

- Number of entities.
- Number of relationships.
- Average degree.
- Degree distribution.
- Number of ontology classes.
- Relationship type distribution.
- Number of documents per entity.
- Average source count per fact.
- Temporal distribution.
- Embedding dimensionality.
- Update frequency.

For example:

If the graph has many highly connected entities, unrestricted neighborhood expansion could be expensive.

The planner could recommend:

- Predicate-restricted traversal.
- Per-hop edge limits.
- PPR with bounded iterations.
- PCST subgraph extraction.
- Precomputed community summaries.

If the graph is dominated by long documents and relatively few relationships, a RAPTOR or KG²RAG projection may be more useful.

## **11.2 Queryability profiles**

I would make the requirements explicit through a profile.

```
pub struct QueryabilityProfile {
    pub semantic_search: bool,
    pub lexical_search: bool,
    pub graph_traversal: bool,
    pub multi_hop: bool,
    pub logical_reasoning: bool,
    pub community_search: bool,
    pub temporal_queries: bool,
    pub provenance: bool,
    pub document_retrieval: bool,
}
```

Then:

```
pub trait QueryabilityPlanner {
    fn plan(
        &self,
        ontology: &Ontology,
        statistics: &GraphStatistics,
        profile: &QueryabilityProfile,
    ) -> Result<Vec<IndexPlan>>;
}
```

This is preferable to hardcoding an index-building pipeline for every RAG implementation.

# **12. Query interfaces: make the knowledge base easy to use**

A knowledge graph is only useful if the agent can query it effectively.

I would expose four complementary query mechanisms.

| Interface              | Purpose                                | Typical caller    |
| ---------------------- | -------------------------------------- | ----------------- |
| SPARQL                 | Exact RDF queries                      | Symbolic reasoner |
| Graph traversal        | Relationship exploration               | GraphRAG          |
| Semantic search        | Entity and concept discovery           | Retriever         |
| Natural-language query | Query interpretation and orchestration | Agent             |

These should share a common query planner.

## **12.1 Query representation**

```
pub enum KnowledgeQuery {
    Sparql(String),

    EntityLookup {
        text: String,
        types: Vec<TermId>,
        limit: usize,
    },

    Traverse {
        seeds: Vec<InstanceId>,
        predicates: Vec<TermId>,
        max_depth: usize,
        limit: usize,
    },

    Pattern {
        patterns: Vec<TriplePattern>,
        filters: Vec<Filter>,
        limit: usize,
    },

    Semantic {
        text: String,
        index: String,
        limit: usize,
    },
}
```

I would also introduce a common query result:

```
pub struct KnowledgeResult {
    pub objects: Vec<KnowledgeObject>,
    pub provenance: Vec<Provenance>,
    pub metadata: Metadata,
}
```

## **12.2 Ontology-aware query planning**

The query planner should use the ontology to improve retrieval.

Suppose someone asks:

> Which organizations manufacture products sold to customers in Europe?

The system should identify:

```
organizations
manufacture
products
sold_to
customers
Europe
```

Then resolve those concepts to the canonical ontology.

A query planner can generate:

1. Entity lookup for Europe and relevant customer concepts.
2. SPARQL or graph traversal for product/customer relationships.
3. Reverse traversal for manufacturers.
4. Type expansion using subclass relationships.
5. Provenance retrieval.

The important part is that the planner can use ontology relationships to expand the query.

For example, if `Manufacturer` is a subclass of `Organization`, a query for organizations can include manufacturers without requiring the LLM to know the taxonomy.

### **Type-aware traversal**

I would add a traversal constraint model:

```
pub struct TraversalPlan {
    pub start_types: Vec<TermId>,
    pub steps: Vec<TraversalStep>,
}

pub struct TraversalStep {
    pub predicates: Vec<TermId>,
    pub direction: Direction,
    pub target_types: Vec<TermId>,
    pub min_depth: usize,
    pub max_depth: usize,
}

pub enum Direction {
    Forward,
    Reverse,
    Both,
}
```

This allows deterministic traversal over semantically meaningful relationship paths.

For your intended RDF system, I would consider this more important than unrestricted graph traversal.

# **13. The complete Rust interface architecture**

Combining the previous RAG framework with this knowledge-engineering subsystem gives the following design.

I would organize it into ten primary interfaces.

| Interface              | Responsibility                                      |
| ---------------------- | --------------------------------------------------- |
| `VocabularyDiscoverer` | Discover terms, aliases, concepts and relationships |
| `TermResolver`         | Normalize, disambiguate and canonicalize vocabulary |
| `TaxonomyBuilder`      | Construct hierarchical concept structures           |
| `OntologyBuilder`      | Generate OWL ontology definitions and axioms        |
| `OntologyAligner`      | Map concepts to existing ontologies                 |
| `OntologyValidator`    | Validate logical consistency and data constraints   |
| `InstanceManager`      | CRUD for entities and instances                     |
| `RelationshipManager`  | CRUD for relationships                              |
| `FactReconciler`       | Reconcile, supersede and retract facts              |
| `KnowledgeBackend`     | Persist and query canonical knowledge               |

Supporting services:

- `EntityResolver`
- `OntologyCatalog`
- `GraphProjector`
- `QueryabilityPlanner`
- `KnowledgeReasoner`
- `KnowledgeMigrator`
- `KnowledgeAuditor`

I would deliberately avoid making every supporting service a mandatory dependency of every other service.

## **13.1 Suggested Rust crate structure**

```
rag/
│
├── rag-core/
│   ├── evidence.rs
│   ├── query.rs
│   ├── context.rs
│   ├── provenance.rs
│   └── capabilities.rs
│
├── rag-knowledge/
│   ├── vocabulary/
│   │   ├── discovery.rs
│   │   ├── normalization.rs
│   │   ├── resolution.rs
│   │   ├── synonyms.rs
│   │   └── concepts.rs
│   │
│   ├── taxonomy/
│   │   ├── builder.rs
│   │   ├── hierarchy.rs
│   │   ├── clustering.rs
│   │   └── validation.rs
│   │
│   ├── ontology/
│   │   ├── model.rs
│   │   ├── builder.rs
│   │   ├── axioms.rs
│   │   ├── alignment.rs
│   │   ├── catalog.rs
│   │   ├── validation.rs
│   │   └── versioning.rs
│   │
│   ├── instances/
│   │   ├── model.rs
│   │   ├── crud.rs
│   │   ├── resolution.rs
│   │   ├── merge.rs
│   │   └── relationships.rs
│   │
│   ├── facts/
│   │   ├── extraction.rs
│   │   ├── reconciliation.rs
│   │   ├── temporal.rs
│   │   └── provenance.rs
│   │
│   ├── storage/
│   │   ├── backend.rs
│   │   ├── rdf.rs
│   │   ├── transactions.rs
│   │   └── projections.rs
│   │
│   ├── reasoning/
│   │   ├── owl.rs
│   │   ├── shacl.rs
│   │   ├── rules.rs
│   │   └── closure.rs
│   │
│   └── query/
│       ├── sparql.rs
│       ├── traversal.rs
│       ├── semantic.rs
│       └── planner.rs
│
├── rag-index/
│   ├── vector.rs
│   ├── graph.rs
│   ├── communities.rs
│   ├── hierarchy.rs
│   ├── fulltext.rs
│   └── planner.rs
│
├── rag-runtime/
│   ├── dag.rs
│   ├── scheduler.rs
│   ├── registry.rs
│   ├── transactions.rs
│   ├── budgets.rs
│   └── tracing.rs
│
└── rag-integrations/
    ├── oxigraph/
    ├── falkordb/
    ├── postgres/
    ├── trustgraph/
    └── llm-providers/
```

## **13.2 Recommended technology choices**

| Function                | Suggested implementation                |
| ----------------------- | --------------------------------------- |
| RDF representation      | `oxrdf`                                 |
| RDF serialization       | `oxttl`                                 |
| RDF/SPARQL store        | Oxigraph                                |
| OWL serialization       | RDF mapping from Ontology IR            |
| OWL reasoning           | Adapter to a conformant OWL 2 reasoner  |
| SHACL validation        | SHACL engine adapter                    |
| Taxonomy representation | SKOS + internal hierarchy               |
| Provenance              | PROV-O                                  |
| Ontology alignment      | SKOS mappings + OWL equivalences        |
| Embeddings              | FastEmbed or external embedding service |
| Entity resolution       | Custom deterministic + vector matching  |
| Graph algorithms        | Custom Rust adjacency representation    |
| Analytical storage      | Parquet                                 |
| Execution               | Tokio                                   |
| Serialization           | Serde                                   |

One important caveat: Oxigraph provides RDF and SPARQL infrastructure, not a complete OWL 2 DL reasoner. I would keep reasoning behind an interface so a dedicated reasoner can be substituted without changing storage or ontology construction.

# **14. An important addition: ontology construction should be evaluated automatically**

I would make the knowledge-engineering subsystem self-evaluating.

Otherwise, it will gradually accumulate incorrect classes, redundant properties, bad mappings and unnecessary complexity.

I would define five evaluation dimensions:

| Dimension          | Evaluation                                               |
| ------------------ | -------------------------------------------------------- |
| Vocabulary quality | Coverage, duplication, ambiguity                         |
| Taxonomy quality   | Hierarchy consistency, cycles, incorrect parents         |
| Ontology quality   | Logical consistency, satisfiable classes                 |
| Alignment quality  | Precision of external ontology mappings                  |
| Instance quality   | Type validity, relationship validity, duplicate entities |

Additionally, define competency questions for every domain.

For example, a CRM ontology might need to support:

```
1. Which accounts are customers?
2. Which contacts belong to an account?
3. Which opportunities are associated with customers?
4. Which promises remain unresolved?
5. Which customer interactions resulted in orders?
6. Which accounts have overdue commitments?
7. Which employees own each relationship?
```

The ontology builder should translate these into executable queries and test whether the knowledge base can answer them.

This is an extremely useful quality gate because an ontology can be perfectly valid OWL while still being useless for the intended business questions.

## **14.1 Autonomous improvement loop**

I would eventually implement:

**Observe new data**

**Discover vocabulary and relationships**

**Propose ontology and instance changes**

**Validate consistency and competency questions**

**Commit approved changes**

**Update indexes and GraphRAG projections**

**Measure query quality and discover gaps**

Feedback into discovery

This could operate continuously, with different approval policies for different kinds of changes.

For example:

- New synonym: automatic.
- New entity instance: automatic after validation.
- New relationship: automatic if confidence and provenance requirements are satisfied.
- New ontology class: proposal and validation.
- New `owl:equivalentClass` assertion: require stronger verification.
- Removal or merging of ontology concepts: controlled migration.

# **15. My strongest architectural recommendation: maintain three distinct representations**

There is one design decision I would emphasize above all the others.

Do not make the OWL ontology itself responsible for everything.

Maintain three related but distinct representations:

1\. Conceptual representation

**SKOS / vocabulary / taxonomy**

What concepts exist, how they are named, which concepts are broader or narrower, and how terms relate across domains.

2\. Logical representation

**OWL / RDF / rules**

What the concepts mean, what relationships are valid, what can be inferred, and what constraints apply.

3\. Operational representation

**Instances / facts / indexes / projections**

Actual entities, observed facts, temporal state, provenance, search indexes and GraphRAG-specific structures.

These representations are linked, but have separate lifecycle and versioning.

This prevents a common failure mode: turning every frequently occurring phrase into an OWL class and every observed relationship into an ontology property.

It also makes the system much easier to evolve.

# **16. Implementation roadmap**

I would build the subsystem in this order:

| Phase | Deliverable                                | Priority  |
| ----- | ------------------------------------------ | --------- |
| 1     | RDF backend, named graphs, provenance      | Essential |
| 2     | Vocabulary extraction and canonicalization | Essential |
| 3     | SKOS taxonomy construction                 | Essential |
| 4     | Ontology IR and OWL serialization          | Essential |
| 5     | Instance and relationship CRUD             | Essential |
| 6     | Entity resolution and fact reconciliation  | Essential |
| 7     | Ontology alignment/catalog                 | High      |
| 8     | SHACL and OWL validation                   | High      |
| 9     | Graph projections and index planner        | High      |
| 10    | Automated ontology evolution               | Advanced  |
| 11    | Feedback-driven autonomous improvement     | Advanced  |

For the initial implementation, I would prioritize a working path from raw documents to:

```
Document
   ↓
Extracted terms and relations
   ↓
Canonical vocabulary
   ↓
SKOS taxonomy
   ↓
OWL ontology
   ↓
Validated RDF instances
   ↓
Provenance
   ↓
Queryable graph
   ↓
GraphRAG indexes
```

## **Final architecture: how this fits with the original RAG framework**

The result is two cooperating systems:

## **Unified knowledge and RAG framework**

**A. Knowledge Engineering**

Discovers, constructs, validates and maintains the knowledge base.

- Vocabulary discovery
- Taxonomy construction
- OWL ontology building
- Ontology alignment
- Instance CRUD
- Entity resolution
- Fact reconciliation
- Provenance and versioning

Canonical RDF knowledge and derived indexes

**B. Retrieval Engineering**

Makes the knowledge base queryable through different RAG architectures.

- Semantic retrieval
- PPR
- Graph traversal
- PCST
- Logical reasoning
- Community retrieval
- Hierarchical retrieval
- Evidence rendering and generation

**The key insight:** Knowledge Engineering should be independent of GraphRAG. It produces a canonical, semantically meaningful, versioned knowledge base. Retrieval Engineering consumes that knowledge base through replaceable projections and algorithms.

That gives you something more powerful than a collection of GraphRAG implementations: a reusable knowledge infrastructure where you can change the ontology, reasoning engine, graph database, indexing strategy or retrieval algorithm independently.

For the particular architecture we're designing, I would make the canonical RDF store, the Ontology IR, provenance, entity identity and versioned change system the non-negotiable foundations. Everything else should be replaceable.
