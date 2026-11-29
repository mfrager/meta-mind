//! Process templates: versioned, validated, persistent.
//!
//! A template is a fixed recipe. Instances pin the template version they
//! start on; editing a template creates a new version and never rewrites
//! history, so in-flight instances finish on the version they started with.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ProcessError, Result};

/// The largest template the runtime accepts.
pub const MAX_STEPS: usize = 50;
/// The largest PROCESS.md document.
pub const MAX_PROCESS_DOC_CHARS: usize = 64 * 1024;
/// The largest single instruction template.
pub const MAX_INSTRUCTIONS_CHARS: usize = 8_000;
/// The largest single output binding name.
pub const MAX_BINDING_CHARS: usize = 64;
/// Template variables that may appear as `{{name}}` in instructions.
pub const ALLOWED_VARS: &[&str] = &["target_path", "instance_id"];
/// Step tools in the retained core. Control tools are never step tools.
pub const ALLOWED_STEP_TOOLS: &[&str] = &[
    "conversation.topic",
    "conversation.depth",
    "conversation.status",
    "conversation.frame",
];

/// What kind of work a template describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessType {
    /// Pauses for `user_input` steps and emits conversational frames.
    Conversational,
    /// Runs `llm_tool_loop` steps without operator turns.
    LlmOperations,
    /// Runs `backend_call` steps (stubbed: honest `backend_unavailable`).
    BackendService,
}

impl ProcessType {
    /// Parse the stored form.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "conversational" => Some(ProcessType::Conversational),
            "llm_operations" => Some(ProcessType::LlmOperations),
            "backend_service" => Some(ProcessType::BackendService),
            _ => None,
        }
    }

    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            ProcessType::Conversational => "conversational",
            ProcessType::LlmOperations => "llm_operations",
            ProcessType::BackendService => "backend_service",
        }
    }
}

/// What a step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepType {
    /// One `ThreePassRunner` turn with a synthetic turn id.
    LlmToolLoop,
    /// A wait condition evaluated without a model call.
    WaitCondition,
    /// A nested process template run inline as one step.
    Subprocess,
    /// A backend service call (stubbed).
    BackendCall,
    /// A step that pauses for one operator message.
    UserInput,
}

/// A wait that needs no model call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum WaitCondition {
    /// Proceed when every key is present in instance data.
    ToolResult {
        /// Required data keys.
        required_keys: Vec<String>,
    },
    /// Pause for one operator message.
    UserInput,
    /// Pause until `signal(key, value)` arrives.
    ExternalSignal {
        /// The signal key.
        signal: String,
    },
    /// Fail the instance when the deadline passes.
    Timeout {
        /// Milliseconds after entering the wait.
        deadline_ms: u64,
    },
}

/// Batched queue consumption for one template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchConfig {
    /// Items per batch.
    pub max_size: usize,
    /// Milliseconds to wait for a full batch.
    pub timeout_ms: u64,
    /// Optional payload key that groups batches.
    #[serde(default)]
    pub batch_key: Option<String>,
}

/// One step in a template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessStep {
    /// Step URI, unique within the template.
    pub uri: String,
    /// Execution order, unique within the template.
    pub order: u32,
    /// Human label.
    pub label: String,
    /// Instructions with `{{variable}}` placeholders.
    #[serde(default)]
    pub instructions_template: String,
    /// What the step does.
    pub step_type: StepType,
    /// Tools the step may use, intersected with the Process scope.
    #[serde(default)]
    pub tools_allowed: Vec<String>,
    /// Wait evaluated for `WaitCondition` steps.
    #[serde(default)]
    pub wait: Option<WaitCondition>,
    /// Sibling steps that may run together.
    #[serde(default)]
    pub parallel_group: Option<String>,
    /// Data keys this step must produce.
    #[serde(default)]
    pub output_bindings: Vec<String>,
    /// Per-step deadline; falls back to the template default.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Step URIs that must complete first.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// A nested template URI executed as a sub-process.
    #[serde(default)]
    pub subprocess_template: Option<String>,
}

/// Per-instance execution tuning copied from the template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceConfig {
    /// Whether parallel groups run concurrently.
    pub parallel_enabled: bool,
    /// Batch consumption, when set.
    #[serde(default)]
    pub batch: Option<BatchConfig>,
    /// Parallel fan-out cap.
    pub max_parallel_items: usize,
}

impl Default for InstanceConfig {
    fn default() -> Self {
        Self {
            parallel_enabled: false,
            batch: None,
            max_parallel_items: 4,
        }
    }
}

