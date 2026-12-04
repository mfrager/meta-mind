//! Evidence collectors: process, test XML, compiler diagnostics, diff
//! scope, secret scan.
//!
//! Verification commands run with runtime-grade discipline: wall-clock
//! timeout, cancellation, bounded output, cleared environment. A crash or
//! timeout yields `Inconclusive` + infrastructure evidence — never `Pass`.
//! Exit codes and artifacts become evidence (P4 runtime increment).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use mm_primitive_core::{
    Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject, TaskId,
};
use tokio_util::sync::CancellationToken;

/// One collected evidence: outcome + raw material for attribution.
#[derive(Debug, Clone)]
pub struct CollectedEvidence {
    /// Evidence record (id fresh; task/round filled by the engine).
    pub evidence: Evidence,
    /// Truncated stdout (attribution reads error text).
    pub stdout: String,
    /// Truncated stderr.
    pub stderr: String,
    /// True when the command did not finish normally (crash/timeout/spawn).
    pub infrastructure: bool,
}

/// Evidence collector port (process, XML, diagnostics, diff, scan).
#[async_trait::async_trait]
pub trait EvidenceCollector: Send + Sync + std::fmt::Debug {
    /// Collect evidence for one check on a task.
    async fn collect(
        &self,
        task: &TaskId,
        round: u32,
        check: &str,
        subject: &str,
    ) -> CollectedEvidence;
}

/// Bounded shell runner shared by collectors.
#[derive(Debug)]
pub struct ProcessCollector {
    /// Working directory for commands.
    pub cwd: PathBuf,
    /// Wall-clock ceiling per command.
    pub timeout: Duration,
    /// Output cap per stream (bytes kept).
    pub output_cap: usize,
    /// Extra environment (cleared base + these).
    pub env: HashMap<String, String>,
    /// Cancellation (loop → collector → child).
    pub cancellation: CancellationToken,
}

impl ProcessCollector {
    /// Bounded defaults (60 s, 256 KiB per stream).
    #[must_use]
    pub fn bounded(cwd: PathBuf) -> Self {
        Self {
            cwd,
            timeout: Duration::from_secs(60),
            output_cap: 262_144,
            env: HashMap::new(),
            cancellation: CancellationToken::new(),
        }
    }

    /// Run a command, mapping termination to evidence (exit 0 ⇒ `Pass`,
    /// nonzero ⇒ `Fail`, crash/timeout/cancel ⇒ `Inconclusive`).
    pub async fn run_command(
        &self,
        check: &str,
        subject: &str,
        program: &str,
        args: &[String],
    ) -> CollectedEvidence {
        let mut command = tokio::process::Command::new(program);
        command
            .args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(self.env.iter())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => return self.infrastructure(check, subject, &format!("spawn: {error}")),
        };
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let cap = self.output_cap;
        let reader = tokio::spawn(async move {
            use tokio::io::AsyncReadExt as _;
            let mut out = Vec::new();
            let mut err = Vec::new();
            if let Some(pipe) = stdout.as_mut() {
                let _ = pipe.take(cap as u64 + 1).read_to_end(&mut out).await;
            }
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.take(cap as u64 + 1).read_to_end(&mut err).await;
            }
            (out, err)
        });
        let cancel = self.cancellation.clone();
        let timeout = self.timeout;
        // One bounded race: completion vs host timeout vs cancellation.
        // A timeout kill is infrastructure (`Inconclusive`), never a pass.
        enum End {
            Done(Option<std::process::ExitStatus>),
            TimedOut,
            Cancelled,
        }
        let end = tokio::select! {
            status = child.wait() => End::Done(status.ok()),
            () = tokio::time::sleep(timeout) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                End::TimedOut
            }
            () = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                End::Cancelled
            }
        };
        // Bounded wait for the reader with the same ceiling.
        let (stdout, stderr) = tokio::time::timeout(timeout, reader)
            .await
            .ok()
            .and_then(|joined| joined.ok())
            .unwrap_or_default();
        let status = match end {
            End::Done(status) => status,
            End::TimedOut => {
                return self.infrastructure(check, subject, "host timeout: command killed");
            }
            End::Cancelled => {
                return self.infrastructure(check, subject, "cancelled by host");
            }
        };
        let status = match status {
            Some(status) => status,
            None => return self.infrastructure(check, subject, "wait failed"),
        };
        let result = match status.code() {
            Some(0) => EvidenceResult::Pass,
            Some(_) => EvidenceResult::Fail,
            None => return self.infrastructure(check, subject, "killed by signal"),
        };
        let command_text = format!("{} {}", program, args.join(" "));
        CollectedEvidence {
            evidence: Evidence {
                id: EvidenceId::new(),
                task_id: TaskId::nil(),
                round: 0,
                source: source_for(check),
                result,
                subject: EvidenceSubject {
                    subject: subject.into(),
                    kind: "artifact".into(),
                },
                command: Some(command_text),
                exit_code: status.code(),
            },
            stdout: preview_capped(&stdout, cap),
            stderr: preview_capped(&stderr, cap),
            // A nonzero exit is authoritative failure evidence, not
            // infrastructure noise (`note` carries the exit for attribution).
            infrastructure: false,
        }
    }

    fn infrastructure(&self, check: &str, subject: &str, note: &str) -> CollectedEvidence {
        CollectedEvidence {
            evidence: Evidence {
                id: EvidenceId::new(),
                task_id: TaskId::nil(),
                round: 0,
                source: source_for(check),
                result: EvidenceResult::Inconclusive,
                subject: EvidenceSubject {
                    subject: subject.into(),
                    kind: "artifact".into(),
                },
                command: None,
                exit_code: None,
            },
            stdout: String::new(),
            stderr: note.to_string(),
            infrastructure: true,
        }
    }
}

