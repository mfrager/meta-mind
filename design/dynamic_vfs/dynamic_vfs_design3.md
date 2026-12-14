# **RDF/OWL Filesystem and Virtual Graph CLI Design**

## **1. Purpose and overall concept**

This design extends the VFS architecture with a dedicated **RDF/OWL filesystem projection layer**. Its purpose is to make RDF datasets, ontologies, schema definitions, and individual RDF resources accessible through ordinary filesystem paths and virtual command-line applications.

The central idea is that an RDF dataset should be navigable and manageable as a filesystem without requiring an agent to understand the underlying RDF storage implementation or construct SPARQL for every operation.

An agent should be able to:

- Browse ontologies as directories and inspect their classes, properties, restrictions, and relationships.
- Navigate individual RDF instances as files and directories.
- Explore instances by class, property, relationship, named graph, or arbitrary query.
- Read RDF resources in human-readable or machine-readable representations.
- Create, update, and delete RDF resources and their properties using filesystem operations or CLI commands.
- Perform graph and quad operations, including explicit named-graph management.
- Search across one graph, multiple graphs, or an entire dataset.
- Discover the ontology and schema associated with a dataset.
- Use virtual applications such as `rdf`, `owl`, `sparql`, and `shacl` to perform structured operations.
- Compose RDF resources with other VFS sources, including application data, agent memory, processes, and physical files.

The design should not create a separate RDF database or duplicate Oxigraph's functionality. Instead, it creates a filesystem and CLI abstraction over the existing RDF dataset, with Oxigraph serving as the underlying graph store.

The resulting architecture has three closely related interfaces:

1. **Filesystem projection:** RDF data becomes navigable paths, directories, and files.
2. **Virtual CLI applications:** Agents perform searches, queries, and CRUD operations through command-line interfaces.
3. **Graph operation API:** Rust applications and VFS providers access the same functionality through typed operations.

All three interfaces use the same RDF dataset and transaction layer.

## **2. Architectural position**

I would implement this as a distinct RDF subsystem within the existing VFS runtime, rather than treating RDF files as ordinary generated files.

**Agent / Linux Application**

Bashkit · FUSE · VFS API

**RDF Filesystem**

Paths · Directories · Files · Resource handles

**Virtual CLI**

Search · Query · CRUD · Schema operations

**RDF Runtime**

Dataset resolver · Term resolver · Query engine · Mutation engine · Transaction manager · Schema registry

**Oxigraph**

Graphs · Quads · SPARQL · Transactions

**Ontology & Validation**

OWL · RDFS · SHACL · Vocabulary registry

The RDF subsystem should have its own typed model, but reuse the existing VFS abstractions:

- Nodes and entries.
- Dynamic directory enumeration.
- Templates.
- Providers.
- Layer composition.
- Access policies.
- Metadata projections.
- Snapshots and versioning.

A useful distinction is that the VFS represents the *way data is accessed*, while the RDF subsystem represents the *semantics and operations of the data*.

For example, `/graphs/customer-data/resources/123` is a filesystem path. Its target is an RDF resource identified by an IRI. The path itself is not the resource's identity.

## **3. RDF filesystem namespace**

I would introduce a dedicated `/rdf/` namespace, with individual datasets mounted beneath it.

An example:

```
/rdf/
├── datasets/
│   ├── application/
│   ├── agent-memory/
│   ├── workspace/
│   └── knowledge/
│
├── ontologies/
│   ├── vfs/
│   ├── crm/
│   ├── schema/
│   └── custom/
│
├── vocabularies/
│
├── queries/
│
├── schemas/
│
└── registry.json
```

The distinction between `datasets`, `ontologies`, and `schemas` is important.

- A **dataset** is an RDF dataset consisting of a default graph and zero or more named graphs.
- An **ontology** defines the vocabulary and semantics used by RDF resources.
- A **schema** is a set of constraints and validation definitions, such as SHACL shapes.
- A **vocabulary** is a reusable collection of RDF terms, potentially imported from external ontologies.

An ontology may be stored in one graph, distributed across several graphs, or assembled from imported vocabularies. A dataset may use multiple ontologies simultaneously.

These relationships should be represented explicitly in RDF rather than inferred from directory placement.

### **Dataset layout**

A dataset should expose the following structure:

```
/rdf/datasets/application/
├── dataset.json
│
├── graphs/
│   ├── default/
│   ├── crm/
│   ├── contacts/
│   ├── accounts/
│   └── provenance/
│
├── resources/
│   ├── by-class/
│   ├── by-id/
│   └── search/
│
├── ontology/
│   ├── imports/
│   ├── classes/
│   ├── properties/
│   ├── individuals/
│   └── axioms/
│
├── schemas/
│   ├── shapes/
│   └── validation/
│
├── queries/
│   ├── saved/
│   └── templates/
│
├── exports/
│
└── .rdf/
    ├── dataset.json
    ├── prefixes.ttl
    ├── statistics.json
    └── capabilities.json
```

