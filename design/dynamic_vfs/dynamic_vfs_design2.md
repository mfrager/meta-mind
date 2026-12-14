# **Design Addendum: FUSE Integration for the RDF/OWL Virtual Filesystem**

## **1. Overview**

The VFS architecture should support Linux FUSE (Filesystem in Userspace) as an additional filesystem interface alongside Bashkit.

FUSE allows the semantic filesystem to be mounted into the host operating system, making its resources accessible to ordinary Linux applications, shell processes, editors, developer tools, and other software without requiring those applications to understand RDF, Oxigraph, or the VFS provider architecture.

The important architectural decision is that **FUSE and Bashkit must be independent filesystem adapters over the same VFS runtime**.

Neither adapter should implement filesystem semantics independently. Both should delegate to the same namespace resolver, projection engine, provider registry, template engine, layer manager, metadata manager, and access-control system.

This allows a single VFS instance to be simultaneously accessible through:

- Bashkit's internal filesystem.
- A mounted Linux filesystem through FUSE.
- Internal Rust application APIs.
- Potentially other interfaces such as MCP filesystem tools or HTTP APIs.

FUSE is an additional presentation layer, not a second filesystem implementation.

## **2. Updated architecture**

The architecture gains a FUSE adapter and a mount manager.

**Consumers**

**Bashkit**

Agent shell

**Linux applications**

Native filesystem

**Bashkit adapter**

**FUSE adapter**

**Shared Rust VFS Runtime**

Namespace resolver

Projection engine

Template engine

Layer manager

Provider registry

Metadata manager

Security engine

Cache manager

**Oxigraph + Provider Registry**

RDF/OWL definitions, application data, memory, physical files, processes and dynamic sources

The FUSE adapter translates Linux filesystem requests into VFS operations. The VFS runtime remains responsible for resolving those operations against the effective RDF-defined namespace.

## **3. FUSE implementation**

The recommended implementation is a Rust FUSE adapter using the `fuser` crate, which provides a userspace implementation of the Linux FUSE protocol.

The adapter should implement the FUSE filesystem operations needed to expose the VFS through a normal Linux mount.

The FUSE layer should remain relatively thin. It should translate kernel requests into asynchronous VFS operations and translate VFS results into Linux filesystem responses.

### **3.1 Core FUSE operations**

The initial implementation should support the following operations.

| FUSE operation | VFS operation         | Purpose                       |
| -------------- | --------------------- | ----------------------------- |
| `lookup`       | Path lookup           | Resolve a child               |
| `getattr`      | Stat                  | Retrieve node attributes      |
| `readdir`      | List                  | Enumerate directory entries   |
| `open`         | Open                  | Create a file handle          |
| `read`         | Read                  | Retrieve content              |
| `write`        | Write                 | Modify content                |
| `release`      | Close                 | Release file handle           |
| `opendir`      | Open directory        | Open directory handle         |
| `releasedir`   | Close directory       | Release directory handle      |
| `create`       | Create                | Create a file                 |
| `mkdir`        | Create directory      | Create a directory            |
| `unlink`       | Delete                | Remove a file                 |
| `rmdir`        | Delete directory      | Remove a directory            |
| `rename`       | Move                  | Rename or relocate a node     |
| `truncate`     | Truncate              | Change file size              |
| `flush`        | Flush                 | Flush pending writes          |
| `fsync`        | Sync                  | Request persistence           |
| `readlink`     | Resolve link          | Read symbolic link target     |
| `symlink`      | Create link           | Create symbolic link          |
| `access`       | Authorize             | Check access permissions      |
| `statfs`       | Filesystem statistics | Return filesystem information |

The initial implementation need not support every operation for every node type. Unsupported operations should return the appropriate Linux error.

For example, a dynamically generated process directory should not necessarily support `rmdir`, and a read-only RDF projection should reject `write`.

### **3.2 FUSE asynchronous execution**

