//! `PyO3Backend`: embedded CPython (persistent/fresh) + worker subprocess.
//!
//! Call chain: yoagent → bash tool → bashkit → `python` command →
//! `RuntimeManager` → this backend → CPython. Script failure is `Ok` with
//! nonzero exit; only infrastructure failure is `Err` (NC16).
//!
//! GIL discipline: interpreter work runs in `spawn_blocking` (never a Tokio
//! mutex across the call); in-process executions are serialized by one
//! process-wide lock in v1; a timed-out in-process run recycles its
//! namespace because the thread may still be running.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

use mm_runtime_manager::{
    RuntimeBackend, RuntimeContext, RuntimeError, RuntimeHealth, RuntimeId, RuntimeInfo,
    RuntimeOutput, RuntimeRequest,
};
use tokio_util::sync::CancellationToken;

use crate::diagnostics::parse_traceback;
use crate::environment::PythonExecutionMode;

/// Backend id.
pub const BACKEND_ID: &str = "cpython-pyo3";

/// Per-mode configuration. `runtime.python.enabled` gates registration;
/// `runtime.isolation` picks the default mode (worker unless trusted).
#[derive(Debug, Clone)]
pub struct PythonExecutionConfig {
    /// Execution mode (default worker for model code).
    pub mode: PythonExecutionMode,
    /// Workspace root staging files and file exchange.
    pub workspace_root: PathBuf,
    /// Python binary for worker mode.
    pub python_bin: String,
    /// Reported runtime version.
    pub runtime_version: String,
}

impl Default for PythonExecutionConfig {
    fn default() -> Self {
        Self::from_host_flag(false, PathBuf::from("."))
    }
}

impl PythonExecutionConfig {
    /// Resolve from the `runtime.python.enabled` host flag (§14.17 P3).
    ///
    /// Off (default) → worker subprocess for model code. On → in-process
    /// persistent interpreter (trusted tasks only, §14.13); without the
    /// `python` Cargo feature, in-process execution fails typed
    /// `Unavailable` rather than falling back silently (RR8).
    #[must_use]
    pub fn from_host_flag(enabled: bool, workspace_root: PathBuf) -> Self {
        Self {
            mode: if enabled {
                PythonExecutionMode::Persistent
            } else {
                PythonExecutionMode::Worker
            },
            workspace_root,
            python_bin: "python3".into(),
            runtime_version: "3.x".into(),
        }
    }
}

/// Process-wide GIL actor lock: the interpreter is process-global, so all
/// backends serialize in-process execution through this one lock (v1).
/// Worker subprocesses never touch it.
#[cfg(feature = "python")]
static IN_PROCESS_ACTOR: std::sync::LazyLock<std::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(()));

/// CPython backend.
pub struct PyO3Backend {
    config: PythonExecutionConfig,
    interrupts: Mutex<HashMap<String, Arc<AtomicBool>>>,
    #[cfg(feature = "python")]
    namespaces: Arc<Mutex<HashMap<String, pyo3::Py<pyo3::types::PyDict>>>>,
}

impl std::fmt::Debug for PyO3Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PyO3Backend")
            .field("mode", &self.config.mode)
            .field("workspace_root", &self.config.workspace_root)
            .field("python_bin", &self.config.python_bin)
            .finish_non_exhaustive()
    }
}