The directory structure is a navigational projection. It does not require the underlying dataset to have the same organization.

For example, `resources/by-class/Person` and `resources/by-id/123` can refer to the same RDF subject.

## **4. Mapping RDF resources into filesystem objects**

The most important design decision is how RDF terms become filesystem objects.

I would define several distinct filesystem projections over the same RDF data.

### **4.1 Resource projection**

Every RDF subject can be represented as a resource directory.

For example:

```
/rdf/datasets/application/resources/by-id/person-123/
├── resource.json
├── subject.txt
├── types/
│   └── Person.ttl
├── properties/
│   ├── name
│   ├── email
│   ├── createdAt
│   └── employer
├── relationships/
│   ├── worksFor/
│   └── manages/
├── statements/
│   └── all.nq
└── .rdf/
    ├── identity.json
    ├── graphs.json
    └── provenance.json
```

Here, `person-123` is a convenient filesystem identifier. The actual RDF subject might be:

```
https://example.org/people/123
```

The `identity.json` file maps the filesystem identity to the original RDF term.

A resource directory should be dynamically generated from the dataset. Its children represent the subject's current RDF statements, not a separately maintained filesystem copy.

### **4.2 Property projection**

Each property is represented as a virtual file or directory.

A property with a single literal value can be exposed as a readable and writable file:

```
resources/by-id/person-123/properties/name
```

Reading it might return:

```
Alice Smith
```

A property with multiple values should be represented as a directory:

```
resources/by-id/person-123/properties/telephone/
├── 0
├── 1
└── values.ttl
```

A property whose values are RDF resources should support relationship navigation.

For example:

```
resources/by-id/person-123/properties/employer/
└── company-456/
```

This should resolve to the employer resource rather than a copied representation.

The provider must distinguish RDF literal values from IRIs and blank nodes. It must not assume every property can be represented as a string.

I would also expose a canonical representation of each value, such as N-Triples, through an associated metadata or value file.

### **4.3 Class projection**

Classes should have their own directory representation:

```
/rdf/datasets/application/ontology/classes/
├── Person/
│   ├── class.ttl
│   ├── definition.md
│   ├── instances/
│   ├── subclasses/
│   ├── superclasses/
│   ├── properties/
│   └── shapes/
│
└── Organization/
    ├── class.ttl
    ├── instances/
    ├── subclasses/
    ├── superclasses/
    ├── properties/
    └── shapes/
```

The `instances` directory is a dynamic directory that enumerates subjects having the relevant `rdf:type`.

For example:

```
/rdf/datasets/application/ontology/classes/Person/instances/
├── person-123/
├── person-124/
└── person-125/
```

Subclasses and superclasses should be exposed through separate directories so an agent can inspect the ontology hierarchy without confusing it with instance membership.

Multiple `rdf:type` assertions are supported naturally: one resource can appear under several class directories.

### **4.4 Property ontology projection**

OWL and RDF properties should also be navigable.

```
/rdf/datasets/application/ontology/properties/
├── name/
│   ├── property.ttl
│   ├── domain/
│   ├── range/
│   ├── subproperties/
│   ├── inverse/
│   ├── characteristics/
│   └── usages/
│
├── worksFor/
│   ├── property.ttl
│   ├── domain/
│   ├── range/
│   ├── inverse/
│   └── usages/
│
└── hasManager/
```

The projection should recognize different property types:

- `owl:ObjectProperty`
- `owl:DatatypeProperty`
- `owl:AnnotationProperty`
- `owl:FunctionalProperty`
- `owl:InverseFunctionalProperty`
- `owl:TransitiveProperty`
- `owl:SymmetricProperty`
- `owl:AsymmetricProperty`
- `owl:ReflexiveProperty`
- `owl:IrreflexiveProperty`

The filesystem should also expose property characteristics and restrictions as RDF-backed metadata, rather than flattening them into simple text descriptions.

## **5. Mapping schema and ontology structures**

The filesystem should provide a rich projection of ontology definitions, not merely a directory containing Turtle files.

The ontology is itself a dataset of RDF statements, but it has a meaningful structural organization that can be exposed to agents.

I would use a schema-oriented projection that recognizes the following structures.

