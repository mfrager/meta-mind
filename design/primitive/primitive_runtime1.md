# **Design Extension: FreeHand Runtime Integration with a Yoagent-Based Rust Agent Loop**

## **1. Purpose and architectural direction**

This extension defines how to integrate the FreeHand runtime philosophy into a conventional LLM agent loop built around **yoagent**, **bashkit**, and a custom Python execution backend implemented in Rust using **PyO3**.

The central design decision is to separate three concerns:

1. **Agent control:** Yoagent manages the LLM conversation, tool-call cycle, streaming, and turn lifecycle.
2. **General-purpose execution:** Bashkit provides the agent with a persistent shell-like environment through which it can inspect files, execute commands, run scripts, and invoke specialized runtimes.
3. **Runtime extensibility:** A backend abstraction allows Bashkit commands to delegate execution to Python, Rust, JavaScript, or other language runtimes without embedding every interpreter into the shell implementation.

FreeHand should not become a second agent loop layered on top of yoagent. It should shape the execution environment and the amount of control delegated to the model. Yoagent remains the authoritative agent loop; FreeHand supplies the model with a relatively small, general execution surface, editable working memory, and execution telemetry.

HEELO Frames remain optional capabilities available through that environment. The model can use one Frame, combine several, write its own script, or work directly in the shell. There should be no mandatory decomposition or orchestration phase.

## **2. Component responsibilities and boundaries**

The architecture should have one control loop and one primary execution tool.

\#chatgpt-mermaid-\_r_8lq\_{font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;font-size:16px;fill:rgb(13, 13, 13);}@keyframes edge-animation-frame{from{stroke-dashoffset:0;}}@keyframes dash{to{stroke-dashoffset:0;}}#chatgpt-mermaid-\_r_8lq\_ .edge-animation-slow{stroke-dasharray:9,5!important;stroke-dashoffset:900;animation:dash 50s linear infinite;stroke-linecap:round;}#chatgpt-mermaid-\_r_8lq\_ .edge-animation-fast{stroke-dasharray:9,5!important;stroke-dashoffset:900;animation:dash 20s linear infinite;stroke-linecap:round;}#chatgpt-mermaid-\_r_8lq\_ .error-icon{fill:rgb(243, 243, 243);}#chatgpt-mermaid-\_r_8lq\_ .error-text{fill:rgb(13, 13, 13);stroke:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ .edge-thickness-normal{stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .edge-thickness-thick{stroke-width:3.5px;}#chatgpt-mermaid-\_r_8lq\_ .edge-pattern-solid{stroke-dasharray:0;}#chatgpt-mermaid-\_r_8lq\_ .edge-thickness-invisible{stroke-width:0;fill:none;}#chatgpt-mermaid-\_r_8lq\_ .edge-pattern-dashed{stroke-dasharray:3;}#chatgpt-mermaid-\_r_8lq\_ .edge-pattern-dotted{stroke-dasharray:2;}#chatgpt-mermaid-\_r_8lq\_ .marker{fill:rgb(143, 143, 143);stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_8lq\_ .marker.cross{stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_8lq\_ svg{font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;font-size:16px;}#chatgpt-mermaid-\_r_8lq\_ p{margin:0;}#chatgpt-mermaid-\_r_8lq\_ .label{font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ .cluster-label text{fill:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ .cluster-label span{color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ .cluster-label span p{background-color:transparent;}#chatgpt-mermaid-\_r_8lq\_ .label text,#chatgpt-mermaid-\_r_8lq\_ span{fill:rgb(13, 13, 13);color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ .node rect,#chatgpt-mermaid-\_r_8lq\_ .node circle,#chatgpt-mermaid-\_r_8lq\_ .node ellipse,#chatgpt-mermaid-\_r_8lq\_ .node polygon,#chatgpt-mermaid-\_r_8lq\_ .node path{fill:rgb(222, 234, 251);stroke:rgb(83, 154, 248);stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .rough-node .label text,#chatgpt-mermaid-\_r_8lq\_ .node .label text,#chatgpt-mermaid-\_r_8lq\_ .image-shape .label,#chatgpt-mermaid-\_r_8lq\_ .icon-shape .label{text-anchor:middle;}#chatgpt-mermaid-\_r_8lq\_ .node .katex path{fill:#000;stroke:#000;stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .rough-node .label,#chatgpt-mermaid-\_r_8lq\_ .node .label,#chatgpt-mermaid-\_r_8lq\_ .image-shape .label,#chatgpt-mermaid-\_r_8lq\_ .icon-shape .label{text-align:center;}#chatgpt-mermaid-\_r_8lq\_ .node.clickable{cursor:pointer;}#chatgpt-mermaid-\_r_8lq\_ .root .anchor path{fill:rgb(143, 143, 143)!important;stroke-width:0;stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_8lq\_ .arrowheadPath{fill:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_8lq\_ .edgePath .path{stroke:rgb(143, 143, 143);stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .flowchart-link{stroke:rgb(143, 143, 143);fill:none;}#chatgpt-mermaid-\_r_8lq\_ .edgeLabel{background-color:rgb(252, 252, 252);text-align:center;}#chatgpt-mermaid-\_r_8lq\_ .edgeLabel p{background-color:rgb(252, 252, 252);}#chatgpt-mermaid-\_r_8lq\_ .edgeLabel rect{opacity:0.5;background-color:rgb(252, 252, 252);fill:rgb(252, 252, 252);}#chatgpt-mermaid-\_r_8lq\_ .labelBkg{background-color:rgba(252, 252, 252, 0.5);}#chatgpt-mermaid-\_r_8lq\_ .cluster rect{fill:rgb(243, 243, 243);stroke:rgba(0, 0, 0, 0.1);stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .cluster text{fill:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ .cluster span{color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ div.mermaidTooltip{position:absolute;text-align:center;max-width:200px;padding:2px;font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;font-size:12px;background:rgb(243, 243, 243);border:1px solid rgba(0, 0, 0, 0.1);border-radius:2px;pointer-events:none;z-index:100;}#chatgpt-mermaid-\_r_8lq\_ .flowchartTitleText{text-anchor:middle;font-size:18px;fill:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_8lq\_ rect.text{fill:none;stroke-width:0;}#chatgpt-mermaid-\_r_8lq\_ .icon-shape,#chatgpt-mermaid-\_r_8lq\_ .image-shape{background-color:rgb(252, 252, 252);text-align:center;}#chatgpt-mermaid-\_r_8lq\_ .icon-shape p,#chatgpt-mermaid-\_r_8lq\_ .image-shape p{background-color:rgb(252, 252, 252);padding:2px;}#chatgpt-mermaid-\_r_8lq\_ .icon-shape .label rect,#chatgpt-mermaid-\_r_8lq\_ .image-shape .label rect{opacity:0.5;background-color:rgb(252, 252, 252);fill:rgb(252, 252, 252);}#chatgpt-mermaid-\_r_8lq\_ .label-icon{display:inline-block;height:1em;overflow:visible;vertical-align:-0.125em;}#chatgpt-mermaid-\_r_8lq\_ .node .label-icon path{fill:currentColor;stroke:revert;stroke-width:revert;}#chatgpt-mermaid-\_r_8lq\_ .node .neo-node{stroke:rgb(83, 154, 248);}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node rect,#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].cluster rect,#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node polygon{stroke:url(#chatgpt-mermaid-\_r_8lq\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].swimlane.cluster rect{filter:none;}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node path{stroke:url(#chatgpt-mermaid-\_r_8lq\_-gradient);stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node .outer-path{filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node .neo-line path{stroke:rgb(83, 154, 248);filter:none;}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node circle{stroke:url(#chatgpt-mermaid-\_r_8lq\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].node circle .state-start{fill:#000000;}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].icon-shape .icon{fill:url(#chatgpt-mermaid-\_r_8lq\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_8lq\_ [data-look="neo"].icon-shape .icon-neo path{stroke:url(#chatgpt-mermaid-\_r_8lq\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_8lq\_ .node text{font-size:14px;font-weight:600;letter-spacing:normal;fill:rgb(0, 79, 153);}#chatgpt-mermaid-\_r_8lq\_ .edgeLabels text{font-size:13px;font-weight:600;letter-spacing:-0.08px;fill:rgb(0, 79, 153);}#chatgpt-mermaid-\_r_8lq\_ .node tspan[font-weight="normal"],#chatgpt-mermaid-\_r_8lq\_ .edgeLabels tspan[font-weight="normal"]{font-weight:600;}#chatgpt-mermaid-\_r_8lq\_ .edgeLabel .label rect{opacity:1;rx:13px;ry:13px;fill:rgb(245, 250, 255);stroke:rgb(206, 219, 229);stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .node rect,#chatgpt-mermaid-\_r_8lq\_ .node circle,#chatgpt-mermaid-\_r_8lq\_ .node ellipse,#chatgpt-mermaid-\_r_8lq\_ .node polygon,#chatgpt-mermaid-\_r_8lq\_ .node path{fill:rgb(229, 243, 255);stroke:rgba(0, 0, 0, 0.1);stroke-width:1px;}#chatgpt-mermaid-\_r_8lq\_ .node rect{rx:16px;ry:16px;}#chatgpt-mermaid-\_r_8lq\_ .mermaid-decision .label-container{fill:rgb(245, 250, 255);stroke:rgb(206, 219, 229);stroke-dasharray:2px,2px;}#chatgpt-mermaid-\_r_8lq\_ .edgePaths .flowchart-link{stroke:rgb(143, 143, 143);stroke-width:1px;stroke-linecap:round;stroke-linejoin:round;}#chatgpt-mermaid-\_r_8lq\_ .marker{fill:rgb(143, 143, 143);stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_8lq\_ :root{--mermaid-font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;}User / Session InputYoagent Agent LoopLLM ProviderExecution Gate / MiddlewareBashkit InterpreterVFS + Environment + ShellStateBuilt-in CommandsRuntime Dispatch CommandRuntime ManagerPython Backend: PyO3Other Runtime BackendsExternal / Isolated RuntimeBackendsShared Artifact InterfaceEditable Transcript / MemoryMeter + Execution TelemetryHost Security Policybash tool call

