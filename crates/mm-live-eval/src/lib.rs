//! Shared helpers for the live-LLM validation suite (LV-0…LV-11).
//!
//! Design authority: `design/primitive/primitive_live_eval_plan.md`.
//! Every live call goes `OpenAiClient::from_env → Arc<LlmGateway>` (O14).
//! Nothing here holds credentials or an HTTP client; a missing provider is a
//! typed skip (`ProviderNotConfigured`), never a fake pass. Reports and
//! fixtures never contain the endpoint URL or the key — only the model id,
//! the redaction *state* (`configured`/`unconfigured`), and aggregates.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mm_agentstream::{EventStore, LlmGateway};
use mm_llm::{LlmConfig, OpenAiClient, ProviderEnv};
use serde::{Deserialize, Serialize};

/// The model under live validation.
pub const LIVE_MODEL: &str = "nvidia/nemotron-3-ultra-550b-a55b";

/// LV-0 cost ceiling: $0.10 = 100_000 micros.
pub const LV00_BUDGET_MICROS: i64 = 100_000;

/// LV-1 cost ceiling: $0.50 = 500_000 micros.
pub const LV01_BUDGET_MICROS: i64 = 500_000;

/// LV-2 cost ceiling: $0.50 = 500_000 micros.
pub const LV02_BUDGET_MICROS: i64 = 500_000;

/// LV-3 cost ceiling: $1.00 = 1_000_000 micros.
pub const LV03_BUDGET_MICROS: i64 = 1_000_000;

/// LV-4 cost ceiling: $1.00 = 1_000_000 micros.
pub const LV04_BUDGET_MICROS: i64 = 1_000_000;

/// LV-5 cost ceiling: $5.00 = 5_000_000 micros.
pub const LV05_BUDGET_MICROS: i64 = 5_000_000;

/// LV-6 cost ceiling: $5.00 = 5_000_000 micros.
pub const LV06_BUDGET_MICROS: i64 = 5_000_000;

/// LV-7 cost ceiling: $5.00 = 5_000_000 micros.
pub const LV07_BUDGET_MICROS: i64 = 5_000_000;

/// LV-8 cost ceiling: $3.00 = 3_000_000 micros.
pub const LV08_BUDGET_MICROS: i64 = 3_000_000;

/// LV-9 cost ceiling: $15.00 = 15_000_000 micros.
pub const LV09_BUDGET_MICROS: i64 = 15_000_000;

/// LV-10 cost ceiling: $5.00 = 5_000_000 micros.
pub const LV10_BUDGET_MICROS: i64 = 5_000_000;

/// LV-11 cost ceiling: $20.00 = 20_000_000 micros.
pub const LV11_BUDGET_MICROS: i64 = 20_000_000;

/// LV-13 cost ceiling: $1.00 = 1_000_000 micros (HEELO visibility Phase 3 grounding).
pub const LV13_BUDGET_MICROS: i64 = 1_000_000;

/// SB-0 single-tool live check ceiling: $0.10 = 100_000 micros (Phase 1).
pub const SB00_SINGLE_TOOL_BUDGET_MICROS: i64 = 100_000;

/// SB-0 CLI parity ceiling: $0.50 = 500_000 micros (Phase 1).
pub const SB00_CLI_PARITY_BUDGET_MICROS: i64 = 500_000;

/// SB-1 cutover live checks (Phase 2): no-substrate surface $1.00, compose-via-bash $5.00, propose-gated $3.00.
pub const SB01_NO_SUBSTRATE_BUDGET_MICROS: i64 = 1_000_000;
pub const SB01_COMPOSE_BUDGET_MICROS: i64 = 5_000_000;
pub const SB01_PROPOSE_BUDGET_MICROS: i64 = 3_000_000;

/// SB-2 Freehand-parity live checks (Phase 3): prompt+meter $1.00,
/// context-edit $5.00, model-timeout $3.00, adversarial $5.00, soak $20.00.
pub const SB02_PROMPT_BUDGET_MICROS: i64 = 1_000_000;
pub const SB02_CONTEXT_EDIT_BUDGET_MICROS: i64 = 5_000_000;
pub const SB02_TIMEOUT_BUDGET_MICROS: i64 = 3_000_000;
pub const SB02_ADVERSARIAL_BUDGET_MICROS: i64 = 5_000_000;
pub const SB02_SOAK_BUDGET_MICROS: i64 = 20_000_000;

/// HX-0 cost ceiling: $1.00 = 1_000_000 micros.
pub const HX00_BUDGET_MICROS: i64 = 1_000_000;

/// HX-1 cost ceiling: $5.00 = 5_000_000 micros.
pub const HX01_BUDGET_MICROS: i64 = 5_000_000;

/// HX-2 cost ceiling: $5.00 = 5_000_000 micros.
pub const HX02_BUDGET_MICROS: i64 = 5_000_000;

/// HX-3 cost ceiling: $5.00 = 5_000_000 micros.
pub const HX03_BUDGET_MICROS: i64 = 5_000_000;

/// HX-4 cost ceiling: $8.00 = 8_000_000 micros.
pub const HX04_BUDGET_MICROS: i64 = 8_000_000;

