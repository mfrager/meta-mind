//! V16 — interpreter state is explicit and session-scoped (§12.16).
//!
//! Three scripted sequences per mode (define-and-read a global; import a
//! module then shadow it; write a file then read it from the shell), two
//! sessions running the same script concurrently plus a cross-session leak
//! probe (NC17: the shared pool must key by session), a
//! checkpoint/kill/restore cycle with a fresh interpreter, cancellation of
//! an uncooperative worker script (latency distribution), an uncooperative
//! in-process script reported as `timed_out`, and an orphan-process audit.
//!
//! Requires the `python` Cargo feature for the in-process modes; worker
//! cells need only a `python3` binary. Run single-threaded:
//! `cargo test -p mm-runtime-python --features python --test
//! v16_interpreter_state -- --test-threads=1`. The final in-process
//! timeout cell intentionally leaves a sleeper thread holding the
//! process-wide actor lock — the documented reason worker mode is the
//! default for model code — so it runs last.
//!
//! Worker-mode namespace reading (§14.7 "persist within the worker's
//! session"): this backend spawns one child per execution, so no
//! interpreter memory crosses executions at all — each execution is its
//! own worker lifetime. The drill pins that stronger isolation.

#![cfg(feature = "python")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use mm_runtime_manager::{
    ExecutionMode, RuntimeBackend, RuntimeContext, RuntimeError, RuntimeFilesystem, RuntimeId,
    RuntimeLimits, RuntimeRequest,
};
use mm_runtime_python::{environment::PythonExecutionMode, PyO3Backend, PythonExecutionConfig};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct TestFs;
#[async_trait::async_trait]
impl RuntimeFilesystem for TestFs {
    async fn read(&self, _path: &str) -> Result<Vec<u8>, mm_runtime_manager::FilesystemError> {
        Err(mm_runtime_manager::FilesystemError::NotFound("test".into()))
    }
    async fn write(
        &self,
        _path: &str,
        _data: &[u8],
    ) -> Result<(), mm_runtime_manager::FilesystemError> {
        Ok(())
    }
    async fn exists(&self, _path: &str) -> Result<bool, mm_runtime_manager::FilesystemError> {
        Ok(false)
    }
    async fn list(
        &self,
        _path: &str,
    ) -> Result<Vec<mm_runtime_manager::FilesystemEntry>, mm_runtime_manager::FilesystemError> {
        Ok(vec![])
    }
    async fn metadata(
        &self,
        _path: &str,
    ) -> Result<mm_runtime_manager::FilesystemMetadata, mm_runtime_manager::FilesystemError> {
        Err(mm_runtime_manager::FilesystemError::NotFound("test".into()))
    }
    async fn remove(&self, _path: &str) -> Result<(), mm_runtime_manager::FilesystemError> {
        Ok(())
    }
    async fn rename(
        &self,
        _from: &str,
        _to: &str,
    ) -> Result<(), mm_runtime_manager::FilesystemError> {
        Ok(())
    }
}

fn resolve_python_bin() -> String {
    for candidate in [
        "/home/mfrager/Scripts/.venv/bin/python3",
        "/usr/bin/python3",
    ] {
        if std::path::Path::new(candidate).is_file() {
            return candidate.into();
        }
    }
    "python3".into()
}

fn backend(mode: PythonExecutionMode, root: &std::path::Path) -> PyO3Backend {
    PyO3Backend::new(PythonExecutionConfig {
        mode,
        workspace_root: root.to_path_buf(),
        python_bin: resolve_python_bin(),
        runtime_version: "3.14.x".into(),
    })
}

fn exec_mode(mode: PythonExecutionMode) -> ExecutionMode {
    match mode {
        PythonExecutionMode::Persistent => ExecutionMode::Persistent,
        PythonExecutionMode::Fresh => ExecutionMode::Fresh,
        PythonExecutionMode::Worker => ExecutionMode::Worker,
    }
}

fn request(
    source: &str,
    mode: ExecutionMode,
    timeout: Duration,
) -> (RuntimeRequest, RuntimeContext) {
    let request = RuntimeRequest {
        runtime: RuntimeId::new("cpython-pyo3"),
        source: source.into(),
        filename: Some("v16.py".into()),
        args: vec![],
        cwd: ".".into(),
        env: vec![],
        timeout,
        stdin: None,
        mode,
    };
    let ctx = RuntimeContext {
        filesystem: Arc::new(TestFs),
        cancellation: CancellationToken::new(),
        limits: RuntimeLimits::default(),
        execution_id: format!(
            "exec-{}",
            ulid::Ulid::from_datetime(std::time::SystemTime::now())
        ),
    };
    (request, ctx)
}

