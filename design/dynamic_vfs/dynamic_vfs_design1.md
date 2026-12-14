# **RDF/OWL Virtual Filesystem for Bash Agents**

## **1. System overview**

The proposed system is a graph-backed, layered virtual filesystem (VFS) implemented in Rust, using Oxigraph as its RDF graph engine and Bashkit as its shell execution environment.

The central design principle is that **the filesystem is a projection of a semantic graph, rather than a collection of files and directories stored in a conventional filesystem**.

Directories, files, mounts, templates, data sources, processes, commands, and agent memory are represented as typed RDF resources. The VFS runtime interprets these resources and exposes them through a conventional POSIX-like filesystem interface to Bashkit.

This provides a common interface for an agent to interact with fundamentally different kinds of information:

- Static files residing on a regular filesystem.
- Dynamically generated files backed by application data.
- Dynamic directory listings generated from RDF queries or external data sources.
- Read/write resources backed by application APIs.
- Agent memory, working state, execution history, and process information.
- Templates that generate complete directory trees and files.
- Additional filesystem layers contributed by applications, plugins, and LLM integrations.
- Metadata that describes the VFS itself and can be inspected through the VFS.

The design should avoid making the RDF graph responsible for storing all application data. Instead, RDF describes the filesystem, its types, relationships, access policies, templates, and backend bindings. Actual content remains in its appropriate backend, whether that is a regular filesystem, database, application service, in-memory state, or dynamically evaluated resource.

The system has five major subsystems:

1. **Ontology:** A comprehensive OWL vocabulary defining VFS resources and their relationships.
2. **Type system:** Rust types for constructing, validating, composing, and instantiating VFS definitions.
3. **Projection engine:** Converts RDF descriptions into an effective virtual directory tree.
4. **Resource providers:** Implement static, dynamic, generated, and application-backed file operations.
5. **Agent interface:** Exposes the resulting filesystem through Bashkit using standard filesystem operations.

The architecture separates the definition of a filesystem from its instantiated runtime state. A VFS can therefore be defined once, instantiated for multiple agents, and dynamically modified through graph updates or layer composition.

## **2. Architecture**

LOGICAL COMPONENTS

**Bashkit Agent**

Shell commands · scripts · tools · agent processes

Filesystem API

**Rust VFS Runtime**

Path Resolver

Lookup and traversal

Projection Engine

Graph to filesystem

Template Engine

Tree instantiation

Layer Resolver

Composition and overrides

Metadata Manager

Self-description

Permission Engine

Read/write/execute

**Backend Provider Registry**

Static FS

Local files

RDF Provider

Oxigraph queries

Application

Internal APIs

Dynamic

Computed content

Memory

Agent state

Process

Execution state

**Oxigraph RDF Store**

VFS ontology · instances · templates · mappings · provenance

The runtime does not need to load every virtual file into memory. It maintains an effective namespace index and resolves file contents lazily. This is important because a filesystem may expose thousands of virtual resources backed by data that is never actually accessed.

A useful implementation boundary is that Bashkit should know only about the filesystem interface. It should not need to understand RDF, OWL, templates, or backend providers.

## **3. The filesystem conceptual model**

The filesystem has two distinct representations.

**Definition graph:** Describes what the filesystem is supposed to contain, how nodes are generated, and where their data comes from.

**Effective filesystem:** The resolved directory and file namespace visible to a particular agent at a particular point in time.

For example, the definition graph might describe a directory called `/memory` whose children are generated from an agent's memory records.

The effective filesystem could look like:

```
/
├── agent/
│   ├── identity.json
│   ├── configuration.yaml
│   └── status.json
├── memory/
│   ├── working/
│   ├── long-term/
│   ├── episodic/
│   └── index.json
├── processes/
│   ├── active/
│   └── history/
├── commands/
│   ├── available/
│   └── installed/
├── workspace/
│   ├── projects/
│   └── files/
├── applications/
│   └── ...
├── AGENTS.md
├── VFS.md
└── llms.txt
```

These paths do not necessarily correspond to physical directories. Some are backed by static files, some are dynamically enumerated, and some are generated from application state.

### **3.1 VFS nodes**

The fundamental filesystem entity is a `VFSNode`.

Every node has:

- A stable RDF identity.
- A filesystem name.
- A node type.
- A parent relationship or namespace membership.
- An optional backend binding.
- An optional template origin.
- An optional layer origin.
- An access policy.
- Optional metadata projection configuration.

There are two primary node types: directories and files.

A directory may contain other directories and files. A file represents a resource that can be read, written, or both.

A directory does not necessarily have to enumerate its children from the RDF graph. It can delegate child enumeration to a dynamic provider.

### **3.2 Node identity versus path**

Paths should not be used as the primary identity of filesystem objects.

Each node has a stable URI, for example:

```
urn:vfs:node:01J...
```

The path is a projection of namespace relationships.

This distinction matters because:

- A node can be moved without changing its identity.
- Multiple paths can reference the same resource through aliases.
- A node can be mounted in multiple locations.
- Layer composition can change its visible path.
- A file can retain its backend identity while its namespace changes.

A node URI identifies the resource. A path identifies one way of accessing it.

### **3.3 Directory membership**

Directory membership should be represented independently of node identity.

The ontology should support three membership modes:

1. Explicit membership: a directory contains specifically declared nodes.
2. Template membership: a directory contains nodes generated from a template.
3. Provider membership: a directory dynamically enumerates nodes from an external data source.

A directory can combine all three.

This is the foundation for dynamic directory listings.

For example, `/processes/active` can contain explicit control files while also dynamically exposing one directory for every currently running process.

## **4. RDF/OWL ontology: the VFS dialect**

The ontology is the foundation of the system. It should be a single comprehensive dialect, provisionally named **VFS Ontology (VFSO)**, designed specifically to describe a filesystem as a projection of an RDF graph.

It should reuse established RDF vocabularies where they fit rather than reinventing generic concepts. However, it should own the semantics of virtual filesystems, because ordinary RDF vocabularies do not adequately describe directory enumeration, dynamic file content, write operations, templates, mounts, and filesystem layers.

### **4.1 Namespace strategy**

Use the following vocabulary namespaces:

| Namespace  | Purpose                                     |
| ---------- | ------------------------------------------- |
| `vfs:`     | Core virtual filesystem ontology            |
| `vfst:`    | Filesystem type definitions and constraints |
| `vfsp:`    | Backend provider definitions                |
| `vfstpl:`  | Template definitions and instantiation      |
| `vfsl:`    | Layering and composition                    |
| `vfsm:`    | Self-describing metadata                    |
| `dcterms:` | Resource descriptions and metadata          |
| `rdf:`     | RDF resource types                          |
| `rdfs:`    | Classes, labels, hierarchies                |
| `owl:`     | Ontology definitions and restrictions       |
| `xsd:`     | Datatypes                                   |
| `prov:`    | Provenance and derivation                   |
| `acl:`     | Access control                              |
| `sh:`      | SHACL validation                            |
| `schema:`  | General application data                    |
| `foaf:`    | Agent identity and relationships            |
| `time:`    | Temporal descriptions                       |
| `void:`    | Dataset descriptions                        |

Recommended standard vocabularies include:

- RDF/RDFS/OWL for semantic definitions.
- Dublin Core Terms for descriptive metadata.
- PROV-O for resource provenance.
- W3C Web Access Control (WAC) for access-control concepts where appropriate.
- SHACL for structural validation.
- SOSA/SSN where sensor-like data sources are exposed.
- Schema.org for application-level entities when useful.
- VoID for describing RDF datasets and their contents.

The ontology should use existing vocabularies through explicit mappings, not require all backend data to conform to every external ontology.

### **4.2 Core ontology classes**

The following classes form the primary VFSO model.

| Class              | Meaning                              |
| ------------------ | ------------------------------------ |
| `vfs:Filesystem`   | A complete VFS instance              |
| `vfs:Namespace`    | A filesystem namespace               |
| `vfs:Node`         | Base class for all filesystem nodes  |
| `vfs:Directory`    | A directory                          |
| `vfs:File`         | A file                               |
| `vfs:Mount`        | A mounted filesystem or namespace    |
| `vfs:Link`         | A symbolic or semantic link          |
| `vfs:Alias`        | An alternate path to a node          |
| `vfs:Entry`        | A directory membership relationship  |
| `vfs:NodeType`     | A reusable node type                 |
| `vfs:AccessPolicy` | Read/write/execute policy            |
| `vfs:Metadata`     | VFS metadata configuration           |
| `vfs:Snapshot`     | A consistent filesystem projection   |
| `vfs:View`         | A filtered or scoped filesystem view |