### **2.1 Yoagent: the agent control plane**

Yoagent owns the conventional agent loop:

1. Assemble the current conversation and system instructions.
2. Send the request to the configured model provider.
3. Stream model output and tool-call events.
4. Execute requested tools.
5. Append tool results to the conversation.
6. Continue until the model produces a final response or the run is stopped.

This is exactly the level at which yoagent is intended to operate: a provider-independent loop with tool execution, streaming, cancellation, context management, and extension points, rather than a framework that dictates a planning or orchestration methodology. Its `agent_loop()` can be driven directly, or the optional `Agent` wrapper can manage history, tool registration, and steering.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://yologdev.github.io\&sz=32)

yoagent Documentation+1



**Recommendation:** use yoagent's `Agent` wrapper initially because it supplies useful session and tool-registry machinery. Keep the runtime integration behind a small adapter so the application can later switch to direct `agent_loop()` control without changing Bashkit or the runtime backends.

Yoagent should not know whether a shell command invokes Python, TypeScript, a HEELO Frame, or a custom Rust operation. It only needs to know that the agent has an execution tool.

### **2.2 Bashkit: the execution plane**

Bashkit provides the agent with a persistent shell-like environment. Its Rust embedding is in-process, uses a virtual filesystem, and does not require launching a host shell with `fork` or `exec`. A Bashkit instance retains its shell environment and VFS state across calls, which is important for a multi-turn agent.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+1



Bashkit should own:

- Shell parsing and command evaluation.
- Virtual filesystem operations.
- Environment variables and working directory.
- Shell pipelines, redirection, variables, functions, and control flow.
- Built-in file and text utilities.
- The command entry point for language runtime dispatch.
- Per-command limits and execution accounting where supported.

Bashkit should not own:

- LLM prompting or conversation history.
- Agent planning or task decomposition.
- Python interpreter lifecycle policy.
- Cross-runtime artifact semantics.
- Host authorization decisions.
- The decision about whether a Frame should be used.

The shell is the agent's general execution interface, not the place where agent policy and reasoning are implemented.

### **2.3 Runtime manager: the language execution plane**

Introduce a Rust `RuntimeManager` between Bashkit and language interpreters. It provides a common contract for executing source code in different languages.

The manager should support multiple backend implementations:

- Embedded CPython through PyO3.
- An isolated CPython process or container.
- Bashkit's own optional embedded Python implementation, if useful for lightweight scripts.
- TypeScript or JavaScript.
- A future WASM runtime.
- Other language runtimes implemented as native Rust integrations or external execution services.

Bashkit already documents optional Python and TypeScript capabilities, including a Monty-based Python implementation and a CPython-in-WASM option. The proposed PyO3 backend is a separate integration choice: it allows the application to embed the CPython implementation it controls, rather than making the Bashkit built-in interpreter the only Python execution path.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

bashkit.sh+1



### **2.4 Host application: the trust and lifecycle plane**

The Rust application remains responsible for:

- User and tenant identity.
- Sandbox construction and configuration.
- Filesystem and network permissions.
- Runtime availability and configuration.
- Maximum execution time and resource budgets.
- Credential injection.
- Approval requirements for sensitive operations.
- Durable artifact storage and session recovery.

The model can choose what to execute, but it cannot grant itself permissions or increase the host's hard resource limits.

## **3. The standard agent loop with FreeHand behavior**

The important integration point is that FreeHand does not replace the standard tool-call loop. It changes what the model receives and what it is allowed to decide within the execution environment.

A typical turn should work as follows:

1. The user submits a request.
2. The host loads the session transcript and restores the associated execution workspace.
3. Yoagent builds the model request with the system prompt, recent conversation, and available tool descriptions.
4. The model decides what to do.
5. If it wants to execute something, it calls the Bashkit tool.
6. The host checks the call against policy and budgets.
7. Bashkit evaluates the command.
8. If the command invokes another language, Bashkit dispatches it to the registered runtime backend.
9. The backend executes the source and returns structured execution information.
10. Bashkit formats the command result as shell output.
11. Yoagent adds that result to the conversation and asks the model to continue.
12. The model may execute more commands, inspect results, edit its working memory, or finish the task.

The model is free to choose the level of structure appropriate to the task. For example:

- A simple question may require no execution.
- A file inspection may require one shell command.
- A data transformation may require a short Python script.
- A larger task may involve multiple scripts, reusable files, and several Frame invocations.
- A complex engineering task may justify a custom task graph, but the runtime should not construct one automatically.

