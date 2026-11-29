# **Meta-Mind: Pluggable Agent Loops and Runtime Environments**

The revised design should make **agent execution and agent runtime environments two independent, replaceable subsystems**. An agent loop decides how an agent reasons, requests model completions, invokes tools, handles continuation, and terminates. A runtime environment decides where and how execution happens: an embedded Bash interpreter, an isolated sandbox, a container, a VM, or a remote host.

Both abstractions should be first-class Meta-Mind interfaces, not implementation details buried inside CME. The critical invariant is that **every agent loop uses Agentstream for all LLM requests and model-call logging**, regardless of which loop implementation is selected. Likewise, every environment-backed operation goes through the runtime-environment interface, regardless of whether the implementation is Bashkit or a more isolated execution backend.

Under this design, the pluggable agent-loop interface replaces the three-pass CME architecture. Interpret → Process → Verify is no longer a required execution model, and the three-pass CME can be removed rather than retained as a compatibility layer. Verification, policy enforcement, planning, approvals, and state management remain Meta-Mind capabilities, but become explicit services that any selected agent loop can use.

## **1. The two abstractions and their boundaries**

I would introduce two independent interfaces, with a third existing interface—Agentstream—remaining the mandatory model boundary:

```
                    Meta-Mind orchestration
                             |
                  AgentLoopProvider registry
                             |
                     AgentLoop interface
                             |
                +------------+------------+
                |                         |
             Yoagent                 Future loop
                |                         |
                +------------+------------+
                             |
                    Agentstream adapter
                             |
                    Agentstream LLM
                  (requests + logging)
                             |
                         Provider


                    Meta-Mind orchestration
                             |
                 RuntimeEnvironment registry
                             |
                  RuntimeEnvironment interface
                             |
                +------------+------------+
                |            |            |
             Bashkit       Container       VM / Host
                |            |            |
             Bash tool    Process API   Remote exec
```

The important separation is that **an agent loop does not own a sandbox, and a sandbox does not own an agent loop**. The loop receives a set of available tools and their execution capabilities. A runtime environment provides one or more tools, such as `bash`, file access, or process execution. Meta-Mind composes the selected loop with the selected environment for each run.

This permits combinations such as yoagent + Bashkit, yoagent + VM, a future graph-oriented loop + Bashkit, or a remote coding-agent loop + container. It also prevents Bashkit-specific types from leaking into the agent-loop interface and prevents yoagent-specific types from leaking into the environment interface.

## **2. Runtime-environment choice: Bashkit is a good first implementation**

Bashkit is a strong initial implementation because it is an embeddable Rust shell interpreter, not a wrapper around the host's shell. Its documented default model is an in-process interpreter with a virtual filesystem and no `fork`/`exec`; host filesystem and network access require explicit configuration. It exposes resource limits, configurable filesystem backends, network allowlisting, custom builtins, and a `BashTool` interface suitable for agent integration. That gives Meta-Mind a useful execution environment without making a host process the default security boundary.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+3



One distinction should be explicit in the design: Bashkit is a **virtual shell execution environment**, not a general-purpose VM or a hardware-isolated operating-system sandbox. It is appropriate for shell commands and virtual filesystem work, but it should not be represented as equivalent to a hardened container, microVM, or separately isolated host. The abstraction should preserve that distinction in its capability and isolation metadata.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+2



## **3. The agent-loop abstraction**

The agent-loop abstraction should represent one complete, bounded agent run. It should not represent a provider, a conversation store, a prompt template, or a tool implementation. Its job is to take a prepared run context, drive the selected loop implementation, emit normalized lifecycle events, and return a normalized result. The abstraction should be stable even if the underlying implementation changes from yoagent to another Rust agent-loop library or to a Meta-Mind-native loop.

I would create a new crate, tentatively named `mm-agent`, for the public contracts and registry, and a separate `mm-agent-yoagent` crate for the yoagent implementation. The core crate should have no dependency on yoagent or on any particular LLM provider. It should define the interfaces, shared types, run configuration, event model, and error model. The adapter crate would depend on `mm-agent`, yoagent, and the Agentstream integration. That dependency direction is important: Meta-Mind should be able to compile without yoagent if it selects a different implementation, and a future loop implementation should not have to modify the rest of Meta-Mind.

The core contract could look conceptually like this:

```
#[async_trait]
pub trait AgentLoop: Send + Sync {
    fn id(&self) -> AgentLoopId;
    fn capabilities(&self) -> AgentLoopCapabilities;

    async fn run(
        &self,
        request: AgentRunRequest,
        services: AgentRunServices,
        events: AgentEventSink,
        cancel: CancellationToken,
    ) -> Result<AgentRunResult, AgentLoopError>;
}
```

`AgentRunRequest` should contain the input messages, the selected model profile, the system prompt or prompt reference, run limits, and any execution options. `AgentRunServices` should provide the dependencies the loop is allowed to use: the Agentstream-backed model provider, the Meta-Mind tool registry, policy middleware, the runtime-environment manager, and any context or artifact services. The loop should receive these as explicit capabilities rather than reaching into global application state. This makes an implementation testable and prevents a loop from quietly constructing its own provider, shell, or persistence layer.