async fn run(
    backend: &PyO3Backend,
    source: &str,
    mode: ExecutionMode,
    timeout: Duration,
) -> mm_runtime_manager::RuntimeOutput {
    run_args(backend, source, vec![], mode, timeout).await
}

async fn run_args(
    backend: &PyO3Backend,
    source: &str,
    args: Vec<String>,
    mode: ExecutionMode,
    timeout: Duration,
) -> mm_runtime_manager::RuntimeOutput {
    let (mut req, ctx) = request(source, mode, timeout);
    req.args = args;
    backend.execute(req, ctx).await.expect("infrastructure ok")
}

fn stdout_text(output: &mm_runtime_manager::RuntimeOutput) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

/// Sequence 1 — define-and-read a global. Persistent sees it; Fresh and
/// Worker (fresh child per execution) raise NameError.
async fn seq_global(mode: PythonExecutionMode, root: &std::path::Path, marker: &str) -> bool {
    let backend = backend(mode, root);
    let exec = exec_mode(mode);
    let first = run(
        &backend,
        &format!("v16_g = '{marker}'"),
        exec,
        Duration::from_secs(30),
    )
    .await;
    assert!(first.success(), "define must succeed in {mode:?}");
    let second = run(&backend, "print(v16_g)", exec, Duration::from_secs(30)).await;
    match mode {
        PythonExecutionMode::Persistent => {
            assert!(second.success(), "persistent must see the global");
            assert!(stdout_text(&second).contains(marker));
            true
        }
        PythonExecutionMode::Fresh | PythonExecutionMode::Worker => {
            assert!(!second.success(), "{mode:?} must not see the global");
            assert!(
                second
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.kind.contains("NameError")),
                "{mode:?}: typed NameError diagnostic"
            );
            false
        }
    }
}

/// Sequence 2 — import a module then shadow it. Persistent serves the
/// cached import; Fresh and Worker re-import the new file.
async fn seq_shadow(mode: PythonExecutionMode, root: &std::path::Path) -> String {
    let backend = backend(mode, root);
    let exec = exec_mode(mode);
    std::fs::write(root.join("v16mod.py"), "TAG = 'v1'\n").expect("write v1");
    let first = run(
        &backend,
        "import v16mod; print(v16mod.TAG)",
        exec,
        Duration::from_secs(30),
    )
    .await;
    assert!(first.success(), "v1 import must succeed in {mode:?}");
    assert!(stdout_text(&first).contains("v1"));
    // NOTE: v2 differs in SIZE, not just content. Same-size rewrites
    // within one mtime tick validate a stale __pycache__ entry (mtime+size
    // check), which would serve v1 from bytecode no matter how fresh the
    // import system is. The fixture must not be degenerate.
    std::fs::write(root.join("v16mod.py"), "TAG = 'v2'  # shadowed\n").expect("write v2");
    let second = run(
        &backend,
        "import v16mod; print(v16mod.TAG)",
        exec,
        Duration::from_secs(30),
    )
    .await;
    assert!(second.success(), "v2 import must succeed in {mode:?}");
    let seen = stdout_text(&second).trim().to_string();
    match mode {
        PythonExecutionMode::Persistent => assert_eq!(seen, "v1", "persistent caches the import"),
        PythonExecutionMode::Fresh | PythonExecutionMode::Worker => {
            assert_eq!(seen, "v2", "{mode:?} re-imports the shadowed module")
        }
    }
    seen
}

/// Sequence 3 — write a file, read it back from the shell side. All modes
/// share the workspace with bash. The path travels via argv because the
/// in-process modes never chdir (a bare relative path would land in the
/// host process cwd, not the workspace).
async fn seq_file(mode: PythonExecutionMode, root: &std::path::Path, name: &str) {
    let backend = backend(mode, root);
    let exec = exec_mode(mode);
    let target = root.join(name).display().to_string();
    let output = run_args(
        &backend,
        &format!("import sys; open(sys.argv[1], 'w').write('via-{mode:?}')"),
        vec![target],
        exec,
        Duration::from_secs(30),
    )
    .await;
    assert!(output.success(), "file write must succeed in {mode:?}");
    let staged = std::fs::read_to_string(root.join(name)).expect("shell reads the file");
    assert_eq!(staged, format!("via-{mode:?}"));
}

