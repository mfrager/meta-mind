//! Missing-item and next-action helpers.

use crate::conversation::frame::{FrameFact, NextAction};

/// Extra evidence that a fact is already answered: data tree paths and recent
/// user messages from the conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnswerContext {
    /// Value paths in the semantic data tree, such as `user.travel_dates`.
    pub data_keys: Vec<String>,
    /// Recent user message text for the session.
    pub user_history: String,
}

impl AnswerContext {
    /// True when the data tree or recent user history already holds `item`.
    /// Only fact tokens (no whitespace) are matched, so free-form questions
    /// never match by accident.
    #[must_use]
    pub fn is_answered(&self, item: &str) -> bool {
        let token = item.trim().to_ascii_lowercase();
        if token.is_empty() || token.chars().any(char::is_whitespace) {
            return false;
        }
        let normalized = normalize_token(&token);
        for path in &self.data_keys {
            let path = path.trim().to_ascii_lowercase();
            if path == token || path.ends_with(&format!(".{token}")) {
                return true;
            }
            let leaf = path.rsplit('.').next().unwrap_or("");
            if normalize_token(leaf) == normalized {
                return true;
            }
        }
        let history = self.user_history.to_ascii_lowercase();
        let spaced = token.replace(['_', '-'], " ");
        history.contains(&token) || history.contains(&spaced)
    }
}

fn normalize_token(value: &str) -> String {
    value.replace(['.', '-'], "_")
}

/// The question asked by a next action, when the action asks for information.
#[must_use]
pub fn asked_question(next: &NextAction) -> Option<&str> {
    match next {
        NextAction::Ask { question } | NextAction::Clarify { question } => Some(question),
        _ => None,
    }
}

/// True when a question asks for a fact already present in `known`.
/// A known fact key matches a question token such as `travel_dates`.
#[must_use]
pub fn is_repeated_question(next: &NextAction, known: &[FrameFact]) -> bool {
    is_repeated_question_with(next, known, &AnswerContext::default())
}

/// True when a question asks for a fact already present in `known`, the data
/// tree, or recent user history.
#[must_use]
pub fn is_repeated_question_with(
    next: &NextAction,
    known: &[FrameFact],
    answers: &AnswerContext,
) -> bool {
    let Some(question) = asked_question(next) else {
        return false;
    };
    let token = question.trim();
    known.iter().any(|fact| fact.key.trim() == token) || answers.is_answered(token)
}

/// True when a missing item is already answered by a known fact.
#[must_use]
pub fn missing_item_answered(item: &str, known: &[FrameFact]) -> bool {
    missing_item_answered_with(item, known, &AnswerContext::default())
}

/// True when a missing item is answered by a known fact, the data tree, or
/// recent user history.
#[must_use]
pub fn missing_item_answered_with(
    item: &str,
    known: &[FrameFact],
    answers: &AnswerContext,
) -> bool {
    let token = item.trim();
    known.iter().any(|fact| fact.key.trim() == token) || answers.is_answered(token)
}

/// Keep missing items that are not already answered by known facts.
#[must_use]
pub fn unanswered_missing(missing: &[String], known: &[FrameFact]) -> Vec<String> {
    unanswered_missing_with(missing, known, &AnswerContext::default())
}

/// Keep missing items that are not already answered by known facts, the data
/// tree, or recent user history.
#[must_use]
pub fn unanswered_missing_with(
    missing: &[String],
    known: &[FrameFact],
    answers: &AnswerContext,
) -> Vec<String> {
    missing
        .iter()
        .filter(|item| !missing_item_answered_with(item, known, answers))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(key: &str) -> FrameFact {
        FrameFact {
            key: key.into(),
            value: "value".into(),
        }
    }

    #[test]
    fn answer_context_matches_data_and_user_history() {
        let answers = AnswerContext {
            data_keys: vec!["user.travel_dates".into()],
            user_history: "My departure city is Rome.".into(),
        };
        assert!(answers.is_answered("travel_dates"));
        assert!(answers.is_answered("travel-dates"));
        assert!(answers.is_answered("departure"));
        assert!(!answers.is_answered("budget"));
        // Free-form questions are never matched by text.
        assert!(!answers.is_answered("When are you thinking of traveling?"));
    }

    #[test]
    fn repeated_questions_are_detected_from_all_sources() {
        let answers = AnswerContext {
            data_keys: vec!["user.travel_dates".into()],
            user_history: "Rome".into(),
        };
        let ask = NextAction::Ask {
            question: "travel_dates".into(),
        };
        assert!(is_repeated_question_with(&ask, &[fact("other")], &answers));
        assert!(!is_repeated_question_with(
            &NextAction::Ask {
                question: "budget".into()
            },
            &[fact("other")],
            &answers
        ));
        let missing = vec!["travel_dates".to_string(), "budget".to_string()];
        assert_eq!(
            unanswered_missing_with(&missing, &[], &answers),
            vec!["budget".to_string()]
        );
    }
}
