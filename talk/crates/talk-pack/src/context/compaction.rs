//! Ogham compaction with configured thresholds and fold materialization.

use std::sync::Arc;

use ::ogham::agent::AgentPolicy;
use ::ogham::budget::ContextBudget;
use ::ogham::ccr::{compute_key, CcrStore};
use ::ogham::pipeline::DEFAULT_COMPRESSORS;
use ::ogham::{
    compact_conversation, CachePolicy, CcrPolicy, CompactConfig, CompressionPolicy, FoldRecord,
    Message, OghamError,
};

use crate::config::ContextConfig;
use crate::error::TalkError;

/// Result of one compaction pass.
pub(crate) struct CompactOutcome {
    pub messages: Vec<Message>,
    pub folds: Vec<FoldRecord>,
}

/// One fold ready to save in the CCR ledger.
pub(crate) struct FoldDraft {
    pub id: String,
    pub summary: String,
    pub original: String,
}

/// Compact messages to fit `limit_tokens` using Ogham.
pub(crate) async fn compact_to_limit(
    messages: Vec<Message>,
    ccr: Option<Arc<dyn CcrStore>>,
    model: &str,
    config: &ContextConfig,
    recent_turns: usize,
    limit_tokens: usize,
) -> Result<CompactOutcome, OghamError> {
    let compressors: Vec<String> = if config.compression.trim() == "none" {
        Vec::new()
    } else {
        DEFAULT_COMPRESSORS
            .iter()
            .map(|name| (*name).to_string())
            .collect()
    };
    let agent_policy = AgentPolicy {
        keep_recent_tool_results: recent_turns.max(1),
        clear_old_tool_results: true,
        keep_recent_assistant: recent_turns.max(1),
        protected_tail_tokens: None,
    };
    let compaction = CompactConfig {
        budget: Some(ContextBudget {
            total_limit: limit_tokens.max(1),
            safety_margin: Some(0.0),
        }),
        agent_policy,
        compression: CompressionPolicy {
            enabled_compressors: compressors,
            reversible: config.reversible,
        },
        ccr: match ccr {
            Some(store) => CcrPolicy::Store(store),
            None => CcrPolicy::Disabled,
        },
        cache: CachePolicy::None,
        model: Some(model.to_string()),
        focus: None,
    };
    let result = compact_conversation(messages, compaction).await?;
    Ok(CompactOutcome {
        messages: result.messages,
        folds: result.folds,
    })
}

/// Build fold drafts with original content for saving in CCR and the ledger.
pub(crate) fn fold_drafts(
    original: &[Message],
    folds: &[FoldRecord],
    counter: &dyn ::ogham::TokenCounter,
) -> Vec<FoldDraft> {
    folds
        .iter()
        .map(|fold| {
            let slice = original
                .get(fold.original_range.clone())
                .unwrap_or(&[]);
            let original_text = match slice {
                [] => String::new(),
                [single] => single.content.clone(),
                many => many
                    .iter()
                    .map(|message| format!("{}: {}", message.role, message.content))
                    .collect::<Vec<_>>()
                    .join("\n---\n"),
            };
            let id = if fold.id.is_empty() {
                compute_key(original_text.as_bytes())
            } else {
                fold.id.clone()
            };
            let summary = format!(
                "{:?}: {} message(s), {} -> {} tokens",
                fold.kind,
                fold.original_roles.len(),
                fold.original_tokens,
                fold.replacement_tokens
            );
            let _ = counter;
            FoldDraft {
                id,
                summary,
                original: original_text,
            }
        })
        .collect()
}