The loop registry should support multiple implementations by stable identifier, such as `yoagent`, `native`, or a future `graph-loop`. Configuration should select the implementation per agent profile, project, or run. The registry should resolve the configured implementation, validate that its required capabilities are available, and construct it with its own implementation-specific configuration. A loop implementation should advertise whether it supports streaming, tool middleware, parallel tool execution, steering, resumability, sub-agents, and other optional behaviors. Meta-Mind should reject unsupported configuration explicitly rather than silently ignoring it.

The interface should not expose yoagent's `Agent`, `AgentContext`, `AgentMessage`, or `AgentEvent` types. Those belong inside `mm-agent-yoagent`. The public contract should use Meta-Mind-owned message and event types, with conversion at the adapter boundary. This is what makes the abstraction genuinely pluggable instead of merely renaming yoagent's API. The adapter can use yoagent's stateless `agent_loop()` and `agent_loop_continue()` functions internally; yoagent explicitly supports this mode without requiring its optional stateful `Agent` wrapper.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://yologdev.github.io\&sz=32)

yoagent Documentation+2



### **Agentstream must remain the only model gateway**

Every loop implementation must use Agentstream for model requests. This is a non-negotiable architectural rule, not a convention that individual loop adapters can choose to follow. The loop abstraction should receive a model-streaming interface that is implemented by an Agentstream adapter. That adapter is the only component permitted to translate Meta-Mind's model request into Agentstream's request format and turn Agentstream's stream into the event stream expected by the loop.

For yoagent, implement its `StreamProvider` trait using `AgentstreamLlm`. The adapter should not instantiate yoagent's built-in provider registry, `ModelConfig` provider constructors, or native HTTP clients. It should not read provider credentials, choose provider profiles, retry against a second provider, or fall back to an OpenAI-compatible endpoint. Those responsibilities remain in Agentstream and its existing profile-selection configuration. Yoagent's provider abstraction is useful as an integration point, but its built-in provider implementations must not become an alternate route around Agentstream.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://yologdev.github.io\&sz=32)

yoagent Documentation+1



The conversion layer must preserve the complete model response, not merely its text. It must handle text deltas, reasoning or thinking content where supported, tool-call starts and incremental arguments, usage data, finish reasons, provider metadata, and stream errors. In particular, an assistant response may contain both user-visible text and tool calls. The adapter must preserve both in their original order and structure. It must not flatten a mixed response into a text string or infer that the model is finished just because a text segment ended.

Agentstream should remain the canonical record of each model request and provider attempt. Its existing journal-before-dispatch behavior, request identifiers, provider-attempt events, and terminal response or error records should remain intact. The agent loop should not create a second model-call journal with different semantics. Instead, it should correlate its own lifecycle events with Agentstream's request and attempt identifiers. A Meta-Mind run can have many model requests; each request can have one or more provider attempts; and each assistant message can produce zero or more tool invocations. These are distinct entities and should remain distinguishable in the logs.

The retry policy also needs one clear owner. I recommend leaving provider retry and provider-attempt logging in Agentstream, with the yoagent adapter configured not to add an independent retry layer for those same failures. If yoagent's retry machinery is retained for a specific class of failure, it must be implemented so every attempt passes through Agentstream and is journaled there. Partial output from a failed attempt must not be presented as though it were the final response. The adapter must also preserve cancellation while streaming and during retry delays.

The public `AgentLoop` contract should therefore never accept an arbitrary provider URL or API key. It should accept a model profile identifier or a resolved Agentstream model handle. The latter is preferable if the existing Agentstream API already provides a typed handle, because it makes it harder for an implementation to bypass the gateway accidentally. At startup, Meta-Mind should validate that the selected loop's model interface is Agentstream-backed. This validation should be enforced in the dependency graph and in tests, not merely documented.

### **Normalized events and results**

The agent-loop interface should define a Meta-Mind event vocabulary independent of yoagent. At minimum, it should represent run start/end, model request start/end, assistant-message updates, tool-call requested/authorized/denied/started/updated/completed/failed, loop continuation, loop detection, budget exhaustion, cancellation, and terminal completion. The event should carry a `run_id`, `session_id`, turn or iteration number, sequence number, and correlation identifiers for model requests and tool calls where available.

The adapter should translate yoagent's `AgentEvent` stream into this vocabulary. It should not expose raw yoagent events to the UI, logging subsystem, or other crates. The event sink should be asynchronous or channel-backed so streaming output can reach the existing serve/UI layer without blocking the loop. Events that affect durable state should be persisted through Meta-Mind's existing event-log mechanism; high-frequency transient token deltas can use the existing streaming path and need not each become durable database records.

The normalized result should include the final assistant messages, a typed termination reason, usage information, tool-call summary, and references to any artifacts produced. Termination reasons should distinguish normal completion, model stop, explicit handoff, maximum iterations, token or time budget exhaustion, cancellation, provider failure, tool failure that ended the run, and policy termination. A loop implementation must not decide that a run succeeded merely because it returned without an exception. Meta-Mind should inspect the terminal result and any required postconditions before marking the task complete.

The design should also make the distinction between **the model's decision to stop** and **Meta-Mind's decision that the task is complete**. A model's stop finish reason means that the current assistant response ended. It does not establish that the user's objective was achieved, that changes were validated, or that a staged operation is safe to commit. Those are application-level decisions owned by Meta-Mind services, not a hidden third pass in the loop.

## **4. The runtime-environment abstraction**