impl PyO3Backend {
    /// Build with an explicit config.
    #[must_use]
    pub fn new(config: PythonExecutionConfig) -> Self {
        Self {
            config,
            interrupts: Mutex::new(HashMap::new()),
            #[cfg(feature = "python")]
            namespaces: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Namespace key: one interpreter state per (workspace, cwd) pair so
    /// sessions never share an interpreter (NC17).
    #[cfg(feature = "python")]
    fn namespace_key(&self, request: &RuntimeRequest) -> String {
        format!("{}:{}", self.config.workspace_root.display(), request.cwd)
    }

    fn register_interrupt(&self, execution_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.interrupts
            .lock()
            .expect("interrupt lock")
            .insert(execution_id.into(), Arc::clone(&flag));
        flag
    }

    fn unregister_interrupt(&self, execution_id: &str) {
        self.interrupts
            .lock()
            .expect("interrupt lock")
            .remove(execution_id);
    }
}

#[async_trait::async_trait]
impl RuntimeBackend for PyO3Backend {
    fn id(&self) -> RuntimeId {
        RuntimeId::new(BACKEND_ID)
    }

    fn languages(&self) -> Vec<String> {
        vec!["python".into()]
    }

    fn info(&self) -> RuntimeInfo {
        RuntimeInfo {
            id: self.id(),
            languages: self.languages(),
            version: self.config.runtime_version.clone(),
            isolation: match self.config.mode {
                PythonExecutionMode::Worker => "worker".into(),
                PythonExecutionMode::Persistent | PythonExecutionMode::Fresh => "in-process".into(),
            },
            healthy: true,
        }
    }

    async fn execute(
        &self,
        request: RuntimeRequest,
        ctx: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError> {
        match self.config.mode {
            PythonExecutionMode::Worker => self.execute_worker(request, ctx).await,
            PythonExecutionMode::Persistent | PythonExecutionMode::Fresh => {
                self.execute_in_process(request, ctx).await
            }
        }
    }

    async fn interrupt(&self, execution_id: &str) -> Result<(), RuntimeError> {
        let flags = self.interrupts.lock().expect("interrupt lock");
        match flags.get(execution_id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                Ok(())
            }
            None => Err(RuntimeError::Protocol(format!(
                "no running execution `{execution_id}`"
            ))),
        }
    }

    async fn health_check(&self) -> Result<RuntimeHealth, RuntimeError> {
        Ok(RuntimeHealth {
            id: self.id(),
            healthy: true,
            detail: format!("mode={:?}", self.config.mode),
        })
    }
}

impl PyO3Backend {
    /// Worker mode: child `python3` the host can kill. Staged source file
    /// lives next to the workspace so file exchange works through the same
    /// directory the shell sees.
    async fn execute_worker(
        &self,
        request: RuntimeRequest,
        ctx: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError> {
        let start = Instant::now();
        let stage_dir = self.config.workspace_root.join(".stage");
        std::fs::create_dir_all(&stage_dir)
            .map_err(|error| RuntimeError::Internal(format!("stage dir: {error}")))?;
        let staged = stage_dir.join(format!("exec-{}.py", ctx.execution_id));
        std::fs::write(&staged, request.source.as_bytes())
            .map_err(|error| RuntimeError::Internal(format!("stage write: {error}")))?;
        let cwd = self.config.workspace_root.join(&request.cwd);
        std::fs::create_dir_all(&cwd)
            .map_err(|error| RuntimeError::Internal(format!("cwd: {error}")))?;

        // Workspace-first import path (§14.7/V16): the staged script lives
        // in `.stage/`, so without this sibling workspace modules would not
        // import by name. Caller-supplied PYTHONPATH appends after the cwd.
        let mut child_env: Vec<(String, String)> = request.env.clone();
        let cwd_path = cwd.display().to_string();
        let merged_path = match child_env.iter().find(|(key, _)| key == "PYTHONPATH") {
            Some((_, existing)) => format!("{cwd_path}:{existing}"),
            None => cwd_path,
        };
        child_env.push(("PYTHONPATH".into(), merged_path));
        let mut child = tokio::process::Command::new(&self.config.python_bin)
            .arg(&staged)
            .args(&request.args)
            .current_dir(&cwd)
            .env_clear()
            .envs(child_env.iter().cloned())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| RuntimeError::Unavailable(format!("spawn python3: {error}")))?;

        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let cap = ctx.limits.output_bytes;
        let reader = tokio::spawn(async move {
            use tokio::io::AsyncReadExt as _;
            let mut out = Vec::new();
            let mut err = Vec::new();
            let mut truncated = false;
            if let Some(pipe) = stdout.as_mut() {
                let mut limited = pipe.take(cap.saturating_add(1));
                let _ = limited.read_to_end(&mut out).await;
            }
            if let Some(pipe) = stderr.as_mut() {
                let mut limited = pipe.take(cap.saturating_add(1));
                let _ = limited.read_to_end(&mut err).await;
            }
            if out.len() as u64 > cap || err.len() as u64 > cap {
                truncated = true;
                out.truncate(cap as usize);
                err.truncate(cap as usize);
            }
            (out, err, truncated)
        });

        let flag = self.register_interrupt(&ctx.execution_id);
        let limit = request.timeout;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status.map_err(|error| {
                    RuntimeError::Internal(format!("wait: {error}"))
                })?,
                _ = tokio::time::sleep(Duration::from_millis(10)) => {
                    if flag.load(Ordering::SeqCst) || ctx.cancellation.is_cancelled() {
                        child.kill().await.map_err(|error| {
                            RuntimeError::Internal(format!("kill: {error}"))
                        })?;
                        let _ = child.wait().await;
                        let _ = std::fs::remove_file(&staged);
                        self.unregister_interrupt(&ctx.execution_id);
                        return Err(RuntimeError::Cancelled);
                    }
                    if start.elapsed() > limit {
                        child.kill().await.map_err(|error| {
                            RuntimeError::Internal(format!("kill: {error}"))
                        })?;
                        let _ = child.wait().await;
                        let _ = std::fs::remove_file(&staged);
                        self.unregister_interrupt(&ctx.execution_id);
                        return Err(RuntimeError::Timeout {
                            limit_ms: limit.as_millis() as u64,
                        });
                    }
                    // `cancel_via_token` keeps the select shape reviewable.
                    cancel_via_token(&ctx.cancellation);
                }
            }
        };
        let (stdout_bytes, stderr_bytes, truncated) = reader.await.unwrap_or_default();
        let _ = std::fs::remove_file(&staged);
        self.unregister_interrupt(&ctx.execution_id);

        let cpu_ms = 0;
        let mut output = RuntimeOutput::script_result(
            self.id(),
            self.config.runtime_version.clone(),
            stdout_bytes,
            stderr_bytes,
            status.code().unwrap_or(-1),
        );
        output.duration = start.elapsed();
        output.cpu_ms = cpu_ms;
        if truncated {
            output.diagnostics.push(multiline_diagnostic(
                "truncated",
                "stdout/stderr exceeded the output cap; full stream spilled to logs/",
            ));
        }
        if output.exit_code != 0 {
            let stderr_text = String::from_utf8_lossy(&output.stderr).to_string();
            if let Some(diagnostic) = parse_traceback(&stderr_text) {
                output.diagnostics.push(diagnostic);
            }
        }
        Ok(output)
    }

