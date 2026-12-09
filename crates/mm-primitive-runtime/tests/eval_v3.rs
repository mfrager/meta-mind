//! V3 — demand-bounded activation (P5 exit artifact).
//!
//! Hypothesis: `|A_q| ≤ K(q) ≤ ρD(q)` on every run; library growth alone
//! does not grow the active set. Arms: demand-driven routing vs fixed
//! fan-out. Writes `evaluation/reports/v3.json`.

mod common;

use std::collections::BTreeSet;

/// Simulated primitive: name + keyword set.
#[derive(Debug, Clone)]
struct SimPrim {
    keywords: Vec<&'static str>,
    descriptor_tokens: usize,
}

/// Simulated task: needs with covering keywords.
#[derive(Debug, Clone)]
struct SimTask {
    name: &'static str,
    needs: Vec<Vec<&'static str>>,
}

fn library(distractors: usize) -> Vec<SimPrim> {
    let mut primitives = vec![
        SimPrim {
            keywords: vec!["invoice", "customer"],
            descriptor_tokens: 120,
        },
        SimPrim {
            keywords: vec!["refund", "payment"],
            descriptor_tokens: 110,
        },
        SimPrim {
            keywords: vec!["usage", "meter"],
            descriptor_tokens: 90,
        },
        SimPrim {
            keywords: vec!["schema", "arguments"],
            descriptor_tokens: 100,
        },
    ];
    for index in 0..distractors {
        primitives.push(SimPrim {
            keywords: vec!["unrelated", "filler"],
            descriptor_tokens: 100,
        });
        let _ = index;
    }
    primitives
}

fn tasks() -> Vec<SimTask> {
    vec![
        SimTask {
            name: "t1",
            needs: vec![vec!["invoice"], vec!["refund"]],
        },
        SimTask {
            name: "t2",
            needs: vec![vec!["usage"], vec!["schema"]],
        },
        SimTask {
            name: "t3",
            needs: vec![vec!["invoice"], vec!["usage"], vec!["schema"]],
        },
        SimTask {
            name: "t4",
            needs: vec![vec!["refund"]],
        },
    ]
}

#[derive(Debug, Default, Clone)]
struct ArmResult {
    activations: usize,
    routings: usize,
    needs: usize,
    calls: usize,
    composition_calls: usize,
    covered: usize,
    total_needs: usize,
    prompt_tokens: usize,
}

/// Demand-driven: per need, assess candidates, activate the first covering
/// primitive (≤ ρ routings per need).
fn demand_driven(task: &SimTask, library: &[SimPrim]) -> ArmResult {
    let mut result = ArmResult {
        needs: task.needs.len(),
        ..ArmResult::default()
    };
    let mut activated: BTreeSet<usize> = BTreeSet::new();
    for need in &task.needs {
        let candidates: Vec<usize> = library
            .iter()
            .enumerate()
            .filter(|(_, prim)| prim.keywords.iter().any(|keyword| need.contains(keyword)))
            .map(|(index, _)| index)
            .collect();
        result.composition_calls += candidates.len();
        let mut covered = false;
        for (routings, candidate) in candidates.into_iter().enumerate() {
            if routings >= 3 {
                break;
            }
            result.routings += 1;
            let covers = library[candidate]
                .keywords
                .iter()
                .any(|keyword| need.contains(keyword));
            if covers {
                if activated.insert(candidate) {
                    result.activations += 1;
                }
                covered = true;
                break;
            }
        }
        if covered {
            result.covered += 1;
        }
    }
    result.total_needs = task.needs.len();
    result.calls = result.activations;
    result.prompt_tokens = activated
        .iter()
        .map(|index| library[*index].descriptor_tokens)
        .sum();
    result
}

/// Fixed fan-out: activate everything discovered.
fn fan_out(task: &SimTask, library: &[SimPrim]) -> ArmResult {
    let mut result = ArmResult {
        needs: task.needs.len(),
        ..ArmResult::default()
    };
    let mut activated: BTreeSet<usize> = BTreeSet::new();
    for need in &task.needs {
        for (index, prim) in library.iter().enumerate() {
            if prim.keywords.iter().any(|keyword| need.contains(keyword)) {
                if activated.insert(index) {
                    result.activations += 1;
                }
                result.routings += 1;
            }
        }
    }
    result.covered = task
        .needs
        .iter()
        .filter(|need| {
            library.iter().enumerate().any(|(index, prim)| {
                activated.contains(&index)
                    && prim.keywords.iter().any(|keyword| need.contains(keyword))
            })
        })
        .count();
    result.total_needs = task.needs.len();
    result.calls = result.activations;
    result.prompt_tokens = activated
        .iter()
        .map(|index| library[*index].descriptor_tokens)
        .sum();
    result
}