The second abstraction should model an environment in which an agent can execute operations. It should be broader than a shell interface. A Bashkit environment can execute shell scripts against a virtual filesystem; a container environment can provide a process namespace and mounted workspace; a VM can provide a separately managed operating system; and a host environment can expose explicitly authorized host capabilities. These are all runtime environments, but they have different isolation guarantees and different operational capabilities.

I would create a `mm-runtime-environment` crate. Its public interface should describe environment creation, execution, file access, lifecycle, resource usage, snapshots, and cleanup. The interface should not expose Bashkit's `Bash` type or assume that every environment supports shell execution. Instead, it should define a common execution request and a capability model. An implementation can advertise that it supports shell execution, file operations, process execution, networking, snapshots, interactive sessions, or persistent workspaces. It can also declare whether its filesystem is in-memory, virtual, mounted, or host-backed.

A conceptual contract would be:

```
#[async_trait]
pub trait RuntimeEnvironment: Send + Sync {
    fn id(&self) -> EnvironmentId;
    fn capabilities(&self) -> EnvironmentCapabilities;
    fn isolation(&self) -> IsolationDescriptor;

    async fn start(
        &self,
        config: EnvironmentConfig,
    ) -> Result<EnvironmentHandle, EnvironmentError>;

    async fn execute(
        &self,
        handle: &EnvironmentHandle,
        request: ExecutionRequest,
        cancel: CancellationToken,
    ) -> Result<ExecutionResult, EnvironmentError>;

    async fn read_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
    ) -> Result<FileContent, EnvironmentError>;

    async fn write_file(
        &self,
        handle: &EnvironmentHandle,
        path: &EnvironmentPath,
        content: FileContent,
    ) -> Result<(), EnvironmentError>;

    async fn snapshot(
        &self,
        handle: &EnvironmentHandle,
    ) -> Result<Option<EnvironmentSnapshot>, EnvironmentError>;

    async fn stop(
        &self,
        handle: EnvironmentHandle,
    ) -> Result<(), EnvironmentError>;
}
```

This is a conceptual surface, not a requirement that every backend implement every method. Some backends will not support snapshots or direct file operations; others may only support a remote execution API. The trait should therefore be divided into a small mandatory lifecycle/execution core and optional capability traits, or use explicit capability checks before optional operations. Returning `Unsupported` is acceptable when the capability is genuinely absent. Pretending to support an operation and then silently doing something different is not.

The environment manager should own environment instances and their lifecycles. It should create an environment for a run or session, assign it a stable identity, track its resource budgets, and clean it up according to the configured retention policy. A run may request a fresh ephemeral environment, reuse a session environment, or attach to a named persistent workspace. That choice must be explicit in the run configuration. It should never be inferred from the loop implementation.

`EnvironmentHandle` should be an opaque identifier and metadata reference, not a serialized copy of the runtime's internal state. It should identify the backend, environment instance, owning tenant or project, associated session and run, and current lifecycle state. The handle should be validated by the manager on every operation. It should not be possible to pass a handle from one tenant or project into another context and gain access to that environment.

The environment abstraction also needs a clear ownership model for files and artifacts. A runtime environment may contain temporary files, generated source code, build outputs, logs, and other artifacts. Meta-Mind should decide which artifacts are imported into durable project storage and which remain ephemeral. A successful shell command must not implicitly make its entire filesystem permanent. Likewise, a snapshot should be a checkpoint of environment state, not a substitute for Meta-Mind's authoritative project or knowledge-graph state.

### **Capabilities and isolation must be explicit**

The environment descriptor should contain more than a label such as `sandbox` or `vm`. It should describe the actual boundary and granted capabilities. For example, a Bashkit environment should identify itself as an in-process virtual shell with a virtual filesystem, no host process execution, and network access disabled unless configured. A container might advertise OS-level process isolation and selected mounts. A VM might advertise a separately managed guest OS. A host environment should be clearly identified as host execution and should require an explicit policy decision.

The capability model should include filesystem scope, network policy, process execution, available interpreters, resource limits, persistence, snapshot support, and interactive I/O. It should also record whether a capability is available, denied, or not supported. That is important because the agent loop should not need to know whether the selected runtime is Bashkit or a VM; it should know whether it has a shell tool, whether it can access a particular workspace, and what restrictions apply.

The security descriptor should not be treated as a self-attested guarantee from the backend. Meta-Mind should derive the effective permissions from the configured environment profile and its own authorization policy, then pass those restrictions to the backend. The backend should enforce the restrictions it can enforce. The environment manager should report the effective configuration and any deviations. If a requested security property cannot be enforced, environment creation should fail rather than quietly downgrade isolation.

## **5. Bashkit as the first runtime-environment implementation**

The first implementation should be `mm-runtime-bashkit`. It should depend on `mm-runtime-environment` and Bashkit, but the core environment crate should not depend on Bashkit. The adapter should own the translation between Meta-Mind's environment configuration and Bashkit's builder, execution, filesystem, limits, and snapshot APIs.

A Bashkit instance should normally be created per environment handle and retained for the lifetime of that environment. This matters because Bashkit documents that a `Bash` instance preserves its shell environment and virtual filesystem across multiple `exec()` calls. Variables, the working directory, and files created by one command are therefore available to later commands in the same environment. Recreating the interpreter for every tool call would break normal shell-session behavior.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh



The initial default should use an in-memory filesystem and a hardened resource profile, with an explicit working directory and virtual identity. The runtime should set command, loop, function-depth, output, filesystem, and session limits based on a Meta-Mind environment profile. Bashkit distinguishes per-execution limits from session limits: the former reset for each `exec()` call, while the latter accumulate across calls on the same interpreter. The adapter must configure both, so an agent cannot evade its overall budget by splitting an expensive task into many small shell calls.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh



Network access should be disabled by default. If a project needs outbound HTTP, Meta-Mind should create an explicit network policy and translate it into Bashkit's allowlist. The model must not be able to grant itself network access by modifying a command or environment variable. The allowlist should be configured by the runtime manager, and the effective policy should be recorded in the environment's metadata. Bashkit's documentation confirms that HTTP support is opt-in and requires an explicit allowlist.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+1



Host filesystem access should also be disabled by default. The first version should avoid enabling Bashkit's optional `realfs` feature. If Meta-Mind later needs a workspace backed by actual project files, introduce a separately reviewed filesystem adapter or mount configuration with explicit path scoping, read/write policy, and audit events. Do not expose an unrestricted host mount just because the environment abstraction supports filesystem mounts.

Bashkit already provides a `BashTool` contract with a description, system prompt, input schema, execution interface, and streaming output. It is tempting to register that tool directly with yoagent, but I would instead wrap Bashkit behind Meta-Mind's environment tool adapter. That wrapper allows Meta-Mind to enforce tool authorization, run attribution, output limits, cancellation, audit logging, and environment ownership consistently across all backends. The Bashkit API can still be used internally to execute commands and stream output.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh



The Bashkit adapter should also investigate its script-analysis functionality. Pre-execution inspection can support policy checks or approval prompts before a script runs, but it should be treated as an additional inspection mechanism, not as a complete security boundary. Meta-Mind's authorization policy must remain authoritative, and the runtime's own limits and isolation must remain effective even if script analysis is unavailable or incomplete. Bashkit documents script analysis specifically as a way to inspect commands, arguments, and file writes before execution.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

guides for the virtual bash sandbox+1



The first implementation should expose at least one Meta-Mind tool, probably named `bash`, whose schema and description are generated from the runtime's capabilities and configuration. The tool should accept a command string and return a structured result containing stdout, stderr, exit status, truncation information, and execution metadata. It should stream output as it becomes available. The tool should not expose Bashkit's internal types or raw implementation details to the model. If a future VM backend supports a richer process API, it can expose additional tools such as `process`, `terminal`, or `workspace`, but the common shell contract should remain consistent.

Bashkit also documents snapshotting and restoration. The runtime adapter should expose this through the optional snapshot capability, allowing a session environment to be checkpointed and resumed where supported. Snapshot metadata should include the backend and format version, environment identity, resource counters, and the associated Meta-Mind project/session. A snapshot from Bashkit should not be assumed portable to a container or VM backend.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+1



One important boundary: Bashkit is a virtual shell runtime, not an OS-level VM. It should be the default low-friction environment for bounded shell and file operations, not the only security option. Work requiring arbitrary native binaries, real operating-system services, kernel features, or stronger isolation should select a container or VM implementation later. This is precisely why the environment abstraction is needed.

## **6. How the two abstractions work together**

The agent loop and runtime environment should be composed by a run coordinator in Meta-Mind. The coordinator is responsible for resolving the selected loop, preparing the prompt and tools, creating or reusing the runtime environment, and then invoking the loop. Neither the loop nor the environment should construct the other.

A typical run should proceed as follows. Meta-Mind receives a user request and creates a `run_id`. It resolves the project, session, agent profile, model profile, and environment profile. It asks the runtime-environment manager to create or reuse the requested environment. The environment manager returns an opaque handle and a capability descriptor. Meta-Mind then builds the run's tool registry from its native tools, project-specific tools, and the tools exposed by the selected runtime. It resolves the prompt using the current project, session, user request, relevant memory, plans, and environment capabilities. Finally, it resolves the configured agent-loop implementation and calls `run()` with this prepared context.

The loop then owns the execution cycle. It requests model output through Agentstream, processes the returned assistant message, and invokes tools through the supplied tool registry. If the model calls `bash`, the tool adapter resolves the environment handle and executes the command against the environment instance. The result is returned to the loop as a normal tool result. The loop feeds that result back into the next model request, again through Agentstream. This continues until the loop terminates, the run is cancelled, or a configured budget is reached.

The coordinator receives the normalized result and performs application-level completion handling. It can run tests, validate expected outputs, check project state, require approval, or stage changes for a later commit. It then records the final run status and decides whether to preserve, snapshot, or destroy the environment. This is not another agent pass. It is deterministic application orchestration around the selected agent loop.

The resulting dependency flow should look like this:

```
mm-serve
   |
   v
mm-agent-orchestrator
   |
   +---- mm-agent registry
   |        |
   |        +---- mm-agent-yoagent
   |        |        |
   |        |        +---- yoagent agent_loop()
   |        |                 |
   |        |                 +---- Agentstream StreamProvider
   |        |
   |        +---- future loop implementations
   |
   +---- mm-runtime-environment manager
   |        |
   |        +---- mm-runtime-bashkit
   |        |        |
   |        |        +---- Bashkit
   |        |
   |        +---- future container backend
   |        |
   |        +---- future VM / host backend
   |
   +---- mm-tools
   |
   +---- mm-prompt
   |
   +---- mm-llm-agentstream
```