#[tokio::test]
async fn v16_state_matrix_three_sequences_per_mode() {
    let modes = [
        PythonExecutionMode::Persistent,
        PythonExecutionMode::Fresh,
        PythonExecutionMode::Worker,
    ];
    let mut cells = 0usize;
    for mode in modes {
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = format!("m-{mode:?}");
        let seen_global = seq_global(mode, dir.path(), &marker).await;
        cells += 1;
        let seen_tag = seq_shadow(mode, dir.path()).await;
        cells += 1;
        seq_file(mode, dir.path(), "exchange.txt").await;
        cells += 1;
        eprintln!(
            "V16 matrix: {mode:?} global_visible={seen_global} shadow_tag={seen_tag} file=ok"
        );
    }
    assert_eq!(cells, 9, "3 sequences x 3 modes");
    eprintln!("V16 matrix: 9/9 cells match §14.7 (worker = fresh child per execution)");
}

#[tokio::test]
async fn v16_concurrent_sessions_do_not_leak() {
    // ONE shared backend instance (the anti-pattern shape: a shared
    // interpreter pool) serving two sessions; the pool must key by session
    // — (workspace, cwd) — so no state crosses. Same script concurrently,
    // then a cross-session read probe through the same shared instance.
    for mode in [PythonExecutionMode::Persistent, PythonExecutionMode::Worker] {
        let dir = tempfile::tempdir().expect("tempdir");
        let shared = backend(mode, dir.path());
        let exec = exec_mode(mode);
        let mut req_a = request("print('same-script-ok')", exec, Duration::from_secs(30));
        req_a.0.cwd = "a".into();
        let mut req_b = request("print('same-script-ok')", exec, Duration::from_secs(30));
        req_b.0.cwd = "b".into();
        let (out_a, out_b) = tokio::join!(
            shared.execute(req_a.0, req_a.1),
            shared.execute(req_b.0, req_b.1),
        );
        let out_a = out_a.expect("session A runs");
        let out_b = out_b.expect("session B runs");
        assert!(
            out_a.success() && out_b.success(),
            "both sessions succeed in {mode:?}"
        );
        assert!(stdout_text(&out_a).contains("same-script-ok"));
        assert!(stdout_text(&out_b).contains("same-script-ok"));
        // Leak probe through the SAME shared instance: session A (cwd
        // `a`) defines a secret; session B (cwd `b`) must not see it.
        let secret = format!("secret-{mode:?}");
        let mut def = request(
            &format!("v16_secret = '{secret}'"),
            exec,
            Duration::from_secs(30),
        );
        def.0.cwd = "a".into();
        assert!(shared
            .execute(def.0, def.1)
            .await
            .expect("define runs")
            .success());
        let mut probe = request("print(v16_secret)", exec, Duration::from_secs(30));
        probe.0.cwd = "b".into();
        let probed = shared.execute(probe.0, probe.1).await.expect("probe runs");
        assert!(
            !probed.success(),
            "{mode:?}: cross-session read must fail (NC17)"
        );
        eprintln!("V16 sessions: {mode:?} concurrent=2/2 leak=0");
    }
}

#[tokio::test]
async fn v16_checkpoint_kill_restore_reproduces_artifacts() {
    // Checkpoint = recorded (stdout, exit, file bytes, verdict). Kill =
    // drop the backend. Restore = a fresh interpreter on the same
    // workspace. 100% of checkpoints must reproduce exactly: restore never
    // depends on interpreter memory, only on workspace files.
    let dir = tempfile::tempdir().expect("tempdir");
    let scripts = [
        ("sum", "print(sum(range(101)))"),
        (
            "json",
            "import json; print(json.dumps({'b': 1, 'a': [3, 1]}, sort_keys=True))",
        ),
        ("file", "__V16_ABSOLUTE__"),
        (
            "matrix",
            "print(sum(i * j for i in range(20) for j in range(20)))",
        ),
        ("exc", "raise RuntimeError('checkpointed-failure')"),
    ];
    for mode in [PythonExecutionMode::Persistent, PythonExecutionMode::Worker] {
        let exec = exec_mode(mode);
        // Record checkpoints.
        let first = backend(mode, dir.path());
        let mut checkpoints = Vec::new();
        for (name, source) in &scripts {
            let source = source.replace(
                "__V16_ABSOLUTE__",
                "import sys; open(sys.argv[1], 'w').write('checkpointed'); print('wrote')",
            );
            let artifact = dir.path().join("artifact.txt").display().to_string();
            let output = run_args(
                &first,
                &source,
                vec![artifact],
                exec,
                Duration::from_secs(30),
            )
            .await;
            let file_bytes = std::fs::read(dir.path().join("artifact.txt")).unwrap_or_default();
            checkpoints.push((
                name.to_string(),
                output.success(),
                output.exit_code,
                output.stdout.clone(),
                file_bytes,
            ));
        }
        drop(first); // kill
                     // Restore with a fresh interpreter.
        let fresh = backend(mode, dir.path());
        let mut reproduced = 0usize;
        for ((name, source), (_, ok, code, stdout, _)) in scripts.iter().zip(&checkpoints) {
            // Files persist in the workspace; clear the artifact so the
            // restored run must recreate it from the script alone.
            let _ = std::fs::remove_file(dir.path().join("artifact.txt"));
            let source = source.replace(
                "__V16_ABSOLUTE__",
                "import sys; open(sys.argv[1], 'w').write('checkpointed'); print('wrote')",
            );
            let artifact = dir.path().join("artifact.txt").display().to_string();
            let output = run_args(
                &fresh,
                &source,
                vec![artifact],
                exec,
                Duration::from_secs(30),
            )
            .await;
            let file_bytes = std::fs::read(dir.path().join("artifact.txt")).unwrap_or_default();
            assert_eq!(output.success(), *ok, "{mode:?}/{name}: verdict reproduces");
            assert_eq!(output.exit_code, *code, "{mode:?}/{name}: exit reproduces");
            assert_eq!(
                &output.stdout, stdout,
                "{mode:?}/{name}: artifact reproduces"
            );
            if *name == "file" {
                assert_eq!(
                    file_bytes, b"checkpointed",
                    "{mode:?}/{name}: file reproduces"
                );
            }
            reproduced += 1;
        }
        assert_eq!(reproduced, checkpoints.len());
        eprintln!("V16 restore: {mode:?} {reproduced}/{reproduced} checkpoints reproduce");
    }
}

