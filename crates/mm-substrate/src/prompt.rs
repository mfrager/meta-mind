//! Substrate system-prompt header (Phase 5 loop integration).
//!
//! The control loop renders identity, topic, capability summary, and the
//! topic-refresh rule on every turn from configuration and the live
//! capability set — never from LLM-supplied strings.

use mm_prompt::substrate::{topic_line, TOPIC_REFRESH_RULE};

/// Builds the substrate header prepended to the run system prompt.
#[must_use]
pub fn system_prompt_header(
    being_name: &str,
    user_name: &str,
    current_topic: Option<&str>,
    capabilities: &[String],
) -> String {
    let summary = if capabilities.is_empty() {
        "no module capabilities loaded".to_owned()
    } else {
        format!("available capabilities: {}", capabilities.join(", "))
    };
    format!(
        "You are {being_name}. The current user is {user_name}.\n{topic}\n{summary}.\n{TOPIC_REFRESH_RULE}",
        topic = topic_line(current_topic),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_carries_identity_topic_capabilities_and_rule() {
        let header = system_prompt_header(
            "Test Being",
            "Test User",
            Some("Being Substrate architecture"),
            &["memory.store".to_owned()],
        );
        assert!(header.contains("Test Being"));
        assert!(header.contains("Test User"));
        assert!(header.contains("Being Substrate architecture"));
        assert!(header.contains("memory.store"));
        assert!(header.contains("call `topic.refresh`"));
    }

    #[test]
    fn header_without_topic_renders_none() {
        let header = system_prompt_header("B", "U", None, &[]);
        assert!(header.contains("<None>"));
        assert!(header.contains("no module capabilities loaded"));
    }
}