There should be no dependency from Agentstream to yoagent, no dependency from the agent-loop core to Bashkit, and no dependency from the environment core to a particular loop implementation.

## **7. Replace CME with the agent-loop runtime**

The largest architectural change is to remove the three-pass CME as the execution model. I would not preserve Interpret → Process → Verify as an internal compatibility mode, nor introduce a new wrapper that continues to execute those three passes under different names. The new agent-loop runtime should become the single execution path for ordinary interactive and autonomous agent runs.

The existing CME responsibilities need to be separated into the services that actually own them. The three-pass structure is not the same thing as those responsibilities. Prompt construction, conversation history, state injection, tool discovery, policy enforcement, verification, approvals, and durable logging are still necessary. They should become independent services used by the agent coordinator and the selected loop.

For example, the prompt system should remain responsible for constructing the system prompt and dynamic context. The conversation/session system should remain responsible for persistent history and branch management. The tool system should remain responsible for tool definitions, schemas, dispatch, and authorization. The policy system should remain responsible for deciding whether an action is allowed. The verifier should remain responsible for checking results and postconditions. The agent loop should be responsible for deciding when to request another model response, when to execute tools, and when the model-driven run has ended.

This is a much cleaner division of responsibility. It avoids embedding application policy inside a particular reasoning sequence. It also means that a future agent loop can use the same Meta-Mind tools, prompt system, environment, and verification services without needing to reproduce CME behavior.

### **Remove the three-pass state machine**

The current three-pass model should be removed as a required state machine. There should no longer be a CME-specific Interpret pass, Process pass, or Verify pass, nor a pass counter that controls which tools or prompt templates are available based on the current stage. The new run should have a single execution lifecycle:

1. Create the run and resolve its configuration.
2. Prepare the prompt, context, and tools.
3. Invoke the selected agent loop.
4. Let the loop alternate between model requests and tool execution.
5. Receive the loop's terminal result.
6. Perform deterministic application-level validation and completion handling.
7. Persist the result and finalize the environment lifecycle.

The model may reason about a task, plan steps, execute tools, inspect results, revise its plan, and perform additional checks within the same loop. Meta-Mind should not force that behavior into three fixed model invocations. The loop should be allowed to continue for as many iterations as necessary within its configured limits.

This does not mean removing verification. It means moving verification out of the fixed three-pass structure. A task can have a verification policy specifying required checks, such as successful compilation, passing tests, valid RDF constraints, or a successful database transaction. The loop can be given tools to perform those checks. The coordinator can also run deterministic checks after the loop ends. A task that requires approval or validation should not be marked complete until those requirements have been met.

Likewise, planning should not disappear. Planning can be a prompt instruction, a tool, a persisted plan artifact, or an explicit Meta-Mind service. The loop should be able to create and update a plan as part of normal execution. Meta-Mind should not require a separate Interpret pass merely to generate a plan.

### **Reorganize the existing Meta-Mind crates**

Based on the earlier repository review, I would organize the changes around the existing `mm-core`, `mm-runtime`, `mm-prompt`, `mm-tools`, `mm-serve`, and `mm-llm-agentstream` boundaries. The exact source-level module moves should be confirmed against the current Cargo workspace before implementation, but the target ownership should be clear.

| Crate / subsystem        | Target responsibility                                                               |
| ------------------------ | ----------------------------------------------------------------------------------- |
| `mm-core`                | Shared identifiers, domain types, session/run state, event types                    |
| `mm-llm-agentstream`     | Sole LLM request, streaming, provider-attempt and model-call logging gateway        |
| `mm-agent`               | Agent-loop traits, registry, normalized events/results, run contracts               |
| `mm-agent-yoagent`       | yoagent adapter and Agentstream-backed `StreamProvider`                             |
| `mm-runtime-environment` | Runtime environment traits, handles, capabilities, lifecycle and manager            |
| `mm-runtime-bashkit`     | Bashkit environment implementation and Meta-Mind shell-tool adapter                 |
| `mm-prompt`              | Prompt templates, context assembly, dynamic state and tool descriptions             |
| `mm-tools`               | Native Meta-Mind tools, schemas, dispatch and authorization integration             |
| `mm-runtime`             | Agent run orchestration, budgets, cancellation, persistence and completion handling |
| `mm-serve`               | HTTP/SSE endpoints, session interaction, configuration and streaming to clients     |

If `mm-cme` currently owns logic that belongs in several of these crates, split that logic by responsibility. Do not simply rename `mm-cme` and move all of its internals into a new crate. The goal is to eliminate the CME execution model, not preserve its coupling under a new name.

The existing `mm-llm-agentstream` crate should remain independent of the agent-loop registry. It should continue to be usable by other Meta-Mind components that need model calls, while all agent-loop implementations use it through the new model-streaming contract. The existing Pi-based autonomous runtime path should be examined separately: if it is another agent execution path, it should ultimately be routed through the same agent-loop abstraction or retired. It should not remain a parallel path with its own direct model access and separate logging semantics.

### **Remove obsolete configuration and pass-specific behavior**

The old CME flags should be retired rather than carried forward indefinitely. In particular, remove configuration that enables or selects the three-pass implementation, including pass-specific feature flags such as the previous three-pass V2 and CME-specific execution toggles. Replace them with configuration for the new agent-loop provider and runtime-environment provider.

