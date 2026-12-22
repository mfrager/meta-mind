//! Two-layer prompt compiler: stable prefix plus dynamic overlay.

use std::collections::BTreeMap;

use serde_json::Value;
use vfs_projection::VfsError;

use crate::prompt::cache::stable_hash;
use crate::prompt::policy;
use crate::prompt::template::PromptTemplate;
use crate::runtime::{DataSnapshot, DataStore};
use crate::vfs::tree::PROMPT_VFS_ROOTS;

/// Stable sections in their fixed order.
pub const STABLE_SECTION_ORDER: &[&str] = &["template", "policies", "personality", "behavior"];
/// Dynamic sections in their fixed order.
pub const DYNAMIC_SECTION_ORDER: &[&str] = &[
    "revision",
    "context",
    "topic",
    "activity",
    "objective",
    "frames",
    "continuity",
    "vfs_roots",
];

/// Compiled prompt layers and section map for cache/diff checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledPrompt {
    pub stable: String,
    pub dynamic: String,
    pub stable_hash: String,
    pub stable_sections: BTreeMap<String, String>,
    pub dynamic_sections: BTreeMap<String, String>,
}

impl CompiledPrompt {
    /// All named sections with stable and dynamic keys.
    #[must_use]
    pub fn sections(&self) -> BTreeMap<String, String> {
        let mut all = self.stable_sections.clone();
        for (key, value) in &self.dynamic_sections {
            all.insert(format!("dynamic.{key}"), value.clone());
        }
        all
    }
}

/// Compile the stable prefix and dynamic overlay from one template and
/// current data snapshot, without conversation frame state.
#[must_use]
pub fn compile(template: &PromptTemplate, snapshot: Option<&DataSnapshot>) -> CompiledPrompt {
    compile_with_frames(template, snapshot, None, &[])
}

/// Compile the stable prefix and dynamic overlay with the active frame and
/// suspended stack. The frame state always reflects the current frame store.
#[must_use]
pub fn compile_with_frames(
    template: &PromptTemplate,
    snapshot: Option<&DataSnapshot>,
    active_frame: Option<&Value>,
    suspended_frames: &[Value],
) -> CompiledPrompt {
    let assistant_name = snapshot_value(snapshot, "assistant.name").unwrap_or_else(|| "Talk".into());
    let user_name =
        snapshot_value(snapshot, "user.name").unwrap_or_else(|| "(not set)".into());

    let filled = template.fill_identity(&assistant_name, &user_name);
    let rules = policy::stable_rules();
    let rendered_template = if filled.contains(crate::prompt::template::STABLE_RULES_PLACEHOLDER) {
        filled.replace(
            crate::prompt::template::STABLE_RULES_PLACEHOLDER,
            &rules,
        )
    } else {
        // Keep each policy block exactly once even with older templates.
        format!("{}\n\n{rules}", filled.trim_end())
    };

    let personality = collect_root(snapshot, "personality");
    let behavior = collect_root(snapshot, "behavior");

    let mut stable_sections = BTreeMap::new();
    stable_sections.insert("template".into(), rendered_template.trim().to_string());
    stable_sections.insert("policies".into(), rules);
    stable_sections.insert("personality".into(), personality);
    stable_sections.insert("behavior".into(), behavior);

    let mut stable = String::new();
    for key in STABLE_SECTION_ORDER {
        // Policy blocks are embedded in the template section once.
        if *key == "policies" {
            continue;
        }
        let value = stable_sections.get(*key).map(String::as_str).unwrap_or("");
        if value.is_empty() {
            continue;
        }
        if !stable.is_empty() {
            stable.push_str("\n\n");
        }
        match *key {
            "personality" => {
                stable.push_str("## Personality\n");
                stable.push_str(value);
            }
            "behavior" => {
                stable.push_str("## Behavior\n");
                stable.push_str(value);
            }
            _ => stable.push_str(value),
        }
    }
    let hash = stable_hash(&stable);

    let revision = snapshot.map(|snapshot| snapshot.revision).unwrap_or(0).to_string();
    let context = snapshot_value(snapshot, "conversation.context");
    let topic = snapshot_value(snapshot, "conversation.topic");
    let activity = snapshot_value(snapshot, "conversation.activity");
    let objective = snapshot_value(snapshot, "goals.active");
    let continuity = snapshot_value(snapshot, "conversation.summary");

    let mut dynamic_sections = BTreeMap::new();
    dynamic_sections.insert("revision".into(), revision.clone());
    dynamic_sections.insert(
        "context".into(),
        context.clone().unwrap_or_else(|| "(not set)".into()),
    );
    dynamic_sections.insert(
        "topic".into(),
        topic.clone().unwrap_or_else(|| "(not set)".into()),
    );
    dynamic_sections.insert(
        "activity".into(),
        activity.clone().unwrap_or_else(|| "(not set)".into()),
    );
    dynamic_sections.insert("objective".into(), objective.clone().unwrap_or_default());
    let frames_block = render_frames(active_frame, suspended_frames);
    dynamic_sections.insert("frames".into(), frames_block.clone());
    dynamic_sections.insert("continuity".into(), continuity.clone().unwrap_or_default());
    dynamic_sections.insert(
        "vfs_roots".into(),
        PROMPT_VFS_ROOTS.join(" "),
    );

    let dynamic = render_dynamic(
        &revision,
        context.as_deref(),
        topic.as_deref(),
        activity.as_deref(),
        objective.as_deref(),
        &frames_block,
        continuity.as_deref(),
    );

    CompiledPrompt {
        stable,
        dynamic,
        stable_hash: hash,
        stable_sections,
        dynamic_sections,
    }
}

