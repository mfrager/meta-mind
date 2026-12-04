//! Shared fixtures: a 12-contract library and labelled goals.
//!
//! Contract vocabulary is deliberately disjoint from goal vocabulary for
//! several contracts so text-similarity pools miss while head-match
//! assessment recovers (the V5 ceiling demonstration).

#![allow(dead_code)]

use mm_math_frame::{
    FormalCondition, FormalObligation, FormalStatement, Goal, LeanArtifactRef, MathConfig,
    MethodContract, MethodProposal, ProofAction, Role, VerifiedMaterial,
};

/// One-line scaffold that the stub accepts (no cheat tokens).
pub fn scaffold(id: &str) -> String {
    format!("theorem {id}_ok : True := trivial\n")
}

/// Worked example (valid: contains `theorem`).
pub fn example(id: &str) -> String {
    format!("theorem {id}_ex : True := trivial\n")
}

#[allow(clippy::too_many_arguments)]
pub fn contract(
    id: &str,
    domain: &str,
    head: &str,
    subterms: &[&str],
    description: &str,
    tactic: &str,
) -> MethodContract {
    let bytes = scaffold(id);
    MethodContract {
        id: id.into(),
        name: format!("{id} method"),
        description: description.into(),
        parameters: vec!["n".into()],
        typical_target: format!("goals headed by {head}"),
        applicability: format!("applies to {domain} goals"),
        exclusions: String::new(),
        domains: vec![domain.into()],
        domain_uncertain: false,
        preconditions: vec![FormalCondition {
            predicate: "wellformed".into(),
            args: vec!["goal".into()],
        }],
        target: FormalStatement {
            text: format!("{head} property"),
            head: head.into(),
            subterms: subterms.iter().map(|item| (*item).into()).collect(),
        },
        action: ProofAction {
            tactic: tactic.into(),
            args: vec!["n".into()],
        },
        scaffold: LeanArtifactRef::from_bytes(&format!("{id}.lean"), bytes.as_bytes()),
        scaffold_source: bytes,
        obligations: vec![FormalObligation {
            statement: format!("{id} side condition holds"),
        }],
        verified_material: vec![VerifiedMaterial {
            id: format!("{id}-material"),
            summary: format!("worked {id} case"),
        }],
        verification_record: format!("vr-{id}-01"),
        depends_on: Vec::new(),
        version: "1.0.0".into(),
    }
}

/// 12-contract library. Heads repeat across pairs so similarity pools must
/// choose; descriptions avoid goal tokens for the `q-*` (quiet) contracts.
pub fn library_12() -> Vec<MethodContract> {
    vec![
        contract(
            "induction-nat",
            "nat",
            "forall-nat",
            &["succ", "zero", "motive"],
            "reasoning about counting numbers by stepwise descent",
            "induction",
        ),
        contract(
            "recursion-nat",
            "nat",
            "forall-nat",
            &["succ"],
            "structural decomposition of tally numerals",
            "recursion",
        ),
        contract(
            "cases-bool",
            "bool",
            "match-bool",
            &["true", "false"],
            "dichotomy on binary truth values",
            "cases",
        ),
        contract(
            "rewrite-add",
            "arith",
            "eq-add",
            &["lhs", "rhs", "add"],
            "equational replacement for summations",
            "rewrite",
        ),
        contract(
            "simp-arith",
            "arith",
            "eq-add",
            &["add"],
            "simplification procedures for plus expressions",
            "simp",
        ),
        contract(
            "ring-norm",
            "ring",
            "eq-ring",
            &["mul", "add", "pow"],
            "normalisation in commutative coefficient domains",
            "ring",
        ),
        contract(
            "omega-lia",
            "lia",
            "le-lin",
            &["le", "coeff"],
            "integer linear constraint resolution",
            "omega",
        ),
        contract(
            "contradiction",
            "logic",
            "false-elim",
            &["hyp", "neg"],
            "deriving absurdity from opposing hypotheses",
            "contradiction",
        ),
        contract(
            "contrapositive",
            "logic",
            "imp-prop",
            &["imp", "neg"],
            "inference via reversed implication with negation",
            "contrapositive",
        ),
        contract(
            "inversion",
            "induct",
            "eq-ctor",
            &["ctor", "inj"],
            "constructor injectivity analysis for inductive equalities",
            "inversion",
        ),
        contract(
            "apply-lemma",
            "general",
            "app-goal",
            &["lemma", "unify"],
            "forward chaining with a previously established fact",
            "apply",
        ),
        contract(
            "exact-assumption",
            "general",
            "app-goal",
            &["hyp"],
            "closing a target directly from the local context",
            "exact",
        ),
    ]
}

