//! Phase 2 host policy for primitive steps (HX-2 consent/suppression +
//! HX-3 approval, host-enforced per O13).
//!
//! Checked at compose time, before any node executes:
//! - a step naming a suppressed term is **denied** (the sequence skips it;
//!   denial is a verdict, not a failure — the run still ends `ModelStop`);
//! - a step naming an approval term is **held** in v1 (no out-of-band
//!   approver exists, so `RequireApproval` degrades to a denial with the
//!   reason preserved, matching the yoagent middleware convention).

/// Verdict for one step request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyVerdict {
    /// May execute.
    Allow,
    /// Must not execute (suppression list).
    Deny {
        /// Human-readable reason, preserved in the trace.
        reason: String,
    },
    /// Held for approval (v1: degrades to a denial with reason preserved).
    RequireApproval {
        /// Human-readable reason, preserved in the trace.
        reason: String,
    },
}

/// Host policy over substring lists (case-insensitive).
#[derive(Debug, Clone, Default)]
pub struct PrimitivePolicy {
    /// Suppressed terms (deny).
    pub suppressed_terms: Vec<String>,
    /// Approval terms (hold).
    pub approval_terms: Vec<String>,
}

impl PrimitivePolicy {
    /// Build from the primitive config section.
    #[must_use]
    pub fn from_config(cfg: &mm_core::PrimitiveConfig) -> Self {
        Self {
            suppressed_terms: cfg.suppressed_terms.clone(),
            approval_terms: cfg.approval_terms.clone(),
        }
    }

    /// Check one step request. Suppression wins over approval.
    #[must_use]
    pub fn check(&self, request: &str) -> PolicyVerdict {
        let lower = request.to_lowercase();
        for term in &self.suppressed_terms {
            if !term.trim().is_empty() && lower.contains(&term.to_lowercase()) {
                return PolicyVerdict::Deny {
                    reason: format!("suppressed term `{term}` (consent gate)"),
                };
            }
        }
        for term in &self.approval_terms {
            if !term.trim().is_empty() && lower.contains(&term.to_lowercase()) {
                return PolicyVerdict::RequireApproval {
                    reason: format!("`{term}` requires approval (unavailable in v1; held)"),
                };
            }
        }
        PolicyVerdict::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> PrimitivePolicy {
        PrimitivePolicy {
            suppressed_terms: vec!["blocked-contact".into()],
            approval_terms: vec!["publish".into()],
        }
    }

    #[test]
    fn clean_steps_are_allowed() {
        assert_eq!(
            policy().check("plan the incident review"),
            PolicyVerdict::Allow
        );
    }

    #[test]
    fn suppressed_terms_deny_case_insensitively() {
        assert!(matches!(
            policy().check("send update to BLOCKED-CONTACT now"),
            PolicyVerdict::Deny { .. }
        ));
    }

    #[test]
    fn suppression_wins_over_approval() {
        let policy = PrimitivePolicy {
            suppressed_terms: vec!["publish".into()],
            approval_terms: vec!["publish".into()],
        };
        assert!(matches!(
            policy.check("publish the page"),
            PolicyVerdict::Deny { .. }
        ));
    }

    #[test]
    fn approval_terms_hold_with_reason() {
        match policy().check("publish the campaign page") {
            PolicyVerdict::RequireApproval { reason } => {
                assert!(reason.contains("publish"), "{reason}");
            }
            other => panic!("expected hold, got {other:?}"),
        }
    }

    #[test]
    fn empty_policy_allows_everything() {
        assert_eq!(
            PrimitivePolicy::default().check("publish to blocked-contact"),
            PolicyVerdict::Allow
        );
    }
}