The VFS provider architecture will likely use asynchronous Rust operations, while the FUSE implementation may expose callback-oriented interfaces.

The adapter should provide a controlled execution boundary between these models.

The preferred design is:

- FUSE callbacks receive kernel requests.
- Requests are translated into internal VFS operation messages.
- A bounded asynchronous runtime executes provider operations.
- Results are returned to the FUSE request handler.
- Timeouts and cancellation are propagated where possible.

The adapter must not block indefinitely waiting for a provider, database query, or LLM-generated resource.

A slow provider should not cause the entire mounted filesystem to become unresponsive.

Provider concurrency limits should be independent of the number of outstanding FUSE requests.

## **4. Inode and node identity mapping**

FUSE introduces a concept that is not directly present in the original VFS model: the inode.

Linux uses inode numbers to identify filesystem objects within a mounted filesystem.

The VFS already has stable RDF node identities, so the natural mapping is:

**RDF Node ID → FUSE inode number**

The inode should be a runtime representation of the stable node identity, not a replacement for it.

### **4.1 Inode registry**

Introduce an `InodeRegistry` within the FUSE adapter.

It maintains mappings between:

- FUSE inode number.
- RDF node identity.
- Effective namespace entry.
- Parent inode.
- Node generation.
- Runtime filesystem instance.

The inode registry must guarantee that an inode number does not accidentally identify a different node while the kernel might still hold references to it.

Use a stable internal identifier or registry allocation scheme rather than truncating arbitrary RDF URIs into inode numbers without collision protection.

A node appearing under multiple paths can retain the same inode if the VFS defines it as the same filesystem object. However, this should be a deliberate identity policy.

### **4.2 Hard links and aliases**

The original VFS distinguishes nodes from directory entries.

FUSE should preserve this distinction.

Multiple directory entries can point to one node, enabling hard-link-like semantics when the backend supports them.

A semantic alias that merely redirects to another node should instead behave as a symbolic link or VFS-level link.

The implementation must not advertise hard-link support unless link counts and mutation behavior are coherent.

### **4.3 Inode lifetime**

Dynamic nodes require particular care.

A process directory might disappear when its process exits, but an application may still hold an open file descriptor to its status file.

The inode registry should therefore distinguish namespace visibility from object lifetime.

Removing a node from a directory should prevent new lookups while allowing existing handles to finish according to their provider's lifetime policy.

This is standard filesystem behavior and should be preserved.

## **5. Dynamic directory integration with FUSE**

Dynamic directories must appear as ordinary Linux directories.

When Linux requests `readdir`, the FUSE adapter delegates to the VFS directory enumeration provider.

For example:

```
/mnt/agent/processes/active/
    1234/
    1235/
    1236/
```

These entries might be generated from a process registry.

The FUSE adapter should not materialize every entry as a permanent RDF node.

Instead, it should obtain a directory snapshot from the provider and expose the resulting entries to the kernel.

### **5.1 Directory handles and enumeration snapshots**

When a process opens a directory, the runtime should establish an enumeration context.

The context contains:

- Directory identity.
- Effective namespace version.
- Provider revision or snapshot token.
- Enumeration cursor.
- Entry cache.
- Access-control context.

FUSE uses directory offsets to support incremental enumeration.

The adapter should map these offsets to stable enumeration cursors.

This is important because Linux applications may call `readdir` multiple times and expect enumeration to continue consistently.

If the underlying dynamic source changes during enumeration, the existing directory handle should continue using its established snapshot where possible.

A subsequent directory open can obtain a newer listing.

### **5.2 Dynamic lookup without enumeration**

FUSE `lookup` should be supported independently of `readdir`.

For example, an application might directly open:

```
/mnt/agent/processes/active/1234/status.json
```

The VFS should resolve `1234` using the dynamic directory provider without first enumerating all active processes.

This is particularly useful when directories are backed by large databases or remote APIs.

### **5.3 Directory notifications**

Where practical, the FUSE adapter should support directory entry invalidation notifications.