Additional classes define dynamic behavior:

| Class                     | Meaning                                 |
| ------------------------- | --------------------------------------- |
| `vfsp:Provider`           | A backend implementation                |
| `vfsp:DataSource`         | A data source                           |
| `vfsp:ReadOperation`      | A read implementation                   |
| `vfsp:WriteOperation`     | A write implementation                  |
| `vfsp:ListOperation`      | A directory enumeration implementation  |
| `vfsp:ContentGenerator`   | A generated content implementation      |
| `vfsp:Query`              | A query-based resource definition       |
| `vfstpl:Template`         | A reusable filesystem template          |
| `vfstpl:TemplateRoot`     | A root of a template expansion          |
| `vfstpl:Parameter`        | A template parameter                    |
| `vfstpl:Binding`          | A template parameter binding            |
| `vfstpl:Instance`         | An instantiated template                |
| `vfsl:Layer`              | A filesystem composition layer          |
| `vfsl:LayerSet`           | An ordered set of layers                |
| `vfsl:MountRule`          | A layer mounting or composition rule    |
| `vfsl:ConflictPolicy`     | A conflict-resolution strategy          |
| `vfsm:MetadataProjection` | A mechanism for exposing graph metadata |
| `vfsm:GraphView`          | A graph-backed metadata view            |

The ontology should be extensible. Application-specific classes can subclass the core classes without changing the VFS runtime.

For example, `agent:MemoryDirectory` can be an `rdfs:subClassOf vfs:Directory`, while `agent:MemoryFile` can be an `rdfs:subClassOf vfs:File`.

### **4.3 Core object properties**

The core relationships describe namespace structure and node identity.

| Property                | Domain → Range            | Meaning                |
| ----------------------- | ------------------------- | ---------------------- |
| `vfs:hasRoot`           | Filesystem → Directory    | Filesystem root        |
| `vfs:contains`          | Directory → Node          | Directory membership   |
| `vfs:parent`            | Node → Directory          | Parent directory       |
| `vfs:hasEntry`          | Directory → Entry         | Membership resource    |
| `vfs:entryNode`         | Entry → Node              | Member node            |
| `vfs:hasMount`          | Node → Mount              | Mounted namespace      |
| `vfs:targets`           | Link → Node               | Link target            |
| `vfs:hasType`           | Node → NodeType           | Node type              |
| `vfs:hasProvider`       | Node → Provider           | Backend binding        |
| `vfs:hasDataSource`     | Provider → DataSource     | Underlying source      |
| `vfs:hasReadOperation`  | Node → ReadOperation      | Read behavior          |
| `vfs:hasWriteOperation` | Node → WriteOperation     | Write behavior         |
| `vfs:hasListOperation`  | Directory → ListOperation | Child enumeration      |
| `vfs:generatedBy`       | Node → Generator          | Content derivation     |
| `vfs:hasTemplate`       | Node → Template           | Template origin        |
| `vfs:hasLayer`          | Node → Layer              | Layer provenance       |
| `vfs:hasMetadata`       | Node → Metadata           | Metadata configuration |
| `vfs:hasAccessPolicy`   | Node → AccessPolicy       | Access policy          |

Additional datatype properties describe filesystem attributes.

| Property              | Datatype       | Meaning                     |
| --------------------- | -------------- | --------------------------- |
| `vfs:name`            | `xsd:string`   | Node name                   |
| `vfs:pathHint`        | `xsd:string`   | Optional preferred path     |
| `vfs:mediaType`       | `xsd:string`   | MIME type                   |
| `vfs:readable`        | `xsd:boolean`  | Read permission             |
| `vfs:writable`        | `xsd:boolean`  | Write permission            |
| `vfs:executable`      | `xsd:boolean`  | Execute permission          |
| `vfs:dynamic`         | `xsd:boolean`  | Dynamic resource            |
| `vfs:visible`         | `xsd:boolean`  | Namespace visibility        |
| `vfs:metadataEnabled` | `xsd:boolean`  | Metadata projection enabled |
| `vfs:cacheTTL`        | `xsd:integer`  | Cache duration              |
| `vfs:createdAt`       | `xsd:dateTime` | Creation timestamp          |
| `vfs:modifiedAt`      | `xsd:dateTime` | Modification timestamp      |
| `vfs:version`         | `xsd:string`   | Resource version            |

The distinction between `vfs:Entry` and `vfs:Node` is important. A directory entry is a relationship between a directory and a node, not the node itself. This allows the same node to appear in multiple locations without duplicating its identity or backend configuration.

It also allows properties to be attached to an individual appearance of a node, including its local name, visibility, and layer precedence.

### **4.4 OWL semantics and validation**

OWL should define the semantic relationships, class hierarchy, property characteristics, and reusable constraints. SHACL should enforce the operational rules that the runtime needs.

This distinction is important because OWL is an open-world logic system. It does not automatically guarantee that a directory has exactly one parent, that filenames are unique within a directory, or that a file has a valid provider.

For example, the ontology should declare that:

- `vfs:Directory` and `vfs:File` are subclasses of `vfs:Node`.
- `vfs:contains` relates directories to nodes.
- `vfs:hasRoot` relates filesystems to root directories.
- `vfs:entryNode` relates membership entries to nodes.
- `vfs:hasProvider` relates nodes to providers.
- A directory's list operation must return directory entries.
- A file must not be enumerated as a directory.
- A writable file must have a writable backend or a defined write policy.

SHACL shapes enforce cardinality, uniqueness, naming constraints, required backend configuration, and valid operation bindings.

For example, a node must have exactly one stable identity and one effective node type. A directory entry must have exactly one target node and one parent directory. A writable file must have an effective write implementation.

These constraints are evaluated when definitions are loaded, when templates are instantiated, and when a layer is modified.

### **4.5 Named graphs and graph organization**

Oxigraph should hold several logical graph categories, separated using named graphs.

The recommended graph structure is:

| Named graph           | Contents                                          |
| --------------------- | ------------------------------------------------- |
| `urn:vfs:ontology`    | VFSO ontology and imported vocabulary definitions |
| `urn:vfs:types`       | Node and provider type definitions                |
| `urn:vfs:definitions` | Reusable filesystem definitions                   |
| `urn:vfs:instances`   | Instantiated VFS nodes                            |
| `urn:vfs:templates`   | Template definitions                              |
| `urn:vfs:layers`      | Layer definitions and composition                 |
| `urn:vfs:metadata`    | Self-description configuration                    |
| `urn:vfs:provenance`  | Derivation and modification history               |
| `urn:vfs:validation`  | SHACL shapes and validation results               |

Each runtime instance should also have its own graph scope, for example:

`urn:vfs:instance:{instance-id}`

Agent-specific information should not accidentally become globally visible just because multiple agents share an Oxigraph store.

The graph organization also enables individual filesystem instances to be exported, copied, snapshotted, or merged without requiring the entire ontology to be copied.

## **5. Filesystem node type system**

The Rust type system should make VFS construction straightforward without forcing developers to construct RDF triples manually.

The key idea is to have a strongly typed declarative API that compiles into the RDF ontology.

A developer should be able to construct a complete filesystem using composable directory and file definitions, attach providers, declare templates, and combine layers.

### **5.1 Fundamental Rust types**

The conceptual Rust model consists of:

| Type               | Responsibility                  |
| ------------------ | ------------------------------- |
| `Vfs`              | Complete filesystem definition  |
| `VfsInstance`      | Instantiated runtime filesystem |
| `NodeId`           | Stable node identity            |
| `NodePath`         | Parsed virtual path             |
| `Node`             | Common node definition          |
| `Directory`        | Directory definition            |
| `File`             | File definition                 |
| `Entry`            | Directory membership            |
| `NodeType`         | Reusable node type              |
| `Provider`         | Backend binding                 |
| `DataSource`       | Backend data definition         |
| `Operation`        | Read/write/list operation       |
| `Template`         | Reusable tree definition        |
| `TemplateInstance` | Instantiated template           |
| `Layer`            | Composable filesystem layer     |
| `LayerSet`         | Layer composition               |
| `MetadataConfig`   | Metadata exposure configuration |
| `AccessPolicy`     | Access rules                    |
| `VfsContext`       | Runtime evaluation context      |

