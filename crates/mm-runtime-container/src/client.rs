//! The container operations a backend needs, behind one trait.
//!
//! [`ContainerRuntime`] is the only container-native surface: create one
//! long-lived container per environment, exec scripts in it, move files
//! through the shared workspace mount, and remove it. [`DockerCliRuntime`]
//! implements it over the `docker`/`podman` CLI; [`FakeContainerRuntime`]
//! emulates the lifecycle for daemon-less tests (command semantics come
//! from an embedded virtual shell — see its audit note).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use mm_runtime_environment::{
    EnvironmentError, EnvironmentPath, ExecutionRequest, RuntimeEnvironment,
};
use tokio_util::sync::CancellationToken;

use crate::config::ContainerConfig;

/// What to create: image, mount, network posture, identity.
#[derive(Debug, Clone)]
pub struct ContainerSpec {
    /// Guest image.
    pub image: String,
    /// Host workspace directory, mounted at the working directory.
    pub workspace_host: PathBuf,
    /// Working directory inside the container.
    pub working_dir: String,
    /// Hostname seed (virtual identity, not a credential).
    pub hostname: String,
    /// Always true in v1: every container gets `--network none`.
    pub network_none: bool,
    /// Memory cap in bytes applied via `--memory`/`--memory-swap`.
    pub memory_bytes: u64,
}

/// One script execution inside a live container.
#[derive(Debug, Clone)]
pub struct ExecSpec {
    /// Shell script (already scoped/pinned by the backend).
    pub script: String,
    /// Working directory inside the container.
    pub cwd: String,
    /// Environment delta for this execution.
    pub env: Vec<(String, String)>,
    /// Standard input.
    pub stdin: Option<String>,
    /// Timeout in milliseconds (tightened-only by the backend).
    pub timeout_ms: u64,
}

/// Raw output of one exec.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    /// Standard output bytes.
    pub stdout: Vec<u8>,
    /// Standard error bytes.
    pub stderr: Vec<u8>,
    /// Exit status.
    pub exit_status: i32,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

/// The container operations a backend needs. Backends never touch a daemon
/// (or a fake) except through this trait.
#[async_trait::async_trait]
pub trait ContainerRuntime: Send + Sync + std::fmt::Debug {
    /// Human-readable client label for audit notes (e.g. `"docker-cli"`).
    fn name(&self) -> &str;
    /// Whether this client provides real OS isolation. The fake returns
    /// false; the audit note then carries the test-only caveat.
    fn enforces_os_isolation(&self) -> bool;
    /// Audit fragment naming this client (binary/image or test-only note).
    fn audit(&self) -> String;
    /// Create one long-lived container; returns its id.
    async fn create(&self, spec: &ContainerSpec) -> Result<String, EnvironmentError>;
    /// Execute a script in a live container.
    async fn exec(&self, id: &str, spec: &ExecSpec) -> Result<ExecOutput, EnvironmentError>;
    /// Read a file through the shared workspace mount.
    async fn read_file(
        &self,
        id: &str,
        path: &EnvironmentPath,
    ) -> Result<Vec<u8>, EnvironmentError>;
    /// Write a file through the shared workspace mount.
    async fn write_file(
        &self,
        id: &str,
        path: &EnvironmentPath,
        content: &[u8],
    ) -> Result<(), EnvironmentError>;
    /// Remove the container (force).
    async fn remove(&self, id: &str) -> Result<(), EnvironmentError>;
}

/// v1 resource envelope, applied to every container.
const MEMORY_BYTES: u64 = 512 * 1024 * 1024;
const PIDS_LIMIT: &str = "256";
const CPUS: &str = "1.0";

/// [`ContainerRuntime`] over the Docker-compatible CLI via `tokio::process`.
///
/// No new dependencies, no daemon probing at boot: a missing daemon (or
/// binary) surfaces as a loud `Backend` error on the first `create`.
/// File operations go through the bind-mounted workspace on the host — the
/// same trust as the mount itself, never a second boundary.
#[derive(Debug)]
pub struct DockerCliRuntime {
    config: ContainerConfig,
    workspaces: Mutex<HashMap<String, PathBuf>>,
}

