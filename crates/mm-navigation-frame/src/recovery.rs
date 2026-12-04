//! Recovery policies and the stall detector (P9 9.5).
//!
//! A stalled need is moved, not rebuilt: `Reframe` narrows its description,
//! `Reroute` sends it to a different territory, `Fallback` hands it to a
//! general search with explicit provenance. Every recovery is counted, and a
//! need never exceeds `rho` routings.

use serde::{Deserialize, Serialize};

use crate::card::WorkerCard;
use crate::config::NavConfig;
use crate::need::InformationNeed;
use crate::text::{content_set, overlap};

/// The three recovery moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction {
    /// Rewrite the need more specifically.
    Reframe,
    /// Choose a different territory.
    Reroute,
    /// Delegate to general search with provenance.
    Fallback,
}

impl RecoveryAction {
    /// Stable label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reframe => "reframe",
            Self::Reroute => "reroute",
            Self::Fallback => "fallback",
        }
    }
}

/// Stall detection: no progress for `stall_attempts`, or repeated empty
/// reports from a territory that looked relevant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StallDetector {
    /// `nav.stall_attempts`.
    pub stall_attempts: u32,
}

impl StallDetector {
    /// From config.
    #[must_use]
    pub fn from_config(config: &NavConfig) -> Self {
        Self {
            stall_attempts: config.stall_attempts.max(1),
        }
    }

    /// Has the need stopped making progress?
    #[must_use]
    pub fn stalled(&self, need: &InformationNeed) -> bool {
        if need.resolution == crate::need::Resolution::Resolved || need.attempts.is_empty() {
            return false;
        }
        let window = usize::try_from(self.stall_attempts).unwrap_or(usize::MAX);
        let recent = &need.attempts[need.attempts.len().saturating_sub(window)..];
        if recent.len() >= 2 && recent[recent.len() - 1].empty && recent[recent.len() - 2].empty {
            return true;
        }
        if recent.len() < window {
            return false;
        }
        // Stalled when the window has made no measurable progress: either no
        // resolution at all, or the same coverage it already had.
        let advancing = recent
            .windows(2)
            .any(|pair| pair[1].progress > pair[0].progress + 1e-9);
        !advancing
    }
}

/// A concrete recovery decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryPlan {
    /// What to do.
    pub action: RecoveryAction,
    /// Need it applies to.
    pub need: String,
    /// Replacement description for `Reframe`.
    pub description: Option<String>,
    /// Why recovery fired.
    pub reason: String,
}

/// Recovery policy: choose a move in `Reframe → Reroute → Fallback` order,
/// without repeating a move that already failed for this need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryPolicy {
    /// `nav.rho`.
    pub rho: usize,
    /// `nav.fallback_enabled`.
    pub fallback_enabled: bool,
}

impl RecoveryPolicy {
    /// From config.
    #[must_use]
    pub fn from_config(config: &NavConfig) -> Self {
        Self {
            rho: config.rho,
            fallback_enabled: config.fallback_enabled,
        }
    }

    /// Plan a move for a stalled need, or `None` when the budget is spent.
    #[must_use]
    pub fn plan(
        &self,
        need: &InformationNeed,
        cards: &[WorkerCard],
        tried: &[String],
        reason: &str,
    ) -> Option<RecoveryPlan> {
        if need.routings() >= self.rho.max(1) {
            return None;
        }
        let used = |action: RecoveryAction| {
            need.attempts
                .iter()
                .any(|attempt| attempt.recovery == Some(action))
        };
        if !need.narrowed && !used(RecoveryAction::Reframe) {
            if let Some(description) = reframe(need, cards) {
                return Some(RecoveryPlan {
                    action: RecoveryAction::Reframe,
                    need: need.id.clone(),
                    description: Some(description),
                    reason: reason.to_string(),
                });
            }
        }
        let untried = cards.iter().any(|card| !tried.contains(&card.territory_id));
        if untried && !used(RecoveryAction::Reroute) {
            return Some(RecoveryPlan {
                action: RecoveryAction::Reroute,
                need: need.id.clone(),
                description: None,
                reason: reason.to_string(),
            });
        }
        if self.fallback_enabled && !used(RecoveryAction::Fallback) {
            return Some(RecoveryPlan {
                action: RecoveryAction::Fallback,
                need: need.id.clone(),
                description: None,
                reason: reason.to_string(),
            });
        }
        None
    }
}

/// Narrow a need with terms from the most relevant unused card that the need
/// does not already contain.
#[must_use]
pub fn reframe(need: &InformationNeed, cards: &[WorkerCard]) -> Option<String> {
    let present = content_set(&need.description);
    let mut ranked: Vec<(usize, &WorkerCard)> = cards
        .iter()
        .map(|card| (overlap(&need.description, &card.search_text()), card))
        .collect();
    ranked.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(left.1.territory_id.cmp(&right.1.territory_id))
    });
    for (_, card) in ranked {
        let additions: Vec<String> = card
            .topics
            .iter()
            .filter(|topic| !present.contains(*topic))
            .take(2)
            .cloned()
            .collect();
        if !additions.is_empty() {
            let base = need.description.trim().trim_end_matches('?').trim();
            return Some(format!("{base} ({})", additions.join(" ")));
        }
    }
    None
}
