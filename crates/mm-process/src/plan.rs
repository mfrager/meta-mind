//! Plans: execution shape plus expiry, compiled to ephemeral templates.
//!
//! A plan is a goal with a structure (`flat`, `tree`, `markdown`). Compiling
//! a plan produces an ephemeral template: retained 7 days after its instance
//! completes, unless `persist_template` is set. `never_expires` plans bypass
//! expiry; expired plans hide from listings and a daily sweep archives them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{ProcessError, Result};
use crate::plan_builder::PlanStepDraft;
use crate::template::{ProcessStep, ProcessTemplate, ProcessType, StepType};

/// Plan execution shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStructure {
    /// Sequential steps with dependency guards.
    Flat,
    /// Depth-bounded branches; siblings may run in parallel.
    Tree,
    /// Heading sections plus a synthesized report step.
    Markdown,
}

impl PlanStructure {
    /// Parse the stored form.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "flat" => Some(PlanStructure::Flat),
            "tree" => Some(PlanStructure::Tree),
            "markdown" => Some(PlanStructure::Markdown),
            _ => None,
        }
    }

    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            PlanStructure::Flat => "flat",
            PlanStructure::Tree => "tree",
            PlanStructure::Markdown => "markdown",
        }
    }
}

/// Plan lifecycle. `Expired` and `Archived` are additive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// Created but not started.
    Draft,
    /// Running.
    Active,
    /// Paused by the operator.
    Paused,
    /// Finished successfully.
    Done,
    /// Cancelled by the operator.
    Cancelled,
    /// Failed.
    Failed,
    /// Stopped.
    Stopped,
    /// Completed.
    Completed,
    /// Abandoned.
    Abandoned,
    /// Past `expires_at_ms` and hidden from listings.
    Expired,
    /// Expired and swept; data retained.
    Archived,
}

impl PlanStatus {
    /// Whether the plan is terminal.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            PlanStatus::Done
                | PlanStatus::Cancelled
                | PlanStatus::Failed
                | PlanStatus::Stopped
                | PlanStatus::Completed
                | PlanStatus::Abandoned
                | PlanStatus::Archived
        )
    }
}

/// A durable plan that can compile to a process template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// Plan id.
    pub id: String,
    /// Owning session.
    pub session_id: String,
    /// One-line goal.
    pub goal: String,
    /// Optional longer description.
    #[serde(default)]
    pub description: Option<String>,
    /// Execution shape.
    pub structure: PlanStructure,
    /// Markdown source (always kept; decoded steps live beside it).
    #[serde(default)]
    pub markdown: String,
    /// Decoded steps for flat/tree plans.
    #[serde(default)]
    pub steps: Vec<PlanStepDraft>,
    /// Linked process instance URI, when started.
    #[serde(default)]
    pub process_uri: Option<String>,
    /// Expiry time, epoch milliseconds.
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
    /// Bypass expiry.
    #[serde(default)]
    pub never_expires: bool,
    /// Optional doc path, workspace-confined.
    #[serde(default)]
    pub doc_path: Option<String>,
    /// Derived template URI, when compiled.
    #[serde(default)]
    pub derived_template_uri: Option<String>,
    /// Make the derived template durable instead of ephemeral.
    #[serde(default)]
    pub persist_template: bool,
    /// Lifecycle status.
    pub status: PlanStatus,
    /// Optimistic-concurrency revision.
    pub revision: u64,
    /// Creation time.
    pub created_at_ms: u64,
    /// Last update time.
    pub updated_at_ms: u64,
}

impl Plan {
    /// Whether the plan is expired at `now_ms`.
    pub fn is_expired(&self, now_ms: u64) -> bool {
        if self.never_expires || self.status.is_terminal() {
            return false;
        }
        self.expires_at_ms
            .is_some_and(|deadline| now_ms >= deadline)
    }

