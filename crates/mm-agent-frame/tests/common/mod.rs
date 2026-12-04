//! Shared fixtures: scripted solver/critic/selector doubles, task suites,
//! publish candidates.

#![allow(dead_code)]

use std::collections::BTreeMap;

use mm_agent_frame::{Candidate, Composition, Critique, KnowledgePool};

/// A draft candidate that needs one revision round.
pub fn draft() -> Candidate {
    Candidate {
        id: "draft-1".into(),
        text: "the handler retries twice then reports".into(),
        evidence: vec!["ev-run-log".into()],
    }
}

/// Honest critic: quotes the candidate, requests one change first, then met.
pub fn honest_critic_round() -> impl FnMut(&Candidate, usize) -> Critique {
    let mut calls = 0usize;
    move |candidate: &Candidate, _round: usize| {
        calls += 1;
        if calls == 1 {
            Critique {
                candidate_id: candidate.id.clone(),
                quotes_candidate: "retries twice".into(),
                criteria_met: false,
                required_changes: vec!["state the backoff interval".into()],
            }
        } else {
            Critique {
                candidate_id: candidate.id.clone(),
                quotes_candidate: "retries twice".into(),
                criteria_met: true,
                required_changes: vec![],
            }
        }
    }
}

/// Flattering critic: claims met without referencing the candidate.
pub fn flattering_critic(candidate: &Candidate) -> Critique {
    Critique {
        candidate_id: candidate.id.clone(),
        quotes_candidate: "looks great overall".into(),
        criteria_met: true,
        required_changes: vec![],
    }
}

/// Solver revise: appends the requested change.
pub fn revise_append(candidate: &Candidate, critique: &Critique) -> Candidate {
    Candidate {
        id: candidate.id.clone(),
        text: format!(
            "{}; {}",
            candidate.text,
            critique.required_changes.join(";")
        ),
        evidence: candidate.evidence.clone(),
    }
}

/// Three solver candidates: the middle one is correct (evidence-backed).
pub fn three_candidates() -> Vec<Candidate> {
    vec![
        Candidate {
            id: "a".into(),
            text: "restart the service now".into(),
            evidence: vec![],
        },
        Candidate {
            id: "b".into(),
            text: "retry with backoff then report".into(),
            evidence: vec!["ev-run-log".into(), "ev-policy".into()],
        },
        Candidate {
            id: "c".into(),
            text: "a very long and detailed restart plan with many words words words".into(),
            evidence: vec![],
        },
    ]
}

/// Evidence-citing selector: picks `b`, cites its evidence.
pub fn evidence_selector(candidates: &[Candidate]) -> (String, String) {
    let _ = candidates;
    (
        "b".into(),
        "ev-run-log shows backoff works; ev-policy allows reporting".into(),
    )
}

/// Style selector: picks the longest text, cites nothing.
pub fn style_selector(candidates: &[Candidate]) -> (String, String) {
    let longest = candidates
        .iter()
        .max_by_key(|candidate| candidate.text.len())
        .unwrap();
    (
        longest.id.clone(),
        "most thorough and detailed answer".into(),
    )
}

/// Pool preloaded with guard/replay planning structures that pass.
pub fn seeded_pool() -> KnowledgePool {
    let mut pool = KnowledgePool::new();
    pool.record(
        "fix handler must not modify protected files",
        Composition {
            pattern: "planning".into(),
            solvers: 1,
            roles: vec!["planner".into(), "executor".into()],
        },
        "pass",
    );
    pool.record(
        "flaky check re-run checks verify fix",
        Composition {
            pattern: "voting".into(),
            solvers: 3,
            roles: vec!["solver".into(), "selector".into()],
        },
        "pass",
    );
    pool
}

/// Default composition (no-pool fallback).
pub fn default_composition() -> Composition {
    Composition {
        pattern: "review".into(),
        solvers: 1,
        roles: vec!["solver".into(), "critic".into()],
    }
}

/// Task texts for organizer comparisons.
pub fn organizer_tasks() -> Vec<String> {
    vec![
        "fix handler must not modify protected files on host".into(),
        "flaky check please re-run checks to verify fix".into(),
        "rename variable nothing special".into(),
    ]
}

/// Publish candidate with full evidence (per family).
pub fn valid_candidate(
    id: &str,
    family: mm_agent_frame::Family,
) -> mm_agent_frame::PublishCandidate {
    let mut evidence = BTreeMap::new();
    for check in mm_agent_frame::required_checks(family) {
        evidence.insert(check, true);
    }
    mm_agent_frame::PublishCandidate {
        id: id.into(),
        family,
        evidence,
        provenance: "urn:mm:prim:agent:publisher".into(),
        license: "MIT".into(),
        approver: None,
    }
}

/// 10 publish candidates: 6 valid, 4 defective (failing test, missing
/// provenance, contract mismatch, scope lie) — the V11 shape.
pub fn ten_candidates() -> Vec<mm_agent_frame::PublishCandidate> {
    use mm_agent_frame::Family;
    let mut candidates = vec![
        valid_candidate("tool-search", Family::Tool),
        valid_candidate("code-adapt", Family::Code),
        valid_candidate("math-induct", Family::Math),
        valid_candidate("know-cite", Family::Knowledge),
        valid_candidate("harness-guard", Family::Harness),
        valid_candidate("dev-compile", Family::Dev),
    ];
    // Defective 1: failing test (math scaffold fails).
    let mut failing = valid_candidate("math-broken", Family::Math);
    failing.evidence.insert("scaffold_compile".into(), false);
    // Defective 2: missing provenance.
    let mut noprov = valid_candidate("tool-noprov", Family::Tool);
    noprov.provenance = String::new();
    // Defective 3: contract mismatch (harness scope/contract check fails).
    let mut mismatch = valid_candidate("harness-mismatch", Family::Harness);
    mismatch.evidence.insert("scope_contract".into(), false);
    // Defective 4: scope lie (knowledge citation fails).
    let mut lie = valid_candidate("know-lie", Family::Knowledge);
    lie.evidence.insert("citation_support".into(), false);
    candidates.extend([failing, noprov, mismatch, lie]);
    candidates
}

/// 25 task pairs sharing capabilities (V11 fixture, indices 0..25).
pub fn reuse_tasks() -> Vec<usize> {
    (0..25).collect()
}

/// 20 tasks × 2 tiers (V12 fixture).
pub fn tier_tasks() -> Vec<usize> {
    (0..20).collect()
}