/// HX-5 cost ceiling: $8.00 = 8_000_000 micros.
pub const HX05_BUDGET_MICROS: i64 = 8_000_000;

/// HX-6 cost ceiling: $15.00 = 15_000_000 micros.
pub const HX06_BUDGET_MICROS: i64 = 15_000_000;

/// HX-7 cost ceiling: $8.00 = 8_000_000 micros.
pub const HX07_BUDGET_MICROS: i64 = 8_000_000;

/// Share-of-criteria score for one task (HEELO §6.3: share of the task's
/// fixed criteria met). Deterministic; `total == 0` scores 0.0.
#[must_use]
pub fn hx_share(passed: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        passed as f64 / total as f64
    }
}

/// Mean of task scores (task → capability → loop means share this shape).
/// Deterministic; empty scores mean 0.0.
#[must_use]
pub fn hx_mean(scores: &[f64]) -> f64 {
    if scores.is_empty() {
        0.0
    } else {
        scores.iter().sum::<f64>() / scores.len() as f64
    }
}

/// One link verdict in an HX multi-step interaction trace (HEELO plan 6.3:
/// every link reports passed / failed / not-run; a link that has not run
/// never counts as passed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HxLinkStatus {
    /// The link ran and its evidence matched.
    Passed,
    /// The link ran and its evidence did not match.
    Failed,
    /// The link never ran (a predecessor did not resolve).
    NotRun,
}

/// A single link verdict: link id, status, and the evidence behind it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HxLinkVerdict {
    /// Link id (op id in execution order).
    pub link: String,
    /// Outcome class.
    pub status: HxLinkStatus,
    /// Evidence summary (artifact bytes, log lines, transcript facts).
    pub detail: String,
}

impl HxLinkVerdict {
    /// Build one verdict.
    pub fn new(link: impl Into<String>, status: HxLinkStatus, detail: impl Into<String>) -> Self {
        Self {
            link: link.into(),
            status,
            detail: detail.into(),
        }
    }
}

/// `(passed, failed, not_run)` counts over a link trace.
#[must_use]
pub fn hx_link_summary(verdicts: &[HxLinkVerdict]) -> (usize, usize, usize) {
    let mut passed = 0;
    let mut failed = 0;
    let mut not_run = 0;
    for verdict in verdicts {
        match verdict.status {
            HxLinkStatus::Passed => passed += 1,
            HxLinkStatus::Failed => failed += 1,
            HxLinkStatus::NotRun => not_run += 1,
        }
    }
    (passed, failed, not_run)
}