When a process starts or terminates, the provider can notify the VFS runtime that the affected directory has changed.

The runtime can then invalidate the appropriate FUSE entry and attribute caches.

This improves responsiveness without forcing applications to repeatedly poll directories.

## **6. Dynamic files through FUSE**

Dynamic files should behave like ordinary files from the perspective of Linux applications.

An application should be able to use:

```
cat /mnt/agent/status.json
```

or:

```
echo "new observation" >> /mnt/agent/memory/working/notes.md
```

The FUSE adapter translates these operations into the standard VFS read and write interfaces.

### **6.1 File handles**

Every FUSE `open` operation should establish a VFS file handle.

The handle stores:

- Node identity.
- Provider reference.
- Open flags.
- Read/write permissions.
- File offset.
- Snapshot or revision context.
- Optional buffered-write state.

The handle should not simply retain a pathname. Paths can change as layers and directory memberships change.

### **6.2 Read behavior**

For dynamically generated files, the runtime must decide whether content is:

- Generated once when opened.
- Generated on the first read.
- Retrieved live for every read.
- Streamed from the provider.

The default should be a consistent per-open read view.

This avoids returning inconsistent content when an application reads a file in multiple chunks.

For example, if an application reads a 100 KB JSON document in multiple operations, it should not receive different versions of the document halfway through.

Providers can explicitly opt into live-streaming behavior where appropriate.

### **6.3 Write behavior and buffering**

FUSE write semantics require special attention.

Linux applications may issue multiple writes, use partial writes, truncate files, or close a file without explicitly requesting `fsync`.

The adapter should support two write models.

**Direct-write mode:** Each write operation is passed to the provider immediately.

This is suitable for append-only logs, streaming resources, and providers that support incremental writes.

**Buffered-write mode:** Writes are accumulated in a per-open buffer and committed through the provider on flush, `fsync`, or release according to the declared consistency policy.

This is suitable for configuration documents and structured application resources.

For structured files such as JSON, buffered replacement is generally preferable because an application may write a complete document through several individual operations.

The provider should validate the final content before committing.

### **6.4 Atomic replacement**

Support atomic replacement for providers that can implement it.

A common Linux application pattern is to write a temporary file and rename it over the original.

The VFS should be able to implement this through a staged write transaction.

For dynamic files, atomic replacement should be defined at the provider level rather than assumed to work automatically.

If the backend cannot support atomic replacement, the filesystem should document its weaker semantics.

### **6.5 File size and attributes**

FUSE requires file attributes such as:

- File type.
- Permissions.
- Size.
- Modification time.
- Inode number.
- Link count.
- Owner and group IDs.

The VFS should map its node metadata and provider-reported attributes into these Linux structures.

Dynamic files may not have a known size until content is generated.

The provider should therefore be able to report either a known size or an unknown/estimated size, with the adapter using an appropriate strategy.

For generated content, the runtime can optionally cache the result to provide stable size and timestamp information.

## **7. Mapping VFS metadata to Linux attributes**

The VFS already defines metadata capabilities, access policies, and node types.

These should map naturally into Linux filesystem attributes.

A recommended default mapping is:

| VFS concept        | Linux representation            |
| ------------------ | ------------------------------- |
| Directory          | `S_IFDIR`                       |
| File               | `S_IFREG`                       |
| Symbolic link      | `S_IFLNK`                       |
| Read capability    | Read permission bits            |
| Write capability   | Write permission bits           |
| Execute capability | Execute permission bits         |
| Node identity      | Inode                           |
| Creation time      | Birth time, where supported     |
| Modified time      | `mtime`                         |
| Access time        | `atime`, where meaningful       |
| Provider revision  | Internal version metadata       |
| Node visibility    | Directory enumeration filtering |

The VFS security engine remains authoritative.

Linux mode bits provide a representation of permissions, but the provider and runtime must still enforce access controls on every operation.

### **7.1 UID and GID mapping**

The filesystem should support configurable ownership mapping.

