//! V15 — runtime substitutability is real (§12.15).
//!
//! Ten small data transformations implemented twice (Python worker +
//! Node worker) over the same inputs; artifact bytes must match exactly.
//! Forty scripted sessions select the backend by language name through
//! `RuntimeManager`; startup cost is measured per session. Registration
//! is one line plus the `runtime.node.enabled` config key; the model tool
//! surface is untouched (languages resolve *inside* `bash`, never as new
//! tools — enforced by `check-single-tool.sh` and the direction suite,
//! cited in the frozen report, not duplicated here).

use std::sync::Arc;
use std::time::{Duration, Instant};

use mm_runtime_manager::{
    ExecutionMode, RuntimeBackend, RuntimeId, RuntimeManager, RuntimeRequest,
};
use mm_runtime_node::{test_context, NodeBackend, NodeExecutionConfig, TestFs};
use mm_runtime_python::{environment::PythonExecutionMode, PyO3Backend, PythonExecutionConfig};

fn resolve_binary(env_key: &str, name: &str) -> String {
    if let Ok(candidate) = std::env::var(env_key) {
        return candidate;
    }
    if let Some(dirs) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&dirs) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        for extra in [".local/bin", "bin", "Scripts/.venv/bin"] {
            let candidate = std::path::Path::new(&home).join(extra).join(name);
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    name.into()
}

fn node_backend(root: &std::path::Path) -> NodeBackend {
    NodeBackend::new(NodeExecutionConfig {
        workspace_root: root.to_path_buf(),
        node_bin: resolve_binary("NODE_BIN", "node"),
        runtime_version: "22.x".into(),
    })
}

fn python_backend(root: &std::path::Path) -> PyO3Backend {
    PyO3Backend::new(PythonExecutionConfig {
        mode: PythonExecutionMode::Worker,
        workspace_root: root.to_path_buf(),
        python_bin: resolve_binary("PYTHON_BIN", "python3"),
        runtime_version: "3.14.x".into(),
    })
}

fn request(runtime: &str, source: &str, input: &str) -> RuntimeRequest {
    RuntimeRequest {
        runtime: RuntimeId::new(runtime),
        source: source.into(),
        filename: Some("v15".into()),
        args: vec![input.into()],
        cwd: ".".into(),
        env: vec![],
        timeout: Duration::from_secs(30),
        stdin: None,
        mode: ExecutionMode::Worker,
    }
}

/// (name, python source over `sys.argv[1]`, node source over
/// `process.argv[2]`, input). Same ten as the parity suite, frozen here
/// so the V15 report pins its fixture.
fn transformations() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    vec![
        ("upper", "import sys; print(sys.argv[1].upper(), end='')",
         "process.stdout.write(process.argv[2].toUpperCase())", "hello world"),
        ("line-sort", "import sys; print('\\n'.join(sorted(sys.argv[1].split('\\n'))), end='')",
         "process.stdout.write(process.argv[2].split('\\n').sort().join('\\n'))", "b\na\nc"),
        ("wordcount", "import sys; print(len(sys.argv[1].split()))",
         "console.log(process.argv[2].trim().split(/\\s+/).length)", "one two three"),
        ("reverse", "import sys; print(sys.argv[1][::-1], end='')",
         "process.stdout.write([...process.argv[2]].reverse().join(''))", "abcdef"),
        ("sum", "import sys,json; print(sum(json.loads(sys.argv[1])))",
         "console.log(JSON.parse(process.argv[2]).reduce((a,b)=>a+b,0))", "[1,2,3,4]"),
        ("keys", "import sys,json; print(','.join(sorted(json.loads(sys.argv[1]).keys())), end='')",
         "process.stdout.write(Object.keys(JSON.parse(process.argv[2])).sort().join(','))", "{\"b\":1,\"a\":2}"),
        ("base64", "import sys,base64; print(base64.b64encode(sys.argv[1].encode()).decode(), end='')",
         "process.stdout.write(Buffer.from(process.argv[2]).toString('base64'))", "encode me"),
        ("head2", "import sys; print('\\n'.join(sys.argv[1].split('\\n')[:2]), end='')",
         "process.stdout.write(process.argv[2].split('\\n').slice(0,2).join('\\n'))", "l1\nl2\nl3"),
        ("dedup", "import sys; print('\\n'.join(dict.fromkeys(sys.argv[1].split('\\n'))), end='')",
         "process.stdout.write([...new Set(process.argv[2].split('\\n'))].join('\\n'))", "a\nb\na\nc"),
        ("json-keys-sorted", "import sys,json; print(json.dumps(json.loads(sys.argv[1]), sort_keys=True, separators=(',',':')), end='')",
         "process.stdout.write(JSON.stringify(JSON.parse(process.argv[2]),Object.keys(JSON.parse(process.argv[2])).sort()))",
         "{\"z\":1,\"a\":[3,1]}"),
    ]
}

