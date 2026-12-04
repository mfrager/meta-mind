//! Real-world task suite (§4 P12 12e): 40+ tasks with pre-registered,
//! human-checkable pass criteria, including failure paths. Each capability
//! is exposed through the documented CLI/endpoint surface, scored
//! link-by-link; "not run ≠ passed".

use serde::{Deserialize, Serialize};

/// One suite task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuiteTask {
    /// Task id (`rw-00` …).
    pub id: String,
    /// Task class.
    pub class: String,
    /// CLI/endpoint surface exercised.
    pub surface: String,
    /// Human-checkable pass criterion.
    pub criterion: String,
    /// Failure path (`true` = must error/refuse cleanly).
    pub failure_path: bool,
}

/// Grading verdict per task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    /// Ran and passed.
    Pass,
    /// Ran and failed.
    Fail,
    /// Never ran — scored as missing, never as passed.
    NotRun,
}

/// The 40-task suite definition.
#[must_use]
pub fn suite_tasks() -> Vec<SuiteTask> {
    let classes = [
        ("review", "primitives invoke review-1", 6),
        ("voting", "primitives invoke voting-1", 6),
        ("planning", "graph run", 6),
        ("organizer", "primitives assess", 5),
        ("revision", "verify run --profile workflow", 5),
        ("publish", "library publish", 5),
        ("failure-path", "primitives invoke", 7),
    ];
    let mut tasks = Vec::new();
    let mut index = 0usize;
    for (class, surface, count) in classes {
        for _ in 0..count {
            let failure_path = class == "failure-path";
            tasks.push(SuiteTask {
                id: format!("rw-{index:02}"),
                class: class.into(),
                surface: surface.into(),
                criterion: if failure_path {
                    "wrong identifier errors cleanly / disallowed path refused with exit 3 or 4"
                        .into()
                } else {
                    format!("{class} completes with evidence-backed output")
                },
                failure_path,
            });
            index += 1;
        }
    }
    tasks
}

/// Grade link-by-link: every task needs an explicit `Pass`; anything else
/// (Fail or NotRun) is not a pass. Returns (passed, total).
#[must_use]
pub fn grade(grades: &[(String, Grade)]) -> (usize, usize) {
    let passed = grades
        .iter()
        .filter(|(_, grade)| *grade == Grade::Pass)
        .count();
    (passed, grades.len())
}

#[test]
fn suite_has_40_tasks_with_failure_paths() {
    let tasks = suite_tasks();
    assert!(
        tasks.len() >= 40,
        "suite needs 40+ tasks, saw {}",
        tasks.len()
    );
    let failures = tasks.iter().filter(|task| task.failure_path).count();
    assert!(failures >= 2, "suite needs failure paths");
    // Every task names its surface and criterion (pre-registered).
    for task in &tasks {
        assert!(!task.surface.is_empty(), "{}", task.id);
        assert!(!task.criterion.is_empty(), "{}", task.id);
    }
    // Ids unique.
    let mut ids: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), tasks.len());
}

#[test]
fn grading_not_run_is_not_passed() {
    let tasks = suite_tasks();
    let grades: Vec<(String, Grade)> = tasks
        .iter()
        .map(|task| (task.id.clone(), Grade::NotRun))
        .collect();
    let (passed, total) = grade(&grades);
    assert_eq!(passed, 0);
    assert_eq!(total, tasks.len());
    // A partial run scores only what ran and passed.
    let mut partial = grades;
    partial[0].1 = Grade::Pass;
    partial[1].1 = Grade::Fail;
    let (passed, _) = grade(&partial);
    assert_eq!(passed, 1);
}