Possible strategies include:

- Single-user ownership for an agent-specific mount.
- Mapping agent identities to Linux UID/GID pairs.
- Per-mount ownership overrides.
- Multi-user ownership derived from application authorization.

For the initial implementation, a single-owner mount is sufficient.

Multi-user mappings can be introduced later.

### **7.2 Permission enforcement**

The FUSE adapter should support Linux permission checking, including an appropriate use of `default_permissions` when the runtime's ownership and permission model is compatible with kernel enforcement.

However, kernel permission checks must not replace VFS provider authorization.

The effective policy is the intersection of Linux-facing permissions and the VFS access policy.

## **8. Self-describing metadata through FUSE**

The existing `.vfs` metadata projection should be exposed unchanged through FUSE.

For example:

```
/mnt/agent/.vfs/
    filesystem.json
    nodes/
    layers/
    templates/
    providers/
    graph/
```

An application can inspect these files using standard Linux tools:

```
cat /mnt/agent/.vfs/filesystem.json
```

It can also query the filesystem's RDF descriptions:

```
cat /mnt/agent/.vfs/graph/filesystem.ttl
```

The metadata provider should expose the effective namespace, not just the underlying RDF definitions.

This means that dynamically generated nodes, layer contributions, and mounted resources can be inspected in the same way as explicitly defined nodes.

Metadata projection should remain optional per node.

### **8.1 FUSE-specific metadata**

The FUSE adapter can additionally expose mount-specific information under a reserved metadata directory:

```
/mnt/agent/.vfs/runtime/fuse/
    mount.json
    statistics.json
    cache.json
    inode-map.json
```

These resources should describe:

- Mount identity.
- Mount options.
- Active FUSE connections.
- Cache statistics.
- Inode registry statistics.
- Outstanding operations.

They should not expose sensitive kernel state or provider credentials.

This information is generated by the FUSE runtime, not stored as static RDF definitions.

## **9. Mount management**

The architecture should introduce a `VfsMountManager`.

Its responsibility is to manage the lifecycle of mounted filesystem instances.

A mount definition should identify:

- VFS instance.
- Linux mount point.
- Mount owner.
- UID/GID mapping.
- Mount options.
- Cache policy.
- Read-only or read/write mode.
- Security configuration.
- Lifecycle policy.

A single VFS instance may have multiple mounts.

For example:

```
/mnt/agent
/mnt/agent-readonly
/mnt/application
```

The first could be a read/write view, the second a read-only view, and the third a restricted application namespace.

Each mount can expose a different `VfsView` over the same underlying definition graphs.

### **9.1 Mount lifecycle**

The mount manager should support:

1. Create a mount definition.
2. Validate the VFS instance.
3. Initialize the FUSE adapter.
4. Register the mount.
5. Start serving filesystem operations.
6. Monitor mount health.
7. Flush outstanding operations.
8. Unmount cleanly.
9. Release inode and cache resources.

Mount lifecycle should be independent of agent process lifecycle where required.

For example, an application may keep a shared workspace mounted even when an individual agent terminates.

### **9.2 Mount namespaces**

Linux mount namespaces can be useful when multiple agents or containers need different views of the same VFS.

The VFS mount manager should not itself need to implement Linux namespace management.

Instead, it should provide a mount abstraction that can be mounted in the appropriate host or container namespace.

This makes it possible to give each Bashkit host, container, or application process a different view without duplicating the filesystem definitions.

## **10. Caching and consistency with FUSE**

FUSE introduces another layer of caching: the Linux kernel.

The VFS already has its own namespace and content caches, so the architecture must coordinate them.

Without coordination, a dynamic directory might change in the provider while Linux continues to show stale entries.

The system should define a cache policy for each node and directory.

### **10.1 Cache levels**

The complete system has four relevant cache levels:

| Cache              | Responsibility                                |
| ------------------ | --------------------------------------------- |
| Provider cache     | Backend data and query results                |
| VFS cache          | Resolved nodes and file content               |
| FUSE adapter cache | Inodes and file/directory handles             |
| Kernel cache       | Attributes, directory entries, and file pages |