The Rust types should distinguish definitions from runtime instances. A `Directory` definition does not itself enumerate its children; the runtime directory handle does.

Similarly, a `File` definition does not necessarily contain content. It contains the information needed to resolve content.

### **5.2 Node variants**

The common node interface should support the following conceptual variants:

**StaticDirectory:** A directory with explicitly declared children.

**DynamicDirectory:** A directory whose children are resolved by a provider.

**TemplateDirectory:** A directory generated from a template and a parameter context.

**StaticFile:** A file backed by an existing regular filesystem object or immutable embedded content.

**DynamicFile:** A file whose contents are evaluated on each read or generated on demand.

**ManagedFile:** A dynamically readable and writable file with a defined persistence mechanism.

**GeneratedFile:** A file produced by a generator, such as an LLM documentation generator.

**LinkedFile:** A virtual node that refers to another filesystem node or a physical filesystem path.

**MetadataDirectory:** A directory that exposes graph information and filesystem metadata.

These variants should be typed definitions rather than separate, unrelated implementations. They should all satisfy a common node contract.

### **5.3 Reusable node types**

The system should support named node types, analogous to reusable structural schemas.

For example, an agent process directory could be defined as a reusable type:

`ProcessDirectoryType`

It would contain:

- A process identifier.
- `status.json`.
- `input.json`.
- `output.json`.
- `logs/`.
- `metadata/`.

When a new process is created, the runtime instantiates this type with the process context.

This allows the filesystem to provide a consistent representation for every process without individually defining every directory and file.

Node types should support inheritance and composition. For instance, a `WritableMemoryFile` could extend a generic `DynamicFile` type with an additional write operation and persistence configuration.

### **5.4 Capabilities and operations**

Read, write, enumerate, and execute should be capabilities rather than assumptions based exclusively on node classes.

A node may expose:

- `Read`: Retrieve content.
- `Write`: Replace content.
- `Append`: Add content.
- `List`: Enumerate children.
- `Stat`: Retrieve metadata.
- `Watch`: Subscribe to changes.
- `Execute`: Invoke an executable resource.
- `Delete`: Remove or deactivate a resource.
- `Create`: Create a child resource.

This is more flexible than a simple `readable` and `writable` boolean.

For example, a memory file may support read and append, but not replacement. A process status file may be readable but never writable. A command file may be executable but not readable.

The effective capabilities are determined by the node definition, provider implementation, and security policy together.

## **6. Dynamic directories and data-driven enumeration**

Dynamic directories are one of the most important parts of the system.

A conventional filesystem assumes that directory contents are stored as directory entries. This VFS must also support directories whose contents are determined by an external source.

A dynamic directory should therefore have a `ListOperation` that returns a collection of virtual node descriptions.

The provider is responsible for obtaining the source data and converting it into node entries. The VFS runtime is responsible for validating those entries, resolving collisions, applying access controls, and presenting them as filesystem objects.

### **6.1 Three enumeration modes**

**Explicit enumeration** uses entries already declared in the RDF graph. This is the ordinary directory model.

**Query enumeration** executes a query against a data source and maps each result into a virtual directory entry. Sources can include Oxigraph, SQL databases, application APIs, in-memory collections, and agent state.

**Provider enumeration** delegates enumeration to a Rust provider implementation that can use arbitrary application logic.

These modes can be combined in the same directory.

For example, `/processes` can have explicit files describing process management and dynamically enumerate active process directories.

### **6.2 Dynamic directory definition**

A dynamic directory definition contains:

- The directory identity and name.
- Its enumeration provider.
- The data source.
- An optional query.
- A result-to-node mapping.
- A child template.
- A cache policy.
- A refresh policy.
- A visibility policy.
- An error policy.

The result-to-node mapping is particularly important.

A query might return records containing `process_id`, `status`, `started_at`, and `command`. The mapping converts each record into a virtual directory named after `process_id`, instantiates a `ProcessDirectoryType`, and binds the resulting files to that process's data.

The directory itself does not need to store every resulting child in Oxigraph. It can generate the entries lazily.

### **6.3 Directory enumeration contract**

The Rust provider interface should conceptually support:

- `list(context, directory)`: Return children.
- `lookup(context, directory, name)`: Resolve a specific child.
- `refresh(context, directory)`: Refresh the enumeration.
- `invalidate(context, directory)`: Invalidate cached entries.

The distinction between `list` and `lookup` matters. A directory might contain millions of records, but the agent may request only one specific file.

A good provider should support targeted lookup without requiring full enumeration.

The runtime should also support pagination internally. Bash `ls` will normally request a complete logical listing, but large directories should be able to stream entries or retrieve pages without requiring all results to reside in memory simultaneously.

### **6.4 Stable identity for dynamic entries**

Dynamic entries need deterministic identity.

For example, the process directory for process `1234` should resolve to the same virtual node identity whenever it is enumerated, provided the underlying process represents the same logical entity.

A provider should derive node identities from the source identity and the template identity, rather than generating random identifiers every time.

This allows:

- Stable file handles.
- Reliable caching.
- Consistent provenance.
- Correct path resolution.
- Tracking changes between directory enumerations.

If a record disappears from the data source, the corresponding entry should become absent from the effective namespace. It should not automatically delete any persistent backend data.

### **6.5 Dynamic directory freshness**

Dynamic directories need explicit consistency semantics.

Each provider should declare whether its enumeration is:

- Snapshot-based.
- Live.
- Cached.
- Event-driven.
- Eventually consistent.

The runtime should support a configurable time-to-live and optional event invalidation.

A process directory, for example, should generally be live or have a very short cache lifetime. A historical memory directory could use a longer cache lifetime.

Directory enumeration must be tied to a particular namespace view so that a directory listing does not change arbitrarily halfway through a single logical operation.

## **7. Dynamic files and the file provider model**

A dynamic file should be treated as a resource with a content interface, not necessarily a stored byte sequence.

A file provider defines how a file is read, written, appended, and optionally watched.

The system should standardize these operations so that every backend can be exposed consistently.

### **7.1 Standard file operation interface**

The conceptual provider contract is:

| Operation  | Input                  | Result           |
| ---------- | ---------------------- | ---------------- |
| `read`     | Context, node, range   | Bytes or stream  |
| `write`    | Context, node, content | Write result     |
| `append`   | Context, node, content | Write result     |
| `stat`     | Context, node          | File metadata    |
| `truncate` | Context, node, size    | Updated metadata |
| `watch`    | Context, node          | Change stream    |
| `delete`   | Context, node          | Deletion result  |

Not all providers need to implement every operation.

The important requirement is that the VFS defines one common contract, regardless of the underlying backend.

### **7.2 Read semantics**

A dynamic file can produce content in several ways:

**Direct data access:** Read from a database, filesystem, application API, or memory store.

**Query evaluation:** Execute a query and serialize the result as JSON, YAML, CSV, text, or another declared media type.

**Computed content:** Evaluate an application function and serialize its output.

**Template rendering:** Render a document using a template and runtime context.

**Aggregated content:** Combine several data sources into a single virtual file.

A file might therefore represent a live JSON view of the agent's status, even though no JSON document exists anywhere in the underlying storage.

The read operation should be able to return a stream, not just a complete byte buffer. This avoids unnecessary memory consumption when files are large.

### **7.3 Write semantics**

Dynamic writes are more complicated because writing content may require updating an application model rather than storing bytes.

Each writable file must define a write policy.

Supported policies should include:

- Replace: Replace the complete underlying resource.
- Append: Add content to an existing resource.
- Patch: Apply a structured update.
- Merge: Merge a supplied document into the existing state.
- Command: Interpret the supplied content as a command or operation request.
- Transaction: Stage changes and commit them atomically.

For example, `/agent/configuration.json` might use replace semantics, while `/memory/working/notes.md` uses append semantics.