/// A versioned, persistent process recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessTemplate {
    /// Template URI (`mmd:process/<ULID>`).
    pub uri: String,
    /// Human label.
    pub label: String,
    /// Optional description.
    #[serde(default)]
    pub description: Option<String>,
    /// Process kind.
    pub process_type: ProcessType,
    /// Ordered steps.
    pub steps: Vec<ProcessStep>,
    /// Whether parallel groups run concurrently.
    pub parallel_enabled: bool,
    /// Batch consumption, when set.
    #[serde(default)]
    pub batch: Option<BatchConfig>,
    /// Relative PROCESS.md path, confined to the workspace.
    #[serde(default)]
    pub process_doc: Option<String>,
    /// Monotonic version; instances pin the version they start on.
    pub version: u32,
    /// The plan this template was derived from, if any.
    #[serde(default)]
    pub derived_from_plan: Option<String>,
    /// Ephemeral derived templates are retained 7 days after completion.
    #[serde(default)]
    pub ephemeral: bool,
    /// Creation time, epoch milliseconds.
    pub created_at_ms: u64,
    /// Creator identity.
    pub created_by: String,
    /// Content hash at validation time.
    #[serde(default)]
    pub content_hash: String,
}

impl ProcessTemplate {
    /// Steps sorted by order.
    pub fn ordered_steps(&self) -> Vec<&ProcessStep> {
        let mut steps = self.steps.iter().collect::<Vec<_>>();
        steps.sort_by_key(|step| step.order);
        steps
    }

    /// Look up one step by URI.
    pub fn step_by_uri(&self, uri: &str) -> Option<&ProcessStep> {
        self.steps.iter().find(|step| step.uri == uri)
    }
}

/// The content hash of a template (for optimistic concurrency).
pub fn content_hash(template: &ProcessTemplate) -> String {
    let mut canonical = serde_json::to_value(template).unwrap_or_default();
    if let Some(object) = canonical.as_object_mut() {
        object.remove("contentHash");
    }
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    let digest = Sha256::digest(bytes);
    format!("{digest:x}")
}

