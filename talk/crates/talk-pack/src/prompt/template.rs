//! Stable prompt template parsing and validation.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::TalkError;

/// Required named sections in `prompt.path` (Section 15.8).
pub const REQUIRED_SECTIONS: &[&str] = &[
    "identity",
    "persistent data",
    "discovery",
    "conversational planning",
    "delegation",
    "tools",
];

/// Placeholder replaced with the assistant name.
pub const ASSISTANT_NAME_PLACEHOLDER: &str = "{ASSISTANT_NAME}";
/// Placeholder replaced with the user name or `(not set)`.
pub const USER_NAME_PLACEHOLDER: &str = "{USER_NAME}";
/// Placeholder replaced with the stable policy blocks.
pub const STABLE_RULES_PLACEHOLDER: &str = "{STABLE_BEHAVIOR_RULES}";

/// Validated stable prompt template with named sections.
#[derive(Debug, Clone)]
pub struct PromptTemplate {
    raw: String,
    sections: BTreeMap<String, String>,
}

impl PromptTemplate {
    /// Parse and validate prompt template text.
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.trim().is_empty() {
            return Err("prompt template is empty".into());
        }
        let mut sections: BTreeMap<String, String> = BTreeMap::new();
        let mut current: Option<String> = None;
        let mut body = String::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(heading) = trimmed.strip_prefix('#') {
                let heading = heading.trim().trim_start_matches('#').trim();
                if !heading.is_empty() && !trimmed.starts_with("##") {
                    if let Some(name) = current.take() {
                        sections.insert(name, body.trim().to_string());
                    }
                    body.clear();
                    current = Some(normalize_heading(heading));
                    continue;
                }
            }
            if current.is_some() {
                body.push_str(line);
                body.push('\n');
            }
        }
        if let Some(name) = current.take() {
            sections.insert(name, body.trim().to_string());
        }
        for required in REQUIRED_SECTIONS {
            match sections.get(*required) {
                Some(section) if !section.trim().is_empty() => {}
                Some(_) => {
                    return Err(format!(
                        "prompt template section `{required}` is empty"
                    ))
                }
                None => {
                    return Err(format!(
                        "prompt template is missing required section `{required}`"
                    ))
                }
            }
        }
        Ok(Self {
            raw: raw.to_string(),
            sections,
        })
    }

    /// Read and validate a prompt template file.
    pub fn from_file(path: &Path) -> Result<Self, TalkError> {
        let raw = std::fs::read_to_string(path).map_err(|error| {
            TalkError::Config(format!(
                "cannot read system prompt {}: {error}",
                path.display()
            ))
        })?;
        Self::parse(&raw).map_err(|error| {
            TalkError::Config(format!("invalid system prompt {}: {error}", path.display()))
        })
    }

    /// Full validated template text.
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Named section bodies after validation.
    #[must_use]
    pub fn sections(&self) -> &BTreeMap<String, String> {
        &self.sections
    }

    /// Replace identity placeholders with concrete values.
    #[must_use]
    pub fn fill_identity(&self, assistant_name: &str, user_name: &str) -> String {
        self.raw
            .replace(ASSISTANT_NAME_PLACEHOLDER, assistant_name)
            .replace(USER_NAME_PLACEHOLDER, user_name)
    }
}

fn normalize_heading(heading: &str) -> String {
    let lower = heading
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || ch.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    match lower.as_str() {
        "discovering information" | "discovery" => "discovery".into(),
        other => other.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "\
# Identity
You are {ASSISTANT_NAME}, speaking with {USER_NAME}.

# Persistent Data
Save useful data.

# Discovering Information
Use lsinfo.

# Conversational Planning
Plan lightly.

# Delegation
Delegate bounded work.

# Tools
bash, data.
";

    #[test]
    fn valid_template_parses_and_fills_identity() {
        let template = PromptTemplate::parse(VALID).unwrap();
        assert!(template.sections().contains_key("discovery"));
        let rendered = template.fill_identity("Talk", "Ada");
        assert!(rendered.contains("You are Talk, speaking with Ada."));
        assert!(!rendered.contains("{ASSISTANT_NAME}"));
    }

    #[test]
    fn empty_missing_and_incomplete_templates_fail() {
        assert!(PromptTemplate::parse("").is_err());
        assert!(PromptTemplate::parse("  \n ").is_err());
        let missing = VALID.replace("# Delegation\nDelegate bounded work.\n", "");
        let error = PromptTemplate::parse(&missing).unwrap_err();
        assert!(error.contains("delegation"), "{error}");
        let empty_section = VALID.replace("Plan lightly.\n", "");
        let error = PromptTemplate::parse(&empty_section).unwrap_err();
        assert!(error.contains("conversational planning"), "{error}");
    }
}