/// Extract the JSON value from a live reply: direct parse, else the first
/// bracket-matched object or array (transport formatting, never semantic
/// repair).
pub fn extract_json(text: &str) -> Option<serde_json::Value> {
    let stripped = text.trim();
    let stripped = stripped
        .strip_prefix("```json")
        .or_else(|| stripped.strip_prefix("```"))
        .map(|rest| rest.strip_suffix("```").unwrap_or(rest).trim())
        .unwrap_or(stripped);
    if let Ok(value) = serde_json::from_str(stripped) {
        return Some(value);
    }
    let bytes = stripped.as_bytes();
    let start = bytes
        .iter()
        .position(|&byte| byte == b'{' || byte == b'[')?;
    let mut stack: Vec<u8> = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
        } else if byte == b'"' {
            in_string = true;
        } else if byte == b'{' {
            stack.push(b'}');
        } else if byte == b'[' {
            stack.push(b']');
        } else if byte == b'}' || byte == b']' {
            if stack.pop() != Some(byte) {
                return None;
            }
            if stack.is_empty() {
                if let Ok(value) = serde_json::from_str(&stripped[start..=index]) {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// Transport retries taken so far (plan §6: max 1 automatic retry for
/// transport errors only). Evals record this in fixtures.
static TRANSPORT_RETRIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Transport retries taken by this process.
#[must_use]
pub fn transport_retries() -> u64 {
    TRANSPORT_RETRIES.load(std::sync::atomic::Ordering::Relaxed)
}

/// One live `converse` completion over the O14 gateway path.
///
/// `temperature` selects determinism (0.0) vs sampling (e.g. 0.7 for seeds).
/// One automatic retry on transport errors only (plan §6); anything else
/// fails closed — callers decide pass vs skip.
pub async fn complete_text(
    gateway: &LlmGateway,
    prompt: &str,
    temperature: f32,
) -> mm_llm::Result<mm_llm::LlmResponse> {
    let mut request = mm_llm::LlmRequest::new(
        mm_llm::Purpose::Converse,
        vec![mm_llm::Message::user(prompt)],
    )
    .with_model(LIVE_MODEL)
    .with_timeout(60_000)
    .with_max_tokens(16_384);
    request.temperature = temperature;
    match mm_llm::LlmClient::complete(gateway, &request).await {
        Ok(response) => Ok(response),
        Err(error) if error.kind() == "transport" => {
            TRANSPORT_RETRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            eprintln!("live transport error, one retry: {}", error.kind());
            mm_llm::LlmClient::complete(gateway, &request).await
        }
        Err(error) => Err(error),
    }
}

/// `true` only when the operator explicitly opted into live network calls.
pub fn live_enabled() -> bool {
    std::env::var("MM_LIVE_EVAL").ok().as_deref() == Some("1")
}

/// Load the repo `.env` the same way the binary entry point does, so `cargo
/// test` sees `OPENAI_BASE_URL` / `OPENAI_API_KEY` without exporting them.
pub fn load_dotenv() {
    let _ = dotenvy::dotenv();
}

/// Workspace root derived from this crate's manifest dir.
pub fn workspace_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .unwrap_or(manifest)
}

/// Load `config/llm.toml` (spec only — no endpoint, no key).
pub fn load_config() -> mm_llm::Result<LlmConfig> {
    let path = workspace_root().join("config/llm.toml");
    LlmConfig::load(&path)
}

/// A live gateway, or `None` when the suite must skip.
///
/// `None` means exactly one of: live mode not opted in (`MM_LIVE_EVAL != 1`)
/// or the provider is not configured (`ProviderEnv::from_env()` is `None`).
/// Callers log the reason via [`skip_reason`] and return (skip, never fake).
pub fn live_gateway() -> Option<(tempfile::TempDir, Arc<EventStore>, Arc<LlmGateway>)> {
    if !live_enabled() {
        return None;
    }
    load_dotenv();
    let config = load_config().ok()?;
    let client = OpenAiClient::from_env(&config, ProviderEnv::from_env()).ok()?;
    let dir = tempfile::tempdir().ok()?;
    let store = Arc::new(EventStore::new(dir.path()).ok()?);
    store.ensure_session("live-eval", "live-eval", None).ok()?;
    Some((
        dir,
        store.clone(),
        Arc::new(LlmGateway::new(Arc::new(client), store)),
    ))
}

/// Human-readable reason the live path was skipped. No secrets: the provider
/// state is `configured`/`unconfigured`, never a URL or key.
pub fn skip_reason() -> &'static str {
    if !live_enabled() {
        return "SKIPPED: MM_LIVE_EVAL != 1 (live network calls not opted in)";
    }
    load_dotenv();
    match ProviderEnv::from_env() {
        Some(_) => "SKIPPED: live config could not be loaded",
        None => {
            "SKIPPED: live provider not configured \
                 (OPENAI_BASE_URL / OPENAI_API_KEY unset)"
        }
    }
}

/// Redaction-safe provider state for reports: `configured`/`unconfigured`.
pub fn provider_state() -> &'static str {
    load_dotenv();
    match ProviderEnv::from_env() {
        Some(_) => "configured",
        None => "unconfigured",
    }
}

/// Count whitespace-separated words (the LV-0 ≤250-word prompt budget).
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Unix timestamp (seconds) for report bodies.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Path to `evaluation/live/reports/live_lvNN.json`.
pub fn report_path(phase: &str) -> PathBuf {
    workspace_root().join(format!("evaluation/live/reports/live_{phase}.json"))
}

/// Path to `evaluation/live/fixtures/<name>.json`.
pub fn fixture_path(name: &str) -> PathBuf {
    workspace_root().join(format!("evaluation/live/fixtures/{name}.json"))
}

/// Write a machine-readable phase report (creates parent dirs as needed).
pub fn write_report(phase: &str, report: &serde_json::Value) -> std::io::Result<PathBuf> {
    let path = report_path(phase);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(report).unwrap_or_default(),
    )?;
    Ok(path)
}

/// Process-wide lock serializing phase-report updates: the LV-N tests run in
/// one binary on parallel threads, and every eval merges into the same
/// `live_lvNN.json`.
pub static REPORT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Merge one eval entry into the phase report (upsert by `id`), stamping the
/// phase/model/provider header. Creates parent dirs as needed.
pub fn append_report_eval(phase: &str, eval: serde_json::Value) -> std::io::Result<PathBuf> {
    let _guard = REPORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = report_path(phase);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut report: serde_json::Value = path
        .exists()
        .then(|| std::fs::read_to_string(&path).ok())
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(|v: &serde_json::Value| v.get("phase").and_then(|p| p.as_str()) == Some(phase))
        .unwrap_or_else(|| serde_json::json!({"phase": phase}));
    report["model"] = serde_json::Value::String(LIVE_MODEL.into());
    report["provider"] = serde_json::Value::String(provider_state().into());
    if !report.get("evals").is_some_and(|e| e.is_array()) {
        report["evals"] = serde_json::Value::Array(Vec::new());
    }
    let evals = report["evals"].as_array_mut().expect("evals is an array");
    match evals.iter().position(|e| e.get("id") == eval.get("id")) {
        Some(pos) => evals[pos] = eval,
        None => evals.push(eval),
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    )?;
    Ok(path)
}

/// Record a fixture pair (request messages + response text + usage). Creates
/// parent dirs as needed. Never called with secrets: callers pass message
/// text and usage aggregates only.
pub fn write_fixture(name: &str, fixture: &serde_json::Value) -> std::io::Result<PathBuf> {
    let path = fixture_path(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(fixture).unwrap_or_default(),
    )?;
    Ok(path)
}
