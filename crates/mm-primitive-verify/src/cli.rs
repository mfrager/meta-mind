//! `verify` CLI (§2.5): `verify run --profile <p> [--subject ...]` and
//! `verify explain <report-id>`.
//!
//! House style: pure `run_cli` over the engine + store returning bounded
//! text, machine JSON, and a §2.5 exit code (0 ok, 2 usage, 5 fail,
//! 7 unavailable). `Inconclusive` is not a pass, so it exits 5.

use std::collections::HashMap;
use std::sync::Arc;

use mm_primitive_core::{Evidence, EvidenceResult, EvidenceSource, EvidenceSubject, TaskId};

use crate::collectors::ProcessCollector;
use crate::engine::{VerificationEngine, VerifyInput};
use crate::profiles::{Profile, VerifyConfig};
use crate::report::verdict_name;
use crate::store::EvidenceStore;

/// Bounded CLI output (text + JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// Exit code (§2.5).
    pub exit_code: i32,
    /// Human-bounded text.
    pub text: String,
    /// Machine payload.
    pub payload: serde_json::Value,
}

/// `verify run|explain` over a store.
pub async fn run_cli(store: Arc<EvidenceStore>, argv: &[&str]) -> CliOutput {
    match argv {
        ["run", rest @ ..] => run_verify(store, rest).await,
        ["explain", id] => explain(store, id),
        _ => CliOutput {
            exit_code: 2,
            text: "usage: verify run --profile <p> [--subject ...] -- <command...>\n       verify explain <report-id>".into(),
            payload: serde_json::json!({}),
        },
    }
}

async fn run_verify(store: Arc<EvidenceStore>, argv: &[&str]) -> CliOutput {
    let mut profile = None;
    let mut subjects: Vec<String> = Vec::new();
    let mut command: Vec<String> = Vec::new();
    let mut seen_dashdash = false;
    let mut iter = argv.iter().peekable();
    while let Some(arg) = iter.next() {
        if seen_dashdash {
            command.push((*arg).to_string());
        } else if *arg == "--" {
            seen_dashdash = true;
        } else if *arg == "--profile" {
            profile = iter.next().map(|text| text.to_string());
        } else if *arg == "--subject" {
            if let Some(subject) = iter.next() {
                subjects.push(subject.to_string());
            }
        } else {
            return usage(format!("unexpected argument `{arg}`"));
        }
    }
    let Some(profile_name) = profile else {
        return usage("missing --profile <p>".into());
    };
    let Some(profile) = Profile::parse(&profile_name) else {
        return usage(format!("unknown profile `{profile_name}`"));
    };
    if command.is_empty() {
        return usage("missing command after `--`".into());
    }
    if subjects.is_empty() {
        subjects.push(command.join(" "));
    }
    let engine = VerificationEngine::new(VerifyConfig::default(), Arc::clone(&store));
    let task = TaskId::new();
    let collector = ProcessCollector::bounded(std::env::temp_dir());
    let (program, args) = command.split_first().expect("nonempty command");
    let args: Vec<String> = args.to_vec();
    let collected = collector
        .run_command(&profile_name, &subjects[0], program, &args)
        .await;
    let subject = subjects[0].clone();
    let mut artifacts = HashMap::new();
    artifacts.insert(subject.clone(), format!("run:{}", collected.evidence.id.0));
    // The caller's subject names the check the command satisfies (when it
    // matches a required check); otherwise the evidence rides along as a
    // source-grouped record and required checks stay missing.
    let mut evidence_list = vec![{
        let mut evidence: Evidence = collected.evidence.clone();
        evidence.task_id = task;
        evidence.round = 1;
        evidence.subject = EvidenceSubject {
            subject: subjects[0].clone(),
            kind: "check".into(),
        };
        evidence
    }];
    // Mandatory secret scan over the command output (O13): always runs
    // and always records evidence, even when the command itself passed.
    let scan_blob = format!("{}\n{}", collected.stdout, collected.stderr);
    let scan = crate::collectors::SecretScanCollector::scan(scan_blob.as_bytes());
    let (scan_result, scan_hash) = match &scan {
        Ok(()) => (EvidenceResult::Pass, "sha256:scan-clean".to_string()),
        Err(pattern) => (EvidenceResult::Fail, format!("leak:{pattern}")),
    };
    evidence_list.push(Evidence {
        id: mm_primitive_core::EvidenceId::new(),
        task_id: task,
        round: 1,
        source: EvidenceSource::SchemaValidator,
        result: scan_result,
        subject: EvidenceSubject {
            subject: "secret_scan".into(),
            kind: "check".into(),
        },
        command: None,
        exit_code: None,
    });
    artifacts.insert("secret_scan".into(), scan_hash);
    let input = VerifyInput {
        task,
        round: 1,
        profile,
        evidence: evidence_list,
        artifacts,
        producers: HashMap::new(),
        edges: vec![],
        model_claim: None,
        human_approval: None,
        task_class: "general".into(),
        model_requests_skip: vec![],
        previous_report: None,
    };
    match engine.verify(input) {
        Ok(report) => {
            let verdict = verdict_name(report.core.verdict);
            CliOutput {
                exit_code: if verdict == "pass" { 0 } else { 5 },
                text: crate::report::explain_report(&report),
                payload: serde_json::json!({
                    "report_id": report.id.0,
                    "verdict": verdict,
                }),
            }
        }
        Err(error) => CliOutput {
            exit_code: 7,
            text: format!("verification unavailable: {error}"),
            payload: serde_json::json!({}),
        },
    }
}

fn explain(store: Arc<EvidenceStore>, id: &str) -> CliOutput {
    let report_id = crate::report::ReportId(id.into());
    match store.get_report(&report_id) {
        Ok(report) => CliOutput {
            exit_code: 0,
            text: crate::report::explain_report(&report),
            payload: serde_json::to_value(&report).unwrap_or_default(),
        },
        Err(error) => CliOutput {
            exit_code: 2,
            text: format!("{error}"),
            payload: serde_json::json!({}),
        },
    }
}

fn usage(message: String) -> CliOutput {
    CliOutput {
        exit_code: 2,
        text: format!(
            "{message}\nusage: verify run --profile <p> [--subject ...] -- <command...>\n       verify explain <report-id>"
        ),
        payload: serde_json::json!({}),
    }
}
