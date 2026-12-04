//! Delivery metric, Eq. 11 (evaluation module).
//!
//! Implemented exactly for evaluation: identity ceiling from original
//! sources, floor from the empty tree, admissibility `c(T)−f(T) ≥ 5`,
//! execution completion, provenance confirming tests exercised generated
//! code, and the zero-score rate.

use serde::{Deserialize, Serialize};

/// One delivered task: what the assembly produced and what it cost.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveryScore {
    /// Task id.
    pub task: String,
    /// Checks passed on the delivered tree.
    pub checks_passed: u32,
    /// Checks failed on the delivered tree.
    pub checks_failed: u32,
    /// The delivered tree builds and its tests ran to completion.
    pub execution_completed: bool,
    /// Tests exercised generated (not vendored) code.
    pub provenance_confirmed: bool,
}

/// Delivery report for one evaluation run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveryReport {
    /// Mean score over admissible tasks.
    pub score: f64,
    /// Tasks counted (admissible).
    pub admissible: usize,
    /// Tasks excluded by admissibility.
    pub inadmissible: usize,
    /// Share of admissible tasks scoring exactly zero.
    pub zero_rate: f64,
    /// Identity ceiling (original sources).
    pub ceiling: f64,
    /// Floor (empty tree).
    pub floor: f64,
}

/// Score one task: pass share with admissibility
/// `checks_passed − checks_failed ≥ 5`, execution completion, and
/// provenance confirmation. Inadmissible tasks score nothing and are
/// excluded (reported, never silently kept).
pub fn score_task(task: &DeliveryScore) -> Option<f64> {
    let margin = task.checks_passed as i64 - task.checks_failed as i64;
    if margin < 5 {
        return None;
    }
    if !task.execution_completed {
        return None;
    }
    if !task.provenance_confirmed {
        return None;
    }
    let total = task.checks_passed + task.checks_failed;
    if total == 0 {
        return None;
    }
    Some(task.checks_passed as f64 / total as f64)
}

/// Aggregate one evaluation run.
#[must_use]
pub fn report(tasks: &[DeliveryScore], ceiling: f64, floor: f64) -> DeliveryReport {
    let mut scores = Vec::new();
    let mut inadmissible = 0;
    for task in tasks {
        match score_task(task) {
            Some(score) => scores.push(score),
            None => inadmissible += 1,
        }
    }
    let admissible = scores.len();
    let score = if admissible == 0 {
        0.0
    } else {
        scores.iter().sum::<f64>() / admissible as f64
    };
    let zero_rate = if admissible == 0 {
        0.0
    } else {
        scores.iter().filter(|score| **score == 0.0).count() as f64 / admissible as f64
    };
    DeliveryReport {
        score,
        admissible,
        inadmissible,
        zero_rate,
        ceiling,
        floor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(passed: u32, failed: u32) -> DeliveryScore {
        DeliveryScore {
            task: "t".into(),
            checks_passed: passed,
            checks_failed: failed,
            execution_completed: true,
            provenance_confirmed: true,
        }
    }

    #[test]
    fn admissibility_margin() {
        assert!(score_task(&task(5, 0)).is_some());
        assert!(score_task(&task(3, 0)).is_none());
        assert!(score_task(&task(9, 4)).is_some());
        assert!(score_task(&task(8, 4)).is_none());
    }

    #[test]
    fn completion_and_provenance_required() {
        let mut incomplete = task(9, 0);
        incomplete.execution_completed = false;
        assert!(score_task(&incomplete).is_none());
        let mut unproven = task(9, 0);
        unproven.provenance_confirmed = false;
        assert!(score_task(&unproven).is_none());
    }

    #[test]
    fn aggregation_counts_admissible() {
        let tasks = vec![task(9, 0), task(7, 1), task(3, 0)];
        let report = report(&tasks, 1.0, 0.0);
        assert_eq!(report.admissible, 2);
        assert_eq!(report.inadmissible, 1);
        assert!((report.score - (1.0 + 0.875) / 2.0).abs() < 1e-9);
        assert_eq!(report.zero_rate, 0.0);
    }
}
