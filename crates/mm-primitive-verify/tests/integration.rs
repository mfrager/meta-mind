//! Integration: real commands through the collector, attribution,
//! mandatory policy, cancellation, and evidence parity.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use mm_primitive_core::{EvidenceResult, PrimitiveId, TaskId, Verdict};
use mm_primitive_verify::{
    collectors::SecretScanCollector, EvidenceStore, ProcessCollector, Profile, VerificationEngine,
    VerifyConfig, VerifyInput,
};

fn process(program: &str, args: &[&str]) -> mm_primitive_verify::CollectedEvidence {
    let collector = ProcessCollector::bounded(std::env::temp_dir());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let subject = format!("run {program}");
    runtime.block_on(collector.run_command("tests", &subject, program, &owned))
}

#[test]
fn broken_test_fails_naming_the_component() {
    let task = TaskId::new();
    let component = "component:payments";
    // A failing test whose stderr names the component artifact.
    let collected = process(
        "sh",
        &[
            "-c",
            &format!("echo '{component} assertion failed' >&2; exit 1"),
        ],
    );
    assert_eq!(collected.evidence.result, EvidenceResult::Fail);
    assert!(!collected.infrastructure);
    assert!(collected.stderr.contains(component));

    let mut artifacts = HashMap::new();
    artifacts.insert(component.into(), "sha256:payments-v1".into());
    let mut producers = HashMap::new();
    let producer = PrimitiveId::new();
    producers.insert(component.into(), producer);
    let mut evidence = vec![{
        let mut record = collected.evidence.clone();
        record.task_id = task;
        record.round = 1;
        record.subject.subject = "tests".into();
        record
    }];
    // Satisfy the other required checks + mandatory scan.
    for check in ["build", "lint", "repro", "diff_scope", "secret_scan"] {
        let (record, subject, hash) = common::check_evidence(&task, check, EvidenceResult::Pass);
        evidence.push(record);
        artifacts.insert(subject, hash);
    }
    let (_, report) = common::verify_round_full(
        &task,
        Profile::Software,
        evidence,
        artifacts,
        producers,
        vec![],
    );
    assert_eq!(report.core.verdict, Verdict::Fail);
    let direct = report
        .observed
        .iter()
        .find(|failure| failure.criterion == "tests")
        .expect("tests failure observed");
    assert_eq!(direct.certainty, mm_primitive_verify::Certainty::Direct);
    assert_eq!(direct.producer, Some(producer));
    assert!(report
        .core
        .implicated
        .iter()
        .any(|implicated| implicated.certainty == "direct"));
}

#[test]
fn fixture_with_no_tests_is_inconclusive() {
    let task = TaskId::new();
    // Only the build lands; tests never ran.
    let (record, subject, hash) = common::check_evidence(&task, "build", EvidenceResult::Pass);
    let mut artifacts = HashMap::new();
    artifacts.insert(subject, hash);
    let (record_scan, subject_scan, hash_scan) =
        common::check_evidence(&task, "secret_scan", EvidenceResult::Pass);
    artifacts.insert(subject_scan, hash_scan);
    let (_, report) = common::verify_round(
        &task,
        Profile::Software,
        vec![record, record_scan],
        artifacts,
    );
    assert_eq!(
        report.core.verdict,
        Verdict::Inconclusive,
        "missing tests cannot pass"
    );
}

#[test]
fn same_command_twice_is_evidence_parity() {
    let first = process("sh", &["-c", "echo parity; exit 3"]);
    let second = process("sh", &["-c", "echo parity; exit 3"]);
    for collected in [&first, &second] {
        assert_eq!(collected.evidence.result, EvidenceResult::Fail);
        assert_eq!(collected.evidence.exit_code, Some(3));
    }
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stderr, second.stderr);
    assert_eq!(first.evidence.command, second.evidence.command);
}