The new configuration should conceptually look like:

```
[agent]
default_loop = "yoagent"
max_iterations = 40
max_tokens = 32000
timeout_seconds = 900

[agent.loop.yoagent]
tool_execution = "sequential"
loop_detection = true
provider_retry = "agentstream"

[runtime_environment]
default = "bashkit"
retention = "session"

[runtime_environment.bashkit]
profile = "hardened"
filesystem = "memory"
network = "deny"
max_commands_per_execution = 1000
max_session_commands = 100000
max_stdout_bytes = 524288

[agentstream]
enabled = true
logging = true
```

These are proposed configuration names, not assertions about existing config syntax. They illustrate the separation: agent-loop settings belong to the selected loop; environment settings belong to the selected runtime; model routing and logging remain under Agentstream.

A project or agent profile should be able to override the default loop and environment independently. For example, a project might use yoagent with Bashkit for ordinary coding tasks, then use a container environment for a task requiring native compilation. A future alternative loop should be selectable without changing the environment configuration.

There should be no configuration path that permits an agent loop to bypass Agentstream. If Agentstream is disabled or unavailable, model-driven agent execution should fail explicitly. The system should not silently fall back to a direct yoagent provider.

## **8. Tool architecture and policy enforcement**

The existing Meta-Mind tool registry should remain the canonical source of tool definitions. The agent-loop adapter should receive tools from Meta-Mind and translate them into the selected library's tool interface. It should not maintain a second independent list of tool implementations.

I would make tool resolution a run-scoped operation. When a run starts, Meta-Mind resolves the native tools available to that agent, the tools contributed by the selected runtime environment, and any project-specific tools. The registry should include the tool's name, description, JSON schema, authorization requirements, environment requirements, and execution classification. The selected loop receives only the tools that are available for that run.

For example, the Bashkit environment contributes a `bash` tool. The agent-loop adapter exposes that tool to yoagent as an `AgentTool`, but the actual execution path remains:

```
yoagent tool call
      |
      v
Meta-Mind tool adapter
      |
      v
Meta-Mind authorization and validation
      |
      v
Runtime environment manager
      |
      v
Bashkit environment instance
      |
      v
Structured execution result
      |
      v
Meta-Mind tool result
      |
      v
yoagent loop
```

This ensures that a future container or VM implementation can provide the same `bash` tool without changing the agent loop. It also allows the same runtime environment to be used by multiple loop implementations.

Authorization should happen before execution. The tool adapter should validate the arguments against the canonical schema, resolve the run's environment handle, check permissions, and apply any required approval policy. A denied tool call should return a structured denial result to the loop, not disappear or be converted into an ambiguous empty response. Unknown tools, invalid arguments, denied operations, missing environments, execution failures, and cancellations should remain distinct error conditions.

For state-changing operations, tool execution should carry a stable idempotency key derived from the run and tool-call identifiers. This is important when an agent loop is interrupted or a request is retried. Meta-Mind should be able to distinguish an operation that never began from one that completed but whose result was not successfully delivered to the model.

I recommend starting with sequential tool execution. Even though yoagent supports parallel, sequential, and batched execution strategies, Meta-Mind tools may modify shared RDF state, project files, session state, or external systems. Parallel execution should be enabled only when the tool metadata explicitly marks operations as independent and safe to run concurrently. The loop's default behavior should not determine Meta-Mind's concurrency policy.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



Tool output should be structured and bounded. The runtime adapter should stream output to the event sink, but the final tool result must also include an authoritative exit status and enough information for the model to understand whether execution succeeded. Large outputs should be stored as retrievable artifacts rather than blindly appended in full to the model context. Meta-Mind should own the artifact reference and access policy; the agent loop should receive a concise representation and an explicit way to retrieve additional content.

## **9. Prompt and context management**

The prompt system should be independent of the agent-loop implementation. It should construct a Meta-Mind prompt using the selected agent profile, project context, current conversation, relevant knowledge-graph state, task description, tool descriptions, and runtime-environment capabilities.

The `[STATE]` section or equivalent dynamic context should be regenerated at the correct point in the loop lifecycle. It is not sufficient to construct it once at the beginning of a run if the model can change project state, create files, update plans, or modify persistent data through tools. The next model request should see the current state where that state is relevant.

There are two possible ways to achieve this. The preferred approach is to use a loop hook that runs before each model request and can add a transient state update to the prompt. Yoagent documents a `TurnHook` for this purpose. The other option is to have the Agentstream adapter or a loop-specific context provider resolve dynamic context before each request. Whichever method is used, the public Meta-Mind interface should be a generic context-refresh service, not a yoagent-specific callback.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



Meta-Mind should remain the authority for persistent conversation history and memory. The yoagent adapter should use the stateless loop API and construct its context from Meta-Mind's current conversation state. It should not introduce a second independent conversation database. Yoagent's own session and history features may be useful in the future, but adopting them now would create two competing sources of truth.

Context compaction should also have one clear owner. Initially, I would keep it in Meta-Mind, using the existing conversation and prompt infrastructure. Disable or avoid any yoagent-side LLM compaction path that would make model calls outside the canonical Agentstream path or create a second history representation. If a future loop offers compaction, it should call through Agentstream and use Meta-Mind's persistence and artifact mechanisms.

## **10. Logging, observability and replay**