| Ontology structure     | Filesystem representation      |
| ---------------------- | ------------------------------ |
| `owl:Class`            | Class directory                |
| `rdfs:subClassOf`      | Superclass/subclass navigation |
| `owl:ObjectProperty`   | Relationship property          |
| `owl:DatatypeProperty` | Literal property               |
| `rdfs:domain`          | Domain directory               |
| `rdfs:range`           | Range directory                |
| `owl:Restriction`      | Restriction definition         |
| `owl:unionOf`          | Union expression               |
| `owl:intersectionOf`   | Intersection expression        |
| `owl:complementOf`     | Complement expression          |
| `owl:equivalentClass`  | Equivalent classes             |
| `owl:disjointWith`     | Disjoint classes               |
| `owl:inverseOf`        | Inverse property               |
| `owl:imports`          | Imported ontology              |
| `sh:NodeShape`         | Node shape directory           |
| `sh:PropertyShape`     | Property constraint            |
| `sh:targetClass`       | Target class mapping           |

### **Restrictions and class expressions**

OWL restrictions need special treatment because they are RDF structures, not ordinary properties.

For example, an ontology could define a restriction that requires every `Order` to have exactly one `customer` relationship.

The filesystem might expose:

```
ontology/classes/Order/restrictions/
└── customer/
    ├── restriction.ttl
    ├── onProperty.ttl
    ├── qualifiedCardinality
    ├── onClass/
    └── expression.json
```

The projection should preserve the original RDF representation while providing a convenient interpreted view.

This matters because an agent should be able to inspect both:

- The actual OWL expression.
- A readable explanation of what the expression means.

The latter is a derived representation and must not replace the original ontology.

### **SHACL shapes**

SHACL should be exposed as a separate schema system, not mixed indiscriminately with OWL class definitions.

For example:

```
schemas/shapes/
├── PersonShape/
│   ├── shape.ttl
│   ├── targets/
│   ├── properties/
│   │   ├── name/
│   │   │   ├── minCount
│   │   │   └── datatype
│   │   └── email/
│   │       ├── minCount
│   │       └── pattern
│   └── validation/
```

This lets an agent understand which constraints apply to an RDF instance and use the same definitions during create and update operations.

The system should not assume that OWL entailment and SHACL validation are interchangeable. They serve different purposes.

## **6. Graph and quad filesystem model**

A particularly important part of this design is that the filesystem must support both RDF graph and RDF dataset semantics.

An RDF triple consists of:

\\[ (s,p,o) \\]

An RDF quad consists of:

\\[ (s,p,o,g) \\]

where \\(g\\) identifies the graph.

The graph is not just an optional label. It is part of the identity of a statement in a dataset.

### **6.1 Graph-oriented view**

A graph-oriented view exposes triples grouped by graph.

```
/rdf/datasets/application/graphs/
├── default/
│   ├── triples.ntriples
│   ├── subjects/
│   ├── predicates/
│   ├── objects/
│   └── statistics.json
│
├── crm/
│   ├── graph.json
│   ├── triples.ntriples
│   ├── subjects/
│   ├── predicates/
│   └── objects/
│
└── provenance/
```

Each graph directory can expose:

- Graph identity.
- Triple count.
- Subjects.
- Predicates.
- Objects.
- Serialization formats.
- Query interface.
- Graph-level access policy.
- Provenance and modification history.

### **6.2 Quad-oriented view**

The dataset should also expose a direct quad-oriented interface.

```
/rdf/datasets/application/quads/
├── all.nquads
├── by-graph/
├── by-subject/
├── by-predicate/
└── by-object/
```

This is a projection of the complete dataset, including named graphs.

The important distinction is that `all.nquads` represents statements with their graph identities. A graph-specific `triples.ntriples` file does not.

### **6.3 Quad identity and mutation**

A triple in two different named graphs represents two separate dataset statements.

For example:

```
<person-123> <name> "Alice" <crm>
<person-123> <name> "Alice" <provenance>
```

Removing the triple from `crm` must not remove the corresponding statement from `provenance`.

Therefore, every mutation operation should explicitly specify its graph scope.

The API should support:

- Insert triple into default graph.
- Insert triple into named graph.
- Delete triple from default graph.
- Delete triple from named graph.
- Delete matching quads across selected graphs.
- Copy graph.
- Move graph.
- Clear graph.
- Drop graph.
- Merge graphs.
- Replace graph contents.
- Export graph.
- Export entire dataset.

The default graph must be treated distinctly from named graphs. An unnamed graph and a named graph with a particular IRI are not interchangeable.

I would make graph scope explicit in every mutating CLI operation, with an explicit `--default` option when targeting the default graph.

## **7. Virtual CLI applications**

The CLI should be a first-class part of the RDF subsystem.

Rather than providing one large command with many unrelated options, I would create a collection of virtual applications with distinct responsibilities.

```
/bin/
├── rdf
├── owl
├── shacl
├── sparql
├── graph
├── dataset
├── prefixes
└── rdf-export
```

