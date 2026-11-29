//! Live-daemon coverage for [`DockerCliRuntime`].
//!
//! Ignored by default: they need a reachable Docker/Podman daemon and pull
//! (or already have) the configured image. Run with:
//!
//! ```bash
//! MM_CONTAINER_LIVE=1 cargo test -p mm-runtime-container --test live -- --ignored
//! ```
//!
//! The contract suite (`tests/contracts.rs`) and the matrix cells run without
//! a daemon via the fake runtime; these tests prove the real client drives a
//! real container.

use mm_runtime_container::{ContainerConfig, ContainerRuntime, DockerCliRuntime, ExecSpec};
use mm_runtime_environment::EnvironmentPath;

fn live_runtime() -> Option<DockerCliRuntime> {
    if std::env::var("MM_CONTAINER_LIVE").as_deref() != Ok("1") {
        return None;
    }
    let config = ContainerConfig::from_env();
    if config.validate().is_err() {
        return None;
    }
    // Fail fast when no daemon answers.
    let probe = std::process::Command::new(&config.binary)
        .args(["info"])
        .output();
    match probe {
        Ok(output) if output.status.success() => Some(DockerCliRuntime::new(config)),
        _ => None,
    }
}

fn exec(script: &str) -> ExecSpec {
    ExecSpec {
        script: script.into(),
        cwd: "/workspace".into(),
        env: Vec::new(),
        stdin: None,
        timeout_ms: 60_000,
    }
}

#[tokio::test]
#[ignore]
async fn live_lifecycle_round_trips() {
    let Some(runtime) = live_runtime() else {
        eprintln!("skipping: no live daemon (MM_CONTAINER_LIVE=1 and a reachable daemon required)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let id = runtime
        .create(&mm_runtime_container_client_spec(dir.path()))
        .await
        .expect("daemon must create the container");
    let out = runtime.exec(&id, &exec("echo live && pwd")).await.unwrap();
    assert_eq!(out.exit_status, 0);
    assert!(String::from_utf8_lossy(&out.stdout).contains("live"));
    runtime
        .write_file(
            &id,
            &EnvironmentPath::new("live.txt").unwrap(),
            b"live-data".as_ref(),
        )
        .await
        .unwrap();
    assert_eq!(
        runtime
            .read_file(&id, &EnvironmentPath::new("live.txt").unwrap())
            .await
            .unwrap(),
        b"live-data"
    );
    runtime.remove(&id).await.unwrap();
}

fn mm_runtime_container_client_spec(
    workspace: &std::path::Path,
) -> mm_runtime_container::ContainerSpec {
    mm_runtime_container::ContainerSpec {
        image: ContainerConfig::from_env().image,
        workspace_host: workspace.to_path_buf(),
        working_dir: "/workspace".into(),
        hostname: "metamind-live".into(),
        network_none: true,
        memory_bytes: 512 * 1024 * 1024,
    }
}