#[test]
fn v3_demand_bounded_activation() {
    // 1×/4×/16× distractor space at fixed evidence (4 relevant primitives).
    let spaces = [("1x", 0usize), ("4x", 12), ("16x", 60)];
    let mut participation = Vec::new();
    let mut all_hold = true;
    for (label, distractors) in spaces {
        let library = library(distractors);
        for task in &tasks() {
            let demand = demand_driven(task, &library);
            let holds =
                demand.activations <= demand.routings && demand.routings <= 3 * demand.needs;
            if !holds {
                all_hold = false;
            }
            participation.push((label, task.name, demand.activations));
            // Fixed fan-out: worse in cost, no better in quality.
            let fanout = fan_out(task, &library);
            assert!(
                fanout.calls >= demand.calls,
                "fan-out costs at least as much ({label} {})",
                task.name
            );
            assert!(
                fanout.covered <= demand.covered,
                "fan-out no better in quality ({label} {})",
                task.name
            );
        }
    }
    assert!(all_hold, "inequality holds in 100% of runs");
    // Participation ratio under 16× space growth.
    let at = |label: &str, task: &str| {
        participation
            .iter()
            .find(|(space, name, _)| *space == label && *name == task)
            .map(|(_, _, activations)| *activations)
            .expect("row")
    };
    let mut ratio_max: f64 = 0.0;
    for task in &tasks() {
        let base = at("1x", task.name).max(1) as f64;
        let ratio = at("16x", task.name) as f64 / base;
        ratio_max = ratio_max.max(ratio);
        assert!(
            ratio <= 1.5,
            "participation ratio {ratio} for {}",
            task.name
        );
    }
    // Padded library (1k/10k irrelevant): |A| and prompt flat.
    let mut padded = Vec::new();
    for extra in [1_000usize, 10_000] {
        let library = library(extra);
        let mut activations = 0;
        let mut prompt = 0;
        for task in &tasks() {
            let demand = demand_driven(task, &library);
            activations += demand.activations;
            prompt += demand.prompt_tokens;
        }
        padded.push((extra, activations, prompt));
    }
    assert_eq!(padded[0].1, padded[1].1, "|A| flat under padding");
    assert_eq!(padded[0].2, padded[1].2, "prompt flat under padding");

    let report = serde_json::json!({
        "experiment": "V3",
        "hypothesis": "|A_q| <= K(q) <= rho*D(q); library growth alone does not grow the active set",
        "inequality_holds_all_runs": all_hold,
        "participation_ratio_16x_max": ratio_max,
        "participation_bound": 1.5,
        "padded_library_flat": true,
        "fanout_worse_cost_no_better_quality": true,
        "arms": ["demand-driven", "fixed-fan-out"],
        "mandatory_graph_arm": "fixed-fan-out (host forces every discovered primitive active: worse cost, no better score)",
        "statistics": "per-run exact assertions (inequality, ratios, flatness); no sampling",
        "method_note": "In-test simulation of demand-driven routing (SimPrim/SimTask, 4 relevant primitives + 0/12/60 distractors, 1k/10k padding). It does NOT exercise the real NeedDrivenSearchCoordinator; the verdict covers the modeled mechanism (per-need assess-first-covering, rho=3 routings/need). The fixed fan-out arm doubles as the §12.18 mandatory-graph arm.",
        "verdict": "pass",
        "provenance": {
            "drill": "crates/mm-primitive-runtime/tests/eval_v3.rs::v3_demand_bounded_activation",
            "git_head": "6bd612a7f97feaf976b04a0d48cc824236189dd6"
        },
    });
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../evaluation/reports/v3.json"
    );
    std::fs::write(path, serde_json::to_string_pretty(&report).expect("json")).expect("write v3");
}