A file backed by a SQL record might use patch semantics to update only selected fields.

Writes should be validated before reaching the backend. The provider should be able to return a structured error indicating validation failure, authorization failure, version conflict, or backend failure.

### **7.4 Read/write consistency**

The system should define versioning and concurrency behavior.

Each file should have an optional version token, such as an ETag or backend revision. A write can specify the version that was previously read.

The provider can then reject stale updates rather than silently overwriting concurrent changes.

For resources that support transactions, the runtime should expose atomic write operations.

For resources that do not support transactions, the provider should explicitly declare its weaker consistency guarantees.

### **7.5 Static filesystem integration**

Static files should be represented by a filesystem provider.

A virtual file may link to:

- An existing physical file.
- A physical directory.
- An embedded resource.
- A read-only filesystem snapshot.

The VFS should not need to copy the file into Oxigraph or into an internal VFS store.

Instead, the node stores a provider binding that identifies the physical resource.

For security, the provider should resolve physical paths relative to configured roots, reject path traversal, and avoid following symlinks outside authorized boundaries.

A linked physical directory can also be exposed as a mount, allowing an existing workspace to appear inside the virtual namespace.

## **8. Templating and filesystem generation**

Templating should be a first-class component of the architecture, not merely a mechanism for generating file contents.

A template must be able to describe a complete filesystem subtree containing directories, files, providers, nested templates, and dynamic enumerations.

This is particularly useful for agent processes, memory records, projects, applications, and user workspaces.

### **8.1 Template model**

A `vfstpl:Template` describes a reusable collection of node definitions.

It contains:

- One or more template roots.
- Parameter declarations.
- Node definitions.
- Nested directory structures.
- Dynamic enumeration definitions.
- File provider bindings.
- Access policies.
- Metadata configuration.
- Optional layer contributions.

A template root is not necessarily a filesystem root. It is simply the top-level node produced by a template expansion.

This enables the same template to be instantiated at different paths.

### **8.2 Multi-root templates**

The system must support a template that produces multiple sibling directories and files in one instantiation.

For example, an agent initialization template could produce:

```
agent/
memory/
processes/
commands/
workspace/
AGENTS.md
```

These are six template roots, not six independent templates.

A template instance should therefore have a collection of root outputs.

This is important because the entire agent environment should be generated as one coherent unit, with shared parameters, identity, provenance, and lifecycle.

A multi-root template can also produce multiple subdirectories at different locations within an existing filesystem.

### **8.3 Nested template composition**

Templates should be able to include other templates.

For example:

- An Agent template includes a Memory template.
- The Agent template also includes a Process template.
- The Process template includes a Process Instance template.
- The Application template includes an LLM Documentation template.

The nested templates receive parameter bindings from their parent template.

Parameters should support:

- Required values.
- Optional values.
- Default values.
- Typed values.
- Lists.
- Maps.
- References to RDF resources.
- Expressions evaluated in the runtime context.

The parameter system should be typed. A process identifier should not be confused with an arbitrary filesystem path, and a backend provider reference should not be accepted where a string is expected.

### **8.4 Template expansion strategies**

There should be three template expansion strategies.

**Static expansion:** All nodes are instantiated when the filesystem is created. Appropriate for stable directory structures.

**Dynamic expansion:** Nodes are generated when a directory is enumerated or a path is accessed. Appropriate for data-driven directories.

**Hybrid expansion:** The directory structure is instantiated once, while selected descendants are dynamically generated. This should be the default for complex agent environments.

The hybrid model avoids repeatedly generating stable filesystem structures while allowing dynamic data to remain live.

### **8.5 Template identity and lifecycle**

Every template instance should have a stable identity and a record of its origin.

The runtime should distinguish between:

- Template definition changes.
- Existing template instance updates.
- Newly instantiated resources.
- Resources that have been manually modified.
- Resources that have disappeared from the source data.

Updating a template should not blindly overwrite agent state.

For example, updating the definition of an agent memory directory should not erase existing memory files.

Template updates should use an explicit reconciliation policy, such as:

- Preserve existing data.
- Update structural definitions only.
- Replace generated content.
- Merge generated and existing content.
- Require manual conflict resolution.

The template engine should distinguish generated structure from user-managed content. This distinction is critical for reliable long-running agents.

### **8.6 Templating dynamic directories**

A template can declare a dynamic directory that expands into one subtree for each source record.

For example, a process template might be:

```
processes/
    {process_id}/
        status.json
        command.txt
        input.json
        output.json
        logs/
```

The `{process_id}` value comes from a data source.

Each process directory is instantiated using the same template but receives a different binding context.

The system should support nested enumeration, meaning that `logs/` could itself dynamically enumerate log streams or log segments.

The runtime should not require an RDF node for every generated child to be permanently stored in the graph. It can maintain a projection cache and materialize graph descriptions only when needed.

### **8.7 Template evaluation context**

Every template expansion should have a `TemplateContext`.

It includes:

- Filesystem instance identity.
- Agent identity.
- Application identity.
- Workspace identity.
- Current layer set.
- Parent node identity.
- Source record.
- Parameter bindings.
- Access-control context.
- Runtime capabilities.

The context is immutable during one expansion operation. This prevents inconsistent templates when multiple source values change during generation.

## **9. Layered filesystem architecture**

The VFS must support composable layers, where multiple independent filesystem definitions contribute to one effective namespace.

This is essential for applications that need to expose their own data while allowing other components to extend the filesystem.

For example, an application might define:

```
application/
    data/
    configuration/
    processes/
```

An LLM integration layer could contribute:

```
AGENTS.md
VFS.md
llms.txt
application/
    documentation/
    schemas/
```

Both layers are combined into a single filesystem without requiring either one to know the complete definition of the other.

### **9.1 Layer model**

A layer is a self-contained contribution to a filesystem.

It can contain:

- Node definitions.
- Directory entries.
- Templates.
- Providers.
- Metadata policies.
- Access policies.
- Mount rules.
- Dependencies.
- Conflict-resolution rules.

A layer should have a stable identity, version, priority, and provenance.

The filesystem itself contains a `LayerSet` describing which layers participate in its effective namespace.

Layers can be independently developed, versioned, enabled, disabled, and replaced.

### **9.2 Layer composition**

The effective filesystem is computed by composing layers according to their mounting and precedence rules.

For example:

| Layer           | Contribution                      |
| --------------- | --------------------------------- |
| Core agent      | `/agent`, `/memory`, `/processes` |
| Application     | `/application`, `/workspace`      |
| LLM integration | `AGENTS.md`, `VFS.md`, `llms.txt` |
| Developer tools | `/commands`, `/tools`             |
| Debugging       | `/debug`, `/diagnostics`          |

A layer may contribute new nodes to an existing directory without replacing that directory.

This is the default merge behavior.

For example, the LLM integration layer can add `/application/documentation` to the existing `/application` directory without changing the application layer's original contents.

### **9.3 Collision resolution**

Two layers may attempt to provide a node at the same path.

The system should support explicit conflict policies:

| Policy      | Behavior                                          |
| ----------- | ------------------------------------------------- |
| `Exclusive` | Reject conflicting definitions                    |
| `Priority`  | Higher-priority layer wins                        |
| `Merge`     | Combine compatible directory contributions        |
| `Overlay`   | Higher layer shadows lower layer                  |
| `Fallback`  | Use lower layer when higher layer has no resource |
| `Coalesce`  | Combine multiple provider results                 |
| `Explicit`  | Require a declared resolution rule                |

Directory merging should be the default for compatible directories.

Files should not be silently merged just because they share a path.

If two layers provide `AGENTS.md`, the runtime must use a declared strategy. This might be priority-based selection or a document aggregation provider.

### **9.4 Layer composition versus physical mounts**

A layer is a semantic contribution to the namespace. A mount is a specific namespace attachment.

These should be separate concepts.

A layer can be mounted at `/application`, `/workspace`, or the root.

A single layer can also be mounted more than once, using different contexts.

For example, the same application filesystem template can be instantiated under:

```
/workspaces/project-a/
/workspaces/project-b/
```

Each mount receives a different application context but uses the same template and layer definitions.

### **9.5 Layer dependencies**

Layers can declare dependencies and compatibility requirements.