This is the core FreeHand integration principle: **the model decides the workflow; the runtime supplies a general environment in which that workflow can be executed.**

### **3.1 The primary tool exposed to the model**

The default model-facing tool should be one Bashkit execution tool, rather than a separate tool schema for every language and every runtime.

Illustrative tool contract:

```
{
  "name": "bash",
  "description": "Execute commands and scripts in the persistent sandboxed workspace.",
  "parameters": {
    "type": "object",
    "properties": {
      "command": {
        "type": "string",
        "description": "Shell commands to execute."
      },
      "timeout_s": {
        "type": "integer",
        "description": "Requested execution timeout."
      }
    },
    "required": ["command"]
  }
}
```

This is an illustrative model-facing contract, not a claim about yoagent's exact serialized tool schema. The application should use the current `AgentTool` interface and Bashkit integration supported by the versions it pins.

The model can then use ordinary shell syntax:

```
ls -la
cat data.json
python analysis.py
python -c 'print(1 + 1)'
```

The `python` command is a Bashkit builtin or registered custom command. It is not a request to launch the host's `python` executable.

The shell should also support ordinary script authoring:

```
cat > analyze.py <<'PY'
import json

with open("input.json") as f:
    data = json.load(f)

print(json.dumps({
    "count": len(data),
    "keys": sorted(data[0].keys()) if data else []
}))
PY

python analyze.py
```

This gives the model a familiar and composable interface. It can use shell operations to prepare inputs, write scripts, invoke a language runtime, inspect outputs, and chain commands.

### **3.2 Avoid turning every runtime into an agent tool**

Do not expose separate top-level model tools such as:

- `execute_python`
- `execute_typescript`
- `execute_rust`
- `execute_sql`
- `execute_frame`
- `execute_shell`

That would recreate the large, prescriptive tool surface that FreeHand is intended to avoid. It also makes the model responsible for selecting between overlapping interfaces.

Instead, expose language runtimes as commands inside the shell. Specialized operations can be exposed as commands or libraries within the execution environment.

There may still be reasons to expose a small number of independent tools—for example, user-facing approval or a non-shell operation with a fundamentally different security boundary—but they should be exceptions, not the default architecture.

## **4. The runtime backend abstraction**

This is the most important new subsystem.

The runtime manager should provide a language-neutral execution contract. Bashkit should not need to know anything about PyO3, CPython, Node, or a future WASM engine.

### **4.1 Core traits**

The following is a proposed Rust design, not an existing Bashkit API.

```
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct RuntimeId(pub String);

#[derive(Clone, Debug)]
pub struct RuntimeRequest {
    pub runtime: RuntimeId,
    pub source: String,
    pub filename: Option<String>,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    pub stdin: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct RuntimeOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: i32,
    pub duration: Duration,
    pub artifacts: Vec<RuntimeArtifact>,
    pub diagnostics: Vec<RuntimeDiagnostic>,
}

#[derive(Clone, Debug)]
pub struct RuntimeArtifact {
    pub path: String,
    pub media_type: Option<String>,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct RuntimeDiagnostic {
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Clone, Debug)]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Error,
}

#[async_trait]
pub trait RuntimeBackend: Send + Sync {
    fn id(&self) -> RuntimeId;

    fn languages(&self) -> &[String];

    async fn execute(
        &self,
        request: RuntimeRequest,
        context: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError>;

    async fn interrupt(
        &self,
        execution_id: &str,
    ) -> Result<(), RuntimeError>;

    async fn health_check(&self) -> Result<RuntimeHealth, RuntimeError>;
}
```

`RuntimeContext` should be a capability-limited interface provided by the host:

```
#[derive(Clone)]
pub struct RuntimeContext {
    pub filesystem: Arc<dyn RuntimeFilesystem>,
    pub cancellation: CancellationToken,
    pub limits: RuntimeLimits,
    pub execution_id: String,
}
```

The precise shape of these interfaces can evolve, but the important point is that the backend receives explicit capabilities instead of unrestricted access to the host application.

### **4.2 Separate runtime identity from language identity**

A language is not necessarily a runtime implementation.

For example, Python may be implemented by:

- `cpython-pyo3`
- `cpython-wasm`
- `monty`
- `python-worker`

All of these execute Python source, but they have different compatibility, performance, security, and package-support properties.

Therefore, the registry should distinguish:

| Concept     | Example            | Purpose                          |
| ----------- | ------------------ | -------------------------------- |
| Language    | `python`           | Source-language selection        |
| Runtime     | `cpython-pyo3`     | Concrete implementation          |
| Backend     | `embedded-cpython` | Execution mechanism              |
| Version     | `3.14.x`           | Runtime compatibility            |
| Environment | `analysis`         | Dependency/package configuration |

This allows the host to register multiple Python runtimes and select one based on the task or execution policy.

For instance, a lightweight Python script could use an embedded interpreter, while a script requiring native extensions or a stronger isolation boundary could use a separate worker.

### **4.3 Runtime registration and selection**

The manager maintains a registry of backends:

```
pub struct RuntimeManager {
    backends: HashMap<RuntimeId, Arc<dyn RuntimeBackend>>,
    language_defaults: HashMap<String, RuntimeId>,
}
```

It should support:

```
impl RuntimeManager {
    pub fn register(
        &mut self,
        backend: Arc<dyn RuntimeBackend>,
    );

    pub fn set_default(
        &mut self,
        language: &str,
        runtime: RuntimeId,
    );

    pub fn resolve(
        &self,
        language: &str,
        preference: Option<&RuntimeId>,
    ) -> Result<Arc<dyn RuntimeBackend>, RuntimeError>;
}
```

The shell command can resolve `python` to the configured default backend. An explicit runtime selector can be added for advanced use:

```
python analysis.py
python --runtime cpython-wasm analysis.py
```

The model should not need to know the runtime's internal implementation unless that distinction matters to the task. The default should be automatic and stable.

### **4.4 Backend lifecycle**

The abstraction needs to handle more than `execute()`. Runtime lifecycle is important because interpreters may retain state, load packages, or consume substantial resources.

The production interface should eventually support:

- Backend initialization.
- Runtime instance creation.
- Runtime instance reuse.
- Execution cancellation.
- Runtime reset.
- Health checks.
- Shutdown.
- Version and capability discovery.
- Per-execution telemetry.

I recommend a two-level design:

- `RuntimeBackend`: a registered implementation, such as PyO3 CPython.
- `RuntimeInstance`: a particular interpreter or worker session with its own state.

That distinction allows the manager to keep one backend registered while creating separate interpreter instances for different agent sessions or tasks.

## **5. Custom Python execution with PyO3**

The Python backend should be a first-class `RuntimeBackend` implementation. It should not be a Python wrapper around the whole agent, and it should not be implemented by spawning a host shell command.

The intended call chain is:

```
Yoagent
  └── bash tool
       └── Bashkit
            └── python command
                 └── RuntimeManager
                      └── PyO3Backend
                           └── CPython interpreter
```

PyO3 supports embedding CPython in a Rust binary and interacting with the interpreter from Rust. The interpreter can be linked dynamically or statically, with the deployment implications depending on the Python distribution used.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://pyo3.rs\&sz=32)

PyO3 user guide+1



### **5.1 PyO3 backend structure**