These are virtual executable files registered through the VFS command/provider mechanism.

They need not be physical binaries. The command registry maps execution to Rust implementations.

The applications should share a common RDF runtime and argument parser.

### **7.1&#x20;**`rdf`**: general resource and statement operations**

The `rdf` command handles resource-level operations, triple/quad CRUD, and searches.

Example command families:

```
rdf resource get person-123
rdf resource create --type Person
rdf resource update person-123 --property name="Alice Smith"
rdf resource delete person-123

rdf property get person-123 name
rdf property set person-123 name "Alice Smith"
rdf property add person-123 telephone "+1-555-0100"
rdf property remove person-123 telephone "+1-555-0100"

rdf search --class Person
rdf search --property name --value "Alice Smith"
rdf search --subject person-123
rdf search --predicate worksFor
rdf search --text "Alice"

rdf triple insert ...
rdf triple delete ...
rdf quad insert ...
rdf quad delete ...
```

Resource creation should use the ontology and schema definitions to identify the correct resource types and expected properties.

The command should support both compact identifiers and full RDF IRIs. Prefix resolution is handled centrally.

### **7.2&#x20;**`graph`**: named graph management**

The `graph` application manages individual graphs.

```
graph list
graph show crm
graph create crm
graph clear crm
graph drop crm
graph copy crm crm-backup
graph merge crm crm-import
graph export crm --format turtle
graph import crm --format turtle ./import.ttl
graph stats crm
```

It should distinguish `clear` from `drop`:

- `clear` removes statements but retains the graph identity.
- `drop` removes the graph itself and its statements.

Graph creation, import, export, and merge should all operate through the dataset transaction layer.

### **7.3&#x20;**`dataset`**: dataset-level operations**

The `dataset` application operates on the entire RDF dataset.

```
dataset info
dataset graphs
dataset stats
dataset export --format nquads
dataset import ./dataset.nq
dataset backup
dataset diff snapshot-1 snapshot-2
dataset validate
```

This is where dataset snapshots, graph inventories, and global consistency operations belong.

### **7.4&#x20;**`sparql`**: query interface**

SPARQL should remain available as the full expressive query language.

```
sparql query 'SELECT ?s WHERE { ?s a :Person }'

sparql query ./queries/people.rq

sparql update ./queries/update-contact.ru

sparql explain ./queries/people.rq
```

The CLI should support:

- SPARQL 1.1 query.
- SPARQL Update.
- Named graph selection.
- Dataset default and named graph configuration.
- Prefix registration.
- Query timeouts.
- Result limits.
- JSON, CSV, TSV, Turtle, and N-Triples output where appropriate.
- Streaming result output.
- Query plans and execution statistics when available.

A query should be able to target the default graph, selected named graphs, or the whole dataset.

The command should not silently rewrite query semantics to fit a filesystem path.

### **7.5&#x20;**`owl`**: ontology inspection and management**

The `owl` application provides higher-level ontology operations.

```
owl ontology list
owl ontology show crm
owl class list
owl class show Person
owl class instances Person
owl class subclasses Person
owl class superclasses Person

owl property list
owl property show worksFor
owl property domain worksFor
owl property range worksFor
owl property inverse worksFor

owl imports list
owl imports resolve
owl restrictions show Order
owl hierarchy Person
```

It should also support ontology authoring:

```
owl class create Person
owl property create worksFor --type object
owl class add-superclass Employee Person
owl property set-domain worksFor Employee
owl property set-range worksFor Organization
```

These commands are semantic operations, not simply raw triple insertion.

For example, `owl property create` should create the required RDF statements and check whether the definition conflicts with existing ontology conventions.

### **7.6&#x20;**`shacl`**: validation and constraint management**

SHACL needs its own CLI because validation is a significant operation.

```
shacl shapes list
shacl shape show PersonShape
shacl validate
shacl validate --graph crm
shacl validate --class Person
shacl report
shacl report --format json
```

It should support validation of:

- A whole dataset.
- A selected graph.
- A particular resource.
- A resource class.
- A proposed change before it is committed.

The validation result should be a structured report with severity, focus node, result path, offending value, source shape, and explanatory message.

## **8. Search architecture**

The search system should expose several complementary search modes rather than attempting to make everything a SPARQL query.

I would build a shared RDF search engine with multiple frontends.

| Search type         | Purpose                                    |
| ------------------- | ------------------------------------------ |
| Subject search      | Find resources by IRI or identifier        |
| Class search        | Find instances of a class                  |
| Predicate search    | Find statements using a property           |
| Object search       | Find statements with a specific object     |
| Literal search      | Search literal values                      |
| Full-text search    | Search indexed textual values              |
| Relationship search | Traverse resource relationships            |
| Structural search   | Find schema and ontology definitions       |
| SPARQL search       | Arbitrary graph pattern matching           |
| Quad search         | Search with graph as an explicit dimension |