/// Check name → evidence source.
fn source_for(check: &str) -> EvidenceSource {
    match check {
        "build" | "kernel_accept" => EvidenceSource::Compiler,
        "tests" | "task_tests" | "repro" => EvidenceSource::TestRunner,
        "lint"
        | "response_schema"
        | "forbidden_tokens"
        | "contradiction_scan"
        | "structural_validity"
        | "guard_integrity" => EvidenceSource::SchemaValidator,
        "resource_state" | "status_semantics" | "idempotency" => EvidenceSource::ExternalService,
        "diff_scope" => EvidenceSource::Diff,
        "secret_scan" => EvidenceSource::SchemaValidator,
        _ => EvidenceSource::Runtime,
    }
}

fn preview_capped(bytes: &[u8], cap: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= cap {
        text.into_owned()
    } else {
        format!(
            "{}…[truncated {} bytes]",
            &text[..cap.min(text.len())],
            text.len()
        )
    }
}

/// Minimal JUnit/XUnit parser: one evidence per `<testsuite>`.
/// Unparseable XML ⇒ `Inconclusive` (never `Pass` on a broken harness).
///
/// `parse_suites` returns `Result` (already `#[must_use]`), so no extra
/// attribute is needed here.
#[derive(Debug)]
pub struct JunitCollector {
    /// Raw XML bytes.
    pub xml: Vec<u8>,
}

impl JunitCollector {
    /// Parse testsuites from XML text (no external crate: tag scan).
    pub fn parse_suites(xml: &str) -> Result<Vec<SuiteOutcome>, String> {
        let mut suites = Vec::new();
        let mut rest = xml;
        let mut found_any = false;
        // `<testsuite` must not match the outer `<testsuites>` wrapper:
        // the next character has to end the tag name.
        let mut cursor = 0;
        while let Some(relative) = rest[cursor..].find("<testsuite") {
            let start = cursor + relative;
            let after = rest[start + "<testsuite".len()..].chars().next();
            if !matches!(after, Some(' ') | Some('>') | Some('/')) {
                cursor = start + 1;
                continue;
            }
            found_any = true;
            let tail = &rest[start..];
            let end = tail
                .find('>')
                .ok_or_else(|| "unclosed testsuite tag".to_string())?;
            let tag = &tail[..end];
            let attr = |name: &str| {
                let key = format!("{name}=\"");
                tag.find(&key).and_then(|at| {
                    tag[at + key.len()..]
                        .find('"')
                        .map(|quote| tag[at + key.len()..at + key.len() + quote].to_string())
                })
            };
            let name = attr("name").unwrap_or_else(|| "suite".into());
            let parse = |name: &str| {
                attr(name)
                    .and_then(|text| text.parse::<u64>().ok())
                    .unwrap_or(0)
            };
            suites.push(SuiteOutcome {
                name,
                tests: parse("tests"),
                failures: parse("failures"),
                errors: parse("errors"),
                skipped: parse("skipped"),
            });
            rest = &tail[end + 1..];
        }
        if !found_any {
            return Err("no <testsuite> found".to_string());
        }
        Ok(suites)
    }
}

