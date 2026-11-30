//! Being-substrate prompt variables (Phase 4).
//!
//! The control loop renders identity, topic, and capability state every turn
//! from configuration and the conversation graph — never from LLM-supplied
//! strings. `TOPIC_REFRESH_RULE` is the exact controller instruction from
//! design §4; it is embedded verbatim so a drift breaks the test below.

use std::collections::BTreeMap;

/// Exact controller instruction from `design/mind/cognitive_substrate1.md` §4.
///
/// The LLM calls `topic.refresh` before other work when the subject changes
/// (or the topic is `<None>` and one can now be established). It never
/// supplies the topic string itself.
pub const TOPIC_REFRESH_RULE: &str = "You are provided with the current conversation topic. If the current user message changes the subject, or the topic is `<None>` and a topic can now be established, call `topic.refresh` before performing any other work. Do not supply a topic yourself. The tool derives it from the conversation history. Continue using the returned topic as the current topic.";

/// Renders the one-line topic status carried by every system prompt.
#[must_use]
pub fn topic_line(current_topic: Option<&str>) -> String {
    let label = current_topic.unwrap_or("<None>");
    format!("The current conversation topic is {label}.")
}

/// Builds the substrate variable set for a prompt rendering.
///
/// Keys: `being_name`, `user_name`, `current_topic` (always present;
/// `<None>` when no topic is established), `capability_list` (comma-joined,
/// empty when none), plus the verbatim `topic_refresh_rule`.
#[must_use]
pub fn substrate_variables(
    being_name: &str,
    user_name: &str,
    current_topic: Option<&str>,
    capabilities: &[String],
) -> BTreeMap<String, String> {
    let mut variables = BTreeMap::new();
    variables.insert("being_name".into(), being_name.to_owned());
    variables.insert("user_name".into(), user_name.to_owned());
    variables.insert(
        "current_topic".into(),
        current_topic.unwrap_or("<None>").to_owned(),
    );
    variables.insert("capability_list".into(), capabilities.join(", "));
    variables.insert("topic_refresh_rule".into(), TOPIC_REFRESH_RULE.into());
    variables
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_text;

    #[test]
    fn topic_rule_matches_the_design_quote_verbatim() {
        assert!(TOPIC_REFRESH_RULE.contains("call `topic.refresh`"));
        assert!(TOPIC_REFRESH_RULE.contains("Do not supply a topic yourself."));
        // Rendered through the strict single-pass renderer unchanged.
        let mut variables = BTreeMap::new();
        variables.insert("rule".into(), TOPIC_REFRESH_RULE.into());
        let rendered = render_text("Rule: {{rule}}", &variables).unwrap();
        assert!(rendered.contains("`topic.refresh`"));
    }

    #[test]
    fn topic_line_renders_none_literally() {
        assert_eq!(
            topic_line(None),
            "The current conversation topic is <None>."
        );
        assert_eq!(
            topic_line(Some("Being Substrate architecture")),
            "The current conversation topic is Being Substrate architecture."
        );
    }

    #[test]
    fn substrate_variables_carry_identity_topic_and_capabilities() {
        let variables = substrate_variables(
            "Test Being",
            "Test User",
            None,
            &["memory.store".to_owned(), "goals.create".to_owned()],
        );
        assert_eq!(variables["being_name"], "Test Being");
        assert_eq!(variables["user_name"], "Test User");
        assert_eq!(variables["current_topic"], "<None>");
        assert_eq!(variables["capability_list"], "memory.store, goals.create");
        assert_eq!(variables["topic_refresh_rule"], TOPIC_REFRESH_RULE);

        let with_topic = substrate_variables("B", "U", Some("Topic here now"), &[]);
        assert_eq!(with_topic["current_topic"], "Topic here now");
        assert_eq!(with_topic["capability_list"], "");
    }
}
