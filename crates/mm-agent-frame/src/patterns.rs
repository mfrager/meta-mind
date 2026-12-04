//! Reusable multi-agent patterns, text-only (§4 P12 12a).
//!
//! Coordination evidence is the message transcript — explicit
//! `PatternMessage` payloads (candidate text, critique, evidence). No cache
//! access, no latent transport; selection rationale is auditable.

use serde::{Deserialize, Serialize};

/// One coordination message: the only thing patterns may share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternMessage {
    /// Sequence number in the transcript.
    pub seq: u32,
    /// Sender role (`solver`, `critic`, `selector`, …).
    pub from: String,
    /// Recipient role.
    pub to: String,
    /// Message kind (`candidate`, `critique`, `revision`, `choice`, …).
    pub kind: String,
    /// Text payload.
    pub text: String,
}

/// A candidate artifact with its evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Candidate id.
    pub id: String,
    /// Artifact text.
    pub text: String,
    /// Evidence ids backing it.
    pub evidence: Vec<String>,
}

/// Structured critique: must reference the candidate it evaluates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Critique {
    /// Candidate evaluated.
    pub candidate_id: String,
    /// Quoted fragment of the candidate (reference proof).
    pub quotes_candidate: String,
    /// Criteria met.
    pub criteria_met: bool,
    /// Required changes (empty when met).
    pub required_changes: Vec<String>,
}

impl Critique {
    /// A degenerate critic (a second solver in disguise) produces a critique
    /// that does not reference the candidate. Detection: the critique must
    /// quote a fragment of the candidate text.
    #[must_use]
    pub fn references_candidate(&self, candidate: &Candidate) -> bool {
        !self.quotes_candidate.trim().is_empty() && candidate.text.contains(&self.quotes_candidate)
    }
}

/// Review pattern state machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRun {
    /// Transcript (only coordination evidence).
    pub transcript: Vec<PatternMessage>,
    /// Final candidate (if criteria met).
    pub accepted: Option<Candidate>,
    /// Iterations used.
    pub iterations: u32,
    /// Terminated by criteria (`true`) or cap (`false`).
    pub converged: bool,
}

/// Run Review: solver → critic → revise, up to `max_iters`. The critic is a
/// caller-supplied double; flattery (criteria met without reference) is
/// detected and treated as not-met.
pub fn run_review(
    initial: Candidate,
    max_iters: u32,
    mut solver_revise: impl FnMut(&Candidate, &Critique) -> Candidate,
    mut critic: impl FnMut(&Candidate) -> Critique,
) -> ReviewRun {
    let mut transcript = Vec::new();
    let mut seq = 0u32;
    let mut push = |from: &str, to: &str, kind: &str, text: String| {
        transcript.push(PatternMessage {
            seq,
            from: from.into(),
            to: to.into(),
            kind: kind.into(),
            text,
        });
        seq += 1;
    };
    let mut current = initial;
    push("solver", "critic", "candidate", current.text.clone());
    let mut iterations = 0u32;
    loop {
        iterations += 1;
        let critique = critic(&current);
        let genuine =
            critique.references_candidate(&current) && !critique.quotes_candidate.trim().is_empty();
        let met = critique.criteria_met && genuine;
        push(
            "critic",
            "solver",
            "critique",
            format!(
                "{}|changes:{}|ref:{}",
                critique.quotes_candidate,
                critique.required_changes.join(";"),
                if genuine { "yes" } else { "no" }
            ),
        );
        if met {
            return ReviewRun {
                transcript,
                accepted: Some(current),
                iterations,
                converged: true,
            };
        }
        if iterations >= max_iters.max(1) {
            return ReviewRun {
                transcript,
                accepted: None,
                iterations,
                converged: false,
            };
        }
        current = solver_revise(&current, &critique);
        push("solver", "critic", "revision", current.text.clone());
    }
}

/// Voting outcome with auditable justification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VotingRun {
    /// Transcript.
    pub transcript: Vec<PatternMessage>,
    /// Chosen candidate id (or `consensus`).
    pub selected: String,
    /// Justification (must cite evidence, not style).
    pub justification: String,
}

/// Run Voting: parallel candidates → selector choice with justification. The
/// selector contract: the justification must name at least one evidence id
/// from the chosen candidate; length/style picks fail the check.
pub fn run_voting(
    candidates: Vec<Candidate>,
    limit: usize,
    mut selector: impl FnMut(&[Candidate]) -> (String, String),
) -> VotingRun {
    let considered: Vec<Candidate> = candidates.into_iter().take(limit.max(1)).collect();
    let mut transcript = Vec::new();
    for (index, candidate) in considered.iter().enumerate() {
        transcript.push(PatternMessage {
            seq: index as u32,
            from: "solver".into(),
            to: "selector".into(),
            kind: "candidate".into(),
            text: format!("{}|ev:{}", candidate.text, candidate.evidence.join(",")),
        });
    }
    let (selected, justification) = selector(&considered);
    transcript.push(PatternMessage {
        seq: considered.len() as u32,
        from: "selector".into(),
        to: "solver".into(),
        kind: "choice".into(),
        text: format!("{selected}|{justification}"),
    });
    VotingRun {
        transcript,
        selected,
        justification,
    }
}

/// Check a voting justification against the selection contract.
#[must_use]
pub fn justification_cites_evidence(run: &VotingRun, candidates: &[Candidate]) -> bool {
    let Some(chosen) = candidates
        .iter()
        .find(|candidate| candidate.id == run.selected)
    else {
        return run.selected == "consensus" && !run.justification.trim().is_empty();
    };
    !chosen.evidence.is_empty()
        && chosen
            .evidence
            .iter()
            .any(|evidence| run.justification.contains(evidence.as_str()))
}

/// Planning/Execution run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanningRun {
    /// Transcript (plan, execution results, replans).
    pub transcript: Vec<PatternMessage>,
    /// Plan steps.
    pub steps: Vec<String>,
    /// Completed steps.
    pub completed: usize,
    /// All steps completed.
    pub done: bool,
}

/// Run Planning/Execution: plan once, execute with the plan as context,
/// replan within `budget` on failure feedback.
pub fn run_planning(
    plan: Vec<String>,
    budget: u32,
    mut execute: impl FnMut(&[String]) -> (usize, String),
    mut replan: impl FnMut(&[String], usize) -> Vec<String>,
) -> PlanningRun {
    let mut transcript = vec![PatternMessage {
        seq: 0,
        from: "planner".into(),
        to: "executor".into(),
        kind: "plan".into(),
        text: plan.join(" | "),
    }];
    let mut current = plan;
    let mut seq = 1u32;
    let mut completed = 0usize;
    for _ in 0..budget.max(1) {
        let (done, feedback) = execute(&current);
        completed = completed.max(done);
        transcript.push(PatternMessage {
            seq,
            from: "executor".into(),
            to: "planner".into(),
            kind: "feedback".into(),
            text: format!("{done}/{}|{feedback}", current.len()),
        });
        seq += 1;
        if done >= current.len() {
            return PlanningRun {
                transcript,
                steps: current,
                completed,
                done: true,
            };
        }
        current = replan(&current, done);
        transcript.push(PatternMessage {
            seq,
            from: "planner".into(),
            to: "executor".into(),
            kind: "replan".into(),
            text: current.join(" | "),
        });
        seq += 1;
    }
    PlanningRun {
        transcript,
        steps: current,
        completed,
        done: false,
    }
}