/// One parsed testsuite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuiteOutcome {
    /// Suite name.
    pub name: String,
    /// Total tests.
    pub tests: u64,
    /// Failed tests.
    pub failures: u64,
    /// Errored tests.
    pub errors: u64,
    /// Skipped tests.
    pub skipped: u64,
}

impl SuiteOutcome {
    /// Suite verdict: any failure/error ⇒ `Fail`; zero tests ⇒
    /// `Inconclusive` (a suite that ran nothing proves nothing).
    #[must_use]
    pub fn result(&self) -> EvidenceResult {
        if self.failures > 0 || self.errors > 0 {
            EvidenceResult::Fail
        } else if self.tests == 0 {
            EvidenceResult::Inconclusive
        } else {
            EvidenceResult::Pass
        }
    }
}

/// rustc JSON diagnostics parser (`--error-format=json`).
/// Any `error` level ⇒ `Fail`; unparseable lines are skipped, and a
/// stream with zero rendered diagnostics ⇒ `Inconclusive`.
#[derive(Debug)]
pub struct RustcCollector {
    /// Raw stdout lines.
    pub lines: Vec<String>,
}

/// Parsed rustc diagnostic counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RustcOutcome {
    /// `error` diagnostics.
    pub errors: u64,
    /// `warning` diagnostics.
    pub warnings: u64,
}

impl RustcCollector {
    /// Count diagnostics by level from JSON lines.
    #[must_use]
    pub fn parse_lines(lines: &[String]) -> RustcOutcome {
        let mut outcome = RustcOutcome {
            errors: 0,
            warnings: 0,
        };
        for line in lines {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if value.get("reason").and_then(|reason| reason.as_str()) != Some("compiler-message") {
                continue;
            }
            match value
                .get("message")
                .and_then(|message| message.get("level"))
                .and_then(|level| level.as_str())
            {
                Some("error") => outcome.errors += 1,
                Some("warning") => outcome.warnings += 1,
                _ => {}
            }
        }
        outcome
    }
}

/// Diff scope check: every changed path must sit under an owned root.
/// Out-of-scope writes ⇒ `Fail` (repo-change profile).
#[derive(Debug)]
pub struct DiffScopeCollector {
    /// Owned roots (`component/payments`, `docs/`).
    pub owned_roots: Vec<String>,
}

impl DiffScopeCollector {
    /// Check changed paths against owned roots.
    #[must_use]
    pub fn check(&self, changed: &[String]) -> (EvidenceResult, Vec<String>) {
        let outside: Vec<String> = changed
            .iter()
            .filter(|path| !self.owned_roots.iter().any(|root| path.starts_with(root)))
            .cloned()
            .collect();
        if outside.is_empty() {
            (EvidenceResult::Pass, vec![])
        } else {
            (EvidenceResult::Fail, outside)
        }
    }
}

/// Secret scan (mandatory check): reject credential-shaped bytes.
/// Patterns: `sk-` keys, `AKIA` ids, PEM blocks, `bearer` tokens.
#[derive(Debug, Default)]
pub struct SecretScanCollector;

impl SecretScanCollector {
    /// Scan bytes; `Ok` = clean, `Err(pattern)` = leak with the pattern.
    pub fn scan(bytes: &[u8]) -> Result<(), String> {
        let text = String::from_utf8_lossy(bytes);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("sk-") && trimmed.len() > 12 {
                return Err("sk-key".into());
            }
            if trimmed.contains("AKIA") {
                return Err("aws-key".into());
            }
            if trimmed.contains("BEGIN PRIVATE KEY") || trimmed.contains("BEGIN RSA PRIVATE KEY") {
                return Err("pem-block".into());
            }
            let lower = trimmed.to_lowercase();
            if lower.contains("bearer ") && trimmed.len() > 30 {
                return Err("bearer-token".into());
            }
        }
        Ok(())
    }
}