```
pub struct PyO3Backend {
    config: PythonRuntimeConfig,
    instances: RuntimeInstancePool,
}

pub struct PythonRuntimeConfig {
    pub python_version: String,
    pub site_packages: Option<String>,
    pub enable_site: bool,
    pub max_instances: usize,
    pub execution_mode: PythonExecutionMode,
}

pub enum PythonExecutionMode {
    Persistent,
    FreshInterpreter,
    WorkerProcess,
}
```

The initial implementation should support a persistent interpreter per agent execution environment, with a later option for isolated worker processes.

The backend needs to handle:

1. Acquiring the appropriate interpreter instance.
2. Preparing the execution globals and locals.
3. Exposing the permitted filesystem and runtime APIs.
4. Executing the source.
5. Capturing standard output and standard error.
6. Translating Python exceptions into structured diagnostics.
7. Returning the exit status and generated artifacts.
8. Releasing or resetting the interpreter instance.

### **5.2 Interpreter state and session semantics**

Python state persistence needs to be explicitly defined.

A reasonable initial model is:

- One Python interpreter session per Bashkit agent workspace.
- Consecutive Python executions in that workspace share the same interpreter globals.
- Python-created files are visible through the shared workspace filesystem.
- Shell environment variables are passed into Python at execution time.
- Python changes to environment variables do not automatically mutate the shell environment unless explicitly synchronized.
- A reset operation clears interpreter state without deleting workspace files.

For example:

```
python -c 'x = 42'
python -c 'print(x)'
```

Should print `42` if the configured backend is persistent.

However:

```
python first.py
python second.py
```

must have a well-defined module/import behavior. The backend should not accidentally preserve stale module imports or hidden state in ways that make script execution unpredictable.

I recommend exposing two modes:

```
python script.py
python -c '...'
python --fresh script.py
```

The default can be persistent for interactive work, while `--fresh` creates a clean execution namespace. A later version can add explicit named interpreter sessions.

### **5.3 GIL and asynchronous execution**

Bashkit is asynchronous, and the runtime manager should not block Tokio worker threads while Python executes.

The PyO3 backend should:

- Acquire the Python interpreter using PyO3's supported attachment/GIL APIs.
- Execute Python on a dedicated blocking thread or bounded interpreter worker pool.
- Avoid holding interpreter attachment while awaiting asynchronous Rust operations.
- Use explicit cancellation checks at safe points.
- Keep interpreter instances isolated from concurrent execution unless the chosen CPython build and embedding design explicitly support the intended concurrency model.

The runtime manager should schedule Python work through a bounded executor rather than calling interpreter execution directly from an async Bashkit command handler.

Conceptually:

```
async fn execute_python(
    backend: Arc<PyO3Backend>,
    request: RuntimeRequest,
    context: RuntimeContext,
) -> Result<RuntimeOutput, RuntimeError> {
    let task = tokio::task::spawn_blocking(move || {
        backend.execute_sync(request, context)
    });

    task.await?
}
```

This is illustrative. The actual implementation must account for PyO3's interpreter attachment model and the selected CPython build.

### **5.4 Standard output, standard error, and exceptions**

The backend should capture output into separate byte streams and preserve the process-like semantics expected by shell scripts.

Python exceptions should become structured diagnostics, including:

- Exception type.
- Exception message.
- Traceback.
- Source filename.
- Line number.
- Exit status.

For example, a failed script should return a nonzero exit code, and its traceback should appear on stderr. Bashkit can then propagate the result through normal shell semantics:

```
python transform.py
if [ $? -ne 0 ]; then
    echo "Transformation failed"
fi
```

The backend should not turn every Python exception into a Rust-level `RuntimeError`. A Python exception is generally an execution result, not a failure of the runtime infrastructure. Infrastructure failures—such as interpreter initialization failure—should be distinguished from script failures.

### **5.5 Filesystem integration**

A critical requirement is that Python and Bashkit operate on the same logical workspace.

The Python backend must not silently use an unrelated host filesystem. Instead, it should receive a `RuntimeFilesystem` capability that maps Python file operations into the agent's workspace.

The ideal behavior is:

```
cat > input.json <<'EOF'
{"items": [1, 2, 3]}
EOF

python -c '
import json
with open("input.json") as f:
    data = json.load(f)
print(sum(data["items"]))
'

cat output.json
```

All paths should resolve against the same workspace namespace.

There are two implementation approaches:

**Approach A — VFS bridge.** Implement Python filesystem operations against Bashkit's VFS through a Python module or custom import/file layer. This gives the strongest integration, but CPython's file and import behavior makes a complete VFS bridge a substantial undertaking.

**Approach B — staged workspace.** Materialize an isolated runtime directory from the Bashkit VFS before execution, run Python against that directory, and synchronize permitted changes back afterward. This is easier to implement initially, but requires careful handling of concurrent modifications, path validation, symlinks, and file-size limits.

I recommend starting with staged workspace execution behind the `RuntimeFilesystem` interface, then replacing the implementation with a deeper VFS bridge if performance or semantics require it. The interface should not expose which approach is in use.

### **5.6 Python packages and environment configuration**

The runtime should have an explicit dependency environment. Avoid letting arbitrary agent scripts install packages into a shared global interpreter.

A runtime environment should identify:

```
pub struct PythonEnvironment {
    pub id: String,
    pub python_version: String,
    pub site_packages: Vec<String>,
    pub package_lock: Option<String>,
    pub environment_root: String,
}
```

Package installation should be a separate capability with explicit policy and resource limits. A command such as:

```
python -m pip install pandas
```

should not automatically gain unrestricted network access or modify a global environment. The host should decide whether package installation is permitted, which indexes are accessible, and whether the environment is session-local or reusable.

### **5.7 Security qualification**

**Embedding CPython with PyO3 is not, by itself, a security sandbox.** Running untrusted Python inside the host process can expose the host to the capabilities available to that interpreter and its imported native extensions.

The architecture must distinguish:

- **Interpreter integration:** PyO3 gives Rust control over CPython.
- **Filesystem isolation:** determines which files Python can access.
- **Process isolation:** determines whether Python can affect the host process.
- **OS-level sandboxing:** constrains syscalls, network access, resources, and process privileges.

For genuinely untrusted agent-generated code, the recommended production configuration is to run CPython in a constrained worker process or stronger OS/container/WASM boundary, with PyO3 used inside that worker or in a controlled execution service. The in-process PyO3 mode should be reserved for trusted code or environments where the host explicitly accepts the risk.

## **6. Integrating language runtimes into Bashkit**

Bashkit already supports custom builtins, and its documentation describes extending the shell with Rust commands. That makes a custom runtime-dispatch command a natural integration point.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

guides for the virtual bash sandbox+1



The design should introduce a small set of runtime commands, rather than embedding runtime-specific logic into the shell interpreter.

### **6.1 Command surface**

Initially, register:

```
python
node
runtime
```

`python` and `node` are convenient language commands. `runtime` provides explicit runtime discovery and diagnostics.

Examples:

```
python analysis.py
python -c 'print("hello")'

node build_report.js

runtime list
runtime info python
runtime health
```

Do not require users to use `runtime` for normal script execution. It is an administrative and diagnostic command.

### **6.2 Command dispatch**

The `python` builtin should parse shell arguments and construct a `RuntimeRequest`.

Conceptually:

```
pub struct RuntimeCommand {
    manager: Arc<RuntimeManager>,
    language: String,
}

impl RuntimeCommand {
    async fn execute(
        &self,
        args: RuntimeArguments,
        shell_context: ShellExecutionContext,
    ) -> CommandResult {
        let backend = self.manager
            .resolve(&self.language, args.runtime.as_ref())?;

        let request = RuntimeRequest {
            runtime: backend.id(),
            source: args.source,
            filename: args.filename,
            args: args.script_args,
            cwd: shell_context.cwd(),
            env: shell_context.environment(),
            timeout: shell_context.timeout(),
            stdin: shell_context.stdin(),
        };

        let output = backend.execute(request, shell_context.runtime_context()).await?;

        CommandResult::from(output)
    }
}
```

The actual Bashkit builtin API should be followed for the pinned version; this pseudocode describes the adapter responsibilities, not the crate's exact callback signature.

### **6.3 Runtime output and shell semantics**

A backend result should be translated into a shell command result consistently:

| Runtime output      | Shell behavior                                     |
| ------------------- | -------------------------------------------------- |
| `stdout`            | Command stdout                                     |
| `stderr`            | Command stderr                                     |
| `exit_code`         | Shell status                                       |
| Timeout             | Nonzero status plus timeout diagnostic             |
| Cancellation        | Interrupted command result                         |
| Backend unavailable | Command error                                      |
| Artifact created    | File appears in shared workspace                   |
| Runtime diagnostic  | Included in stderr or structured diagnostic output |

The runtime command must preserve pipeline and redirection behavior where Bashkit supports it:

```
cat input.json | python transform.py > output.json
```

This may require streaming stdin and stdout instead of collecting the complete input and output in memory. The first implementation can use bounded buffers, but the abstraction should allow streaming execution later.

### **6.4 Runtime backends should not own shell parsing**

The backend receives source code, arguments, environment, and execution capabilities. It should not receive raw shell command text.

For example, Bashkit handles:

```
python transform.py --mode compact
```

It resolves the command and parses the arguments. The Python backend receives the script path and arguments, not the original shell line.

This separation allows the same Python backend to be invoked by another execution surface in the future, without depending on Bashkit.

## **7. Shared workspace and artifact model**

The shell, Python runtime, other language runtimes, and HEELO Frames need a consistent way to exchange data.

The most important rule is:

**Files and artifacts are the durable interchange format; interpreter memory is an optimization, not the source of truth.**

For example:

```
python extract.py
python analyze.py
python render.py
```

Each script can exchange data through files in the workspace. A later TypeScript script can read the same output without needing access to Python objects.

### **7.1 Workspace interface**

Define a runtime-neutral interface:

```
#[async_trait]
pub trait RuntimeFilesystem: Send + Sync {
    async fn read(
        &self,
        path: &str,
    ) -> Result<Vec<u8>, FilesystemError>;

    async fn write(
        &self,
        path: &str,
        data: &[u8],
    ) -> Result<(), FilesystemError>;

    async fn exists(
        &self,
        path: &str,
    ) -> Result<bool, FilesystemError>;

    async fn list(
        &self,
        path: &str,
    ) -> Result<Vec<FilesystemEntry>, FilesystemError>;
}
```

The production implementation should also support directory creation, deletion, metadata, rename, and streaming I/O.

### **7.2 Artifact references**

Large outputs should not be copied into the LLM conversation. The runtime can return an artifact reference:

```
{
  "path": "/workspace/results/report.json",
  "media_type": "application/json",
  "size": 18432
}
```

The shell result can summarize the artifact and show its path. The model can inspect it with `cat`, `head`, `jq`, or another command when needed.

This follows the same general principle as yoagent's shared-state support: large artifacts can be retained outside the prompt and retrieved by reference rather than repeatedly injected into every model request.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



### **7.3 Atomicity and concurrent access**

A runtime execution should ideally operate against a stable workspace snapshot or a well-defined transactional view.

For the initial implementation:

- Each command receives a workspace revision.
- Writes are staged.
- Successful execution commits its writes.
- Failed execution may preserve diagnostic files, but should not partially overwrite important artifacts.
- Concurrent commands must either operate on independent paths or be serialized when they share mutable state.

This is especially important if yoagent executes multiple tool calls in parallel. The shell tool should initially be configured for sequential execution per session. Parallel execution can be introduced later for commands proven to be independent.

## **8. Editable transcript and model-managed memory**

FreeHand's editable transcript is a key runtime feature. The model should be able to manage its working context without the host imposing a rigid summarization or memory-compaction strategy.

However, the transcript should be distinct from the workspace.

### **8.1 Three forms of state**

| State                   | Owner               | Purpose                                 |
| ----------------------- | ------------------- | --------------------------------------- |
| Conversation transcript | Yoagent session     | User/model/tool messages                |
| Working memory          | Model-editable file | Task notes, plans, summaries, reminders |
| Workspace               | Bashkit VFS         | Scripts, source files, artifacts, data  |

The transcript is the authoritative record of the conversation. Working memory is an editable aid. The workspace holds task artifacts.

### **8.2 Memory file**

Expose a simple file, for example:

```
/memory/working.md
```

The model can read or update it through ordinary shell commands:

```
cat /memory/working.md
```

Or:

```
cat > /memory/working.md <<'EOF'
# Current task

- Input data is in /workspace/input.csv.
- The transformation script is transform.py.
- The output schema has been validated.
- Remaining work: generate the final report.
EOF
```

The host should not automatically rewrite this file every turn. The model decides when it is useful to update, prune, or replace its working notes.

### **8.3 Transcript safety and consistency**

The model should not be able to alter the authoritative session history by editing a text file. The working-memory file is a derived and editable representation, not the canonical transcript.

If the system exposes transcript editing, it should use an explicit session-editing interface with validation and version checks. Yoagent's session model supports branching and checkpointing, which can provide the basis for controlled transcript revision and replay.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



The initial design should therefore implement model-managed working memory first, while retaining yoagent's native session history and persistence.

## **9. Metering and execution telemetry**

FreeHand gives the model visibility into the resources it is consuming. The goal is not to impose a fixed strategy, but to let the model make informed decisions about whether to continue, simplify, checkpoint, or stop.

Yoagent already provides token and cost tracking, context management, execution limits, and tracing hooks. The extension should build on those facilities rather than create a competing accounting system.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://yologdev.github.io\&sz=32)

yoagent Documentation+1



### **9.1 Unified meter**

Define a per-session meter:

```
#[derive(Clone, Debug, Default)]
pub struct MeterSnapshot {
    pub llm_input_tokens: u64,
    pub llm_output_tokens: u64,
    pub llm_cached_tokens: u64,
    pub llm_cost_micros: u64,

    pub shell_commands: u64,
    pub runtime_executions: u64,
    pub runtime_cpu_ms: u64,
    pub runtime_wall_ms: u64,

    pub workspace_bytes: u64,
    pub artifact_bytes_written: u64,

    pub elapsed_ms: u64,
    pub remaining_budget: BudgetSnapshot,
}
```

The runtime manager contributes execution data. Yoagent contributes LLM usage and cost. Bashkit contributes shell command and workspace metrics. The host aggregates them into one meter.

### **9.2 Model-visible meter**

Expose a compact meter summary in a runtime status file:

```
/runtime/meter
```

Example:

```
Session elapsed: 00:04:12
LLM input tokens: 18,450
LLM output tokens: 3,120
LLM cached tokens: 12,000
Estimated LLM cost: $0.083
Shell commands: 27
Runtime executions: 8
Runtime execution time: 14.2s
Workspace size: 3.8 MB
```

The meter can be updated after every LLM request and execution. The model can inspect it when it wants:

```
cat /runtime/meter
```

It should also be possible to inject a short meter update into the next model turn through a Yoagent turn hook. That is useful when the model needs to see resource consumption without having to remember to inspect a file.

### **9.3 Requested timeouts and hard limits**

The model should be allowed to choose a timeout for individual commands:

```
python long_analysis.py
```

Or, where the shell command supports it:

```
timeout 120 python long_analysis.py
```

The host must enforce a maximum regardless of the requested timeout. The model's requested timeout is a preference, not an authorization.

Distinguish:

- Per-command timeout.
- Per-runtime execution timeout.
- Per-turn execution budget.
- Per-session wall-clock budget.
- Total compute or monetary budget.

These limits should be enforced outside the interpreter. A Python script must not be able to defeat a timeout simply by catching an exception or ignoring a cancellation flag.

## **10. Yoagent integration in detail**

The integration should be implemented as a thin adapter around the existing Yoagent tool interface.

### **10.1 Tool registration**

Create a `BashkitTool` implementing the Yoagent `AgentTool` interface.

Its responsibilities are limited to:

1. Accepting the shell command and optional timeout.
2. Resolving the active session's Bashkit instance.
3. Passing the request through host policy.
4. Executing the command.
5. Capturing stdout, stderr, exit status, and telemetry.
6. Returning a bounded tool result to Yoagent.

Conceptual structure:

```
pub struct BashkitTool {
    sessions: Arc<ExecutionSessionRegistry>,
    policy: Arc<ExecutionPolicy>,
}

impl AgentTool for BashkitTool {
    // Implement the pinned yoagent version's
    // name, description, schema, and execution methods.
}
```

The exact `AgentTool` method signatures should be taken from the pinned Yoagent release. The architecture should not depend on guessed signatures or a local fork of Yoagent.

### **10.2 Session registry**

Each active agent session should have a corresponding execution session:

```
pub struct ExecutionSession {
    pub id: SessionId,
    pub bash: Mutex<Bash>,
    pub runtimes: Arc<RuntimeManager>,
    pub meter: Arc<SessionMeter>,
    pub workspace: Arc<Workspace>,
    pub cancellation: CancellationToken,
}
```

The registry maps Yoagent session identifiers to execution sessions:

```
pub struct ExecutionSessionRegistry {
    sessions: DashMap<SessionId, Arc<ExecutionSession>>,
}
```

This ensures that each user session has its own shell state, interpreter state, working directory, environment, and workspace.

The registry should also support:

- Creating sessions.
- Restoring sessions.
- Closing sessions.
- Checkpointing.
- Runtime cleanup.
- Expiring inactive sessions.
- Rebinding a session to a different model without losing execution state.

### **10.3 One execution tool, one policy gate**

Every Bashkit invocation should pass through the same authorization gate.

Yoagent provides tool middleware and extension hooks that can allow, modify, or deny calls. This is an appropriate place to integrate host policy, approval requirements, and audit events.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



The policy layer should inspect:

- Session identity.
- Requested timeout.
- Command count and execution budget.
- Filesystem access implied by the command.
- Network capabilities.
- Runtime availability.
- Whether the operation requires approval.
- Whether the session is still active.

Bashkit's own sandbox controls then enforce the execution boundary. The middleware is not a substitute for the sandbox; it is the policy decision point before execution.

### **10.4 Tool result size**

The model should not receive arbitrarily large command output. The tool adapter should apply a bounded result policy:

- Preserve the beginning and end of large output.
- Report the total output size.
- Store full output as a workspace artifact when necessary.
- Include a path or artifact identifier for retrieval.
- Never silently discard output that may be necessary for correctness.

This is particularly important for Python data processing, where a script may generate a large report or diagnostic log.

### **10.5 Yoagent context management**

Use Yoagent's context-management facilities for token tracking and context overflow handling, but do not make automatic compaction the only memory strategy.

The model should be able to maintain its own working notes. Automatic compaction is a fallback for context limits, not a mandatory task-planning step.

The intended behavior is:

- The model manages working memory when useful.
- Yoagent tracks context consumption.
- The host enforces hard context and token limits.
- Compaction is invoked when required by the configured context policy.
- The model can reconstruct task state from its notes and workspace artifacts.

## **11. Runtime cancellation and concurrency**

This subsystem must coordinate three different execution lifecycles:

1. The Yoagent tool-call lifecycle.
2. The Bashkit command lifecycle.
3. The language runtime lifecycle.

A cancellation request must propagate through all three.

### **11.1 Cancellation propagation**

```
User cancellation
       |
       v
Yoagent CancellationToken
       |
       v
Bashkit command cancellation
       |
       v
RuntimeManager cancellation
       |
       v
PyO3 worker / external runtime
```

For external workers, cancellation can terminate the worker process. For embedded CPython, cancellation is more difficult because arbitrary Python code may not cooperate with a cancellation flag.

Therefore, the PyO3 backend should initially use one of these policies:

- Execute only bounded, trusted scripts in-process, with cooperative cancellation checks.
- Execute potentially untrusted or long-running scripts in a worker process that the host can terminate.

A Python-level signal or exception is not a reliable security boundary for hostile code.

### **11.2 Interpreter concurrency**

Do not allow multiple unrelated tool calls to execute concurrently against the same persistent Python interpreter unless the backend explicitly supports that behavior.

The initial policy should be:

- One active shell command per execution session.
- One active Python execution per persistent interpreter instance.
- Multiple independent sessions can execute concurrently, subject to a global worker limit.

This avoids races over Python globals, imported modules, current working directory, environment state, and filesystem synchronization.

Yoagent supports different tool execution strategies, including parallel, sequential, and batched execution. Configure the Bashkit tool to execute sequentially per session initially; the host can later permit concurrency for independent sessions or explicitly isolated workspaces.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://github.com\&sz=32)

GitHub+1



### **11.3 Deadlocks and blocking operations**

The runtime backend must not hold a Tokio mutex across a blocking Python execution or an async filesystem operation. Use an ownership or actor model for each interpreter instance:

```
PythonRuntimeInstance
        |
        v
Bounded command channel
        |
        v
Dedicated interpreter worker
        |
        v
CPython
```

This makes interpreter access sequential and provides a natural place for cancellation, reset, and lifecycle management.

## **12. HEELO Frame integration**

The Frames should be installed into the execution environment as reusable capabilities. They should not be inserted into the Yoagent control loop as mandatory stages.

There are two useful integration patterns.

### **12.1 Frames as shell commands**

A Frame can be exposed as a command:

```
frame search "find a proof method for this proposition"
frame inspect math/lean-induction
frame invoke math/lean-induction --input task.json
```

This lets the model discover and invoke Frames through the same execution surface it uses for scripts and file operations.

The command layer can resolve the Frame registry and call the appropriate Frame implementation.

### **12.2 Frames as libraries**

Some Frames may be more useful as APIs callable from Python or another runtime:

```
from agent_frames import knowledge, mathsource = knowledge.retrieve(    query="the relevant protocol requirements")proof = math.apply(    method="induction",    proposition="...")
```

This is particularly useful when a model wants to write a custom script that combines multiple capabilities.

The library interface should be a thin client to the same Rust Frame registry, not a separate implementation of Frame logic in Python.

### **12.3 Keep the registry independent of the shell**

The `FrameRegistry` should be an application-level service:

```
pub struct FrameRegistry {
    frames: HashMap<FrameId, Arc<dyn Frame>>,
}
```

The shell command and Python bindings are just two adapters to it.

```
                   FrameRegistry
                   /            \
                  /              \
          Bashkit command     Python binding
                  \              /
                   \            /
                 Rust Frame implementations
```

That preserves the HEELO architecture while keeping the model-facing interface simple.

### **12.4 HarnessFrame is optional**

The existence of a `HarnessFrame` should not cause every task to be compiled into a predefined harness. It is simply another capability the model can choose when a reusable control operation would be beneficial.

For example, a model may decide to use a contract-case explorer for a complicated API migration, while handling a small file edit directly through the shell.

The same rule applies to `AgentFrame`, `NavigationFrame`, and `DevFrame`: they are optional reusable structures, not fixed runtime phases.

## **13. Security architecture**

FreeHand delegates strategy to the model; it does not delegate authority over the host.

The system needs several independent security layers.

| Layer                    | Responsibility                                          |
| ------------------------ | ------------------------------------------------------- |
| Yoagent middleware       | Gate tool requests and apply approval policy            |
| Bashkit                  | Shell execution limits and virtual filesystem boundary  |
| Runtime manager          | Runtime selection, resource limits, lifecycle           |
| Runtime backend          | Enforce its own execution-specific constraints          |
| Host OS / worker sandbox | Process, syscall, network, and memory isolation         |
| Application host         | Identity, credentials, tenant boundaries, total budgets |

### **13.1 Filesystem permissions**

Each execution session should have a distinct workspace. The runtime must not be able to access host paths simply because they exist on the machine.

Host mounts should be explicit, read-only by default, and restricted to specific paths.

### **13.2 Network permissions**

Network access should be denied by default and selectively enabled through host policy. Bashkit documents a per-domain HTTP allowlist and default-deny networking behavior.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

guides for the virtual bash sandbox+1



The Python runtime must use the same policy. It must not gain unrestricted network access by importing a Python networking library.

This is an important reason to avoid treating in-process PyO3 as a complete sandbox: Python libraries and native extensions may access OS facilities outside the virtual shell's normal command controls.

### **13.3 Credentials**

Credentials should never be written into the transcript, working-memory file, or ordinary environment variables visible to arbitrary scripts.

Instead, use a credential broker:

```
Python script
    |
    v
Approved HTTP capability
    |
    v
Credential broker
    |
    v
Injected request authorization
```

The script receives the result of an authorized operation, not the underlying long-lived secret.

### **13.4 Resource budgets**

Enforce limits on:

- Wall-clock execution time.
- CPU time.
- Memory.
- Number of child processes, where applicable.
- Number of shell commands.
- Output size.
- Filesystem size.
- Network requests and transferred bytes.
- Interpreter count.
- Concurrent executions.
- Total session cost.

The model may choose how to spend the available budget. It must not be able to modify the budget itself.

## **14. End-to-end execution examples**

### **14.1 Simple Python execution**

The model decides that a calculation is easier to perform in Python.

```
User:
    Calculate statistics for the supplied CSV.

Yoagent:
    Sends request to model.

Model:
    Calls bash("python analyze.py")

Bashkit:
    Parses command and resolves python builtin.

RuntimeManager:
    Resolves python -> cpython-pyo3.

PyO3Backend:
    Executes analyze.py.

RuntimeOutput:
    stdout, stderr, exit_code, duration.

Bashkit:
    Converts RuntimeOutput to shell command result.

Yoagent:
    Appends result to conversation and continues.

Model:
    Explains the results.
```

No separate Python tool call is needed at the agent-loop level.

### **14.2 Multi-language execution**

Suppose the model needs to process data in Python and generate a report using TypeScript.

```
python extract.py input.csv --output intermediate.json

node render.js intermediate.json --output report.html

ls -lh report.html
```

Both runtimes access the same workspace. Python and TypeScript do not need to share interpreter objects or internal state.

### **14.3 Custom script and Frame combination**

The model may choose to use a KnowledgeFrame and then perform custom analysis:

```
frame invoke knowledge/protocol-spec \
    --query "Extract the requirements for message validation" \
    --output requirements.json

python compare_implementation.py \
    requirements.json \
    src/protocol/
```

The Frame performs its specialized operation. Python handles task-specific glue and analysis. Neither operation needs to know about the internal implementation of the other.

### **14.4 Model-managed continuation**

A task may extend across many LLM turns. The model can checkpoint its own working state:

```
cat > /memory/working.md <<'EOF'
# Task checkpoint

Completed:
- Extracted protocol requirements.
- Generated a machine-readable requirements file.
- Compared current implementation against the requirements.

Remaining:
- Fix two validation discrepancies.
- Run regression tests.
- Generate final report.

Artifacts:
- /workspace/requirements.json
- /workspace/comparison.json
EOF
```

If the conversation context is later compacted, the model can recover the task state from its working notes and artifacts.

## **15. Proposed Rust crate and module organization**

Keep the execution system modular, but avoid turning every subsystem into an independently configurable framework.

```
agent/
    runtime.rs
    session.rs
    model.rs
    transcript.rs
    memory.rs
    meter.rs
    events.rs

yoagent/
    adapter.rs
    bashkit_tool.rs
    middleware.rs
    hooks.rs
    context.rs

execution/
    session.rs
    workspace.rs
    policy.rs
    cancellation.rs
    limits.rs
    artifacts.rs

bash/
    builder.rs
    commands.rs
    runtime_command.rs
    frame_command.rs
    filesystem.rs

runtimes/
    manager.rs
    registry.rs
    backend.rs
    instance.rs
    request.rs
    output.rs
    errors.rs
    python/
        backend.rs
        instance.rs
        executor.rs
        filesystem.rs
        environment.rs
        diagnostics.rs
    typescript/
        backend.rs
        instance.rs
    wasm/
        backend.rs

frames/
    registry.rs
    discovery.rs
    invocation.rs
    validation.rs
    tool/
    code/
    math/
    knowledge/
    agent/
    dev/
    navigation/
    harness/

host/
    identity.rs
    credentials.rs
    permissions.rs
    budgets.rs
    audit.rs
    persistence.rs
```

### **15.1 Dependency direction**

The dependency direction should be:

```
host
  |
  v
agent / yoagent adapter
  |
  v
execution session
  |
  +----> bashkit
  |
  +----> runtime manager
  |          |
  |          +----> PyO3 backend
  |          +----> TypeScript backend
  |          +----> WASM backend
  |
  +----> Frame registry
```

The runtime manager must not depend on Yoagent. The Frame registry must not depend on Bashkit. Bashkit should depend on the runtime manager through the command adapter, not through Python-specific code.

This permits the same runtimes and Frames to be used by other execution surfaces in the future.

## **16. Implementation sequence**

I recommend implementing this in stages, with a working agent after each stage.