    /// Mark expired. Returns true when the status changed.
    pub fn mark_expired(&mut self, now_ms: u64) -> bool {
        if self.status == PlanStatus::Expired || self.status == PlanStatus::Archived {
            return false;
        }
        if self.is_expired(now_ms) {
            self.status = PlanStatus::Expired;
            self.updated_at_ms = now_ms;
            self.revision = self.revision.saturating_add(1);
            return true;
        }
        false
    }

    /// Archive an expired plan. Returns true when the status changed.
    pub fn mark_archived(&mut self, now_ms: u64) -> bool {
        if self.status != PlanStatus::Expired {
            return false;
        }
        self.status = PlanStatus::Archived;
        self.updated_at_ms = now_ms;
        self.revision = self.revision.saturating_add(1);
        true
    }
}

/// Compile a plan to an ephemeral process template.
///
/// - flat: sequential steps; dependencies become guard order.
/// - tree: depth-first steps; siblings at the same depth share a
///   `parallel_group` so they may run together.
/// - markdown: `##` heading sections become steps in order, plus a
///   synthesized final "report" step.
/// - Conflicting dependencies fail with `PLAN_STRUCTURE_INVALID`.
/// - Derived templates are ephemeral with a 7-day retention unless the plan
///   sets `persist_template`.
pub fn compile_to_template(
    plan: &Plan,
    template_uri: &str,
    author: &str,
    now_ms: u64,
) -> Result<ProcessTemplate> {
    if plan.goal.trim().is_empty() {
        return Err(ProcessError::PlanStructureInvalid(
            "a plan needs a non-empty goal to compile".into(),
        ));
    }
    let steps = match plan.structure {
        PlanStructure::Flat => compile_flat(plan)?,
        PlanStructure::Tree => compile_tree(plan)?,
        PlanStructure::Markdown => compile_markdown(plan, template_uri),
    };
    let template = ProcessTemplate {
        uri: template_uri.into(),
        label: format!("plan: {}", plan.goal.trim()),
        description: plan.description.clone(),
        process_type: ProcessType::LlmOperations,
        parallel_enabled: steps.iter().any(|step| step.parallel_group.is_some()),
        batch: None,
        process_doc: plan.doc_path.clone(),
        steps,
        version: 1,
        derived_from_plan: Some(plan.id.clone()),
        ephemeral: !plan.persist_template,
        created_at_ms: now_ms,
        created_by: author.into(),
        content_hash: String::new(),
    };
    crate::template::validate_template(&template)?;
    Ok(template)
}

fn step_uri(template_uri: &str, index: usize) -> String {
    format!("{template_uri}/step{}", index + 1)
}

fn base_step(template_uri: &str, index: usize, title: &str, detail: &str) -> ProcessStep {
    let instructions = if detail.trim().is_empty() {
        title.trim().to_owned()
    } else {
        format!("{}\n{}", title.trim(), detail.trim())
    };
    ProcessStep {
        uri: step_uri(template_uri, index),
        order: (index + 1) as u32,
        label: title.trim().chars().take(200).collect(),
        instructions_template: instructions.chars().take(8_000).collect(),
        step_type: StepType::LlmToolLoop,
        tools_allowed: vec!["conversation.topic".into()],
        wait: None,
        parallel_group: None,
        output_bindings: vec!["reply".into()],
        timeout_ms: None,
        depends_on: vec![],
        subprocess_template: None,
    }
}

fn compile_flat(plan: &Plan) -> Result<Vec<ProcessStep>> {
    if plan.steps.is_empty() {
        return Err(ProcessError::PlanStructureInvalid(
            "a flat plan needs decoded steps to compile".into(),
        ));
    }
    let mut ordered = plan.steps.clone();
    ordered.sort_by_key(|step| step.order);
    let mut uris_by_order: BTreeMap<u32, String> = BTreeMap::new();
    for (index, step) in ordered.iter().enumerate() {
        uris_by_order.insert(step.order, step_uri(&plan.id, index));
    }
    let mut steps = Vec::with_capacity(ordered.len());
    for (index, draft) in ordered.iter().enumerate() {
        let mut step = base_step(
            &plan.id,
            index,
            &draft.title,
            draft.detail.as_deref().unwrap_or(""),
        );
        let mut dependencies = BTreeSet::new();
        for dependency in &draft.deps {
            let Some(uri) = uris_by_order.get(dependency) else {
                return Err(ProcessError::PlanStructureInvalid(format!(
                    "flat step `{}` depends on unknown order {dependency}",
                    draft.title
                )));
            };
            if dependency >= &draft.order {
                return Err(ProcessError::PlanStructureInvalid(format!(
                    "flat step `{}` depends on a later step",
                    draft.title
                )));
            }
            dependencies.insert(uri.clone());
        }
        if index > 0 && dependencies.is_empty() {
            dependencies.insert(step_uri(&plan.id, index - 1));
        }
        step.depends_on = dependencies.into_iter().collect();
        steps.push(step);
    }
    Ok(steps)
}

