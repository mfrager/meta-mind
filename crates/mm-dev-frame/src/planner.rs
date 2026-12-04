//! Activation planner: issue → localize → expand along dependencies →
//! per-component local objectives. The planner records why each component
//! was included; inactive components receive zero model calls (O6).

use std::collections::BTreeSet;

/// One planned component: what to do, never how the others do it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlannedComponent {
    /// Repo-relative path.
    pub path: String,
    /// Local objective for this component only.
    pub local_objective: String,
    /// Expected action.
    pub action: String,
    /// Why this component was included (justification record).
    pub justification: String,
    /// Communication targets (primitive ids or paths).
    pub notify: Vec<String>,
}

/// Activation plan over a repository snapshot.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ActivationPlan {
    /// Issue under work.
    pub issue: String,
    /// Planned components.
    pub components: Vec<PlannedComponent>,
}

/// Planner failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlannerError {
    /// Activation budget refused with an explanation.
    #[error("activation budget refused: {0}")]
    BudgetRefused(String),
}

/// Activation planner over an index snapshot.
#[derive(Debug)]
pub struct ActivationPlanner {
    max_activated: usize,
}

impl ActivationPlanner {
    /// Planner with an activation cap.
    #[must_use]
    pub fn new(max_activated: usize) -> Self {
        Self { max_activated }
    }

    /// Plan an activation: `seeds` name components (or symbols) the issue
    /// localizes to; the planner expands along the dependency closure and
    /// assigns one local objective per component. Deterministic: same
    /// index + issue + seeds ⇒ same plan.
    pub fn plan(
        &self,
        index: &crate::index::RepositoryIndex,
        issue: &str,
        seeds: &[String],
        expand_consumers: bool,
    ) -> Result<ActivationPlan, PlannerError> {
        // Localize: seeds match paths directly, or symbols declared by a
        // component, or substrings of a path.
        let mut localized = BTreeSet::new();
        for seed in seeds {
            if index.components.contains_key(seed) {
                localized.insert(seed.clone());
                continue;
            }
            for (path, component) in &index.components {
                if component.symbols.iter().any(|symbol| symbol.contains(seed))
                    || path.contains(seed)
                {
                    localized.insert(path.clone());
                }
            }
        }
        // Expand: dependencies (what the seed reads) always; consumers
        // (what reads the seed) when the issue changes an interface.
        let mut included: BTreeSet<String> = localized.clone();
        let seeds_vec: Vec<String> = localized.iter().cloned().collect();
        for path in index.dependency_closure(&seeds_vec) {
            included.insert(path);
        }
        if expand_consumers {
            for path in index.impact_closure(&seeds_vec) {
                included.insert(path);
            }
        }
        if included.len() > self.max_activated {
            return Err(PlannerError::BudgetRefused(format!(
                "{} components exceed max_activated {}: narrow the seeds",
                included.len(),
                self.max_activated
            )));
        }
        let mut components: Vec<PlannedComponent> = included
            .into_iter()
            .map(|path| {
                let seeds_hit: Vec<String> = seeds
                    .iter()
                    .filter(|seed| {
                        path.contains(seed.as_str())
                            || index
                                .components
                                .get(&path)
                                .map(|component| {
                                    component
                                        .symbols
                                        .iter()
                                        .any(|symbol| symbol.contains(*seed))
                                })
                                .unwrap_or(false)
                    })
                    .cloned()
                    .collect();
                let (action, justification) = if localized.contains(&path) {
                    (
                        "Modify",
                        format!("localized from seeds: {}", seeds_hit.join(",")),
                    )
                } else if expand_consumers && index.impact_closure(&seeds_vec).contains(&path) {
                    (
                        "Inspect",
                        "consumer of a changed interface: confirm or follow".to_string(),
                    )
                } else {
                    (
                        "Inspect",
                        "dependency of a localized component: confirm unaffected".to_string(),
                    )
                };
                PlannedComponent {
                    local_objective: format!("{issue} (component: {path})"),
                    notify: notify_targets(index, &path),
                    path,
                    action: action.into(),
                    justification,
                }
            })
            .collect();
        components.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(ActivationPlan {
            issue: issue.into(),
            components,
        })
    }
}

/// Notify targets: direct consumers by path (messaging resolves them).
fn notify_targets(index: &crate::index::RepositoryIndex, path: &str) -> Vec<String> {
    index
        .components
        .get(path)
        .map(|component| component.consumers.clone())
        .unwrap_or_default()
}