#[tokio::test]
async fn v15_substitutability_is_real() {
    let dir = tempfile::tempdir().expect("tempdir");
    let node = Arc::new(node_backend(dir.path()));
    let python = Arc::new(python_backend(dir.path()));
    assert!(
        node.health_check()
            .await
            .map(|health| health.healthy)
            .unwrap_or(false),
        "node binary must be present"
    );

    // ---- One-line registration: node pins javascript/js/node. ----
    let manager = RuntimeManager::new();
    NodeExecutionConfig::register_defaults(
        &manager,
        NodeExecutionConfig {
            workspace_root: dir.path().to_path_buf(),
            node_bin: resolve_binary("NODE_BIN", "node"),
            runtime_version: "22.x".into(),
        },
    )
    .expect("one-line node registration");
    manager
        .register(python.clone())
        .expect("python registration");
    manager
        .set_default("python", RuntimeId::new("cpython-pyo3"))
        .expect("python default");
    for language in ["javascript", "js", "node"] {
        let backend = manager.resolve(language, None).expect("resolves");
        assert_eq!(backend.id().0, "node", "{language}");
    }
    let backend = manager.resolve("python", None).expect("python resolves");
    assert_eq!(backend.id().0, "cpython-pyo3");
    assert!(
        manager.resolve("bash", None).is_err(),
        "tool registry untouched"
    );
    assert_eq!(node.languages(), vec!["javascript", "js", "node"]);

    // ---- Ten transformations: byte-identical artifacts, exit parity. ----
    let cases = transformations();
    assert_eq!(cases.len(), 10);
    let mut parity_ok = 0usize;
    for (name, python_src, node_src, input) in &cases {
        let node_out = node
            .execute(
                request("node", node_src, input),
                test_context(Arc::new(TestFs)),
            )
            .await
            .expect("node runs");
        let python_out = python
            .execute(
                request("cpython-pyo3", python_src, input),
                test_context(Arc::new(TestFs)),
            )
            .await
            .expect("python runs");
        assert!(node_out.success(), "{name}: node failed");
        assert!(python_out.success(), "{name}: python failed");
        assert_eq!(
            node_out.exit_code, python_out.exit_code,
            "{name}: exit parity"
        );
        assert_eq!(
            node_out.stdout, python_out.stdout,
            "{name}: artifact bytes differ"
        );
        parity_ok += 1;
    }

    // ---- Forty scripted sessions selecting backends by language name. ----
    let node_names = ["javascript", "js", "node"];
    let mut sessions_ok = 0usize;
    let mut startup_ms: Vec<f64> = Vec::with_capacity(40);
    for session in 0..40 {
        let language = if session % 2 == 0 {
            "python"
        } else {
            node_names[(session / 2) % 3]
        };
        let input = format!("session payload {session:02}");
        let t = Instant::now();
        let backend = manager.resolve(language, None).expect("session resolves");
        let (source, expected) = if language == "python" {
            (
                "import sys; print(sys.argv[1].upper(), end='')".to_string(),
                input.to_uppercase().into_bytes(),
            )
        } else {
            (
                "process.stdout.write(process.argv[2].toUpperCase())".to_string(),
                input.to_uppercase().into_bytes(),
            )
        };
        let output = backend
            .execute(
                RuntimeRequest {
                    runtime: backend.id(),
                    source,
                    filename: Some("v15-session".into()),
                    args: vec![input],
                    cwd: ".".into(),
                    env: vec![],
                    timeout: Duration::from_secs(30),
                    stdin: None,
                    mode: ExecutionMode::Worker,
                },
                test_context(Arc::new(TestFs)),
            )
            .await
            .expect("session runs");
        startup_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(output.success(), "session {session} ({language}) failed");
        assert_eq!(output.stdout, expected, "session {session} bytes");
        let want = if language == "python" {
            "cpython-pyo3"
        } else {
            "node"
        };
        assert_eq!(backend.id().0, want);
        sessions_ok += 1;
    }
    assert_eq!(parity_ok, 10);
    assert_eq!(sessions_ok, 40);

    startup_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mean: f64 = startup_ms.iter().sum::<f64>() / startup_ms.len() as f64;
    let p95 = startup_ms[(0.95 * (startup_ms.len() as f64 - 1.0)).round() as usize];
    eprintln!(
        "V15 summary: parity={parity_ok}/10 sessions={sessions_ok}/40 \
         startup_ms{{min={:.0},mean={mean:.0},p95={p95:.0},max={:.0},n={}}}",
        startup_ms[0],
        startup_ms[startup_ms.len() - 1],
        startup_ms.len(),
    );
}