Example:

```
rdf search --class Person
rdf search --property email --exists
rdf search --property name --contains "Alice"
rdf search --relationship worksFor --target company-456
rdf search --graph crm --class Person
rdf search --all-graphs --property name --value "Alice"
rdf search --subject https://example.org/people/123
```

The search engine should use Oxigraph's query capabilities for RDF matching, with optional secondary indexes for full-text search or application-specific lookup.

The distinction matters: a full-text index is an optimization and supplementary capability. It must not become a second source of truth.

### **Search results as filesystem resources**

Search results should be addressable through virtual directories.

For example:

```
/rdf/datasets/application/resources/search/
├── query-001/
│   ├── query.json
│   ├── results.json
│   ├── results.ttl
│   └── resources/
│       ├── person-123/
│       └── person-124/
```

A query can be saved as a reusable definition and its results can be enumerated dynamically.

This gives agents a way to navigate search results with ordinary filesystem operations:

```
ls /rdf/datasets/application/resources/search/query-001/resources
cat /rdf/datasets/application/resources/search/query-001/results.json
```

A search result directory should be tied to a query definition and dataset revision. It should not silently behave as a permanent collection if the underlying data changes.

## **9. CRUD semantics and filesystem writes**

A critical design decision is how ordinary filesystem writes map to RDF mutations.

Not every file should be writable, and not every RDF change should be expressible as a simple file replacement.

I would define three mutation interfaces.

### **9.1 Resource-oriented mutations**

These operate on a resource as a semantic object.

```
rdf resource create --class Person --id person-123
rdf property set person-123 name "Alice"
rdf property add person-123 worksFor company-456
rdf property delete person-123 telephone
```

The runtime translates these into RDF statements or quads.

This is the preferred interface for semantic CRUD.

### **9.2 File-oriented mutations**

These operate through the filesystem.

For example:

```
cat /rdf/datasets/application/resources/by-id/person-123/properties/name
```

Could return:

```
Alice Smith
```

Writing a new value:

```
echo "Alice Jones" > /rdf/datasets/application/resources/by-id/person-123/properties/name
```

Could replace the corresponding property value.

However, the provider needs to know whether the property is single-valued or multivalued and whether the new value is a literal, IRI, or another RDF term.

For multivalued properties, a directory is preferable to a single writable file. Individual value files can be created or removed to add and remove values.

A canonical representation should always be available for cases where the convenient projection is ambiguous.

### **9.3 Statement-oriented mutations**

These operate directly on triples and quads.

For example:

```
rdf quad insert \
  --subject person-123 \
  --predicate name \
  --literal "Alice Smith" \
  --graph crm
```

Or using a file:

```
rdf quad insert --file ./statement.nq
```

This is the lowest-level interface and should preserve the full RDF term model.

### **Mutation policy**

I would introduce an explicit mutation policy on every projected node.

| Policy       | Meaning                                        |
| ------------ | ---------------------------------------------- |
| ReadOnly     | Read and enumerate only                        |
| Replace      | Replace the current value                      |
| Append       | Add another value                              |
| Remove       | Remove selected values                         |
| Merge        | Apply a defined merge strategy                 |
| CreateDelete | Permit resource or entry creation and deletion |
| Statement    | Allow direct triple/quad operations            |
| Semantic     | Apply ontology-aware mutation rules            |

A file's writable flag should be derived from its effective mutation capabilities, not simply from its existence.

For example, a property may be writable through `rdf property set` but not through ordinary `echo >` if its value is structurally complex.

## **10. RDF term handling**

The RDF runtime must retain the distinction between all RDF term types.

| RDF term      | Representation                 |
| ------------- | ------------------------------ |
| IRI           | Resource reference             |
| Blank node    | Scoped resource identity       |
| Literal       | Typed or language-tagged value |
| Default graph | Explicit default graph scope   |
| Named graph   | Named graph IRI                |

This is particularly important when exposing data through filenames.

An IRI should not be converted into a path by simply replacing slashes or stripping its namespace. That creates collisions and loses identity.

I would introduce an `RdfTermId` registry that maps stable filesystem identifiers to RDF terms.

The mapping should be reversible and preserve:

- Full IRI.
- Blank-node scope.
- Literal datatype.
- Language tag.
- Original lexical value.
- Named graph identity.

For example:

```
/rdf/datasets/application/resources/by-id/person-123/
```

could be a human-friendly alias for:

```
https://example.org/people/123
```