For example, an LLM documentation layer may require:

- A core agent layer.
- A filesystem metadata interface.
- A documentation generator provider.

A layer should not activate if required dependencies are missing or incompatible.

The layer manager should validate the complete composition before publishing it.

### **9.6 Layer isolation and updates**

Each layer should retain ownership of its own definitions and generated nodes.

Removing an LLM integration layer should remove its contributions from the effective filesystem without deleting application data.

Likewise, updating an application layer should not overwrite documentation or developer-tool resources owned by other layers.

This requires explicit provenance on every node and entry.

### **9.7 Layer composition as a graph operation**

Layer composition should not physically duplicate all RDF triples.

Instead, the runtime should construct an effective graph view that resolves:

- Active layers.
- Mount points.
- Precedence.
- Directory merging.
- File shadowing.
- Provider selection.
- Visibility.
- Metadata inheritance.

This view can be cached and incrementally recomputed when layer definitions change.

The original layer graphs remain intact, preserving the ability to inspect and modify individual contributions.

## **10. Self-describing filesystem metadata**

The VFS should be able to expose its own graph structure through the filesystem.

This creates a recursive system in which an agent can inspect the filesystem that it is currently using.

For example, an agent could access:

```
/.vfs/
    filesystem.json
    namespaces/
    nodes/
    layers/
    templates/
    providers/
    metadata/
    graph/
```

These paths are not mandatory. They are the default metadata projection convention.

The important design requirement is that metadata exposure is configurable per node.

### **10.1 Metadata as a node capability**

Metadata should be controlled by a `MetadataConfig` associated with each node.

The configuration should have three modes:

- `Disabled`: No metadata projection is exposed.
- `Local`: Expose metadata about the node itself.
- `Recursive`: Expose metadata about the node and its descendants.

The recursive mode should apply to directory subtrees, but not automatically expose metadata about unrelated filesystem nodes.

A node can explicitly override an inherited metadata configuration.

For example, a root directory may enable recursive metadata while a sensitive directory disables it.

This prevents a global metadata setting from forcing every node to expose its RDF description.

### **10.2 Metadata projection paths**

The default convention should be a reserved `.vfs` namespace.

There are two ways to expose metadata:

**Centralized metadata:** A global `/.vfs/` tree provides metadata about the entire filesystem.

**Local metadata:** A directory with metadata enabled can expose a local `.vfs/` subtree.

For example:

```
/memory/
    working/
    long-term/
    .vfs/
        node.json
        entries/
        graph/
```

The local projection is scoped to the parent directory and its visible contents.

This allows agents to inspect local structure without having to traverse the global metadata namespace.

### **10.3 Metadata resource types**

The metadata manager should expose standard resource representations.

| Virtual resource  | Contents                                  |
| ----------------- | ----------------------------------------- |
| `node.json`       | Node identity, type, capabilities, origin |
| `entries.json`    | Directory membership                      |
| `layers.json`     | Contributing layers                       |
| `provider.json`   | Backend configuration description         |
| `template.json`   | Template origin and bindings              |
| `provenance.json` | Resource derivation and history           |
| `access.json`     | Effective permissions                     |
| `schema.json`     | Node type and validation schema           |
| `graph.ttl`       | RDF description in Turtle                 |
| `graph.jsonld`    | RDF description in JSON-LD                |

The metadata provider should support filtering and pagination.

It should also be possible to expose only selected RDF predicates rather than the entire internal node description.

### **10.4 Metadata as a graph projection**

The metadata directory should not contain copied static metadata files.

It should be dynamically generated from the authoritative RDF graph.

Reading `node.json` resolves the node's current graph description and serializes it.

Reading `graph.ttl` produces the RDF representation.

Reading `entries.json` queries the effective namespace rather than simply dumping the original directory's graph triples.

This is important because a directory may have children contributed by multiple layers or generated dynamically from providers.

The metadata provider therefore needs access to both the definition graph and the effective projection.

### **10.5 Preventing recursive metadata expansion**

The metadata filesystem must not recursively expose its own metadata forever.

The `.vfs` subtree should be marked as a system projection, with metadata recursion disabled by default.

A metadata projection can expose information about the metadata system through explicit resources, but should not recursively generate metadata directories beneath every metadata file.

### **10.6 Metadata security**

Metadata must obey the same security model as ordinary files.

An agent should not be able to inspect:

- Other agents' private nodes.
- Provider credentials.
- Internal database connection strings.
- Hidden layer definitions.
- Restricted graph statements.
- Backend implementation secrets.

Metadata projection is an API surface, not an unrestricted graph dump.

The system should distinguish public node metadata from private implementation configuration.

## **11. Application and agent filesystem design**

The filesystem should provide a standard agent environment through a collection of composable templates and layers.

A core agent template establishes the basic filesystem structure. Application-specific layers extend it with domain resources.

A useful default filesystem is:

```
/
├── agent/
│   ├── identity.json
│   ├── configuration.json
│   ├── status.json
│   └── capabilities.json
│
├── memory/
│   ├── working/
│   ├── long-term/
│   ├── episodic/
│   ├── semantic/
│   ├── conversations/
│   └── index.json
│
├── processes/
│   ├── active/
│   ├── history/
│   └── current.json
│
├── commands/
│   ├── available/
│   ├── installed/
│   └── registry.json
│
├── tools/
│   ├── available/
│   └── schemas/
│
├── workspace/
│   ├── files/
│   ├── projects/
│   └── artifacts/
│
├── applications/
│
├── AGENTS.md
├── VFS.md
└── llms.txt
```

### **11.1 Agent state**

The `/agent` directory exposes the agent's operational identity and configuration.

`identity.json` contains stable identity information. `configuration.json` exposes the permitted runtime configuration. `status.json` provides a live view of agent status, and `capabilities.json` describes the capabilities currently available.

These should be dynamic files backed by the agent runtime.

Configuration writes should be validated against the corresponding schema and applied through the application configuration API rather than directly modifying internal state.

### **11.2 Agent memory**

The `/memory` directory should expose multiple memory types.

Each memory type can be backed by a separate provider.

For example, working memory may use an in-memory key-value store, episodic memory may use an RDF graph or database, and semantic memory may use an application retrieval service.

The VFS should not impose a particular memory storage architecture.

Instead, it defines a common filesystem representation for accessing these different forms of memory.

Dynamic directories can enumerate individual memories, while dynamic files expose their contents.

An individual memory could be represented as:

```
/memory/episodic/{memory_id}/
    content.md
    metadata.json
    provenance.json
```

The template generates the structure, and the provider binds the files to the underlying memory record.

### **11.3 Processes**

The `/processes` directory should represent agent execution and orchestration state.

The `active` directory dynamically enumerates running processes. Each process is represented by a generated process subtree.

The process provider can expose:

- Execution status.
- Input and output.
- Logs.
- Environment information.
- Execution metadata.
- Cancellation controls.

Writable resources should be carefully limited. For example, an agent may be allowed to request cancellation through a control file, but not arbitrarily modify process execution state.

### **11.4 Commands and tools**

The `/commands` directory provides a discoverable representation of commands and executable capabilities.

The filesystem can enumerate registered commands and expose their descriptions, argument schemas, and documentation.

However, exposing a command as a file does not automatically make it executable by Bash.

Execution must go through a trusted command registry and an explicit execution policy.

The `/tools` directory can expose application tools and their schemas without exposing credentials or internal implementation details.

### **11.5 Workspace**

The `/workspace` directory can link to a regular filesystem directory or a collection of application-managed files.

This allows an agent to use normal shell commands against actual files while accessing internal state through the same filesystem abstraction.

The workspace is a natural location for regular filesystem mounts.

## **12. LLM integration layer**

LLM integrations should be implemented as independent filesystem layers, rather than being built directly into the core VFS.

This makes the filesystem useful to non-LLM applications while allowing LLM-aware applications to contribute additional resources.

The integration layer should provide three primary files.

`AGENTS.md` is a generated description of the agent's operating environment, instructions, capabilities, workspace conventions, and available resources. It can be assembled from application configuration, enabled tools, agent identity, and filesystem structure.

`VFS.md` describes the virtual filesystem itself. It should document available directories, dynamic resources, file capabilities, read/write semantics, and important metadata conventions. It can be generated from the effective filesystem projection.

