//! V15 — the second backend runs the same transformations (S9).
//!
//! Ten small data transformations implemented twice (Python worker +
//! Node worker) over the same argv input; artifact (stdout) hashes must
//! match exactly. Registration resolves by language name; script failure
//! stays `Ok` with nonzero exit (NC16).

use std::sync::Arc;
use std::time::Duration;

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
    // Developer-machine fallbacks (the test-harness PATH is minimal).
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

/// (name, python source reading `sys.argv[1]`, node source reading
/// `process.argv[2]`, input).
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

fn sha(bytes: &[u8]) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn request(runtime: &str, source: &str, input: &str) -> RuntimeRequest {
    RuntimeRequest {
        runtime: RuntimeId::new(runtime),
        source: source.into(),
        filename: Some("parity".into()),
        args: vec![input.into()],
        cwd: ".".into(),
        env: vec![],
        timeout: Duration::from_secs(30),
        stdin: None,
        mode: ExecutionMode::Worker,
    }
}

#[tokio::test]
async fn ten_transformations_match_byte_for_byte() {
    let dir = tempfile::tempdir().expect("tempdir");
    let node = node_backend(dir.path());
    let python = python_backend(dir.path());
    assert!(
        node.health_check()
            .await
            .map(|health| health.healthy)
            .unwrap_or(false),
        "node binary must be present for the parity suite"
    );
    let cases = transformations();
    assert_eq!(cases.len(), 10);
    for (name, python_src, node_src, input) in cases {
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
        assert!(
            node_out.success(),
            "{name}: node failed: {:?}",
            String::from_utf8_lossy(&node_out.stderr)
        );
        assert!(python_out.success(), "{name}: python failed");
        assert_eq!(
            sha(&node_out.stdout),
            sha(&python_out.stdout),
            "{name}: artifact hash mismatch ({:?} vs {:?})",
            String::from_utf8_lossy(&node_out.stdout),
            String::from_utf8_lossy(&python_out.stdout),
        );
    }
}

#[tokio::test]
async fn registration_resolves_by_language_name() {
    let manager = RuntimeManager::new();
    NodeExecutionConfig::register_defaults(
        &manager,
        NodeExecutionConfig {
            workspace_root: std::env::temp_dir(),
            node_bin: "node".into(),
            runtime_version: "22.x".into(),
        },
    )
    .expect("register");
    for language in ["javascript", "js", "node"] {
        let backend = manager.resolve(language, None).expect("resolves");
        assert_eq!(backend.id().0, "node", "{language}");
    }
    assert!(
        manager.resolve("python", None).is_err(),
        "python not registered here"
    );
}

#[tokio::test]
async fn script_failure_is_ok_with_nonzero_exit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let node = node_backend(dir.path());
    let output = node
        .execute(
            request("node", "throw new Error('boom');", "x"),
            test_context(Arc::new(TestFs)),
        )
        .await
        .expect("infrastructure ok");
    assert!(!output.success());
    assert!(!output.diagnostics.is_empty(), "stack frame parsed");
    assert_eq!(output.diagnostics[0].kind, "exception");
}

#[tokio::test]
async fn missing_binary_is_typed_unavailable() {
    let backend = NodeBackend::new(NodeExecutionConfig {
        workspace_root: std::env::temp_dir(),
        node_bin: "node-binary-that-does-not-exist".into(),
        runtime_version: "22.x".into(),
    });
    let health = backend.health_check().await;
    assert!(matches!(
        health,
        Err(mm_runtime_manager::RuntimeError::Unavailable(_))
    ));
}