The VFS cache manager should coordinate invalidation across these levels.

### **10.2 Cache policies**

A node should support the following policies:

- No cache.
- Time-based cache.
- Version-based cache.
- Event-invalidated cache.
- Immutable cache.
- Snapshot cache.

These policies should be configurable through the existing `vfs:EvaluationPolicy` and `vfs:cacheTTL` concepts.

For example:

| Resource                   | Recommended cache              |
| -------------------------- | ------------------------------ |
| `/agent/identity.json`     | Immutable or long-lived        |
| `/agent/status.json`       | Very short-lived               |
| `/processes/active/`       | Short-lived with notifications |
| `/memory/working/notes.md` | Version-based                  |
| `/AGENTS.md`               | Cached until source changes    |
| `/workspace/`              | Backend-dependent              |

### **10.3 Kernel cache invalidation**

The FUSE adapter should use entry, attribute, and data invalidation notifications where supported by the chosen FUSE implementation.

A provider update should follow this general process:

1. Backend data changes.
2. Provider emits a change notification.
3. VFS identifies affected nodes and directories.
4. VFS invalidates internal caches.
5. FUSE adapter invalidates corresponding kernel entries or attributes.
6. Subsequent operations retrieve updated data.

This is especially important for shared application state.

### **10.4 Avoiding stale writes**

The FUSE adapter should use version tokens for writes to dynamic resources.

If the file has changed since it was opened, the provider can reject the write with a conflict rather than silently replacing newer content.

The adapter should translate this into an appropriate filesystem error, normally `EAGAIN` or another explicitly chosen error based on the operation semantics.

## **11. FUSE mount isolation and security**

FUSE exposes internal agent state to the host operating system, which makes security especially important.

The default configuration should be a private mount accessible only to the intended agent or application.

The design should support:

- Unprivileged FUSE mounts where available.
- Mount ownership restrictions.
- Read-only mounts.
- Per-mount capability sets.
- UID/GID mapping.
- `allow_other` only when explicitly authorized and properly constrained.
- Provider-level authorization.
- Path traversal protection.
- Resource limits.
- Mount lifecycle isolation.

A FUSE mount should never implicitly grant a host process access to every resource available to the agent.

For example, the application may expose `/memory/working` to a host-side editor while keeping `/memory/long-term` private.

This should be accomplished through a restricted `VfsView`, not by relying exclusively on Linux directory permissions.

### **11.1 Sensitive resources**

Some resources should be excluded from host mounts by default:

- Provider credentials.
- Internal graph administration.
- Other agents' private state.
- Runtime execution secrets.
- Restricted application operations.

The mount manager should support explicit visibility policies.

### **11.2 FUSE execution safety**

The FUSE adapter should not execute arbitrary provider operations merely because a file is opened.

Execution should require the appropriate VFS capability.

Similarly, an executable file exposed through FUSE should not automatically become an unrestricted host executable.

The distinction between exposing a resource and granting permission to execute it must remain explicit.

## **12. Expanded RDF/OWL ontology**

The original VFSO ontology should be extended with FUSE-specific concepts.

These additions should remain an optional ontology module so that the core VFS does not depend on Linux or FUSE.

### **12.1 Additional classes**

| Class                         | Purpose                             |
| ----------------------------- | ----------------------------------- |
| `vfslinux:FuseMount`          | FUSE mount definition               |
| `vfslinux:MountPoint`         | Host mount location                 |
| `vfslinux:InodeMapping`       | Node-to-inode mapping               |
| `vfslinux:MountNamespace`     | Linux mount namespace               |
| `vfslinux:OwnershipMapping`   | UID/GID mapping                     |
| `vfslinux:KernelCachePolicy`  | Kernel cache configuration          |
| `vfslinux:DirectorySnapshot`  | FUSE directory enumeration snapshot |
| `vfslinux:FileHandle`         | Active FUSE file handle             |
| `vfslinux:MountOptions`       | FUSE mount configuration            |
| `vfslinux:InvalidationPolicy` | Kernel cache invalidation behavior  |