impl DockerCliRuntime {
    /// Drive `config.binary`/`config.image`.
    pub fn new(config: ContainerConfig) -> Self {
        Self {
            config,
            workspaces: Mutex::new(HashMap::new()),
        }
    }

    /// The exact `create` argv (unit-tested; deny-by-default is structural:
    /// `--network none` is unconditional — there is no flag to turn it off).
    pub fn create_argv(&self, spec: &ContainerSpec) -> Vec<String> {
        vec![
            "create".to_owned(),
            "--network".to_owned(),
            "none".to_owned(),
            "--memory".to_owned(),
            MEMORY_BYTES.to_string(),
            "--memory-swap".to_owned(),
            MEMORY_BYTES.to_string(),
            "--pids-limit".to_owned(),
            PIDS_LIMIT.to_owned(),
            "--cpus".to_owned(),
            CPUS.to_owned(),
            "-v".to_owned(),
            format!("{}:{}:rw", spec.workspace_host.display(), spec.working_dir),
            "-w".to_owned(),
            spec.working_dir.clone(),
            "--hostname".to_owned(),
            spec.hostname.clone(),
            spec.image.clone(),
            "sleep".to_owned(),
            "infinity".to_owned(),
        ]
    }
}

fn backend_error(context: &str, error: std::io::Error) -> EnvironmentError {
    EnvironmentError::Backend(format!("{context}: {error}"))
}

/// Drain a child pipe to EOF. A missing pipe yields empty output.
async fn drain_pipe(pipe: Option<impl tokio::io::AsyncRead + Unpin + Send>) -> Vec<u8> {
    use tokio::io::AsyncReadExt as _;
    let Some(mut pipe) = pipe else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let _ = pipe.read_to_end(&mut out).await;
    out
}

#[async_trait::async_trait]
impl ContainerRuntime for DockerCliRuntime {
    fn name(&self) -> &str {
        "docker-cli"
    }

    fn enforces_os_isolation(&self) -> bool {
        true
    }

    fn audit(&self) -> String {
        format!(
            "{} image {} (OS process isolation, mounted workspace, deny-by-default network)",
            self.config.binary, self.config.image
        )
    }