`llms.txt` provides a machine-readable discovery document that points to useful documentation, application resources, and relevant context. It should be generated from the enabled application and documentation layers.

Additional resources could include:

- `TOOLS.md`: Available tools and invocation conventions.
- `MEMORY.md`: Memory access conventions.
- `WORKSPACE.md`: Workspace documentation.
- `CONTEXT.md`: Current application and project context.
- `SCHEMAS/`: JSON schemas and resource descriptions.

These files should be dynamically generated from their source definitions rather than maintained as independent copies.

The documentation generator should have access to the effective filesystem view, but should not blindly expose every node. It must honor visibility, metadata, and access policies.

An important capability is that documentation generation itself can be layered. An application can contribute documentation fragments, while the LLM integration layer combines them into a single `AGENTS.md` or `VFS.md`.

This should use an aggregation provider with explicit ordering and conflict rules, rather than relying on filesystem overlay precedence alone.

## **13. RDF graph projection and namespace resolution**

The projection engine is responsible for converting the RDF graph and active layer definitions into a usable filesystem namespace.

It is the central component that connects the ontology to actual filesystem behavior.

The projection engine should maintain two conceptual data structures.

The first is the **definition index**, which contains the graph-backed definitions of nodes, templates, providers, and layers.

The second is the **effective namespace index**, which contains the resolved visible directory entries for a particular filesystem instance.

The effective namespace index is an optimization. It is not the authoritative data model.

### **13.1 Projection process**

When a filesystem is instantiated, the projection engine performs the following logical operations:

1. Resolve the filesystem definition.
2. Identify active layers.
3. Resolve layer dependencies and mount points.
4. Instantiate static templates.
5. Resolve explicit directory membership.
6. Register dynamic directory providers.
7. Apply collision and visibility policies.
8. Apply inherited and local metadata configurations.
9. Validate the effective namespace.
10. Publish the filesystem instance.

The process should be incremental. Changing one application layer should not require rebuilding the entire filesystem.

### **13.2 Path resolution**

Path resolution should be performed against the effective namespace.

The runtime resolves each path component independently.

For example, when an agent requests:

`/processes/active/1234/status.json`

The runtime resolves:

- `/` to the filesystem root.
- `processes` to a directory node.
- `active` to a dynamic directory.
- `1234` through the directory's lookup provider.
- `status.json` through the instantiated process template.

The provider can perform a targeted lookup for process `1234` rather than enumerating every active process.

The resulting file handle retains the resolved node identity and provider binding.

### **13.3 Namespace caching**

The effective namespace index should support multiple cache levels.

A stable directory can be cached for the lifetime of the filesystem instance.

A dynamic directory can use a time-based or event-driven cache.

A generated file can use a content cache independent of the directory cache.

The runtime should track cache dependencies so that a change in an underlying source invalidates the affected projection.

For example, a process status change should invalidate the process's `status.json` content without requiring the `/processes/active` directory to be completely rebuilt.

### **13.4 Snapshot semantics**

The system should support named filesystem snapshots.

A snapshot captures a consistent view of:

- Active layers.
- Static directory membership.
- Template definitions and bindings.
- Provider versions.
- Namespace configuration.
- Relevant source revisions.

Dynamic content does not necessarily have to be copied into the snapshot. The snapshot can record the source revision or consistency token used when it was created.

This allows an agent process to operate against a stable namespace even when other application components are modifying the filesystem definition.

For fully reproducible execution, providers should support snapshot-aware reads where the underlying data source allows them.

## **14. Rust runtime and Bashkit integration**

The Rust implementation should be divided into independently testable components.

Oxigraph provides the graph storage and SPARQL query engine. Bashkit provides the shell execution environment. The VFS runtime sits between them and presents a conventional filesystem API.

The runtime should not make Bashkit aware of Oxigraph.

### **14.1 Rust module organization**

A reasonable crate organization would be:

| Module       | Responsibility                          |
| ------------ | --------------------------------------- |
| `ontology`   | VFSO definitions and RDF serialization  |
| `graph`      | Oxigraph integration and named graphs   |
| `types`      | Typed VFS definitions                   |
| `schema`     | SHACL validation                        |
| `builder`    | Declarative filesystem construction     |
| `projection` | RDF-to-namespace projection             |
| `namespace`  | Path resolution and directory entries   |
| `templates`  | Template definitions and expansion      |
| `layers`     | Layer composition and conflict handling |
| `providers`  | Provider registry and dispatch          |
| `filesystem` | File and directory operation contracts  |
| `metadata`   | Self-describing metadata projection     |
| `security`   | Permissions and capability enforcement  |
| `cache`      | Namespace and content caching           |
| `snapshot`   | Consistent filesystem views             |
| `bashkit`    | Bashkit filesystem adapter              |

The implementation should keep the ontology and runtime interfaces independent of Bashkit. This allows the same VFS to be exposed to other consumers later, such as MCP tools, application APIs, or a FUSE filesystem.

### **14.2 Bashkit filesystem adapter**

Bashkit should receive a filesystem implementation that translates shell operations into VFS operations.

The relevant operations include:

| Shell operation | VFS operation                   |
| --------------- | ------------------------------- |
| `ls`            | Directory enumeration           |
| `stat`          | Node metadata                   |
| `cat`           | Read                            |
| `head` / `tail` | Range or stream read            |
| `echo > file`   | Replace/write                   |
| `echo >> file`  | Append                          |
| `mkdir`         | Create directory                |
| `touch`         | Create file or update metadata  |
| `rm`            | Delete                          |
| `mv`            | Rename or move                  |
| `cp`            | Read plus create/write          |
| `find`          | Recursive directory enumeration |
| `grep`          | Read and search file content    |

Not every shell operation needs to be supported for every node type.

For example, a dynamic process directory might permit enumeration and reading but reject `mkdir` and `mv`.

The filesystem adapter should translate unsupported operations into conventional filesystem errors, such as permission denied, read-only filesystem, not found, or operation not supported.

### **14.3 File handles**

The runtime should maintain file handles for opened resources.

A handle should retain:

- Node identity.
- Resolved provider.
- Runtime context.
- Access mode.
- Snapshot or version context.
- Current offset, where applicable.
- Any required provider-specific state.

This avoids repeating path resolution on every read operation.

Dynamic resources should be able to choose whether an open file handle represents a stable snapshot or a live resource. This behavior must be explicitly declared by the provider.

### **14.4 Standard streams and special resources**

The VFS should support conventional shell streams and special resources.

For example:

- `/dev/stdin`
- `/dev/stdout`
- `/dev/stderr`
- `/dev/null`

These should be provided by a special device provider.

The same mechanism could expose application-specific pseudo-files, such as process control interfaces or runtime metrics.

The VFS should distinguish these from ordinary files so that they can implement special read/write semantics.

### **14.5 Bashkit compatibility boundary**

The Bashkit integration must account for how Bashkit implements its virtual filesystem and command execution.

The adapter should implement the actual filesystem interfaces available in the selected Bashkit version rather than assuming a complete operating-system filesystem.

Where Bashkit exposes operations through a custom filesystem abstraction, the adapter should implement that abstraction directly.

Where a shell feature requires functionality not available in Bashkit, the VFS should not pretend that it has full POSIX semantics.

The initial implementation should target the filesystem operations required for common agent workflows and expand compatibility incrementally.

## **15. Provider architecture and standard backend APIs**

Providers are the abstraction that allows the VFS to connect to arbitrary data sources.

A provider is a Rust implementation registered under a provider type and referenced from RDF definitions.

The ontology describes what a provider does and how it is configured. The Rust implementation performs the actual operation.

This is an important separation: RDF should not contain executable Rust code, closures, or arbitrary application functions.

### **15.1 Provider categories**

The core provider registry should support the following provider categories:

| Provider              | Purpose                                  |
| --------------------- | ---------------------------------------- |
| `FilesystemProvider`  | Existing physical filesystem             |
| `MemoryProvider`      | Agent memory and runtime state           |
| `RdfProvider`         | Oxigraph graph resources                 |
| `SqlProvider`         | SQL-backed application data              |
| `ApplicationProvider` | Internal application APIs                |
| `QueryProvider`       | Dynamic query-backed resources           |
| `TemplateProvider`    | Generated documents and content          |
| `ProcessProvider`     | Process state and controls               |
| `CommandProvider`     | Command and tool registry                |
| `AggregateProvider`   | Combined content from multiple providers |

