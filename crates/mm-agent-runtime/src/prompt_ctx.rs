//! Prompt assembly: deterministic rendering, hashed reference.
//!
//! The coordinator renders the system prompt from four parts — profile
//! preamble, task, tool descriptions, environment capabilities — and records
//! `prompt_ref = "mm-agent-runtime:v1:<sha256>"` so the trace names the exact
//! prompt the model saw. Rendering is pure string composition over the
//! resolved run inputs; strategy-backed rendering via `mm-prompt` assets is
//! a Phase 5 wiring option, not a v1 requirement.

use mm_agent::ResolvedToolSet;
use mm_runtime_environment::{EnvironmentCapabilities, IsolationDescriptor, TriState};
use sha2::{Digest, Sha256};

/// Prompt assembly version. Bump when the template changes.
pub const PROMPT_TEMPLATE_VERSION: &str = "v1";

/// The assembled prompt plus its content hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAssembly {
    /// Fully rendered system prompt.
    pub system_prompt: String,
    /// `"mm-agent-runtime:v1:<sha256 hex>"` of the rendered prompt.
    pub prompt_ref: String,
}

/// Render the system prompt for one run.
pub fn assemble_prompt(
    base: &str,
    task: &str,
    tools: &ResolvedToolSet,
    caps: &EnvironmentCapabilities,
    isolation: &IsolationDescriptor,
) -> PromptAssembly {
    let mut prompt = String::new();
    prompt.push_str(base.trim());
    prompt.push_str("\n\n## Task\n");
    prompt.push_str(task.trim());
    prompt.push_str("\n\n## Tools\n");
    if tools.tools.is_empty() {
        prompt.push_str("No tools are available; answer directly.\n");
    } else {
        for tool in &tools.tools {
            prompt.push_str("- ");
            prompt.push_str(&tool.name);
            prompt.push_str(": ");
            prompt.push_str(&tool.description);
            prompt.push('\n');
        }
    }
    prompt.push_str("\n## Environment\n");
    prompt.push_str(&format!(
        "- shell: {}\n",
        match caps.shell {
            TriState::Available => "available",
            TriState::Denied => "denied by policy",
            TriState::Unsupported => "unsupported",
        }
    ));
    prompt.push_str(&format!(
        "- network: {}\n",
        match caps.network {
            TriState::Available => "available",
            TriState::Denied => "denied by policy",
            TriState::Unsupported => "unsupported",
        }
    ));
    prompt.push_str(&format!("- isolation: {}\n", isolation.audit_note));

    let mut hasher = Sha256::new();
    hasher.update(prompt.as_bytes());
    let prompt_ref = format!(
        "mm-agent-runtime:{PROMPT_TEMPLATE_VERSION}:{}",
        hex::encode(hasher.finalize())
    );
    PromptAssembly {
        system_prompt: prompt,
        prompt_ref,
    }
}

/// Hex-encode without adding a dependency: `sha2` is already required.
mod hex {
    pub fn encode(bytes: impl AsRef<[u8]>) -> String {
        bytes
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_runtime_environment::IsolationKind;

    fn caps() -> EnvironmentCapabilities {
        EnvironmentCapabilities::shell_only()
    }

    fn isolation() -> IsolationDescriptor {
        IsolationDescriptor {
            kind: IsolationKind::InProcessVirtual,
            enforcement: Vec::new(),
            audit_note: "test sandbox".into(),
        }
    }

    #[test]
    fn assembly_renders_all_four_parts() {
        let tools = ResolvedToolSet {
            tools: vec![mm_agent::ResolvedTool {
                name: "bash".into(),
                description: "Run shell.".into(),
                parameters: serde_json::json!({}),
            }],
        };
        let assembly = assemble_prompt("Be careful.", "List files.", &tools, &caps(), &isolation());
        assert!(assembly.system_prompt.contains("Be careful."));
        assert!(assembly.system_prompt.contains("## Task\nList files."));
        assert!(assembly.system_prompt.contains("- bash: Run shell."));
        assert!(assembly.system_prompt.contains("shell: available"));
        assert!(assembly.prompt_ref.starts_with("mm-agent-runtime:v1:"));
    }

    #[test]
    fn prompt_ref_is_a_content_hash() {
        let tools = ResolvedToolSet::default();
        let first = assemble_prompt("Base.", "Task.", &tools, &caps(), &isolation());
        let second = assemble_prompt("Base.", "Task.", &tools, &caps(), &isolation());
        assert_eq!(first.prompt_ref, second.prompt_ref);
        let other = assemble_prompt("Base!", "Task.", &tools, &caps(), &isolation());
        assert_ne!(first.prompt_ref, other.prompt_ref);
    }
}