Logging should be designed around one correlated run trace. Agentstream remains the canonical record of model requests, provider attempts, streamed responses, and terminal model outcomes. Meta-Mind's event log remains the canonical record of application-level state transitions, tool execution, environment lifecycle, and agent-run lifecycle. These two records should be linked, not duplicated.

For each run, record the selected loop implementation and version, environment implementation and version, configuration profile, prompt version, model profile, and tool-registry revision. For each model request, record the Agentstream request identifier. For each tool call, record the tool-call identifier, authorization decision, environment identifier where applicable, start and completion times, exit status, and artifact references. This will make it possible to reconstruct what happened without pretending that every layer has the same logging responsibility.

The event stream should preserve a monotonic sequence within each run. If multiple tools execute concurrently in the future, their events should still have a deterministic sequence number and explicit parent-child correlation. Durable state transitions should be committed before the system reports them as completed. If the process crashes after a tool executes but before the result is persisted, the recovery process should be able to identify the uncertain operation and reconcile it rather than blindly rerunning it.

Sensitive values must be redacted according to the existing Meta-Mind policy before logs are persisted. Environment variables, credentials, authorization headers, private file contents, and user data should not be copied indiscriminately into tool logs. The event record should distinguish the raw execution output from the redacted representation used for telemetry and model context. Access to stored artifacts should be controlled separately from access to event metadata.

The existing inspector and structured logging path should be extended to display the new event model. It should show the selected agent loop, selected environment, model requests and attempts, tool calls, output streams, cancellations, and final termination reason. The inspector should not need to understand yoagent's native event types or Bashkit's internal execution objects.

## **11. Cancellation, budgets and recovery**

Cancellation should be a first-class capability shared by the coordinator, loop, and environment. A cancellation request from the session supervisor, HTTP client, user, timeout, or project lifecycle should propagate through the run's cancellation token. The loop should stop issuing new model requests, and active tool executions should receive cancellation where supported.

For Bashkit, the adapter should connect cancellation to the execution lifecycle. If a command cannot be interrupted safely at a particular point, the adapter should report that cancellation was requested and whether execution actually stopped. It must not report successful cancellation if the underlying operation continued running. For container and VM environments, cancellation may require terminating a process or stopping a guest execution. The environment contract should define this behavior per capability.

Budgets should be enforced at more than one layer. The agent coordinator should enforce overall wall-clock time, model-token budget, iteration count, and tool-call count. Agentstream should enforce provider-level request and streaming limits. The runtime environment should enforce command, CPU, memory, output, filesystem, and network limits as applicable. A model should not be able to evade an overall budget by creating many short tool calls.

Recovery should distinguish between the agent-loop state and the environment state. A run can be resumed only if the loop's conversation context and the environment's state are both recoverable. The loop abstraction should advertise whether it supports continuation from a persisted checkpoint. The environment abstraction should advertise whether it supports snapshots. If either side cannot resume, Meta-Mind should start a new run using persisted messages and available artifacts, rather than pretending it can restore an exact execution state.

Bashkit's snapshot functionality is a useful initial implementation of environment checkpointing, but it should be treated as backend-specific. Meta-Mind should store the snapshot reference and metadata, not assume that the serialized snapshot is a portable environment format.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+1



## **12. Implementation phases**

I would implement this in the following order. The phases are designed to establish the two abstractions first, then replace CME, rather than integrating yoagent and Bashkit directly into the existing CME code.

**Phase 1 — Define the contracts.** Create `mm-agent` and `mm-runtime-environment`. Define the loop trait, registry, run request/result, normalized event model, environment trait, environment handles, capabilities, isolation descriptors, execution requests/results, and lifecycle errors. Add mock implementations of both interfaces. At this stage, do not change CME's behavior. The goal is to compile and test the new abstractions independently of any implementation.

**Phase 2 — Implement the Agentstream-backed yoagent adapter.** Create `mm-agent-yoagent`. Implement yoagent's `StreamProvider` using the existing Agentstream interface, and translate yoagent messages and events into Meta-Mind's normalized types. Use the stateless loop API so Meta-Mind remains the source of truth for history. Do not enable yoagent's built-in providers or direct model access. Add tests proving that every model request and retry flows through Agentstream and that the adapter preserves text, reasoning, tool calls, usage, finish reasons, and errors.

**Phase 3 — Implement the Bashkit runtime.** Create `mm-runtime-bashkit`. Implement environment creation, persistent interpreter instances, execution, streaming output, file access where supported, limits, network configuration, and snapshot support. Wrap Bashkit's `BashTool` or core execution API behind Meta-Mind's environment tool adapter. Register `bash` as a runtime-provided tool. Use an in-memory filesystem and hardened defaults, with network and host filesystem access disabled. Add tests for persistence across calls, budget exhaustion, isolation between environment instances, output truncation, cancellation, and cleanup.

**Phase 4 — Compose the loop and environment.** Implement the run coordinator in `mm-runtime`. It should resolve the configured loop and environment independently, construct the run-scoped tool registry, prepare the prompt, invoke the loop, and finalize the run. The first working combination should be yoagent + Agentstream + Bashkit + existing Meta-Mind tools. Add a second mock loop and mock environment to prove that the coordinator does not depend on either concrete implementation.

