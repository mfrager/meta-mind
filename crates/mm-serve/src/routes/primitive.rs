//! `POST /api/primitive/candidates` — Phase 3 independent VALIDATE before
//! publish (HEELO §13).
//!
//! The caller submits preserved artifacts; the server proposes a candidate
//! via ultra, runs deterministic checks plus an LLM semantic judge, and
//! publishes a new immutable version only on a full pass. The model never
//! writes to the registry: a failing report returns with the registry
//! untouched.

use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use mm_core::{SessionId, TurnId};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::primitive_validate::{propose_and_validate, validate_model};
use crate::state::AppState;

/// Candidate submission: preserved artifacts the model may generalize.
#[derive(Debug, Deserialize)]
pub struct ProposeCandidateRequest {
    /// Preserved scripts/workflows/outputs to generalize from.
    pub artifacts: String,
    /// Existing session, or a new one when absent.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Optional user id for a new session.
    #[serde(default)]
    pub user_id: Option<String>,
}

/// Validation outcome: the report plus whether a version published.
#[derive(Debug, Serialize)]
pub struct ProposeCandidateResponse {
    /// Whether a new immutable version published.
    pub published: bool,
    /// Candidate name.
    pub candidate_id: String,
    /// `pass` or `fail`.
    pub verdict: String,
    /// Per-check evidence.
    pub checks: Vec<CheckView>,
    /// Validation run id (admitted into provenance on publish).
    pub provenance: String,
    /// Published name@version, when `published`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_version: Option<String>,
}

/// One check on the wire.
#[derive(Debug, Serialize)]
pub struct CheckView {
    /// Check name.
    pub name: String,
    /// Whether it passed.
    pub passed: bool,
    /// Evidence detail.
    pub detail: String,
}

/// Propose, independently validate, and maybe publish one candidate.
pub async fn propose_candidate(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProposeCandidateRequest>,
) -> Result<Json<ProposeCandidateResponse>, AppError> {
    let artifacts = body.artifacts.trim().to_owned();
    if artifacts.is_empty() {
        return Err(AppError::BadRequest("artifacts must not be empty".into()));
    }
    if artifacts.chars().count() > 32_000 {
        return Err(AppError::BadRequest(
            "artifacts is longer than 32000 characters".into(),
        ));
    }
    let Some(deps) = state.primitive.clone() else {
        return Err(AppError::Internal(
            "primitive path disabled: enable [primitive] to validate candidates".into(),
        ));
    };
    let session_id = body
        .session_id
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| SessionId::generate().to_string());
    let user_id = body.user_id.unwrap_or_else(|| "operator".into());
    state.store.ensure_session(&session_id, &user_id, None)?;
    let turn_id = TurnId::generate().to_string();
    let model = validate_model(state.model.as_str());
    let client: Arc<dyn mm_llm::LlmClient> = state.gateway.clone();
    let context = mm_llm::CallContext::new("primitive")
        .with_session(session_id.clone())
        .with_turn(turn_id.clone())
        .with_pass("primitive.validate", Some(1))
        .with_origin("primitive.validate");
    let (report, published) = mm_llm::scope(
        context,
        propose_and_validate(&client, &model, &deps.registry, &artifacts),
    )
    .await
    .map_err(AppError::Internal)?;
    let verdict = format!("{:?}", report.verdict).to_lowercase();
    Ok(Json(ProposeCandidateResponse {
        published: published.is_some(),
        candidate_id: report.candidate_id,
        verdict,
        checks: report
            .checks
            .into_iter()
            .map(|check| CheckView {
                name: check.name,
                passed: check.passed,
                detail: check.detail,
            })
            .collect(),
        provenance: report.provenance,
        published_version: published
            .map(|descriptor| format!("{}@{}", descriptor.name, descriptor.version)),
    }))
}