/// Validate a template. Every rejection names its reason.
pub fn validate_template(template: &ProcessTemplate) -> Result<()> {
    if template.uri.trim().is_empty() {
        return Err(ProcessError::TemplateInvalid(
            "template uri must not be empty".into(),
        ));
    }
    if template.label.trim().is_empty() {
        return Err(ProcessError::TemplateInvalid(
            "template label must not be empty".into(),
        ));
    }
    if template.steps.is_empty() || template.steps.len() > MAX_STEPS {
        return Err(ProcessError::TemplateInvalid(format!(
            "template must have 1..={MAX_STEPS} steps",
        )));
    }
    let mut orders = BTreeSet::new();
    let mut uris = BTreeSet::new();
    for step in &template.steps {
        if step.uri.trim().is_empty() {
            return Err(ProcessError::TemplateInvalid(
                "step uri must not be empty".into(),
            ));
        }
        if !uris.insert(step.uri.clone()) {
            return Err(ProcessError::TemplateInvalid(format!(
                "duplicate step uri `{}`",
                step.uri
            )));
        }
        if !orders.insert(step.order) {
            return Err(ProcessError::TemplateInvalid(format!(
                "duplicate step order {}",
                step.order
            )));
        }
        if step.label.trim().is_empty() {
            return Err(ProcessError::TemplateInvalid(format!(
                "step `{}` label must not be empty",
                step.uri
            )));
        }
        if step.instructions_template.chars().count() > MAX_INSTRUCTIONS_CHARS {
            return Err(ProcessError::TemplateInvalid(format!(
                "step `{}` instructions exceed {MAX_INSTRUCTIONS_CHARS} characters",
                step.uri
            )));
        }
        if step.step_type == StepType::LlmToolLoop && step.instructions_template.trim().is_empty() {
            return Err(ProcessError::TemplateInvalid(format!(
                "step `{}` of type llm_tool_loop needs instructions",
                step.uri
            )));
        }
        for tool in &step.tools_allowed {
            if tool == "metamind.verify" || tool == "metamind.approve" {
                return Err(ProcessError::TemplateInvalid(format!(
                    "step `{}` may not use control tool `{tool}`",
                    step.uri
                )));
            }
            if !ALLOWED_STEP_TOOLS.contains(&tool.as_str()) {
                return Err(ProcessError::TemplateInvalid(format!(
                    "step `{}` uses unknown tool `{tool}`",
                    step.uri
                )));
            }
        }
        for binding in &step.output_bindings {
            let binding = binding.trim();
            if binding.is_empty() || binding.chars().count() > MAX_BINDING_CHARS {
                return Err(ProcessError::TemplateInvalid(format!(
                    "step `{}` has an invalid output binding",
                    step.uri
                )));
            }
        }
        for variable in template_variables(&step.instructions_template) {
            if ALLOWED_VARS.contains(&variable.as_str()) {
                continue;
            }
            if let Some(key) = variable.strip_prefix("data.") {
                if !key.is_empty()
                    && key
                        .chars()
                        .all(|char| char.is_ascii_alphanumeric() || char == '_')
                {
                    continue;
                }
            }
            return Err(ProcessError::TemplateInvalid(format!(
                "step `{}` uses unknown template variable `{{{{{variable}}}}}`",
                step.uri
            )));
        }
        match step.step_type {
            StepType::Subprocess => {
                if step
                    .subprocess_template
                    .as_deref()
                    .is_none_or(|uri| uri.trim().is_empty())
                {
                    return Err(ProcessError::TemplateInvalid(format!(
                        "step `{}` is a sub-process step but names no template",
                        step.uri
                    )));
                }
            }
            StepType::LlmToolLoop
            | StepType::WaitCondition
            | StepType::BackendCall
            | StepType::UserInput => {
                if let Some(subprocess) = step.subprocess_template.as_deref() {
                    if subprocess.trim().is_empty() {
                        return Err(ProcessError::TemplateInvalid(format!(
                            "step `{}` has an empty subprocess template",
                            step.uri
                        )));
                    }
                }
            }
        }
    }
    // Dependencies refer to existing steps, never to self, without cycles,
    // and parallel-group members must not depend on each other.
    let uri_set: BTreeSet<&str> = template
        .steps
        .iter()
        .map(|step| step.uri.as_str())
        .collect();
    for step in &template.steps {
        for dependency in &step.depends_on {
            if dependency == &step.uri {
                return Err(ProcessError::TemplateInvalid(format!(
                    "step `{}` depends on itself",
                    step.uri
                )));
            }
            if !uri_set.contains(dependency.as_str()) {
                return Err(ProcessError::TemplateInvalid(format!(
                    "step `{}` depends on unknown step `{dependency}`",
                    step.uri
                )));
            }
        }
    }
    if has_dependency_cycle(template) {
        return Err(ProcessError::TemplateInvalid(
            "template dependencies contain a cycle".into(),
        ));
    }
    let mut groups: BTreeMap<&str, Vec<&ProcessStep>> = BTreeMap::new();
    for step in &template.steps {
        if let Some(group) = step.parallel_group.as_deref() {
            groups.entry(group).or_default().push(step);
        }
    }
    for (group, members) in &groups {
        for member in members {
            for dependency in &member.depends_on {
                if members.iter().any(|other| &other.uri == dependency) {
                    return Err(ProcessError::TemplateInvalid(format!(
                        "parallel group `{group}` members must not depend on each other"
                    )));
                }
            }
        }
    }
    if let Some(document) = template.process_doc.as_deref() {
        if document.chars().count() > MAX_PROCESS_DOC_CHARS {
            return Err(ProcessError::TemplateInvalid(
                "PROCESS.md exceeds 64 KiB".into(),
            ));
        }
        let path = std::path::Path::new(document);
        if path.is_absolute() || document.contains("..") {
            return Err(ProcessError::TemplateInvalid(
                "PROCESS.md must be a workspace-relative path without `..`".into(),
            ));
        }
    }
    Ok(())
}

/// Extract `{{variable}}` placeholders from instructions.
pub fn template_variables(instructions: &str) -> Vec<String> {
    let mut variables = Vec::new();
    let mut rest = instructions;
    while let Some(open) = rest.find("{{") {
        rest = &rest[open + 2..];
        if let Some(close) = rest.find("}}") {
            let variable = rest[..close].trim().to_owned();
            if !variable.is_empty() && !variables.contains(&variable) {
                variables.push(variable);
            }
            rest = &rest[close + 2..];
        } else {
            break;
        }
    }
    variables
}