Providers should be registered through a typed registry.

A provider type definition includes its configuration schema, capabilities, operation contracts, and implementation identifier.

The runtime resolves the implementation identifier to a trusted Rust implementation.

### **15.2 Provider configuration**

A provider definition should describe its backend without embedding credentials or sensitive implementation details.

For example, a SQL provider can identify:

- A registered connection resource.
- A table or view.
- A query definition.
- A record identity field.
- A serialization format.
- A write strategy.

The actual database connection and credentials remain in the application configuration or secure runtime context.

Likewise, an application provider can identify an internal service operation without exposing the service's credentials through RDF.

### **15.3 Provider composition**

A file can be backed by multiple providers through an aggregation provider.

For example, `AGENTS.md` can combine:

- Agent configuration.
- Application instructions.
- Tool descriptions.
- Filesystem structure.
- Workspace documentation.

The aggregation provider defines how these resources are combined, their ordering, and their conflict behavior.

A directory can also combine multiple enumeration providers.

For example, `/tools` could combine application tools, agent tools, and plugin-provided tools into a single listing.

### **15.4 Provider error handling**

All provider operations should return structured results.

Errors should distinguish:

- Missing resource.
- Permission denied.
- Unsupported operation.
- Invalid input.
- Validation failure.
- Backend unavailable.
- Version conflict.
- Timeout.
- Resource too large.
- Provider implementation failure.

The filesystem adapter translates these errors into appropriate shell-level errors while retaining structured diagnostic information for the application.

## **16. Security, access control, and isolation**

A graph-backed filesystem introduces security considerations beyond ordinary filesystem permissions.

The runtime must enforce access controls at the operation boundary, not merely hide nodes from directory listings.

A node's effective permissions should be calculated from its own policy, inherited directory policy, active layer policy, agent identity, and runtime capability context.

The access-control model should support:

- Read.
- Write.
- Append.
- List.
- Create.
- Delete.
- Execute.
- Metadata inspection.
- Provider invocation.

Access should be checked both during path resolution and immediately before provider execution.

This is especially important for dynamic directories, where a provider might generate a node that was not present during the original filesystem validation.

### **16.1 Agent isolation**

Each agent should have a distinct filesystem context.

A shared Oxigraph instance can hold multiple agent graphs, but an agent must not be able to query or inspect other agents' private resources.

The graph provider should enforce graph-level authorization and query scoping.

The filesystem context should also contain a capability set defining which providers and application operations the agent can invoke.

### **16.2 Write isolation**

Writing to a virtual file should never implicitly grant unrestricted access to its backend.

A file may permit writing a particular application field while the provider retains control over the actual update operation.

For example, writing to `/agent/configuration.json` should update permitted configuration properties, not replace the entire internal agent object.

### **16.3 Resource limits**

Dynamic providers and template expansion need explicit resource limits.

The runtime should enforce:

- Maximum directory entries.
- Maximum file size.
- Maximum template expansion depth.
- Maximum nested template instances.
- Provider execution timeouts.
- Query execution budgets.
- Maximum recursive enumeration depth.
- Maximum concurrent provider operations.

These controls are especially important when Bashkit is executing untrusted or semi-trusted agent-generated scripts.

## **17. RDF graph representation of a filesystem**

To make the ontology concrete, consider a small filesystem definition.

The filesystem has a root directory containing an `agent` directory and a dynamic `processes` directory.

The `processes` directory enumerates active processes from a process provider. Every process directory is generated from a reusable process template.

The graph represents the root, directories, providers, templates, and relationships. It does not need to contain every generated process directory as a permanent RDF resource.

The RDF graph should use URI resources for nodes and providers, and RDF literals for names and configuration values.

A directory membership can be represented through an explicit `vfs:Entry` resource, which preserves the ability to attach layer provenance and local naming information to the relationship.

For dynamic directories, the list operation references a provider and an enumeration mapping. The provider returns source records, and the mapping produces entries according to the process template.

This creates a clear distinction between three things:

1. The directory definition.
2. The provider that enumerates source records.
3. The template that turns each record into a filesystem subtree.

This is preferable to encoding directory generation as a special property of a directory because it allows the same provider and template to be reused in other parts of the filesystem.

### **17.1 Suggested ontology extensions**

The core VFS ontology should include a few additional reusable concepts to make this practical.

`vfs:ProjectionRule` describes how a graph resource, query result, or source record becomes a filesystem node.

`vfs:EnumerationMapping` describes how source fields map to child names, node identities, and template parameters.

`vfs:ContentMapping` describes how a source resource becomes file content.

`vfs:MutationMapping` describes how a file write is translated into an update to the underlying source.

`vfs:ResolutionContext` describes the values needed to resolve a node.

`vfs:EvaluationPolicy` describes caching, refresh, consistency, and evaluation behavior.

These should be reusable resources rather than opaque provider-specific configuration blobs wherever possible.

### **17.2 RDF serialization requirements**

The ontology should support Turtle as its primary human-readable serialization and JSON-LD as its application-facing interchange format.

RDF/XML can be supported for compatibility but should not be the preferred format for authoring.

The system should also be able to export:

- A complete filesystem definition.
- A single layer.
- A template and its dependencies.
- A node and its reachable descriptions.
- A snapshot of the effective namespace.

Export should preserve stable identifiers and provenance.

## **18. Filesystem mutation and graph synchronization**

The graph must remain the authoritative source for filesystem definitions, but it should not necessarily be the authoritative source for application content.

This distinction determines how mutations work.

There are two categories of changes.

**Structural mutations** modify the filesystem itself. Examples include creating directories, adding nodes, changing layer membership, modifying templates, or changing provider bindings. These changes are represented in Oxigraph.

**Content mutations** modify data exposed through the filesystem. Examples include writing a memory file, updating application configuration, or appending to a process log. These changes are handled by the appropriate provider.

The runtime should not turn every file write into an RDF graph mutation.

### **18.1 Structural transactions**

Structural modifications should be transactional.

A structural change should:

1. Identify the affected graph resources.
2. Validate the proposed changes.
3. Check access policies.
4. Apply the changes atomically.
5. Recompute the affected namespace projection.
6. Publish the new effective filesystem version.
7. Invalidate affected caches.

If validation fails, the previous effective filesystem remains active.

### **18.2 Content transactions**

Content writes should use the provider's transaction capabilities.

For example, updating an application configuration file could involve:

- Parsing the supplied JSON.
- Validating against the declared schema.
- Checking write permissions.
- Applying the update through the application provider.
- Recording provenance and the resulting revision.
- Invalidating the file content cache.

Where possible, providers should expose transactional writes and optimistic concurrency.

### **18.3 Graph and backend synchronization**

The system should not assume that Oxigraph and an external backend share a transaction.

For operations involving both, use an explicit staged mutation model.

A mutation can have states such as:

- Prepared.
- Validated.
- Applied.
- Committed.
- Failed.
- Compensated.

For example, creating a process directory may involve creating a process record in an application backend and publishing the corresponding filesystem projection.

The process should be idempotent so that retries do not create duplicate resources.

## **19. Standard filesystem construction API**

The Rust API should make it possible to define a complete filesystem without requiring direct RDF authoring.

The API should have a declarative builder model with typed definitions.

A filesystem definition consists of a root namespace, a set of reusable types, providers, templates, layers, and metadata policies.

The builder compiles this model into RDF resources and validates it before instantiation.

The important design decision is to separate four operations:

**Define:** Describe a filesystem or reusable component.

**Instantiate:** Bind definitions to a particular agent, application, or workspace.

**Compose:** Combine multiple layers into an effective filesystem.

**Publish:** Make the effective filesystem available to Bashkit.

These should be separate lifecycle operations.

### **19.1 Construction primitives**

The public API should provide conceptual constructors for:

| Primitive          | Function                              |
| ------------------ | ------------------------------------- |
| `filesystem()`     | Create a filesystem definition        |
| `directory()`      | Define a directory                    |
| `file()`           | Define a file                         |
| `node_type()`      | Define a reusable node type           |
| `provider()`       | Define a backend provider             |
| `template()`       | Define a reusable filesystem template |
| `template_roots()` | Define multiple template roots        |
| `enumerate()`      | Define dynamic directory enumeration  |
| `generate()`       | Define dynamic file generation        |
| `mount()`          | Mount an existing filesystem or layer |
| `layer()`          | Define a composable layer             |
| `metadata()`       | Configure metadata projection         |
| `policy()`         | Define access policy                  |
| `instantiate()`    | Create an instance                    |
| `compose()`        | Build an effective namespace          |

These primitives should be composable, with defaults for common operations.

### **19.2 Type safety**

The API should use typed provider references, typed template parameters, and typed operation declarations.

For example, a template expecting a process identifier should require a process identifier parameter, not an arbitrary unvalidated string.

A file that declares a writable capability should require a provider implementing the corresponding write contract.

Likewise, a dynamic directory should require a list provider.

These constraints should be checked at compile time wherever Rust's type system can express them, and at runtime through SHACL and provider validation for graph-defined configurations.

The RDF graph remains the interoperable representation, while the Rust type system provides a safer construction interface.

### **19.3 Definitions versus instances**

Reusable definitions should be immutable or versioned.

A template definition can be updated by publishing a new version. Existing instances can then be reconciled against that version according to their update policy.

This is preferable to silently modifying instantiated nodes whenever a reusable definition changes.

The same principle applies to providers, node types, and layers.

## **20. Example: assembling an agent filesystem**

Consider an application that creates a Bashkit agent with memory, processes, tools, and an application workspace.

The core agent layer provides the basic filesystem structure.

The memory layer contributes memory directories and dynamic memory providers.

The process layer provides dynamic process enumeration and process templates.

The application layer mounts application data and workspace resources.

Finally, the LLM layer contributes generated documentation.

The effective filesystem might be:

```
/
├── agent/
│   ├── identity.json
│   ├── configuration.json
│   └── status.json
│
├── memory/
│   ├── working/
│   ├── episodic/
│   ├── semantic/
│   └── long-term/
│
├── processes/
│   ├── active/
│   │   ├── 1234/
│   │   │   ├── status.json
│   │   │   ├── input.json
│   │   │   ├── output.json
│   │   │   └── logs/
│   │   └── 1235/
│   │       ├── status.json
│   │       ├── input.json
│   │       ├── output.json
│   │       └── logs/
│   └── history/
│
├── commands/
│   ├── available/
│   └── installed/
│
├── tools/
│   ├── available/
│   └── schemas/
│
├── workspace/
│   ├── projects/
│   └── files/
│
├── applications/
│   └── crm/
│       ├── contacts/
│       ├── accounts/
│       └── opportunities/
│
├── AGENTS.md
├── VFS.md
└── llms.txt
```

The process directories are dynamically generated. The memory directories are backed by different memory providers. The workspace can be linked to a regular filesystem. The CRM directory is backed by an application provider. The documentation files are generated by the LLM integration layer.

The metadata manager can independently expose `.vfs` resources at the root, under the application directory, or under individual memory directories.

The entire filesystem is available through one Bashkit filesystem interface.

### **20.1 Example agent operations**

An agent could use ordinary shell commands to inspect its environment:

```
ls /
cat /agent/status.json
cat /AGENTS.md
ls /processes/active
cat /processes/active/1234/status.json
cat /memory/working/notes.md
ls /applications/crm/contacts
```

It could also write to permitted resources:

```
echo "Important observation" >> /memory/working/notes.md
```

Or update a configuration resource:

```
cat > /agent/configuration.json <<'EOF'
{
  "reasoning_mode": "extended"
}
EOF
```

The runtime translates these operations into provider calls. The agent does not need to know whether the memory file is backed by a database, an in-memory store, or a graph.

## **21. Recommended implementation boundaries**

There are several architectural decisions worth making explicit before implementation.

| Concern               | Recommended design                            |
| --------------------- | --------------------------------------------- |
| Filesystem identity   | Stable RDF URI                                |
| Filesystem paths      | Derived namespace projection                  |
| Graph storage         | Oxigraph named graphs                         |
| Ontology              | One VFSO dialect                              |
| Structural validation | SHACL                                         |
| Rust construction     | Typed declarative builder                     |
| Runtime execution     | Async Rust                                    |
| Shell interface       | Bashkit adapter                               |
| Directory membership  | Explicit entries plus dynamic providers       |
| Dynamic files         | Standard read/write provider contracts        |
| Templates             | Multi-root, nested, typed                     |
| Template expansion    | Static, dynamic, hybrid                       |
| Layering              | Ordered graph composition                     |
| Collision handling    | Explicit per-path policies                    |
| Metadata              | Optional per-node graph projection            |
| Physical files        | Filesystem provider and mounts                |
| Agent memory          | Pluggable data providers                      |
| Documentation         | Independent LLM layer                         |
| Consistency           | Versioned namespace and provider revisions    |
| Security              | Capability-based authorization                |
| Caching               | Dependency-aware namespace and content caches |

One important implementation boundary is that the effective namespace should not be stored as a second authoritative graph. It should be a materialized runtime view derived from the definition graphs and provider results.

Likewise, generated content should not automatically be persisted into Oxigraph. The graph describes the resource and its behavior; the provider owns its content.

This prevents the VFS from becoming an unnecessarily complicated database of file contents.

## **22. Suggested development sequence**

I would build this in six stages.

1. **Stage 1 — Core ontology and typed filesystem definitions**

   Implement VFSO, the core RDF classes and properties, named graphs, SHACL validation, stable node identities, and the Rust builder API. Support explicit directories, static files, and filesystem mounts.
2. **Stage 2 — Projection engine and Bashkit**

   Implement effective namespace construction, path resolution, directory enumeration, file handles, static filesystem access, and the Bashkit adapter. At this point, a Bashkit agent should be able to use the VFS as an ordinary filesystem.
3. **Stage 3 — Dynamic providers**

   Introduce standard read/write/list interfaces, provider registration, dynamic directory enumeration, dynamic files, query-backed resources, caching, and version-aware writes.
4. **Stage 4 — Templates**

   Implement multi-root templates, nested templates, typed parameters, source-record bindings, dynamic subtree generation, template provenance, and reconciliation.
5. **Stage 5 — Layers and self-description**

   Implement layer composition, conflict resolution, mount rules, metadata projection, `.vfs` directories, RDF export, and graph inspection.
6. **Stage 6 — Agent integration**

   Implement the standard agent filesystem, memory and process providers, command discovery, application integrations, and the LLM documentation layer.

## **23. Final architectural recommendations**

There are five design decisions I would consider particularly important to preserve.

**1. Treat the RDF graph as the filesystem definition, not the filesystem contents.**

Oxigraph should describe nodes, relationships, providers, templates, layers, and metadata. It should not become the universal storage engine for every file exposed to the agent.

**2. Make directory enumeration a first-class operation.**

Dynamic directories are just as important as dynamic files. The ability to map arbitrary data sources into virtual directory structures is what makes this system substantially more powerful than a conventional filesystem backed by a collection of file adapters.

**3. Make templates generate filesystem structures, not just documents.**

Multi-root templates, nested templates, typed bindings, and dynamic expansion should be fundamental features. This allows entire agent environments and application contexts to be constructed declaratively.

**4. Make layers independent and composable.**

Application data, agent memory, process execution, developer tooling, and LLM integration should be separate contributions. The effective filesystem should be the composition of those contributions, not a monolithic definition.

**5. Make metadata a projection of the effective filesystem.**

The self-describing `.vfs` interface should expose the graph that actually defines the filesystem the agent sees, including layer composition and dynamically generated nodes. It should be configurable per node and obey the same access controls as the filesystem itself.

The resulting architecture is effectively a **semantic filesystem runtime**: RDF/OWL defines the structure and meaning of resources, Rust supplies the typed execution and provider system, Oxigraph supplies the graph engine, and Bashkit supplies the shell interface.

It can expose application data, internal agent state, memory, processes, commands, tools, and ordinary files through one coherent namespace without requiring any of those underlying systems to adopt the same storage model.