fn compile_tree(plan: &Plan) -> Result<Vec<ProcessStep>> {
    if plan.steps.is_empty() {
        return Err(ProcessError::PlanStructureInvalid(
            "a tree plan needs decoded steps to compile".into(),
        ));
    }
    let mut ordered = plan.steps.clone();
    ordered.sort_by_key(|step| (step.depth, step.order));
    let mut steps = Vec::with_capacity(ordered.len());
    let mut last_at_depth: BTreeMap<u32, String> = BTreeMap::new();
    let mut siblings: BTreeMap<(u32, String), Vec<usize>> = BTreeMap::new();
    for (index, draft) in ordered.iter().enumerate() {
        let mut step = base_step(
            &plan.id,
            index,
            &draft.title,
            draft.detail.as_deref().unwrap_or(""),
        );
        if draft.depth > 0 {
            if let Some(parent) = last_at_depth.get(&draft.depth.saturating_sub(1)) {
                step.depends_on.push(parent.clone());
                let key = (draft.depth, parent.clone());
                siblings.entry(key).or_default().push(index);
            }
        }
        last_at_depth.insert(draft.depth, step.uri.clone());
        steps.push(step);
    }
    for ((_, _), members) in siblings.iter() {
        if members.len() > 1 {
            // Sibling order within the group decides nothing; the group id is
            // the parent step URI so the engine can schedule them together.
            let group = steps[members[0]]
                .depends_on
                .first()
                .cloned()
                .unwrap_or_default();
            for member in members {
                steps[*member].parallel_group = Some(group.clone());
            }
        }
    }
    // Guard order: every step also waits for its DFS predecessor so a skipped
    // dependency can never run before its parent finished.
    for index in 1..steps.len() {
        let predecessor = steps[index - 1].uri.clone();
        if !steps[index].depends_on.contains(&predecessor) && steps[index].parallel_group.is_none()
        {
            steps[index].depends_on.push(predecessor);
        }
    }
    Ok(steps)
}