/// Deterministic pair-safe fallback compaction. Drops the oldest unprotected
/// units until the token count fits `limit_tokens`, and returns fold drafts for
/// the removed originals. The latest user message, tool errors, and the recent
/// `recent_turns` user turns are protected.
pub(crate) fn fallback_compact(
    messages: &[Message],
    counter: &dyn ogham::TokenCounter,
    limit_tokens: usize,
    recent_turns: usize,
) -> (Vec<Message>, Vec<FoldDraft>) {
    let latest_user = messages.iter().rposition(|message| message.role == "user");
    let user_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == "user")
        .map(|(index, _)| index)
        .collect();
    let keep_from = if recent_turns == 0 {
        messages.len()
    } else if user_indices.len() > recent_turns {
        user_indices[user_indices.len() - recent_turns]
    } else {
        0
    };

    // Units: one message, plus trailing tool results after an assistant.
    let mut units: Vec<(usize, usize)> = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        let mut end = index + 1;
        if messages[index].role == "assistant" {
            while end < messages.len()
                && matches!(messages[end].role.as_str(), "tool" | "function")
            {
                end += 1;
            }
        }
        units.push((index, end));
        index = end;
    }

    let is_error_tool = |message: &Message| {
        message.role == "tool"
            && (message
                .metadata
                .get(::ogham::meta_keys::TOOL_STATUS)
                .map(String::as_str)
                == Some("error")
                || message
                    .metadata
                    .get(::ogham::meta_keys::AGENT_CONTENT_TYPE)
                    .map(String::as_str)
                    == Some("tool_result_error")
                || crate::context::ogham::looks_like_tool_error(&message.content))
    };

    let protected: Vec<bool> = units
        .iter()
        .map(|&(start, end)| {
            let has_latest_user = latest_user.is_some_and(|idx| idx >= start && idx < end);
            let has_error = (start..end).any(|i| is_error_tool(&messages[i]));
            let recent = start >= keep_from;
            has_latest_user || has_error || recent
        })
        .collect();

    let mut remaining: Vec<Option<Message>> = messages.iter().cloned().map(Some).collect();
    let mut drafts = Vec::new();
    let mut tokens = counter.count_messages(messages);

    while tokens > limit_tokens {
        let Some(position) = units
            .iter()
            .enumerate()
            .find(|(position, _)| !protected[*position] && remaining[units[*position].0].is_some())
            .map(|(position, _)| position)
        else {
            break;
        };
        let (start, end) = units[position];
        let removed: Vec<Message> = (start..end)
            .filter_map(|i| remaining[i].take())
            .collect();
        if removed.is_empty() {
            break;
        }
        let slice: Vec<Message> = messages[start..end].to_vec();
        let original_text = match slice.as_slice() {
            [single] => single.content.clone(),
            many => many
                .iter()
                .map(|message| format!("{}: {}", message.role, message.content))
                .collect::<Vec<_>>()
                .join("\n---\n"),
        };
        let id = compute_key(original_text.as_bytes());
        let summary = format!(
            "Dropped: {} message(s), {} tokens",
            removed.len(),
            counter.count_messages(&removed)
        );
        if !drafts.iter().any(|draft: &FoldDraft| draft.id == id) {
            drafts.push(FoldDraft {
                id,
                summary,
                original: original_text,
            });
        }
        let kept_now: Vec<Message> = remaining.iter().flatten().cloned().collect();
        tokens = counter.count_messages(&kept_now);
    }

    let kept: Vec<Message> = remaining.into_iter().flatten().collect();
    (kept, drafts)
}

/// Repair orphaned tool results after compaction so providers never see a
/// tool message without a preceding assistant call message.
pub(crate) fn normalize_pair_integrity(messages: &mut Vec<Message>) {
    let mut index = 0;
    let mut previous_non_tool = "";
    while index < messages.len() {
        let role = messages[index].role.as_str();
        if matches!(role, "tool" | "function") {
            if previous_non_tool != "assistant" {
                messages.insert(index, Message::new("assistant", "[Earlier tool call]"));
                previous_non_tool = "assistant";
                index += 1;
            }
        } else {
            previous_non_tool = role;
        }
        index += 1;
    }
}

/// Map an Ogham compaction error to a Talk error.
pub(crate) fn map_error(error: OghamError) -> TalkError {
    TalkError::Context(format!("compaction failed: {error}"))
}