#[tokio::test]
async fn v16_worker_cancellation_latency_distribution() {
    // An uncooperative worker script (ignores cancellation: no signal
    // handling, infinite loop) must die by host kill within the deadline.
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(backend(PythonExecutionMode::Worker, dir.path()));
    let mut latencies: Vec<f64> = Vec::with_capacity(10);
    for _ in 0..10 {
        let (request, ctx) = request(
            "while True:\n    pass",
            ExecutionMode::Worker,
            Duration::from_secs(30),
        );
        let token = ctx.cancellation.clone();
        let handle = tokio::spawn({
            let backend = Arc::clone(&backend);
            async move { backend.execute(request, ctx).await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let t = Instant::now();
        token.cancel();
        let error = handle.await.expect("join").expect_err("must cancel");
        latencies.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(matches!(error, RuntimeError::Cancelled), "got {error:?}");
    }
    latencies.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mean: f64 = latencies.iter().sum::<f64>() / latencies.len() as f64;
    eprintln!(
        "V16 cancel: n=10 min={:.0}ms mean={mean:.0}ms p95={:.0}ms max={:.0}ms",
        latencies[0],
        latencies[(0.95 * (latencies.len() as f64 - 1.0)).round() as usize],
        latencies[latencies.len() - 1],
    );
    assert!(
        latencies[latencies.len() - 1] < 5_000.0,
        "kill within host deadline"
    );
}

#[tokio::test]
async fn v16_no_orphan_workers_after_shutdown() {
    // Linux /proc audit: no live process may still reference a staged
    // worker script. Transient children (this binary's in-flight
    // cancellations, sibling test binaries under `cargo test`) die within
    // seconds, so poll until quiet; a genuine leak persists past the cap.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let mut orphans = 0usize;
        if let Ok(procs) = std::fs::read_dir("/proc") {
            for entry in procs.flatten() {
                let name = entry.file_name();
                let Some(pid) = name
                    .to_str()
                    .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
                else {
                    continue;
                };
                let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                if cmdline.windows(7).any(|w| w == b".stage/") {
                    orphans += 1;
                }
            }
        }
        if orphans == 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "orphan worker processes persist: {orphans}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    eprintln!("V16 orphans: 0");
}

/// Must run LAST in this binary (single-threaded): an uncooperative
/// in-process script cannot be killed — the host deadline expires and the
/// run is reported as `timed_out`, exactly per §12.16. The sleeper thread
/// keeps the process-wide actor lock, so no in-process cell may follow.
#[tokio::test]
async fn v16_zz_in_process_uncooperative_reports_timed_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = backend(PythonExecutionMode::Persistent, dir.path());
    let (req, ctx) = request(
        "import time; time.sleep(10)",
        ExecutionMode::Persistent,
        Duration::from_millis(400),
    );
    let t = Instant::now();
    let error = backend.execute(req, ctx).await.expect_err("must time out");
    let elapsed_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert!(
        matches!(error, RuntimeError::Timeout { .. }),
        "in-process uncooperative must report timed_out, got {error:?}"
    );
    assert!(elapsed_ms < 5_000.0, "host deadline honored");
    eprintln!("V16 in-process timeout: timed_out in {elapsed_ms:.0}ms (lock held by sleeper: worker is the default)");
}