The alias is a filesystem lookup convenience. It must not replace the canonical RDF identifier.

For literals, the system should offer multiple representations:

```
properties/name/value.txt
properties/name/value.json
properties/name/value.nt
```

The plain text form is convenient for agents, while the canonical representation preserves datatype and language information.

## **11. RDF templates and ontology-driven resource creation**

The existing VFS template system can provide a powerful mechanism for creating filesystem projections from ontology definitions.

I would introduce an RDF-aware template type that maps ontology classes and properties into filesystem structures.

For example, a `Person` template could generate:

```
Person/
├── resource.json
├── properties/
│   ├── name
│   ├── email
│   ├── telephone/
│   └── employer/
└── relationships/
    └── manages/
```

The template is not necessarily a fixed directory definition. It can inspect the ontology and dynamically generate the structure based on:

- Class definitions.
- Inherited properties.
- Domain and range declarations.
- SHACL property shapes.
- OWL restrictions.
- Cardinality.
- Property characteristics.
- Access policies.
- Dataset configuration.

A class template can therefore create a directory structure that reflects the actual schema.

### **Schema-driven creation**

When an agent runs:

```
rdf resource create --class Person
```

the runtime can:

1. Resolve the `Person` class.
2. Discover inherited and applicable properties.
3. Retrieve SHACL constraints.
4. Generate a resource identity.
5. Construct a proposed RDF mutation.
6. Validate the proposed resource.
7. Commit the resulting quads.
8. Return the filesystem path for the new resource.

The same process should support interactive editing through the generated property files.

### **Template provenance**

The generated filesystem structure should retain a reference to the ontology version and template version used to construct it.

That makes it possible to detect when an ontology changes and decide whether a projected resource interface needs to be refreshed.

An ontology update should not silently overwrite instance data.

## **12. Dataset and graph selection contexts**

CLI applications need a consistent way to select their target dataset and graph.

I would provide a context mechanism similar to the current working directory, but with explicit RDF semantics.

For example:

```
cd /rdf/datasets/application
rdf context show
```

The context could contain:

```
{
  "dataset": "application",
  "defaultGraph": "default",
  "namedGraphs": ["crm"],
  "prefixes": {
    "ex": "https://example.org/",
    "crm": "https://example.org/crm/"
  },
  "ontology": "crm",
  "validation": "enabled"
}
```

Commands then operate relative to that context unless explicitly overridden.

For example:

```
rdf search --class Person
```

uses the active dataset and graph scope.

The same command can override that context:

```
rdf search --dataset application --graph crm --class Person
```

A key rule: graph selection must never be ambiguous for writes. Read operations may use configured default scopes, but mutation commands should resolve to a precise target graph or an explicitly defined dataset-wide operation.

## **13. Rust subsystem design**

I would implement this as a separate group of Rust crates or modules that sit between Oxigraph and the existing VFS runtime.

A possible workspace structure:

```
vfs/
├── vfs-core/
├── vfs-runtime/
├── vfs-providers/
├── vfs-templates/
├── vfs-layers/
├── vfs-bashkit/
├── vfs-fuse/
│
├── rdf-core/
├── rdf-dataset/
├── rdf-terms/
├── rdf-ontology/
├── rdf-schema/
├── rdf-query/
├── rdf-search/
├── rdf-mutation/
├── rdf-projection/
├── rdf-templates/
├── rdf-cli/
│
└── rdf-oxigraph/
```

Responsibilities:

| Component        | Responsibility                                       |
| ---------------- | ---------------------------------------------------- |
| `rdf-core`       | Shared RDF types, identifiers, operation definitions |
| `rdf-terms`      | IRI, blank-node, literal, quad, term identity        |
| `rdf-dataset`    | Dataset and named graph management                   |
| `rdf-ontology`   | OWL/RDFS semantic inspection and editing             |
| `rdf-schema`     | SHACL shapes and validation                          |
| `rdf-query`      | SPARQL query and update interface                    |
| `rdf-search`     | Search abstractions and indexes                      |
| `rdf-mutation`   | Transactional triple/quad CRUD                       |
| `rdf-projection` | RDF-to-VFS namespace mapping                         |
| `rdf-templates`  | Ontology-driven filesystem generation                |
| `rdf-cli`        | Virtual command implementations                      |
| `rdf-oxigraph`   | Oxigraph-specific storage integration                |

This keeps Oxigraph-specific APIs out of the general RDF filesystem abstractions.

### **Core Rust types**

I would introduce typed concepts along these lines:

- `RdfDataset`
- `RdfGraph`
- `GraphName`
- `RdfQuad`
- `RdfTriple`
- `RdfTerm`
- `RdfResource`
- `RdfClass`
- `RdfProperty`
- `Ontology`
- `OntologyImport`
- `ClassExpression`
- `PropertyRestriction`
- `Shape`
- `ShapeConstraint`
- `RdfQuery`
- `RdfSearch`
- `RdfMutation`
- `MutationBatch`
- `DatasetSnapshot`
- `RdfProjection`
- `RdfProjectionContext`

The most important separation is between the RDF data model, the ontology interpretation, and the filesystem representation.

For instance, `RdfResource` should not depend on a filesystem path. The projection layer should be responsible for converting a resource identity into one or more paths.

## **14. Unified operation model**

The filesystem and CLI should not each implement their own RDF logic.

They should both use a shared typed operation interface.

I would define several operation families:

**Dataset operations**

- Open dataset.
- List graphs.
- Create graph.
- Clear graph.
- Drop graph.
- Export dataset.
- Import dataset.
- Snapshot dataset.

**Query operations**

- Search resources.
- Match triples.
- Match quads.
- Execute SPARQL query.
- Execute SPARQL Update.
- Resolve ontology relationships.

**Resource operations**

- Resolve resource.
- Create resource.
- Read resource.
- Update resource.
- Delete resource.
- List resource properties.
- Traverse relationships.

**Statement operations**

- Insert triple.
- Delete triple.
- Insert quad.
- Delete quad.
- Match statements.
- Replace matching statements.

**Ontology operations**

- List classes.
- Inspect class.
- List properties.
- Inspect property.
- Resolve restrictions.
- Inspect imports.
- Calculate class hierarchy.

**Validation operations**

- Validate resource.
- Validate graph.
- Validate dataset.
- Validate proposed mutation.
- Return validation report.

Each operation should accept an explicit `RdfContext` describing the dataset, graph scope, agent identity, access rights, transaction policy, and snapshot or revision.

This is important because the same RDF operation may be invoked by a CLI command, a filesystem write, a Rust application, or eventually an MCP tool.

## **15. Transaction and integrity model**

RDF mutation is not simply writing a file. A single semantic operation may involve many triples and possibly multiple graphs.

For example, creating a resource may require:

- An `rdf:type` statement.
- Several property values.
- Relationships to other resources.
- Provenance statements.
- Graph placement.
- Validation against SHACL constraints.

These changes should be staged as one logical mutation batch.

I would use a transaction workflow:

1. **Resolve**

   Resolve the dataset, target graph, resource identities, and applicable ontology.
2. **Construct**

   Build the proposed triple/quad changes without publishing them.
3. **Validate**

   Check RDF term validity, graph permissions, ontology rules, and applicable SHACL constraints.
4. **Commit**

   Apply the changes atomically within the supported dataset transaction boundary.
5. **Invalidate**

   Refresh affected filesystem projections, resource metadata, search indexes, and cached query results.
6. **Report**

   Return the committed revision, affected graphs, affected resources, and validation results.

For updates spanning multiple datasets or external providers, the runtime should use a staged operation with explicit compensation rather than pretending there is a global ACID transaction.

The system should also support optimistic concurrency. A write can specify the revision it was based on, and the runtime can reject a stale update rather than silently overwriting concurrent changes.

One additional point: OWL entailment should not automatically mean that inferred triples are stored as asserted data. The system should distinguish asserted, inferred, and materialized statements, and make that distinction visible in the filesystem and query context.

## **16. RDF filesystem metadata and self-description**

The existing `.vfs` metadata mechanism should be complemented by an RDF-specific `.rdf` metadata namespace.

For example:

```
/rdf/datasets/application/.rdf/
├── dataset.json
├── graphs.json
├── ontology.json
├── prefixes.ttl
├── capabilities.json
├── revision.json
├── statistics.json
└── provenance.json
```

Individual resources can expose:

```
resources/by-id/person-123/.rdf/
├── identity.json
├── types.json
├── source-graphs.json
├── statements.nq
├── provenance.json
└── schema.json
```

The metadata should distinguish:

- Actual asserted statements.
- Inferred statements.
- Projected filesystem properties.
- Ontology-derived information.
- Validation results.
- Provenance.
- Dataset and graph membership.

The `.rdf` namespace should be generated dynamically from the dataset and the effective projection. It should not become another independently writable representation of the data.

## **17. Integration with layers and applications**

This RDF subsystem becomes considerably more useful when combined with the existing VFS layer architecture.

For example, an application could mount multiple RDF datasets into one filesystem.

```
/
├── rdf/
│   ├── datasets/
│   │   ├── crm/
│   │   ├── knowledge/
│   │   └── agent-memory/
│   │
│   └── ontologies/
│       ├── crm/
│       ├── agent/
│       └── business/
│
├── applications/
│   └── crm/
│       ├── contacts/
│       ├── accounts/
│       └── opportunities/
│
├── agent/
├── memory/
├── processes/
└── workspace/
```

