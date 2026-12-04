//! Integration: 12-contract library × 10 goals → advertise → gate → rank →
//! select → compile (stub) → repair path.

mod common;

use common::{goals_10, library_12, test_config, ScriptedAssessor};
use mm_math_frame::{MathCoordinator, MethodProposal};

#[tokio::test]
async fn integration_select_compile_repair() {
    let library = library_12();
    let goals = goals_10();
    let assessor = ScriptedAssessor::for_goals(&goals, &library);
    let coordinator = MathCoordinator::new(test_config());
    let mut proved = 0usize;
    for (goal, correct) in &goals {
        let mut runner = mm_math_frame::StubLeanRunner::accepting();
        let report = coordinator
            .prove(&library, goal, &assessor, &mut runner, |source, _| {
                source.to_string()
            })
            .await
            .expect("prove runs");
        let attempt = report.attempt.expect("top contract selected");
        assert!(attempt.success, "goal {correct} should prove with stub");
        assert!(attempt.cheats.is_empty());
        // The correct contract is selected or ranked in the top 5 after
        // gate + runoff (distractor starts 0.05 higher but covers less).
        assert!(
            report.ranked.iter().take(5).any(|id| id == correct),
            "correct {correct} ranked {ranked:?}",
            ranked = report.ranked
        );
        proved += usize::from(attempt.success);
    }
    assert_eq!(proved, goals.len());
}

#[tokio::test]
async fn integration_repair_path_recovers() {
    use mm_math_frame::{MathConfig, StubLeanRunner};
    let config = MathConfig {
        max_compilations: 3,
        ..test_config()
    };
    let mut runner = StubLeanRunner::failing_on("BROKEN");
    let attempt =
        mm_math_frame::prove_with_repair(&mut runner, &config, "demo", "BROKEN source", |_, _| {
            "theorem demo_ok : True := trivial\n".to_string()
        })
        .await
        .expect("repair runs");
    assert!(attempt.success);
    assert_eq!(attempt.compilations, 2);
    assert!(attempt.cheats.is_empty());
}

#[test]
fn integration_ranking_deterministic_across_runs() {
    let library = library_12();
    let goals = goals_10();
    let assessor = ScriptedAssessor::for_goals(&goals, &library);
    let first: Vec<Vec<String>> = goals
        .iter()
        .map(|(goal, _)| rank_ids(&library, goal, &assessor))
        .collect();
    let second: Vec<Vec<String>> = goals
        .iter()
        .map(|(goal, _)| rank_ids(&library, goal, &assessor))
        .collect();
    assert_eq!(first, second);
}

fn rank_ids(
    library: &[mm_math_frame::MethodContract],
    goal: &mm_math_frame::Goal,
    assessor: &ScriptedAssessor,
) -> Vec<String> {
    let mut proposals: Vec<MethodProposal> =
        mm_math_frame::advertise::advertise(library, goal, assessor, 16);
    mm_math_frame::gate::apply_gate(&mut proposals, library, goal);
    mm_math_frame::gate::rank(&mut proposals);
    mm_math_frame::gate::runoff(&mut proposals, goal, 10);
    proposals.into_iter().map(|item| item.contract_id).collect()
}