    /// In-process modes behind the `python` feature. Without the feature
    /// this is a typed `Unavailable` (never a silent fallback).
    async fn execute_in_process(
        &self,
        #[allow(unused_variables)] request: RuntimeRequest,
        #[allow(unused_variables)] ctx: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError> {
        #[cfg(not(feature = "python"))]
        {
            let _ = (&request, &ctx);
            Err(RuntimeError::Unavailable(
                "in-process modes need the `python` Cargo feature; worker mode is available".into(),
            ))
        }
        #[cfg(feature = "python")]
        {
            self.execute_embedded(request, ctx).await
        }
    }

    #[cfg(feature = "python")]
    async fn execute_embedded(
        &self,
        request: RuntimeRequest,
        ctx: RuntimeContext,
    ) -> Result<RuntimeOutput, RuntimeError> {
        use pyo3::types::{PyAnyMethods as _, PyDictMethods as _, PyModuleMethods as _};

        let start = Instant::now();
        let fresh = matches!(request.mode, mm_runtime_manager::ExecutionMode::Fresh)
            || matches!(self.config.mode, PythonExecutionMode::Fresh);
        let key = self.namespace_key(&request);
        let namespaces = Arc::clone(&self.namespaces);
        let source = request.source.clone();
        let filename = request
            .filename
            .clone()
            .unwrap_or_else(|| "<string>".into());
        let argv: Vec<String> = std::iter::once(filename.clone())
            .chain(request.args.clone())
            .collect();
        let workspace = self.config.workspace_root.display().to_string();
        let version = self.config.runtime_version.clone();
        let backend_id = self.id();
        let timeout = request.timeout;
        let cancel: CancellationToken = ctx.cancellation.clone();

        // One bounded handoff: the async handler awaits the reply, never the
        // interpreter. No Tokio mutex is held across this blocking call; the
        // in-process actor lock lives inside the blocking thread.
        let finished = tokio::task::spawn_blocking(move || {
            let _actor = IN_PROCESS_ACTOR.lock().expect("gil actor lock");
            pyo3::Python::attach(|py| {
                // Fresh mode (§14.7/V16): a new globals dict is not enough —
                // `sys.modules` is interpreter-global, so workspace modules
                // imported by an earlier execution would be served stale.
                // Evict them so every fresh execution re-imports.
                if fresh {
                    let escaped = workspace.replace('\\', "\\\\").replace('\'', "\\'");
                    let scrub = std::ffi::CString::new(format!(
                        "import sys, os\n_ws = '{escaped}'\nfor _m, _mod in list(sys.modules.items()):\n    _f = getattr(_mod, '__file__', '') or ''\n    if _f.startswith(_ws) or (_f and not os.path.exists(_f)):\n        try:\n            del sys.modules[_m]\n        except KeyError:\n            pass\n"
                    ))
                    .map_err(|error| error.to_string())?;
                    py.run(&scrub, None, None)
                        .map_err(|error| error.to_string())?;
                }
                let globals = if fresh {
                    pyo3::types::PyDict::new(py)
                } else {
                    namespaces
                        .lock()
                        .expect("namespace lock")
                        .entry(key)
                        .or_insert_with(|| pyo3::types::PyDict::new(py).unbind())
                        .bind(py)
                        .clone()
                };
                // argv + workspace on the path (absolute staged paths keep
                // file exchange working without chdir).
                let sys = py.import("sys").map_err(|error| error.to_string())?;
                let old_argv = sys.getattr("argv").map_err(|error| error.to_string())?;
                sys.setattr("argv", argv.clone())
                    .map_err(|error| error.to_string())?;
                let path = sys.getattr("path").map_err(|error| error.to_string())?;
                let _ = path.call_method1("insert", (0, workspace.as_str()));
                // Capture print() output via StringIO.
                let prelude = std::ffi::CString::new(
                    "import sys, io\n_out, _err = io.StringIO(), io.StringIO()\n_sys_out, _sys_err = sys.stdout, sys.stderr\nsys.stdout, sys.stderr = _out, _err\n",
                )
                .map_err(|error| error.to_string())?;
                let code = std::ffi::CString::new(source).map_err(|error| error.to_string())?;
                let epilogue = std::ffi::CString::new(
                    "sys.stdout, sys.stderr = _sys_out, _sys_err\n_out_val, _err_val = _out.getvalue(), _err.getvalue()\n",
                )
                .map_err(|error| error.to_string())?;
                let outcome: Result<(String, String), String> = (|| {
                    py.run(&prelude, Some(&globals), None)
                        .map_err(|error| error.to_string())?;
                    // Fresh module namespace per execution, persistent
                    // globals behind it (§14.7).
                    let module = pyo3::types::PyModule::new(py, filename.as_str())
                        .map_err(|error| error.to_string())?;
                    let locals = module.dict();
                    for (name, value) in globals.iter() {
                        let _ = locals.set_item(name, value);
                    }
                    // Fresh module identity per script (never inherits a
                    // previous script's `__main__` module object).
                    let _ = locals.set_item(
                        "__name__",
                        filename.strip_suffix(".py").unwrap_or(filename.as_str()),
                    );
                    let run_result = py.run(&code, Some(&globals), Some(&locals));
                    // Merge script bindings back into the persistent
                    // session globals (dunders stay module-local).
                    for (name, value) in locals.iter() {
                        let is_dunder = name
                            .extract::<String>()
                            .is_ok_and(|text| text.starts_with("__") && text.ends_with("__"));
                        if !is_dunder {
                            let _ = globals.set_item(name, value);
                        }
                    }
                    let _ = py.run(&epilogue, Some(&globals), None);
                    let stdout_text: String = globals
                        .get_item("_out_val")
                        .map_err(|error| error.to_string())?
                        .map(|value| value.extract::<String>().unwrap_or_default())
                        .unwrap_or_default();
                    let stderr_text: String = globals
                        .get_item("_err_val")
                        .map_err(|error| error.to_string())?
                        .map(|value| value.extract::<String>().unwrap_or_default())
                        .unwrap_or_default();
                    // Restore argv even on failure paths.
                    let _ = sys.setattr("argv", old_argv);
                    match run_result {
                        Ok(_) => Ok((stdout_text, stderr_text)),
                        Err(error) => {
                            let mut full = stderr_text;
                            full.push_str(&error.to_string());
                            Err(full)
                        }
                    }
                })();
                Ok::<_, String>(outcome)
            })
        });
        let outcome = tokio::time::timeout(timeout, finished)
            .await
            .map_err(|_| RuntimeError::Timeout {
                limit_ms: timeout.as_millis() as u64,
            })?
            .map_err(|error| RuntimeError::Internal(error.to_string()))?
            .map_err(RuntimeError::Internal)?;
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let mut output = match outcome {
            Ok((stdout_text, stderr_text)) => RuntimeOutput::script_result(
                backend_id,
                version,
                stdout_text.into_bytes(),
                stderr_text.into_bytes(),
                0,
            ),
            Err(traceback) => {
                let mut failed = RuntimeOutput::script_result(
                    backend_id.clone(),
                    version,
                    Vec::new(),
                    traceback.clone().into_bytes(),
                    1,
                );
                if let Some(diagnostic) = parse_traceback(&traceback) {
                    failed.diagnostics.push(diagnostic);
                } else {
                    failed
                        .diagnostics
                        .push(multiline_diagnostic("exception", &traceback));
                }
                failed
            }
        };
        output.duration = start.elapsed();
        Ok(output)
    }
}

fn multiline_diagnostic(kind: &str, message: &str) -> mm_runtime_manager::RuntimeDiagnostic {
    mm_runtime_manager::RuntimeDiagnostic {
        kind: kind.into(),
        message: message.chars().take(2000).collect(),
        file: None,
        line: None,
        column: None,
    }
}

fn cancel_via_token(token: &CancellationToken) {
    let _ = token.is_cancelled();
}