/// Render instructions with instance data.
pub fn render_instructions(
    instructions: &str,
    instance_id: &str,
    target_path: Option<&str>,
    data: &BTreeMap<String, String>,
) -> String {
    let mut rendered = instructions.replace("{{instance_id}}", instance_id);
    if let Some(target) = target_path {
        rendered = rendered.replace("{{target_path}}", target);
    }
    for (key, value) in data {
        rendered = rendered.replace(&format!("{{{{data.{key}}}}}"), value);
    }
    rendered
}

fn has_dependency_cycle(template: &ProcessTemplate) -> bool {
    #[derive(PartialEq, Eq)]
    enum Mark {
        Visiting,
        Done,
    }
    let edges: BTreeMap<&str, Vec<&str>> = template
        .steps
        .iter()
        .map(|step| {
            (
                step.uri.as_str(),
                step.depends_on
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let mut marks: BTreeMap<&str, Mark> = BTreeMap::new();
    fn visit<'a>(
        node: &'a str,
        edges: &BTreeMap<&'a str, Vec<&'a str>>,
        marks: &mut BTreeMap<&'a str, Mark>,
    ) -> bool {
        match marks.get(node) {
            Some(Mark::Visiting) => return true,
            Some(Mark::Done) => return false,
            None => {}
        }
        marks.insert(node, Mark::Visiting);
        if let Some(dependencies) = edges.get(node) {
            for dependency in dependencies {
                if visit(dependency, edges, marks) {
                    return true;
                }
            }
        }
        marks.insert(node, Mark::Done);
        false
    }
    edges.keys().any(|node| visit(node, &edges, &mut marks))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn step(uri: &str, order: u32) -> ProcessStep {
        ProcessStep {
            uri: uri.into(),
            order,
            label: format!("step {order}"),
            instructions_template: "Do {{target_path}} for {{instance_id}}.".into(),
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

    pub(crate) fn template() -> ProcessTemplate {
        ProcessTemplate {
            uri: "mmd:process/01TEST".into(),
            label: "Test".into(),
            description: None,
            process_type: ProcessType::LlmOperations,
            steps: vec![
                step("mmd:process/01TEST/s1", 1),
                step("mmd:process/01TEST/s2", 2),
            ],
            parallel_enabled: false,
            batch: None,
            process_doc: None,
            version: 1,
            derived_from_plan: None,
            ephemeral: false,
            created_at_ms: 1,
            created_by: "tests".into(),
            content_hash: String::new(),
        }
    }

    #[test]
    fn a_valid_template_passes() {
        assert!(validate_template(&template()).is_ok());
    }

    #[test]
    fn step_bounds_are_rejected() {
        let mut invalid = template();
        invalid.steps = vec![];
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps = (0..MAX_STEPS + 1)
            .map(|index| step(&format!("mmd:process/01TEST/s{index}"), index as u32))
            .collect();
        assert!(validate_template(&invalid).is_err());
    }

    #[test]
    fn duplicates_orders_and_empty_instructions_are_rejected() {
        let mut invalid = template();
        invalid.steps[1].order = 1;
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps[1].uri = invalid.steps[0].uri.clone();
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps[0].instructions_template = "   ".into();
        assert!(validate_template(&invalid).is_err());
    }

    #[test]
    fn control_and_unknown_tools_are_rejected() {
        let mut invalid = template();
        invalid.steps[0].tools_allowed = vec!["metamind.approve".into()];
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps[0].tools_allowed = vec!["agent.run".into()];
        assert!(validate_template(&invalid).is_err());
    }

    #[test]
    fn unknown_variables_bad_docs_and_bad_dependencies_are_rejected() {
        let mut invalid = template();
        invalid.steps[0].instructions_template = "Do {{mystery}}.".into();
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.process_doc = Some("../outside.md".into());
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps[1].depends_on = vec![invalid.steps[1].uri.clone()];
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps[1].depends_on = vec!["mmd:process/01TEST/nope".into()];
        assert!(validate_template(&invalid).is_err());
        let mut invalid = template();
        invalid.steps[0].depends_on = vec![invalid.steps[1].uri.clone()];
        invalid.steps[1].depends_on = vec![invalid.steps[0].uri.clone()];
        assert!(validate_template(&invalid).is_err());
    }

    #[test]
    fn parallel_members_must_not_depend_on_each_other() {
        let mut invalid = template();
        invalid.steps[0].parallel_group = Some("g".into());
        invalid.steps[1].parallel_group = Some("g".into());
        invalid.steps[1].depends_on = vec![invalid.steps[0].uri.clone()];
        assert!(validate_template(&invalid).is_err());
    }
}
