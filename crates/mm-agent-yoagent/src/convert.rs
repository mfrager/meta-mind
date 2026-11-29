//! Conversions between yoagent-native and Meta-Mind message shapes.
//!
//! The boundary rule: Meta-Mind-owned types (`mm_agent`, `mm_llm`) are the
//! contract; yoagent types live on the far side of these functions and never
//! escape the crate. Conversions preserve text, reasoning, tool calls (in
//! order), usage, finish reasons, and errors — a mixed text+tool-call
//! response is never flattened into bare text.

use mm_agent::{
    AgentMessage as MmAgentMessage, AgentRole as MmRole, ContentBlock as MmBlock,
    ModelHandle as MmModelHandle,
};
use mm_llm::{
    CacheMode, LlmRequest, LlmResponse, Message as LlmMessage, ProviderToolCall, Purpose,
    ToolSchema,
};
use yoagent::provider::traits::{ProviderError as YProviderError, StreamConfig, ToolDefinition};
use yoagent::types::{
    AgentMessage as YAgentMessage, Content as YContent, Message as YMessage,
    StopReason as YStopReason, Usage as YUsage,
};

// ---------------------------------------------------------------------------
// yoagent -> mm-llm (outgoing history)
// ---------------------------------------------------------------------------

/// Concatenate text-like blocks of one yoagent message for an `mm_llm`
/// history slot. Thinking blocks ride along as model context; images have no
/// `mm_llm` representation and become an explicit placeholder.
fn yo_content_text(content: &[YContent]) -> String {
    let mut out = String::new();
    for block in content {
        match block {
            YContent::Text { text } => out.push_str(text),
            YContent::Thinking { thinking, .. } => out.push_str(thinking),
            YContent::Image { mime_type, .. } => {
                out.push_str(&format!("[image omitted: {mime_type}]"));
            }
            YContent::ToolCall { .. } => {}
            _ => {}
        }
    }
    out
}

/// Tool calls carried by yoagent content blocks, in order.
fn yo_tool_calls(content: &[YContent]) -> Vec<ProviderToolCall> {
    content
        .iter()
        .filter_map(|block| match block {
            YContent::ToolCall {
                id,
                name,
                arguments,
                ..
            } => Some(ProviderToolCall {
                id: id.clone(),
                name: name.clone(),
                arguments: arguments.to_string(),
            }),
            _ => None,
        })
        .collect()
}

/// One yoagent conversation message into the provider-neutral history shape.
pub fn yo_message_to_llm(message: &YMessage) -> LlmMessage {
    match message {
        YMessage::User { content, .. } => LlmMessage::user(yo_content_text(content)),
        YMessage::Assistant { content, .. } => {
            LlmMessage::assistant_calls(yo_content_text(content), yo_tool_calls(content))
        }
        YMessage::ToolResult {
            tool_call_id,
            tool_name,
            content,
            is_error,
            ..
        } => {
            let text = yo_content_text(content);
            let content = if *is_error && !text.starts_with("[tool error]") {
                format!("[tool error] {text}")
            } else {
                text
            };
            LlmMessage::tool(tool_call_id.clone(), tool_name.clone(), content)
        }
    }
}

// ---------------------------------------------------------------------------
// mm-agent -> yoagent (incoming prompts)
// ---------------------------------------------------------------------------