| Stage | Deliverable              | Acceptance criterion                                                |
| ----- | ------------------------ | ------------------------------------------------------------------- |
| 1     | Yoagent + Bashkit        | Agent can execute persistent shell commands                         |
| 2     | Session registry         | Separate users/sessions have isolated shell state                   |
| 3     | Runtime abstraction      | A mock runtime can execute through Bashkit                          |
| 4     | PyO3 backend             | Python scripts execute and return proper shell results              |
| 5     | Shared workspace         | Python and Bashkit can exchange files                               |
| 6     | Runtime lifecycle        | Persistent instances, reset, timeout, cancellation                  |
| 7     | Meter                    | Unified LLM and execution usage visible to model                    |
| 8     | Working memory           | Model can maintain its own task notes                               |
| 9     | Additional runtimes      | TypeScript or another backend uses the same interface               |
| 10    | Frame integration        | Frames discoverable and invokable through the execution environment |
| 11    | Isolation hardening      | Worker-process or OS sandbox for untrusted Python                   |
| 12    | Persistence and recovery | Sessions can checkpoint and restore                                 |

### **Stage 1: Yoagent and Bashkit**

Build a minimal application with:

- One Yoagent agent.
- One Bashkit instance per session.
- One model-facing Bashkit tool.
- Basic filesystem and command execution.
- A persistent conversation session.

Do not add Python, Frames, or advanced memory management yet.

Verify that the model can use multiple shell commands over multiple LLM turns while retaining shell state.

### **Stage 2: Runtime abstraction and mock backend**

Implement `RuntimeBackend`, `RuntimeManager`, `RuntimeRequest`, and `RuntimeOutput`.

Start with a mock backend that accepts source and returns a predictable result. Register a `python` command that delegates to the mock backend.

This tests the entire dispatch path without involving interpreter lifecycle complexity.

### **Stage 3: PyO3 backend**

Implement the embedded CPython backend.

Start with:

- Script execution.
- `-c` execution.
- Argument passing.
- stdout/stderr capture.
- Exception conversion.
- Exit codes.
- Runtime initialization and shutdown.
- Interpreter instance reuse.

Then add the shared filesystem interface and dependency environment.

### **Stage 4: Session persistence**

Persist:

- Yoagent session state.
- Bashkit snapshots.
- Working memory.
- Workspace artifacts.
- Runtime configuration and version metadata.

Bashkit documents snapshotting and restoration, which can be used as a basis for shell-state recovery.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://bashkit.sh\&sz=32)

guides for the virtual bash sandbox+1



Do not assume that a serialized Bashkit snapshot also serializes a live CPython interpreter. These are separate state systems. Initially, restore the workspace and start a clean interpreter, then let the model reconstruct any necessary in-memory state from its artifacts.

### **Stage 5: Additional runtime backends**

Implement a second backend—TypeScript is a good candidate—to prove that the abstraction is actually language-neutral.

The second backend should not require changes to:

- Yoagent.
- The Bashkit tool adapter.
- The Frame registry.
- The workspace artifact interface.

If adding a runtime requires changes to those components, the abstraction is too tightly coupled.

### **Stage 6: FreeHand features**

Add:

- Editable working memory.
- Meter visibility.
- Model-selected command timeouts within host limits.
- Runtime and workspace inspection.
- Optional task checkpointing.
- Adaptive context handling.

At this point, the architecture should support the FreeHand model of operation without introducing a separate planner or mandatory graph scheduler.

## **17. Critical design decisions and trade-offs**

| Decision               | Recommendation                 | Reason                                       |
| ---------------------- | ------------------------------ | -------------------------------------------- |
| Agent loop             | Yoagent                        | Owns the normal LLM/tool cycle               |
| Primary execution tool | One Bashkit tool               | General, composable execution interface      |
| Shell                  | Persistent Bashkit per session | Preserves environment and VFS state          |
| Python                 | Custom PyO3 backend            | Direct Rust control of CPython               |
| Runtime integration    | `RuntimeBackend` trait         | Language/runtime independence                |
| Interpreter state      | Per-session runtime instances  | Avoids cross-session contamination           |
| Filesystem             | Shared workspace abstraction   | Cross-language artifact exchange             |
| Large output           | Artifact references            | Prevents context-window flooding             |
| Memory                 | Model-editable working file    | Supports FreeHand-style self-management      |
| Meter                  | Unified session meter          | Makes resource usage visible                 |
| Cancellation           | Propagated host token          | Coordinates agent, shell, and runtime        |
| Security               | Host-enforced sandbox          | Model autonomy must not imply host authority |
| Frames                 | Optional capabilities          | Avoids mandatory HEELO orchestration         |
| Task graphs            | Model-created when useful      | Avoids imposing a fixed workflow             |

Two points deserve particular emphasis.

**First, PyO3 and sandboxing are separate concerns.** PyO3 is an interpreter integration mechanism. It does not make arbitrary Python code safe to execute inside the host process. If the system will execute untrusted model-generated scripts, the production architecture should provide an isolated worker boundary.

**Second, do not make the runtime manager into another agent orchestrator.** Its job is to resolve a language to an implementation, manage interpreter instances, enforce execution limits, and return results. It should not decide which scripts to write, how to divide the task, or whether a Frame is appropriate. Those are model decisions.

## **18. Final architecture**

## **FreeHand + Yoagent + Bashkit**

**Yoagent**

LLM provider · conversation · tool loop · streaming · cancellation

**Bashkit execution tool**

One general-purpose execution interface

**Shell and VFS**

Commands, files, pipes, workspace

**Runtime manager**

Backend discovery, dispatch, lifecycle

**PyO3**

CPython

**TypeScript**

JS runtime

**Other**

WASM / workers

**HEELO Frames**

Optional reusable capabilities

**FreeHand services**

Working memory · meter · artifacts

**Host enforcement**

Identity · permissions · sandbox · budgets · credentials

The resulting system is a conventional LLM agent loop with an unusually capable, extensible execution environment. Yoagent controls the conversation and tool cycle. Bashkit provides the general shell. The runtime manager makes languages interchangeable. PyO3 supplies the custom CPython implementation. HEELO provides optional reusable capabilities. FreeHand determines the philosophy governing the whole arrangement: the model should control its own workflow, while the host retains control over safety, permissions, and resource boundaries.

## **References**

- [Yoagent documentation](https://yologdev.github.io/yoagent/?utm_source=chatgpt.com) — loop, sessions, events, tools, context management, and extensions.
- [Yoagent repository](https://github.com/yologdev/yoagent?utm_source=chatgpt.com) — architecture, middleware, execution strategies, shared state, and persistence.
- [Bashkit Rust integration](https://bashkit.sh/docs/start-rust/?utm_source=chatgpt.com) — embedding Bashkit, persistent shell state, and sandbox configuration.
- [Bashkit documentation](https://bashkit.sh/docs/?utm_source=chatgpt.com) — runtimes, custom builtins, VFS, security, and snapshotting.
- [PyO3 building and distribution guide](https://pyo3.rs/main/building-and-distribution?utm_source=chatgpt.com) — embedding CPython and interpreter configuration.
- [PyO3 repository](https://github.com/pyo3/pyo3?utm_source=chatgpt.com) — Rust bindings and embedding capabilities.
- FreeHand: *The Bitter Lesson Comes to Agent Harnesses*, arXiv:2612.02442v1, discussed in the preceding design work.