The `/applications/crm` filesystem might be a higher-level semantic projection over the RDF dataset at `/rdf/datasets/crm`.

The former is optimized for application use. The latter exposes the underlying RDF structure.

This separation is important. Agents should not need to navigate raw RDF every time they want to work with a CRM contact, but they should always have access to the underlying semantic data when needed.

### **Layers can contribute ontology and dataset views**

For example:

- Core RDF layer supplies generic dataset and graph interfaces.
- CRM layer supplies CRM ontology and resource templates.
- Agent layer supplies memory ontology.
- Knowledge layer supplies imported ontologies and shared knowledge graphs.
- LLM layer supplies generated documentation and usage instructions.

A layer can contribute schema definitions, namespace prefixes, query templates, search configurations, and CLI commands.

The effective filesystem composes these contributions without copying the underlying datasets.

## **18. Example end-to-end workflow**

Consider an agent that needs to create a new CRM contact.

First, it inspects the ontology:

```
owl class show crm:Contact
```

It discovers the applicable properties and SHACL constraints.

Next, it creates the resource:

```
rdf resource create \
  --dataset crm \
  --graph contacts \
  --class crm:Contact \
  --id contact-789
```

The runtime resolves the class definition and generates the resource's virtual filesystem structure.

The agent then writes the properties:

```
echo "Alice Smith" > \
  /rdf/datasets/crm/resources/by-id/contact-789/properties/name

echo "alice@example.org" > \
  /rdf/datasets/crm/resources/by-id/contact-789/properties/email
```

It can inspect the resource:

```
rdf resource get contact-789
```

And inspect its graph membership:

```
rdf resource graphs contact-789
```

Then it searches for the associated account:

```
rdf search \
  --dataset crm \
  --graph accounts \
  --class crm:Account \
  --property name \
  --contains "Example"
```

Finally, it creates a relationship:

```
rdf property set contact-789 \
  crm:associatedAccount \
  account-456
```

The runtime validates the change and commits the corresponding quad.

The same resource is immediately visible through:

```
/rdf/datasets/crm/graphs/contacts/
/rdf/datasets/crm/resources/by-id/contact-789/
/rdf/datasets/crm/ontology/classes/Contact/instances/
/applications/crm/contacts/
```

These are different projections of the same underlying RDF dataset.

## **19. Recommended design decisions**

I would make the following decisions explicit in the implementation specification.

| Area                  | Recommended approach                                        |
| --------------------- | ----------------------------------------------------------- |
| RDF storage           | Oxigraph behind a storage abstraction                       |
| Dataset model         | First-class dataset, default graph, named graphs, and quads |
| Filesystem projection | Dynamic RDF-backed provider                                 |
| Resource identity     | Canonical RDF terms with stable filesystem aliases          |
| Ontology projection   | Class, property, restriction, hierarchy, and import views   |
| Schema validation     | Separate SHACL subsystem                                    |
| CLI                   | Virtual Rust applications sharing one operation API         |
| Query engine          | SPARQL plus structured search                               |
| CRUD                  | Resource, property, statement, and graph operations         |
| Writes                | Transactional mutation batches                              |
| Templates             | Ontology-driven filesystem generation                       |
| Search                | Query-based, with optional secondary indexes                |
| Metadata              | Dynamic `.rdf` and `.vfs` projections                       |
| Integration           | Existing VFS layers, Bashkit, and FUSE                      |

### **20. The most important architectural distinction**

There are actually three different models that should remain separate:

**1. RDF dataset model**

The authoritative data: RDF terms, triples, quads, named graphs, and dataset revisions.

**2. Ontology and schema model**

The semantic interpretation: classes, properties, restrictions, relationships, imports, and validation constraints.

**3. Filesystem and CLI interaction model**

The interfaces: directories, files, searches, commands, resource operations, and graph management.

The ontology model interprets the dataset. The filesystem and CLI expose both models. Neither should become the authoritative owner of RDF data.

This also prevents a common design mistake: treating an ontology as a fixed directory hierarchy. RDF graphs are not inherently hierarchical. The filesystem should provide several useful navigational projections over the same graph, rather than imposing a single tree as the underlying data model.

**My recommendation:** build the RDF subsystem as a reusable semantic data-access layer, with `rdf-projection` and `rdf-cli` as separate consumers. Make graph and quad semantics first-class from the beginning, and make ontology-aware CRUD a higher-level operation over the same transactional statement engine. This gives the agent a filesystem it can browse naturally, a CLI it can use for precise operations, and a consistent RDF API that other applications can consume without depending on Bashkit or FUSE.