#[test]
fn cancellation_terminates_by_the_host_deadline() {
    use std::time::{Duration, Instant};
    use tokio_util::sync::CancellationToken;
    let token = CancellationToken::new();
    let collector = ProcessCollector {
        cwd: std::env::temp_dir(),
        timeout: Duration::from_secs(60),
        output_cap: 64 * 1024,
        env: HashMap::new(),
        cancellation: token.clone(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    let started = Instant::now();
    let outcome = runtime.block_on(async {
        let handle = tokio::spawn(async move {
            collector
                .run_command("tests", "sleep", "sleep", &["30".to_string()])
                .await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        token.cancel();
        handle.await.expect("join")
    });
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "host deadline respected"
    );
    assert_eq!(outcome.evidence.result, EvidenceResult::Inconclusive);
    assert!(
        outcome.infrastructure,
        "cancelled runs are infrastructure, not evidence"
    );
}

#[test]
fn model_skip_request_is_recorded_and_ignored() {
    let task = TaskId::new();
    let (evidence, artifacts) = common::passing_set(&task, Profile::Software);
    let (store, report) = common::verify_round_full(
        &task,
        Profile::Software,
        evidence,
        artifacts,
        HashMap::new(),
        vec!["secret_scan".into(), "tests".into()],
    );
    // Evidence for every check is present, so the verdict still passes —
    // but the attempt is on the audit trail (O13).
    assert_eq!(report.core.verdict, Verdict::Pass);
    let events = store.events_for_task(&task);
    assert!(
        events
            .iter()
            .any(|event| event.starts_with("mandatory_override_attempted")),
        "override attempt audited, got {events:?}"
    );
}

#[tokio::test]
async fn runtime_backend_output_becomes_evidence() {
    use mm_runtime_manager::{
        mock::{MockBehavior, MockRuntime},
        RuntimeBackend, RuntimeContext, RuntimeLimits, RuntimeManager, RuntimeRequest,
    };
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    // Verification commands run through the runtime: exit codes and
    // artifacts become evidence (P4 runtime increment).
    fn runtime_evidence(
        _check: &str,
        subject: &str,
        output: &mm_runtime_manager::RuntimeOutput,
    ) -> mm_primitive_verify::CollectedEvidence {
        let result = if output.exit_code == 0 {
            EvidenceResult::Pass
        } else {
            EvidenceResult::Fail
        };
        mm_primitive_verify::CollectedEvidence {
            evidence: mm_primitive_core::Evidence {
                id: mm_primitive_core::EvidenceId::new(),
                task_id: TaskId::nil(),
                round: 0,
                source: mm_primitive_core::EvidenceSource::Runtime,
                result,
                subject: mm_primitive_core::EvidenceSubject {
                    subject: subject.into(),
                    kind: "artifact".into(),
                },
                command: Some("runtime exec".into()),
                exit_code: Some(output.exit_code),
            },
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            infrastructure: false,
        }
    }

    let manager = RuntimeManager::new();
    let backend = Arc::new(MockRuntime::new(
        "mock-verify",
        vec!["mock".into()],
        "0.1.0",
    ));
    backend.push_behavior(MockBehavior::Succeed {
        stdout: b"ok".to_vec(),
        stderr: vec![],
        exit_code: 1,
    });
    manager.register(backend.clone()).expect("register");
    manager.set_default("mock", backend.id()).expect("default");
    let resolved = manager.resolve("mock", None).expect("resolve");
    let output = resolved
        .execute(
            RuntimeRequest {
                runtime: backend.id(),
                source: "verify script".into(),
                filename: None,
                args: vec![],
                cwd: ".".into(),
                env: vec![],
                timeout: std::time::Duration::from_secs(30),
                stdin: None,
                mode: mm_runtime_manager::ExecutionMode::Worker,
            },
            RuntimeContext {
                filesystem: Arc::new(TestFs),
                cancellation: CancellationToken::new(),
                limits: RuntimeLimits::default(),
                execution_id: "exec-1".into(),
            },
        )
        .await
        .expect("mock executes");
    let collected = runtime_evidence("tests", "component:payments", &output);
    assert_eq!(collected.evidence.result, EvidenceResult::Fail);
    assert_eq!(collected.evidence.exit_code, Some(1));
    assert!(
        !collected.infrastructure,
        "clean failure is evidence, not infra"
    );
    assert_eq!(
        backend.recorded().len(),
        1,
        "command went through the runtime"
    );
}

#[derive(Debug)]
struct TestFs;
#[async_trait::async_trait]
impl mm_runtime_manager::RuntimeFilesystem for TestFs {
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

#[test]
fn secret_leak_in_output_fails_the_round() {
    let task = TaskId::new();
    // Even a passing command fails when its output carries a key (O13).
    let collected = process("sh", &["-c", "echo 'sk-live-abc123xyz'; exit 0"]);
    assert_eq!(collected.evidence.result, EvidenceResult::Pass);
    let blob = format!("{}\n{}", collected.stdout, collected.stderr);
    assert_eq!(
        SecretScanCollector::scan(blob.as_bytes()),
        Err("sk-key".into())
    );
    let store = Arc::new(EvidenceStore::new());
    let engine = VerificationEngine::new(VerifyConfig::default(), Arc::clone(&store));
    let out = engine
        .verify(VerifyInput {
            task,
            round: 1,
            profile: Profile::Software,
            evidence: vec![{
                let mut record = collected.evidence.clone();
                record.task_id = task;
                record.round = 1;
                record.subject.subject = "tests".into();
                record
            }],
            artifacts: [("tests".into(), "sha256:t".into())].into_iter().collect(),
            producers: HashMap::new(),
            edges: vec![],
            model_claim: None,
            human_approval: None,
            task_class: "general".into(),
            model_requests_skip: vec![],
            previous_report: None,
        })
        .expect("verify succeeds");
    // Mandatory secret_scan evidence is missing → Fail (the CLI path adds
    // the scan evidence; the engine blocks without it).
    assert_eq!(out.core.verdict, Verdict::Fail);
}