/// One Meta-Mind message into yoagent's conversation shape.
///
/// `model` names the model for constructed assistant turns. `System` roles
/// have no yoagent counterpart (the system prompt travels via
/// `AgentContext.system_prompt`), so they arrive as user turns; `Tool`
/// messages without a call id are malformed history and arrive as user text
/// rather than being dropped.
pub fn mm_agent_message_to_yo(message: &MmAgentMessage, model: &str) -> YAgentMessage {
    match message.role {
        MmRole::System => YAgentMessage::Llm(YMessage::user(message.text_content(true))),
        MmRole::User => YAgentMessage::Llm(YMessage::user(message.text_content(true))),
        MmRole::Assistant => {
            let mut content = Vec::new();
            for block in &message.blocks {
                match block {
                    MmBlock::Text { text } => content.push(YContent::Text { text: text.clone() }),
                    MmBlock::Reasoning { text } => content.push(YContent::thinking(text.clone())),
                    MmBlock::ToolCall {
                        id,
                        name,
                        arguments,
                    } => {
                        content.push(YContent::tool_call(
                            id.clone(),
                            name.clone(),
                            arguments.clone(),
                        ));
                    }
                    MmBlock::ToolResult { .. } => {}
                }
            }
            let stop_reason = if content
                .iter()
                .any(|block| matches!(block, YContent::ToolCall { .. }))
            {
                YStopReason::ToolUse
            } else {
                YStopReason::Stop
            };
            YAgentMessage::Llm(YMessage::assistant(
                content,
                stop_reason,
                model,
                "agentstream",
                YUsage::default(),
            ))
        }
        MmRole::Tool => {
            let mut tool_results = Vec::new();
            let mut texts = Vec::new();
            for block in &message.blocks {
                match block {
                    MmBlock::ToolResult {
                        tool_call_id,
                        name,
                        result,
                        is_error,
                    } => {
                        tool_results.push((tool_call_id.clone(), name.clone(), result, *is_error));
                    }
                    MmBlock::Text { text } => texts.push(text.clone()),
                    MmBlock::Reasoning { .. } | MmBlock::ToolCall { .. } => {}
                }
            }
            if tool_results.len() == 1 && texts.is_empty() {
                let (id, name, result, is_error) = &tool_results[0];
                YAgentMessage::Llm(YMessage::ToolResult {
                    tool_call_id: id.clone(),
                    tool_name: name.clone(),
                    content: vec![YContent::Text {
                        text: result.to_string(),
                    }],
                    is_error: *is_error,
                    timestamp: yoagent::types::now_ms(),
                })
            } else {
                // Zero or several results: join everything into one user turn
                // rather than inventing call ids.
                let mut text = texts.join("");
                for (id, name, result, _) in &tool_results {
                    text.push_str(&format!("\n[tool result {name}#{id}: {result}]"));
                }
                YAgentMessage::Llm(YMessage::user(text))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// mm-llm -> yoagent (model responses)
// ---------------------------------------------------------------------------

/// Parse streamed tool-call argument text into a JSON value. Falls back to
/// the raw string so unparseable arguments stay visible instead of failing
/// the whole turn.
pub fn parse_tool_arguments(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or_else(|_| serde_json::Value::String(text.to_owned()))
}

/// One Agentstream response into the yoagent assistant message the loop acts
/// on. Text, reasoning, and tool calls travel together in order; usage and
/// the provider name ride on the message for the loop's accounting.
pub fn llm_response_to_yo(response: &LlmResponse, model: &str) -> YMessage {
    let mut content = Vec::new();
    if !response.text.is_empty() {
        content.push(YContent::Text {
            text: response.text.clone(),
        });
    }
    if !response.reasoning_text.is_empty() {
        content.push(YContent::thinking(response.reasoning_text.clone()));
    }
    for call in &response.tool_calls {
        content.push(YContent::tool_call(
            call.id.clone(),
            call.name.clone(),
            parse_tool_arguments(&call.arguments),
        ));
    }
    let stop_reason = if response.tool_calls.is_empty() {
        match response.finish_reason.as_deref() {
            Some("length") => YStopReason::Length,
            Some("tool_calls") | Some("tool_use") => YStopReason::ToolUse,
            Some("refusal") => YStopReason::Refusal,
            Some("error") => YStopReason::Error,
            Some("aborted") => YStopReason::Aborted,
            _ => YStopReason::Stop,
        }
    } else {
        YStopReason::ToolUse
    };
    YMessage::assistant(
        content,
        stop_reason,
        model,
        "agentstream",
        YUsage {
            input: u64::from(response.usage.tokens_in),
            output: u64::from(response.usage.tokens_out),
            cache_read: 0,
            cache_write: 0,
            total_tokens: u64::from(response.usage.tokens_in)
                + u64::from(response.usage.tokens_out),
        },
    )
}

// ---------------------------------------------------------------------------
// yoagent -> mm-agent (outgoing transcript)
// ---------------------------------------------------------------------------

/// One yoagent transcript message into Meta-Mind's vocabulary.
pub fn yo_agent_message_to_mm(message: &YAgentMessage) -> MmAgentMessage {
    match message {
        YAgentMessage::Llm(inner) => match inner {
            YMessage::User { content, .. } => MmAgentMessage {
                role: MmRole::User,
                blocks: yo_blocks_to_mm(content),
            },
            YMessage::Assistant { content, .. } => MmAgentMessage {
                role: MmRole::Assistant,
                blocks: yo_blocks_to_mm(content),
            },
            YMessage::ToolResult {
                tool_call_id,
                tool_name,
                content,
                is_error,
                ..
            } => MmAgentMessage {
                role: MmRole::Tool,
                blocks: vec![MmBlock::ToolResult {
                    tool_call_id: tool_call_id.clone(),
                    name: tool_name.clone(),
                    result: serde_json::Value::String(yo_content_text(content)),
                    is_error: *is_error,
                }],
            },
        },
        YAgentMessage::Custom(custom) => MmAgentMessage {
            // Loop-injected notes (loop-detection nudges, stop markers) are
            // UI-side data; preserve them as user-visible text.
            role: MmRole::User,
            blocks: vec![MmBlock::Text {
                text: format!("[{}:{}] {}", custom.kind, custom.role, custom.data),
            }],
        },
    }
}

fn yo_blocks_to_mm(content: &[YContent]) -> Vec<MmBlock> {
    let mut blocks = Vec::new();
    for block in content {
        match block {
            YContent::Text { text } => blocks.push(MmBlock::Text { text: text.clone() }),
            YContent::Thinking { thinking, .. } => {
                blocks.push(MmBlock::Reasoning {
                    text: thinking.clone(),
                });
            }
            YContent::ToolCall {
                id,
                name,
                arguments,
                ..
            } => {
                blocks.push(MmBlock::ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    arguments: arguments.clone(),
                });
            }
            YContent::Image { mime_type, .. } => blocks.push(MmBlock::Text {
                text: format!("[image omitted: {mime_type}]"),
            }),
            _ => {}
        }
    }
    blocks
}

// ---------------------------------------------------------------------------
// StreamConfig -> LlmRequest; LlmError -> ProviderError
// ---------------------------------------------------------------------------

/// One yoagent provider call into the Agentstream request shape.
///
/// Purpose is always [`Purpose::Agent`]: agent turns are pinned to the agent
/// profile and never served by the semantic cache. The cache is bypassed for
/// the same reason. Limits come from the loop config, which the driver seeds
/// from the run's [`mm_agent::RunLimits`].
pub fn stream_config_to_llm_request(config: &StreamConfig, model: &MmModelHandle) -> LlmRequest {
    let mut messages = Vec::with_capacity(config.messages.len() + 1);
    if !config.system_prompt.trim().is_empty() {
        messages.push(LlmMessage::system(config.system_prompt.clone()));
    }
    messages.extend(config.messages.iter().map(yo_message_to_llm));
    let tools = config
        .tools
        .iter()
        .map(|tool: &ToolDefinition| ToolSchema {
            name: tool.name.clone(),
            description: tool.description.clone(),
            parameters: tool.parameters.clone(),
        })
        .collect();
    let model_name = match model {
        MmModelHandle::Profile(name) | MmModelHandle::AgentstreamHandle(name) => name.clone(),
    };
    let mut request = LlmRequest::new(Purpose::Agent, messages)
        .with_model(model_name)
        .with_tools(tools)
        .with_cache(CacheMode::Bypass);
    request.max_tokens = config.max_tokens.unwrap_or(mm_llm::DEFAULT_MAX_TOKENS);
    request.temperature = config.temperature.unwrap_or(0.0);
    request
}

/// One substrate failure into the provider error the loop's retry logic sees.
///
/// The loop retries nothing on our path (`RetryConfig::none`), so every
/// error ends the turn; the mapping still distinguishes transport, auth,
/// cancellation, and overflow for the journal and the terminal reason.
pub fn provider_error_for_llm(error: &mm_llm::LlmError) -> YProviderError {
    use mm_llm::LlmError as E;
    match error {
        E::Transport(message) => YProviderError::Network(message.clone()),
        E::Timeout(ms) => YProviderError::Network(format!("timed out after {ms} ms")),
        E::ProviderNotConfigured(message) => YProviderError::Auth(message.clone()),
        E::BudgetExhausted(message) => YProviderError::ContextOverflow {
            message: message.clone(),
        },
        E::NetworkForbidden(message) => YProviderError::Other(message.clone()),
        E::Journal(message) => YProviderError::Other(format!("agentstream journal: {message}")),
        other => YProviderError::Other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant_with(text: &str, calls: Vec<ProviderToolCall>) -> LlmResponse {
        LlmResponse {
            call_id: mm_core::Ulid::nil(),
            text: text.into(),
            reasoning_chars: 0,
            reasoning_text: String::new(),
            model: "m".into(),
            usage: mm_llm::Usage::default(),
            cached: false,
            schema_valid: true,
            decoder: mm_llm::DecoderKind::None,
            tool_calls: calls,
            finish_reason: None,
            provider_metadata: std::collections::BTreeMap::new(),
            streamed: false,
        }
    }

    #[test]
    fn text_only_response_maps_to_stop_without_tool_calls() {
        let message = llm_response_to_yo(&assistant_with("hi", vec![]), "m");
        match message {
            YMessage::Assistant {
                content,
                stop_reason,
                provider,
                ..
            } => {
                assert_eq!(stop_reason, YStopReason::Stop);
                assert_eq!(provider, "agentstream");
                assert_eq!(content.len(), 1);
            }
            _ => panic!("expected assistant"),
        }
    }

    #[test]
    fn mixed_response_preserves_text_reasoning_and_tool_calls_in_order() {
        let mut response = assistant_with(
            "working",
            vec![ProviderToolCall {
                id: "c1".into(),
                name: "bash".into(),
                arguments: r#"{"command": "ls"}"#.into(),
            }],
        );
        response.reasoning_text = "list first".into();
        let message = llm_response_to_yo(&response, "m");
        match message {
            YMessage::Assistant {
                content,
                stop_reason,
                ..
            } => {
                assert_eq!(stop_reason, YStopReason::ToolUse);
                assert_eq!(content.len(), 3);
                assert!(matches!(&content[0], YContent::Text { text } if text == "working"));
                assert!(
                    matches!(&content[1], YContent::Thinking { thinking, .. } if thinking == "list first")
                );
                match &content[2] {
                    YContent::ToolCall {
                        id,
                        name,
                        arguments,
                        ..
                    } => {
                        assert_eq!(id, "c1");
                        assert_eq!(name, "bash");
                        assert_eq!(arguments["command"], "ls");
                    }
                    _ => panic!("expected tool call"),
                }
            }
            _ => panic!("expected assistant"),
        }
    }

    #[test]
    fn multiple_tool_calls_keep_their_order() {
        let response = assistant_with(
            "",
            vec![
                ProviderToolCall {
                    id: "c1".into(),
                    name: "a".into(),
                    arguments: "{}".into(),
                },
                ProviderToolCall {
                    id: "c2".into(),
                    name: "b".into(),
                    arguments: "{}".into(),
                },
            ],
        );
        let message = llm_response_to_yo(&response, "m");
        match message {
            YMessage::Assistant { content, .. } => {
                let ids: Vec<&str> = content
                    .iter()
                    .filter_map(|block| match block {
                        YContent::ToolCall { id, .. } => Some(id.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(ids, vec!["c1", "c2"]);
            }
            _ => panic!("expected assistant"),
        }
    }

    #[test]
    fn unparseable_tool_arguments_stay_visible_as_a_string() {
        assert_eq!(
            parse_tool_arguments("{oops"),
            serde_json::Value::String("{oops".into())
        );
        assert_eq!(
            parse_tool_arguments(r#"{"a": 1}"#),
            serde_json::json!({"a": 1})
        );
    }

    #[test]
    fn finish_reasons_map_to_stop_reasons() {
        for (finish, expected) in [
            (Some("length".to_owned()), YStopReason::Length),
            (Some("refusal".to_owned()), YStopReason::Refusal),
            (Some("error".to_owned()), YStopReason::Error),
            (Some("aborted".to_owned()), YStopReason::Aborted),
            (None, YStopReason::Stop),
        ] {
            let mut response = assistant_with("t", vec![]);
            response.finish_reason = finish;
            match llm_response_to_yo(&response, "m") {
                YMessage::Assistant { stop_reason, .. } => assert_eq!(stop_reason, expected),
                _ => panic!("expected assistant"),
            }
        }
    }

    #[test]
    fn yo_history_converts_without_dropping_tool_calls() {
        let history = YMessage::assistant(
            vec![
                YContent::Text {
                    text: "run it".into(),
                },
                YContent::tool_call("c9", "bash", serde_json::json!({})),
            ],
            YStopReason::ToolUse,
            "m",
            "agentstream",
            YUsage::default(),
        );
        let converted = yo_message_to_llm(&history);
        assert_eq!(converted.content, "run it");
        assert_eq!(converted.tool_calls.len(), 1);
        assert_eq!(converted.tool_calls[0].id, "c9");
    }

    #[test]
    fn error_tool_results_keep_their_error_flag_in_history() {
        let history = YMessage::ToolResult {
            tool_call_id: "c1".into(),
            tool_name: "bash".into(),
            content: vec![YContent::Text {
                text: "boom".into(),
            }],
            is_error: true,
            timestamp: 0,
        };
        let converted = yo_message_to_llm(&history);
        assert!(converted.content.starts_with("[tool error]"));
    }

    #[test]
    fn mm_messages_convert_to_yo_prompts() {
        let user = MmAgentMessage::user("hello");
        match mm_agent_message_to_yo(&user, "m") {
            YAgentMessage::Llm(YMessage::User { content, .. }) => {
                assert_eq!(content.len(), 1);
            }
            _ => panic!("expected user"),
        }
        let assistant = MmAgentMessage::assistant_text("done");
        match mm_agent_message_to_yo(&assistant, "m") {
            YAgentMessage::Llm(YMessage::Assistant { stop_reason, .. }) => {
                assert_eq!(stop_reason, YStopReason::Stop);
            }
            _ => panic!("expected assistant"),
        }
    }

    #[test]
    fn every_llm_error_maps_to_a_provider_error() {
        use mm_llm::LlmError as E;
        let cases = [
            E::Transport("x".into()),
            E::Timeout(1),
            E::ProviderNotConfigured("x".into()),
            E::ReasoningOnly {
                reasoning_chars: 1,
                finish_reason: "stop".into(),
            },
            E::SchemaRejected {
                schema_id: "s".into(),
                detail: "d".into(),
            },
            E::CacheMiss("x".into()),
            E::Io("x".into()),
            E::Db("x".into()),
            E::Config("x".into()),
            E::BudgetExhausted("x".into()),
            E::Replay("x".into()),
            E::Journal("x".into()),
            E::NetworkForbidden("x".into()),
        ];
        for error in &cases {
            let mapped = provider_error_for_llm(error);
            // Transport/timeout are network; auth is auth; nothing is lost.
            match error {
                E::Transport(_) | E::Timeout(_) => {
                    assert!(matches!(mapped, YProviderError::Network(_)))
                }
                E::ProviderNotConfigured(_) => {
                    assert!(matches!(mapped, YProviderError::Auth(_)))
                }
                _ => assert!(!mapped.to_string().is_empty()),
            }
        }
    }
}