    async fn create(&self, spec: &ContainerSpec) -> Result<String, EnvironmentError> {
        if !spec.network_none {
            return Err(EnvironmentError::Unsupported(
                "container egress requires a reviewed network driver (Phase 7 follow-up)".into(),
            ));
        }
        std::fs::create_dir_all(&spec.workspace_host).map_err(|error| {
            EnvironmentError::Backend(format!(
                "cannot provision workspace {}: {error}",
                spec.workspace_host.display()
            ))
        })?;
        let argv = self.create_argv(spec);
        let output = tokio::process::Command::new(&self.config.binary)
            .args(&argv)
            .output()
            .await
            .map_err(|error| backend_error("container create failed to spawn", error))?;
        if !output.status.success() {
            return Err(EnvironmentError::Backend(format!(
                "container create failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if id.is_empty() {
            return Err(EnvironmentError::Backend(
                "container create returned no id".into(),
            ));
        }
        // Start the long-lived container.
        let output = tokio::process::Command::new(&self.config.binary)
            .args(["start", &id])
            .output()
            .await
            .map_err(|error| backend_error("container start failed to spawn", error))?;
        if !output.status.success() {
            let _ = tokio::process::Command::new(&self.config.binary)
                .args(["rm", "-f", &id])
                .output()
                .await;
            return Err(EnvironmentError::Backend(format!(
                "container start failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        self.workspaces
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id.clone(), spec.workspace_host.clone());
        Ok(id)
    }

    async fn exec(&self, id: &str, spec: &ExecSpec) -> Result<ExecOutput, EnvironmentError> {
        let mut argv = vec!["exec".to_owned(), "-w".to_owned(), spec.cwd.clone()];
        for (key, value) in &spec.env {
            argv.push("-e".to_owned());
            argv.push(format!("{key}={value}"));
        }
        argv.push(id.to_owned());
        argv.push("sh".to_owned());
        argv.push("-c".to_owned());
        argv.push(spec.script.clone());
        let started = Instant::now();
        let mut child = tokio::process::Command::new(&self.config.binary)
            .args(&argv)
            .stdin(if spec.stdin.is_some() {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| backend_error("container exec failed to spawn", error))?;
        if let Some(stdin_text) = spec.stdin.clone() {
            if let Some(mut stdin) = child.stdin.take() {
                use tokio::io::AsyncWriteExt as _;
                stdin
                    .write_all(stdin_text.as_bytes())
                    .await
                    .map_err(|error| backend_error("container exec stdin failed", error))?;
            }
        }
        // Drain both pipes concurrently so a chatty exec can never block on
        // a full pipe while the parent waits for exit.
        let stdout_task = tokio::spawn(drain_pipe(child.stdout.take()));
        let stderr_task = tokio::spawn(drain_pipe(child.stderr.take()));
        let timeout = tokio::time::Duration::from_millis(spec.timeout_ms);
        let status = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(result) => result.map_err(|error| backend_error("container exec failed", error))?,
            Err(_) => {
                // The exec may continue server-side; report honestly and let
                // the backend mark the run down, never claim a stop.
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(EnvironmentError::Backend(format!(
                    "container exec timed out after {}ms",
                    spec.timeout_ms
                )));
            }
        };
        let stdout = stdout_task
            .await
            .map_err(|error| backend_error("container exec stdout join failed", error.into()))?;
        let stderr = stderr_task
            .await
            .map_err(|error| backend_error("container exec stderr join failed", error.into()))?;
        Ok(ExecOutput {
            stdout,
            stderr,
            exit_status: status.code().unwrap_or(128),
            duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        })
    }

    async fn read_file(
        &self,
        id: &str,
        path: &EnvironmentPath,
    ) -> Result<Vec<u8>, EnvironmentError> {
        let root = self.workspace_for(id)?;
        let full = join_scoped(&root, path)?;
        std::fs::read(&full).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                EnvironmentError::NotFound(format!("no such file: {}", path.as_str()))
            } else {
                EnvironmentError::Backend(format!("cannot read {}: {error}", path.as_str()))
            }
        })
    }

    async fn write_file(
        &self,
        id: &str,
        path: &EnvironmentPath,
        content: &[u8],
    ) -> Result<(), EnvironmentError> {
        let root = self.workspace_for(id)?;
        let full = join_scoped(&root, path)?;
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                EnvironmentError::Backend(format!("cannot provision parent dir: {error}"))
            })?;
        }
        std::fs::write(&full, content).map_err(|error| {
            EnvironmentError::Backend(format!("cannot write {}: {error}", path.as_str()))
        })
    }