/// Snapshot helper plus a store read helper for turn assembly.
pub fn snapshot_from_store(store: &dyn DataStore) -> Result<DataSnapshot, VfsError> {
    store
        .snapshot()
        .map_err(|error| VfsError::BackendDown(error.to_string()))
}

fn render_dynamic(
    revision: &str,
    context: Option<&str>,
    topic: Option<&str>,
    activity: Option<&str>,
    objective: Option<&str>,
    frames: &str,
    continuity: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("CURRENT STATE (revision {revision})\n"));
    out.push_str(&format!("Context: {}\n", context.unwrap_or("(not set)")));
    out.push_str(&format!("Topic: {}\n", topic.unwrap_or("(not set)")));
    out.push_str(&format!("Activity: {}\n", activity.unwrap_or("(not set)")));
    if let Some(objective) = objective {
        out.push_str(&format!("Objective: {objective}\n"));
    }
    if !frames.is_empty() {
        out.push('\n');
        out.push_str(frames);
        if !frames.ends_with('\n') {
            out.push('\n');
        }
    }
    if let Some(continuity) = continuity {
        out.push_str(&format!("\nCONTINUITY\n{continuity}\n"));
    }
    out.push_str("\nVFS ROOTS\n");
    out.push_str(&PROMPT_VFS_ROOTS.join(" "));
    out.push('\n');
    out
}

fn render_frames(active_frame: Option<&Value>, suspended_frames: &[Value]) -> String {
    let mut out = String::new();
    if let Some(frame) = active_frame {
        let text = |key: &str| frame.get(key).and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!(
            "ACTIVE CONVERSATIONAL FRAME {}\n",
            text("id")
        ));
        out.push_str(&format!("Goal: {}\n", text("goal")));
        out.push_str(&format!("Status: {}\n", text("status")));
        let known = frame
            .get("known")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !known.is_empty() {
            out.push_str("Known:\n");
            for fact in &known {
                let key = fact.get("key").and_then(Value::as_str).unwrap_or("");
                let value = fact.get("value").and_then(Value::as_str).unwrap_or("");
                out.push_str(&format!("- {key}: {value}\n"));
            }
        }
        let missing = frame
            .get("missing")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !missing.is_empty() {
            out.push_str("Missing:\n");
            for item in &missing {
                if let Some(item) = item.as_str() {
                    out.push_str(&format!("- {item}\n"));
                }
            }
        }
        out.push_str(&format!("Next: {}\n", text("next")));
        let plan = frame
            .get("plan")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !plan.is_empty() {
            out.push_str("Plan:\n");
            for item in &plan {
                if let Some(item) = item.as_str() {
                    out.push_str(&format!("- {item}\n"));
                }
            }
        }
    }
    if !suspended_frames.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str("SUSPENDED FRAMES\n");
        for frame in suspended_frames {
            let goal = frame.get("goal").and_then(Value::as_str).unwrap_or("");
            let status = frame.get("status").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!(
                "- {goal} ({status}; read /conversation/frames/suspended for details)\n"
            ));
        }
    }
    out
}

fn snapshot_value(snapshot: Option<&DataSnapshot>, path: &str) -> Option<String> {
    let snapshot = snapshot?;
    snapshot
        .values
        .iter()
        .find(|value| value.path.as_str() == path)
        .map(|value| value.value.clone())
}

fn collect_root(snapshot: Option<&DataSnapshot>, root: &str) -> String {
    let Some(snapshot) = snapshot else {
        return String::new();
    };
    let prefix = format!("{root}.");
    let mut entries: Vec<(String, String)> = snapshot
        .values
        .iter()
        .filter(|value| value.path.as_str().starts_with(&prefix))
        .map(|value| {
            (
                value.path.as_str().to_string(),
                value.value.lines().collect::<Vec<_>>().join(" "),
            )
        })
        .collect();
    entries.sort();
    entries
        .into_iter()
        .map(|(path, value)| format!("{path}: {value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> PromptTemplate {
        PromptTemplate::parse(
            "\
# Identity
You are {ASSISTANT_NAME}, speaking with {USER_NAME}.

# Persistent Data
Save data.

# Discovery
Use lsinfo.

# Conversational Planning
Plan.

# Delegation
Delegate.

# Tools
bash, data.
",
        )
        .unwrap()
    }

    #[test]
    fn fresh_snapshot_compiles_stable_and_dynamic_layers() {
        let compiled = compile(&template(), None);
        assert!(compiled.stable.contains("You are Talk, speaking with (not set)."));
        assert!(compiled.dynamic.contains("CURRENT STATE (revision 0)"));
        assert!(compiled.dynamic.contains("Topic: (not set)"));
        assert_eq!(compiled.stable_hash.len(), 16);
    }
}