/// Ten labelled goals: text uses head + subterm tokens the correct contract
/// grounds on.
pub fn goals_10() -> Vec<(Goal, String)> {
    let rows = [
        ("forall-nat succ zero motive", "nat", "induction-nat"),
        ("forall-nat succ tally", "nat", "recursion-nat"),
        ("match-bool true false", "bool", "cases-bool"),
        ("eq-add lhs rhs add", "arith", "rewrite-add"),
        ("eq-add add simplify", "arith", "simp-arith"),
        ("eq-ring mul add pow", "ring", "ring-norm"),
        ("le-lin le coeff bound", "lia", "omega-lia"),
        ("false-elim hyp neg absurd", "logic", "contradiction"),
        ("imp-prop imp neg reverse", "logic", "contrapositive"),
        ("eq-ctor ctor inj discriminate", "induct", "inversion"),
    ];
    rows.into_iter()
        .map(|(text, domain, correct)| {
            (
                Goal {
                    text: text.to_string(),
                    head: text.split_whitespace().next().unwrap_or("").into(),
                    subterms: text
                        .split_whitespace()
                        .skip(1)
                        .map(str::to_string)
                        .collect(),
                    domain: domain.into(),
                },
                correct.to_string(),
            )
        })
        .collect()
}

/// 80 labelled goals for V5: the 10 above cycled ×8 with indexed subterms.
pub fn goals_80() -> Vec<(Goal, String)> {
    let base = goals_10();
    let mut goals = Vec::with_capacity(80);
    for round in 0..8 {
        for (goal, correct) in &base {
            let mut goal = goal.clone();
            goal.text = format!("{} round{round}", goal.text);
            goals.push((goal, correct.clone()));
        }
    }
    goals
}

/// Scripted assessor: correct contract scores 0.9, one distractor 0.95 with
/// narrow coverage (runoff target), everything else 0.1.
pub struct ScriptedAssessor {
    /// goal text → (correct id, distractor id).
    pub labels: Vec<(String, String, String)>,
}

impl ScriptedAssessor {
    /// Build from goals: distractor is the next contract in library order.
    pub fn for_goals(goals: &[(Goal, String)], library: &[MethodContract]) -> Self {
        let labels = goals
            .iter()
            .map(|(goal, correct)| {
                let position = library
                    .iter()
                    .position(|contract| &contract.id == correct)
                    .unwrap_or(0);
                let distractor = library[(position + 1) % library.len()].id.clone();
                (goal.text.clone(), correct.clone(), distractor)
            })
            .collect();
        Self { labels }
    }
}

impl mm_math_frame::Assessor for ScriptedAssessor {
    fn assess(&self, contract: &MethodContract, goal: &Goal) -> MethodProposal {
        let entry = self.labels.iter().find(|(text, _, _)| text == &goal.text);
        let (correct, distractor) = match entry {
            Some((_, correct, distractor)) => (correct.clone(), distractor.clone()),
            None => (String::new(), String::new()),
        };
        if contract.id == correct {
            MethodProposal {
                contract_id: contract.id.clone(),
                target_instance: format!(
                    "{} instance covering {}",
                    goal.text,
                    goal.subterms.join(" ")
                ),
                action: format!("{} n", contract.action.tactic),
                required_facts: vec!["wellformed".into()],
                supporting_evidence: vec![format!("{}-material", contract.id)],
                offers: true,
                role: Role::Main,
                score: 0.9,
            }
        } else if contract.id == distractor {
            // Grounded (names the goal head) but narrow: the runoff target.
            MethodProposal {
                contract_id: contract.id.clone(),
                target_instance: format!("{} instance via {}", goal.head, contract.target.text),
                action: format!("{} n", contract.action.tactic),
                required_facts: vec!["wellformed".into()],
                supporting_evidence: vec![format!("{}-material", contract.id)],
                offers: true,
                role: Role::Main,
                score: 0.95,
            }
        } else {
            MethodProposal {
                contract_id: contract.id.clone(),
                target_instance: format!("unrelated {}", contract.target.text),
                action: format!("{} n", contract.action.tactic),
                required_facts: Vec::new(),
                supporting_evidence: Vec::new(),
                offers: false,
                role: Role::Support,
                score: 0.1,
            }
        }
    }
}

/// Default test config (small budgets for speed).
pub fn test_config() -> MathConfig {
    MathConfig {
        max_compilations: 4,
        runoff_top: 10,
        selection_batch: 16,
        forbid_sorry: true,
        allowed_axioms: vec![
            "propext".into(),
            "Classical.choice".into(),
            "Quot.sound".into(),
        ],
        compile_timeout_ms: 5_000,
    }
}