### **12.2 Additional properties**

| Property                      | Meaning                                  |
| ----------------------------- | ---------------------------------------- |
| `vfslinux:mountsAt`           | Host mount point                         |
| `vfslinux:mountsFilesystem`   | Mounted VFS instance                     |
| `vfslinux:inodeNumber`        | Assigned inode number                    |
| `vfslinux:uid`                | Owner UID                                |
| `vfslinux:gid`                | Owner GID                                |
| `vfslinux:kernelCacheTTL`     | Kernel cache lifetime                    |
| `vfslinux:entryCacheTTL`      | Directory entry cache lifetime           |
| `vfslinux:attributeCacheTTL`  | Attribute cache lifetime                 |
| `vfslinux:directIO`           | Direct I/O configuration                 |
| `vfslinux:allowOther`         | Whether other users can access the mount |
| `vfslinux:readOnly`           | Mount read-only configuration            |
| `vfslinux:inodePolicy`        | Inode allocation strategy                |
| `vfslinux:invalidationPolicy` | Cache invalidation strategy              |

These properties should describe mount configuration and behavior, not replace the existing VFS node properties.

For example, `vfs:writable` continues to describe a VFS capability, while `vfslinux:readOnly` describes a particular mount's restrictions.

This distinction allows one underlying VFS instance to be mounted read/write in one location and read-only in another.

## **13. Rust module additions**

The Rust implementation should introduce a dedicated FUSE crate or module.

Recommended additions:

| Module                | Responsibility                              |
| --------------------- | ------------------------------------------- |
| `fuse`                | FUSE integration                            |
| `fuse::adapter`       | Translate FUSE requests to VFS operations   |
| `fuse::inode`         | Inode registry                              |
| `fuse::handles`       | File and directory handle management        |
| `fuse::mount`         | Mount lifecycle                             |
| `fuse::attributes`    | Linux attribute mapping                     |
| `fuse::cache`         | Kernel cache coordination                   |
| `fuse::notifications` | Entry and attribute invalidation            |
| `fuse::permissions`   | UID/GID and permission translation          |
| `fuse::directory`     | Directory snapshots and enumeration cursors |

The core VFS crate should not depend on `fuser`.

Instead, the dependency direction should be:

```
fuser
  ↓
VFS FUSE adapter
  ↓
VFS public operation interfaces
  ↓
VFS runtime
  ↓
Oxigraph and providers
```

This allows the VFS runtime to be used independently of Linux.

### **13.1 Suggested crate structure**

```
vfs/
├── vfs-core/
├── vfs-ontology/
├── vfs-graph/
├── vfs-types/
├── vfs-providers/
├── vfs-templates/
├── vfs-layers/
├── vfs-runtime/
├── vfs-metadata/
├── vfs-bashkit/
├── vfs-fuse/
└── vfs-cli/
```

The `vfs-fuse` crate depends on `vfs-runtime` and `fuser`.

The `vfs-bashkit` crate also depends on `vfs-runtime`, but does not depend on `vfs-fuse`.

This preserves the separation between the two interfaces.

## **14. FUSE-specific operational considerations**

There are several Linux filesystem behaviors that should be accounted for explicitly.

**Memory mapping:** Applications may use `mmap` to access files. The initial implementation should either support the required FUSE capabilities and coherent page-cache behavior or explicitly report that a resource does not support memory mapping. Dynamic application resources should not automatically advertise mmap support.

**Locks:** POSIX record locks and flock behavior should be supported only where the FUSE implementation and underlying resource semantics can provide coherent behavior. Provider-level locking may be required for shared mutable files.

**Extended attributes:** Linux extended attributes could be mapped to VFS metadata, allowing selected properties to be inspected with tools such as `getfattr`. This should be optional and must not expose unrestricted RDF predicates.

