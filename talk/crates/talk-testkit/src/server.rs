//! Start and stop the real `talkd` binary on an ephemeral loopback port.

use std::fs::File;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http;
use crate::store::TempStore;

/// A live `talkd` process over a temporary store.
pub struct TestServer {
    child: Option<Child>,
    base_url: String,
    store: TempStore,
    log_path: PathBuf,
    stopped: bool,
}

impl TestServer {
    /// Start a server with a fresh temporary store and the default configuration.
    #[must_use]
    pub fn start(llm_url: &str) -> Self {
        Self::start_with_store(TempStore::new(), llm_url)
    }

    /// Start a server over an existing temporary store (restart or reopen).
    #[must_use]
    pub fn start_with_store(store: TempStore, llm_url: &str) -> Self {
        Self::start_inner(store, llm_url, None)
    }

    /// Start a server that reads its API key from `env_name` with value `secret`.
    #[must_use]
    pub fn start_with_api_key(llm_url: &str, env_name: &str, secret: &str) -> Self {
        Self::start_inner(TempStore::new(), llm_url, Some((env_name, secret)))
    }

    fn start_inner(store: TempStore, llm_url: &str, api_key: Option<(&str, &str)>) -> Self {
        let talkd = find_talkd_binary();
        let port = free_loopback_port();
        let base_url = format!("http://127.0.0.1:{port}");
        if let Some(parent) = store.ccr_path().parent() {
            std::fs::create_dir_all(parent).expect("create ccr dir");
        }
        let config_path = write_config(
            &store,
            llm_url,
            port,
            api_key.map(|(env_name, _)| env_name),
        );
        let log_path = store.log_path();
        let log_file = File::create(&log_path).expect("create talkd log");
        let log_err = log_file.try_clone().expect("clone talkd log handle");
        let mut command = Command::new(&talkd);
        command
            .arg("--config")
            .arg(&config_path)
            .current_dir(repo_root())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err));
        if let Some((env_name, secret)) = api_key {
            command.env(env_name, secret);
        }
        let child = command
            .spawn()
            .unwrap_or_else(|error| {
                panic!("cannot start talkd at {}: {error}", talkd.display())
            });
        let mut server = Self {
            child: Some(child),
            base_url,
            store,
            log_path,
            stopped: false,
        };
        server.wait_healthy();
        server
    }

    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    #[must_use]
    pub fn store(&self) -> &TempStore {
        &self.store
    }

    #[must_use]
    pub fn log(&self) -> String {
        std::fs::read_to_string(&self.log_path).unwrap_or_default()
    }

    #[must_use]
    pub fn healthz(&self) -> Value {
        let response = http::healthz(&self.base_url);
        assert_eq!(
            response.status,
            200,
            "healthz failed: {}",
            response.body
        );
        response.json()
    }

    /// Stop the server gracefully with SIGTERM and keep the temporary store
    /// for a restart test.
    pub fn stop(mut self) -> TempStore {
        self.terminate();
        self.store.clone()
    }

    fn terminate(&mut self) {
        if self.stopped {
            return;
        }
        if let Some(child) = self.child.as_mut() {
            let pid = child.id().to_string();
            let _ = Command::new("kill")
                .arg("-TERM")
                .arg(&pid)
                .status();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    _ if Instant::now() >= deadline => break,
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }
        self.kill();
    }

    fn wait_healthy(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Some(child) = self.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    panic!(
                        "talkd exited early with {status}:\n{}",
                        self.log()
                    );
                }
            }
            if let Some(response) = http::try_get(&self.base_url, "/healthz") {
                if response.status == 200 {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.kill();
        panic!("talkd did not become healthy:\n{}", self.log());
    }

    fn kill(&mut self) {
        if self.stopped {
            return;
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.stopped = true;
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.kill();
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

fn find_talkd_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("TALKD_BIN") {
        let path = PathBuf::from(path);
        if path.exists() {
            return path;
        }
        panic!("TALKD_BIN points to a missing file: {}", path.display());
    }
    let candidates = [
        repo_root().join("target/debug/talkd"),
        repo_root().join("target/release/talkd"),
    ];
    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }
    panic!(
        "missing talkd binary; build it first (cargo build -p talkd) or set TALKD_BIN. Tried: {:?}",
        candidates
    );
}

fn free_loopback_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("ephemeral local addr").port()
}

fn write_config(
    store: &TempStore,
    llm_url: &str,
    port: u16,
    api_key_env: Option<&str>,
) -> PathBuf {
    let raw = std::fs::read_to_string(repo_root().join("config/talk.toml"))
        .expect("read repository config/talk.toml");
    let prompt = repo_root().join("talk/prompts/system.md");
    let graph = store.graph_path();
    let ccr = store.ccr_path();
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("bind =") {
            lines.push("bind = \"127.0.0.1\"".to_string());
        } else if trimmed.starts_with("port =") {
            lines.push(format!("port = {port}"));
        } else if trimmed.starts_with("host =") {
            lines.push(format!("host = \"{llm_url}\""));
        } else if trimmed == "cache_ip = true" {
            lines.push("cache_ip = false".to_string());
        } else if trimmed.starts_with("graph_path =") {
            lines.push(format!("graph_path = \"{}\"", graph.display()));
        } else if trimmed.starts_with("ccr_path =") {
            lines.push(format!("ccr_path = \"{}\"", ccr.display()));
        } else if trimmed == "api_key_env = \"\"" {
            if let Some(name) = api_key_env {
                lines.push(format!("api_key_env = \"{name}\""));
            } else {
                lines.push(line.to_string());
            }
        } else if trimmed.starts_with("path = \"talk/prompts/system.md\"") {
            lines.push(format!("path = \"{}\"", prompt.display()));
        } else {
            lines.push(line.to_string());
        }
    }
    let text = lines.join("\n") + "\n";
    let path = store.config_path();
    std::fs::write(&path, text).expect("write test config");
    path
}