    async fn remove(&self, id: &str) -> Result<(), EnvironmentError> {
        let output = tokio::process::Command::new(&self.config.binary)
            .args(["rm", "-f", id])
            .output()
            .await
            .map_err(|error| backend_error("container rm failed to spawn", error))?;
        self.workspaces
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        if !output.status.success() {
            return Err(EnvironmentError::Backend(format!(
                "container rm failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }
}

impl DockerCliRuntime {
    fn workspace_for(&self, id: &str) -> Result<PathBuf, EnvironmentError> {
        self.workspaces
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| EnvironmentError::NotFound(format!("no such container: {id}")))
    }
}

/// Join a scoped environment path under a host workspace root.
///
/// The lexical check rejects `..` escapes before touching the filesystem;
/// the mount confines everything else.
fn join_scoped(root: &Path, path: &EnvironmentPath) -> Result<PathBuf, EnvironmentError> {
    let mut full = root.to_path_buf();
    for component in Path::new(path.as_str()).components() {
        use std::path::Component as C;
        match component {
            C::Normal(part) => full.push(part),
            C::CurDir => {}
            _ => {
                return Err(EnvironmentError::InvalidPath(format!(
                    "path escapes the workspace: {}",
                    path.as_str()
                )));
            }
        }
    }
    Ok(full)
}

/// Recorded lifecycle calls for assertions.
#[derive(Debug, Default)]
struct FakeCalls {
    images: Vec<String>,
    execs: Vec<String>,
    removed: Vec<String>,
    network_none: Vec<bool>,
}

/// [`ContainerRuntime`] for daemon-less tests: emulates create/exec/remove
/// and workspace bookkeeping while delegating command semantics to an
/// embedded virtual shell.
///
/// The audit note states this outright, and `enforces_os_isolation()`
/// returns false. Matrix cells using this fake prove registry routing, the
/// backend translation, and the coordinator contract — never OS isolation.
#[derive(Debug)]
pub struct FakeContainerRuntime {
    shell: mm_runtime_bashkit::BashkitEnvironment,
    handles: Mutex<HashMap<String, mm_runtime_environment::EnvironmentHandle>>,
    calls: Mutex<FakeCalls>,
}

impl FakeContainerRuntime {
    /// A fake with an empty embedded shell.
    pub fn new() -> Self {
        Self {
            shell: mm_runtime_bashkit::BashkitEnvironment::new(),
            handles: Mutex::new(HashMap::new()),
            calls: Mutex::new(FakeCalls::default()),
        }
    }

    /// How many containers were created (test hook).
    pub fn created_count(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .images
            .len()
    }

    /// Images requested per create, in order (test hook).
    pub fn created_images(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .images
            .clone()
    }

    /// How many execs ran (test hook).
    pub fn exec_count(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .execs
            .len()
    }

    /// How many containers were removed (test hook).
    pub fn removed_count(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .removed
            .len()
    }

    /// Whether every create requested no network (test hook).
    pub fn all_network_none(&self) -> bool {
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .network_none
            .iter()
            .all(|none| *none)
    }
}

impl Default for FakeContainerRuntime {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for FakeContainerRuntime {
    fn name(&self) -> &str {
        "fake-test"
    }

    fn enforces_os_isolation(&self) -> bool {
        false
    }

    fn audit(&self) -> String {
        "fake-test-client: lifecycle emulated, command semantics via an embedded virtual shell \
         (test-only — no OS isolation)"
            .into()
    }

    async fn create(&self, spec: &ContainerSpec) -> Result<String, EnvironmentError> {
        let id = format!("fake-{}", self.created_count());
        let config = mm_runtime_environment::EnvironmentConfig {
            backend: "bashkit".into(),
            profile: "hardened".into(),
            retention: mm_runtime_environment::RetentionPolicy::Ephemeral,
            limits: mm_runtime_environment::ResourceLimits::default(),
            network: mm_runtime_environment::NetworkPolicy::deny(),
            filesystem: mm_runtime_environment::FilesystemPolicy::default(),
            working_dir: "/workspace".into(),
            identity: "fake-container".into(),
            tenant: "t".into(),
            project: "p".into(),
        };
        let handle = self.shell.start(config).await?;
        self.handles
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id.clone(), handle);
        let mut calls = self.calls.lock().unwrap_or_else(|error| error.into_inner());
        calls.network_none.push(spec.network_none);
        calls.images.push(spec.image.clone());
        Ok(id)
    }

    async fn exec(&self, id: &str, spec: &ExecSpec) -> Result<ExecOutput, EnvironmentError> {
        let handle = self
            .handles
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| EnvironmentError::NotFound(format!("no such container: {id}")))?;
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .execs
            .push(spec.script.clone());
        let request = ExecutionRequest {
            command: spec.script.clone(),
            cwd: None,
            env_delta: spec.env.iter().cloned().collect(),
            stdin: spec.stdin.clone(),
            timeout_ms: Some(spec.timeout_ms),
            output_limit_bytes: None,
            idempotency_key: format!("fake:{id}"),
        };
        let started = Instant::now();
        let result = self
            .shell
            .execute(&handle, request, CancellationToken::new())
            .await?;
        Ok(ExecOutput {
            stdout: result.stdout.into_bytes(),
            stderr: result.stderr.into_bytes(),
            exit_status: result.exit_status,
            duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        })
    }

    async fn read_file(
        &self,
        id: &str,
        path: &EnvironmentPath,
    ) -> Result<Vec<u8>, EnvironmentError> {
        let handle = self
            .handles
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| EnvironmentError::NotFound(format!("no such container: {id}")))?;
        Ok(self.shell.read_file(&handle, path).await?.bytes)
    }

    async fn write_file(
        &self,
        id: &str,
        path: &EnvironmentPath,
        content: &[u8],
    ) -> Result<(), EnvironmentError> {
        let handle = self
            .handles
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| EnvironmentError::NotFound(format!("no such container: {id}")))?;
        self.shell
            .write_file(
                &handle,
                path,
                mm_runtime_environment::FileContent {
                    bytes: content.to_vec(),
                    media_type: "application/octet-stream".into(),
                },
            )
            .await
    }

    async fn remove(&self, id: &str) -> Result<(), EnvironmentError> {
        let handle = self
            .handles
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id)
            .ok_or_else(|| EnvironmentError::NotFound(format!("no such container: {id}")))?;
        self.shell.stop(handle).await?;
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .removed
            .push(id.to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ContainerSpec {
        ContainerSpec {
            image: "debian:stable-slim".into(),
            workspace_host: PathBuf::from("/tmp/ws"),
            working_dir: "/workspace".into(),
            hostname: "metamind".into(),
            network_none: true,
            memory_bytes: MEMORY_BYTES,
        }
    }

    #[test]
    fn create_argv_is_deny_by_default() {
        let runtime = DockerCliRuntime::new(ContainerConfig::default());
        let argv = runtime.create_argv(&spec());
        // Deny-by-default is structural: --network none is always present.
        let network = argv.iter().position(|arg| arg == "--network").unwrap();
        assert_eq!(argv[network + 1], "none");
        assert!(argv
            .windows(2)
            .any(|pair| pair[0] == "-v" && pair[1] == "/tmp/ws:/workspace:rw"));
        assert!(argv.contains(&MEMORY_BYTES.to_string()));
        assert_eq!(argv.last().map(String::as_str), Some("infinity"));
    }

    #[test]
    fn fake_reports_no_os_isolation() {
        let fake = FakeContainerRuntime::new();
        assert!(!fake.enforces_os_isolation());
        assert!(fake.audit().contains("test-only"));
    }

    #[tokio::test]
    async fn fake_lifecycle_round_trips() {
        let fake = FakeContainerRuntime::new();
        let id = fake.create(&spec()).await.unwrap();
        let out = fake
            .exec(
                &id,
                &ExecSpec {
                    script: "echo hi".into(),
                    cwd: "/workspace".into(),
                    env: Vec::new(),
                    stdin: None,
                    timeout_ms: 30_000,
                },
            )
            .await
            .unwrap();
        assert_eq!(out.exit_status, 0);
        assert!(String::from_utf8_lossy(&out.stdout).contains("hi"));
        fake.write_file(
            &id,
            &EnvironmentPath::new("a.txt").unwrap(),
            b"data".as_ref(),
        )
        .await
        .unwrap();
        assert_eq!(
            fake.read_file(&id, &EnvironmentPath::new("a.txt").unwrap())
                .await
                .unwrap(),
            b"data"
        );
        fake.remove(&id).await.unwrap();
        assert_eq!(fake.created_count(), 1);
        assert_eq!(fake.exec_count(), 1);
        assert_eq!(fake.removed_count(), 1);
        assert!(fake.all_network_none());
        assert!(fake
            .exec(
                &id,
                &ExecSpec {
                    script: "echo late".into(),
                    cwd: "/workspace".into(),
                    env: Vec::new(),
                    stdin: None,
                    timeout_ms: 30_000,
                }
            )
            .await
            .is_err());
    }
}