**File timestamps:** Dynamic files should report meaningful timestamps based on their provider revision or last modification time. Reading a generated file should not necessarily update the underlying resource's modification timestamp.

**Special files:** `/dev/null`, standard streams, and other pseudo-files should use special provider implementations. The FUSE adapter should not assume that every node is an ordinary regular file.

**Symlinks:** VFS links should have explicitly defined Linux symlink behavior. Resolution must prevent escaping a restricted `VfsView`.

**File locking and concurrent writes:** Multiple host processes may access the same dynamic file simultaneously. The provider must enforce the actual consistency policy, rather than assuming FUSE serializes all operations.

## **15. Example usage**

The goal is for an application to create an agent VFS once and expose it through both Bashkit and Linux.

For example, an application could instantiate a filesystem with:

```
VFS instance: agent-123

Bashkit:
    Internal filesystem = agent-123

FUSE:
    Mount point = /mnt/agents/agent-123

Layers:
    CoreAgent
    Memory
    Processes
    Application
    LLMIntegration

Metadata:
    Root = Recursive
    Memory = Local
    Processes = Local
    Credentials = Disabled
```

A Bashkit agent can access:

```
cat /agent/status.json
ls /processes/active
```

A Linux application can access the same resources:

```
cat /mnt/agents/agent-123/agent/status.json
ls /mnt/agents/agent-123/processes/active
```

An editor can modify a writable memory resource through the FUSE mount. The same update becomes visible through Bashkit because both interfaces use the same underlying provider and runtime.

A separate read-only mount could expose selected resources to another application without granting write access.

The filesystem definition, provider state, and template definitions remain shared.

## **16. Updated development roadmap**

FUSE should be implemented after the core filesystem operation contracts and namespace resolver are stable, but its requirements should influence the original API design from the beginning.

I would adjust the original six stages as follows:

| Stage | Deliverable                                                             |
| ----- | ----------------------------------------------------------------------- |
| 1     | RDF/OWL ontology, typed definitions, Oxigraph integration               |
| 2     | Shared VFS runtime, namespace resolver, static filesystem provider      |
| 3     | Bashkit adapter and standard file operations                            |
| 4     | Dynamic providers, directory enumeration, dynamic files                 |
| 5     | Templates, multi-root expansion, layered composition                    |
| 6     | Metadata projection, security, caching, snapshots                       |
| 7     | FUSE adapter, inode registry, mount manager                             |
| 8     | Kernel cache invalidation, notifications, advanced filesystem semantics |

The FUSE adapter can initially support a restricted subset of filesystem operations and expand as the VFS runtime matures.

The initial FUSE milestone should demonstrate:

1. Mounting a VFS instance.
2. Browsing static and dynamic directories.
3. Reading static and dynamic files.
4. Writing and appending to writable dynamic files.
5. Accessing `.vfs` metadata.
6. Sharing updates between Bashkit and FUSE.
7. Unmounting without losing committed data.

## **17. Final architectural decision**

I recommend treating the VFS as a **multi-interface semantic filesystem**, rather than a Bashkit-specific virtual filesystem.

The distinction is significant.

Bashkit is one consumer of the filesystem. FUSE is another. Neither should own filesystem definitions, node identity, directory enumeration, templates, or provider semantics.

The shared Rust runtime is the authoritative execution layer.

This provides a particularly useful capability for agent infrastructure: an agent's internal state and application environment can be represented as a semantic filesystem and accessed both internally through its shell and externally through ordinary Linux applications.

It also creates a clean path toward additional adapters:

- FUSE for Linux.
- Bashkit for embedded agent execution.
- MCP for remote agent filesystem access.
- HTTP for application integrations.
- WebDAV for remote file-oriented access.
- Potentially a native macOS filesystem adapter in the future.

The RDF/OWL model, templates, providers, and layers remain independent of all these interfaces. That is the key architectural property worth preserving.