fn compile_markdown(plan: &Plan, template_uri: &str) -> Vec<ProcessStep> {
    let mut sections = Vec::new();
    let mut current: Option<(String, Vec<String>)> = None;
    for line in plan.markdown.lines() {
        if let Some(heading) = line.strip_prefix("## ").map(str::trim) {
            if !heading.is_empty() {
                if let Some((title, body)) = current.take() {
                    sections.push((title, body.join("\n")));
                }
                current = Some((heading.to_owned(), Vec::new()));
            }
        } else if let Some((_, body)) = current.as_mut() {
            body.push(line.to_owned());
        }
    }
    if let Some((title, body)) = current.take() {
        sections.push((title, body.join("\n")));
    }
    if sections.is_empty() {
        let fallback = if plan.markdown.trim().is_empty() {
            plan.goal.clone()
        } else {
            plan.markdown.clone()
        };
        sections.push(("Work through the plan".into(), fallback));
    }
    let mut steps = Vec::with_capacity(sections.len() + 1);
    for (index, (title, body)) in sections.iter().enumerate() {
        let mut step = base_step(template_uri, index, title, body);
        if index > 0 {
            step.depends_on.push(step_uri(template_uri, index - 1));
        }
        steps.push(step);
    }
    let report_index = sections.len();
    let mut report = base_step(
        template_uri,
        report_index,
        "Report",
        "Summarize what was done, what changed, and what remains open.",
    );
    if report_index > 0 {
        report
            .depends_on
            .push(step_uri(template_uri, report_index - 1));
    }
    steps.push(report);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_builder::{PlanStepDraft, PlanType};

    fn flat_plan() -> Plan {
        Plan {
            id: "mmd:plan/01P".into(),
            session_id: "s".into(),
            goal: "Fix the auth test".into(),
            description: None,
            structure: PlanStructure::Flat,
            markdown: "## One\n## Two".into(),
            steps: vec![
                PlanStepDraft {
                    order: 1,
                    title: "Reproduce".into(),
                    detail: None,
                    depth: 0,
                    deps: vec![],
                },
                PlanStepDraft {
                    order: 2,
                    title: "Fix".into(),
                    detail: None,
                    depth: 0,
                    deps: vec![1],
                },
            ],
            process_uri: None,
            expires_at_ms: None,
            never_expires: false,
            doc_path: None,
            derived_template_uri: None,
            persist_template: false,
            status: PlanStatus::Draft,
            revision: 0,
            created_at_ms: 1,
            updated_at_ms: 1,
        }
    }

    #[test]
    fn flat_compiles_to_sequential_guarded_steps() {
        let plan = flat_plan();
        let template = compile_to_template(&plan, "mmd:process/01T", "tests", 2).unwrap();
        assert_eq!(template.steps.len(), 2);
        assert!(template.steps[1]
            .depends_on
            .contains(&template.steps[0].uri));
        assert!(template.ephemeral);
        assert_eq!(template.derived_from_plan.as_deref(), Some("mmd:plan/01P"));
        let _ = PlanType::Flat;
    }

    #[test]
    fn later_or_missing_dependencies_fail() {
        let mut plan = flat_plan();
        plan.steps[0].deps = vec![2];
        assert!(compile_to_template(&plan, "mmd:process/01T", "tests", 2).is_err());
        let mut plan = flat_plan();
        plan.steps[1].deps = vec![9];
        assert!(compile_to_template(&plan, "mmd:process/01T", "tests", 2).is_err());
    }

    #[test]
    fn tree_siblings_share_a_parallel_group() {
        let mut plan = flat_plan();
        plan.structure = PlanStructure::Tree;
        plan.steps = vec![
            PlanStepDraft {
                order: 1,
                title: "Root".into(),
                detail: None,
                depth: 0,
                deps: vec![],
            },
            PlanStepDraft {
                order: 2,
                title: "Left".into(),
                detail: None,
                depth: 1,
                deps: vec![],
            },
            PlanStepDraft {
                order: 3,
                title: "Right".into(),
                detail: None,
                depth: 1,
                deps: vec![],
            },
        ];
        let template = compile_to_template(&plan, "mmd:process/01T", "tests", 2).unwrap();
        assert!(template.parallel_enabled);
        let groups = template.steps[1].parallel_group.clone();
        assert!(groups.is_some());
        assert_eq!(template.steps[2].parallel_group, groups);
    }

    #[test]
    fn markdown_compiles_headings_plus_a_report() {
        let mut plan = flat_plan();
        plan.structure = PlanStructure::Markdown;
        plan.steps = vec![];
        let template = compile_to_template(&plan, "mmd:process/01T", "tests", 2).unwrap();
        assert_eq!(template.steps.len(), 3);
        assert_eq!(template.steps[2].label, "Report");
    }

    #[test]
    fn expiry_hides_then_archives() {
        let mut plan = flat_plan();
        plan.expires_at_ms = Some(100);
        assert!(!plan.is_expired(50));
        assert!(plan.mark_expired(100));
        assert_eq!(plan.status, PlanStatus::Expired);
        assert!(plan.mark_archived(200));
        assert_eq!(plan.status, PlanStatus::Archived);
        let mut plan = flat_plan();
        plan.never_expires = true;
        plan.expires_at_ms = Some(100);
        assert!(!plan.mark_expired(200));
    }
}
