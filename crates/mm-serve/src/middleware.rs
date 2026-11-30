//! Management-route gates: operator API switch, bearer auth, rate limit.
//!
//! All three apply only to the plugin/graph/context/system management
//! routes (the turn and agentstream surfaces keep their loopback-only
//! posture). Auth: `MM_API_KEY` wins when set, otherwise
//! `api_key` from `config/server.toml`; unset means open. Rate limit: a
//! global fixed window (600/minute) returning `429 + Retry-After`.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::state::AppState;

/// Management requests allowed per window.
pub const RATE_LIMIT_PER_MINUTE: u64 = 600;

/// Rate-limit window.
pub const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);

/// Resolves the effective bearer token: `MM_API_KEY` wins when set and
/// non-empty, otherwise the configured `api_key`. `None` means open.
#[must_use]
pub fn resolve_api_key(cfg: &mm_core::Config) -> Option<String> {
    std::env::var("MM_API_KEY")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| cfg.api_key.clone())
}

/// Fixed-window limiter: at most `limit` checks per `window`.
#[derive(Debug)]
pub struct RateLimiter {
    limit: u64,
    window: Duration,
    state: Mutex<(Instant, u64)>,
}

impl RateLimiter {
    /// Builds a limiter (production uses [`RATE_LIMIT_PER_MINUTE`]).
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            window: RATE_LIMIT_WINDOW,
            state: Mutex::new((Instant::now(), 0)),
        }
    }

    /// Records one request. `Err` carries `Retry-After` seconds.
    pub fn check(&self) -> Result<(), u64> {
        let mut guard = self.state.lock().unwrap_or_else(|error| {
            // A poisoned limiter fails open: lockback-only exposure, and a
            // stuck counter must not wedge the operator API.
            tracing::warn!("rate limiter lock poisoned; failing open");
            error.into_inner()
        });
        let now = Instant::now();
        if now.duration_since(guard.0) >= self.window {
            *guard = (now, 1);
            return Ok(());
        }
        if guard.1 < self.limit {
            guard.1 += 1;
            Ok(())
        } else {
            Err(guard.0.elapsed().as_secs().max(1))
        }
    }
}

/// Rejects disabled-API callers (403) and bad/missing bearers (401).
pub async fn management_gate(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    if !state.cfg.plugin_api_enabled {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({
                "error": "the plugin API is disabled (set plugin_api_enabled = true)",
                "code": "forbidden",
            })),
        )
            .into_response();
    }
    if let Some(expected) = resolve_api_key(&state.cfg) {
        let authorized = request
            .headers()
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| subtle_eq(token, &expected));
        if !authorized {
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({
                    "error": "missing or wrong bearer token",
                    "code": "unauthorized",
                })),
            )
                .into_response();
        }
    }
    next.run(request).await
}

/// Global fixed-window rate limit for management routes.
pub async fn management_rate_limit(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    if let Err(retry_after) = state.limiter.check() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, retry_after.to_string())],
            axum::Json(serde_json::json!({
                "error": "management rate limit exceeded",
                "code": "rate_limited",
            })),
        )
            .into_response();
    }
    next.run(request).await
}

/// Constant-time bearer comparison (loopback API, but no cheap oracle).
fn subtle_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_opens_a_fresh_window() {
        let limiter = RateLimiter::new(2);
        assert!(limiter.check().is_ok());
        assert!(limiter.check().is_ok());
        assert!(limiter.check().is_err());
    }

    #[test]
    fn bearer_comparison_is_exact() {
        assert!(subtle_eq("secret", "secret"));
        assert!(!subtle_eq("secret", "Secret"));
        assert!(!subtle_eq("short", "longer"));
    }
}