**Phase 5 — Replace CME execution.** Move the existing CME responsibilities into their proper services, then route interactive and autonomous agent runs through the new coordinator. Replace the three-pass prompt and execution flow with a single agent-loop run. Remove pass counters, pass-specific tool restrictions, and pass-specific orchestration. Keep verification, policy, planning, approvals, and state refresh as independent services. This phase should include updating the HTTP/SSE layer so the existing clients can receive the new normalized event stream.

**Phase 6 — Remove CME completely.** Delete the three-pass CME implementation, its obsolete feature flags, pass-specific prompt templates, and redundant state-machine logic. Remove dead dependencies and update the workspace documentation, configuration, tests, and examples. There should be one supported agent-run path. Do not keep the old three-pass implementation as a fallback, hidden mode, or second execution engine.

**Phase 7 — Add more runtime environments and loop implementations.** Once the interfaces are stable, add a container implementation, then a VM or remote-host implementation according to the isolation requirements of the workloads. Add a second agent-loop implementation only when there is a concrete reason to support a different execution strategy. These should be independent additions: adding a new environment should not require changes to the loop registry, and adding a new loop should not require changes to the environment manager.

## **13. Testing and acceptance criteria**

The new architecture should have contract tests that every loop implementation and every environment implementation must pass. This is important because pluggability is not established merely by defining traits. It is established when implementations can be swapped without changing the coordinator or application behavior.

For the agent-loop contract, test normal completion, multiple model/tool iterations, mixed text and tool-call responses, multiple tool calls, unknown tools, denied tools, malformed arguments, provider errors, partial streams, cancellation, loop detection, iteration limits, token limits, timeouts, and context refresh. Test that the final result has an unambiguous termination reason. Test that no implementation can reach a provider except through Agentstream.

For the environment contract, test environment isolation, persistent state within one environment, isolation between two environments, resource exhaustion, filesystem permissions, network denial, explicit network allowlisting, output limits, cancellation, snapshot and restore where supported, and cleanup. Test that an environment cannot be accessed using another project's or tenant's handle. For Bashkit specifically, test that separate instances cannot see each other's variables or virtual files, and that repeated `exec()` calls in one instance do preserve state.

For the integration, test at least these combinations:

| Agent loop | Runtime environment | Expected result                            |
| ---------- | ------------------- | ------------------------------------------ |
| Yoagent    | Bashkit             | First supported production combination     |
| Mock loop  | Bashkit             | Proves the environment is loop-independent |
| Yoagent    | Mock environment    | Proves the loop is environment-independent |
| Mock loop  | Mock environment    | Proves coordinator contracts independently |

A future container or VM should be able to enter the matrix without changing the yoagent adapter. A future loop should be able to enter the matrix without changing the Bashkit adapter.

I would also require explicit acceptance checks for the architectural invariants:

- All model requests are sent through Agentstream.
- All model-call attempts and terminal outcomes are recorded by Agentstream.
- No agent-loop implementation owns provider credentials or direct provider clients.
- The loop registry can select a different loop without modifying the coordinator.
- The environment registry can select a different backend without modifying the loop.
- Runtime-provided tools pass through Meta-Mind's normal authorization and logging path.
- The selected environment's actual isolation and capabilities are visible in run metadata.
- The three-pass CME is no longer part of the execution path or required configuration.
- Verification and approval still work, but are not implemented as mandatory model passes.
- The existing conversation and project persistence remains authoritative.

## **14. Final target architecture**

## **Meta-Mind agent execution architecture**

**Meta-Mind application**

Sessions · Projects · Goals · Tasks · Knowledge graph

**Agent run coordinator**

Prompt · Context · Budgets · Policy · Lifecycle · Completion

**Pluggable agent loops**

First: yoagent

Future: native loop, graph loop, specialized loops

**Pluggable environments**

First: Bashkit

Future: containers, VMs, remote hosts

**Agentstream**

Exclusive LLM gateway, streaming, provider selection, request and attempt logging

**Runtime manager**

Environment creation, isolation, execution, resource enforcement, snapshots

**Meta-Mind persistence and observability**

Conversation history · RDF state · Event log · Artifacts · Run inspector

The most important architectural outcome is that Meta-Mind becomes the owner of **agent orchestration**, while the selected loop owns **reasoning execution mechanics**, Agentstream owns **all model communication and model-call logging**, and the selected environment owns **execution isolation and runtime state**. These are separate concerns with explicit contracts.

That makes yoagent an implementation choice rather than a foundational dependency, and Bashkit an initial execution backend rather than a permanent assumption about what a sandbox is. It also allows the three-pass CME to be removed cleanly: the agent loop becomes the single model-driven execution mechanism, while Meta-Mind's existing domain capabilities remain available as services around it.

*Version note:* The current yoagent documentation describes a stateless loop API, custom `StreamProvider`, tool interfaces, and event hooks; the current crate listing has moved beyond the older 0.25 version discussed previously. Pin the exact release only after checking its current API against Meta-Mind's Rust toolchain. Bashkit's current documentation describes the persistent interpreter, resource profiles, virtual filesystem, and tool interface used in this plan.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://yologdev.github.io\&sz=32)

yoagent Documentation+4



The one remaining source-level qualification is that this is an architecture plan based on the earlier repository review and the current public crate documentation, not a verified patch against every current source file. The next concrete implementation step should be to map the existing Cargo dependency graph and CME modules onto these target crate boundaries before moving code.
