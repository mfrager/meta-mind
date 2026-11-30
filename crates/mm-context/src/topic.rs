//! `topic.refresh`: derive the current topic from the conversation tail.
//!
//! The LLM never supplies the topic string. The tool reads the last N
//! messages (default 12, token-capped) plus the previous topic, makes one
//! secondary structured-output LLM call **with tools disabled**, validates a
//! 3–12 word label (or null), writes it to the conversation graph, and
//! returns it. Null clears the label; the controller renders `<None>`.

use std::sync::Arc;

use mm_llm::{LlmClient, LlmRequest, Message, Purpose, SchemaId, SchemaRegistry};

/// Structured-output schema id for the secondary topic call.
pub const TOPIC_SCHEMA_ID: &str = "topic.refresh.v1";
/// Default conversation tail length (plan §4 recommended setting).
pub const DEFAULT_TAIL_MESSAGES: usize = 12;
/// Approximate token cap for the tail, in characters (~4 chars/token).
pub const TAIL_CHAR_CAP: usize = 6000;
/// Topic label bounds, in words (plan §4: approximately 3–12 words).
pub const TOPIC_MIN_WORDS: usize = 3;
pub const TOPIC_MAX_WORDS: usize = 12;

/// Outcome of one `topic.refresh` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicOutcome {
    /// New label, or `None` when the model returned null (renders `<None>`).
    pub topic: Option<String>,
    /// Previous label before this refresh, if one was stored.
    pub previous: Option<String>,
}

/// Builds the strict `topic.refresh` schema value (design §4).
#[must_use]
pub fn topic_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["topic"],
        "properties": {
            "topic": { "type": ["string", "null"], "maxLength": 200 }
        }
    })
}

/// Registers the topic schema in a fresh registry.
pub fn topic_registry() -> Result<SchemaRegistry, mm_llm::LlmError> {
    let mut registry = SchemaRegistry::new();
    registry.register(SchemaId::new(TOPIC_SCHEMA_ID), topic_schema())?;
    Ok(registry)
}

/// Validates a decoded topic label: null clears, otherwise 3–12 words.
///
/// # Errors
///
/// Returns [`mm_core::MmError::Codec`] when the label is blank, too short,
/// too long, or overlong as raw text.
pub fn validate_topic_label(topic: Option<&str>) -> mm_core::Result<Option<String>> {
    let Some(raw) = topic else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let words = trimmed.split_whitespace().count();
    if !(TOPIC_MIN_WORDS..=TOPIC_MAX_WORDS).contains(&words) {
        return Err(mm_core::MmError::Codec(format!(
            "topic must be {TOPIC_MIN_WORDS}-{TOPIC_MAX_WORDS} words, saw {words}: {trimmed:?}"
        )));
    }
    if trimmed.chars().count() > 200 {
        return Err(mm_core::MmError::Codec(
            "topic must be at most 200 characters".into(),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

/// Extracts the last `tail_messages` text lines from a session's events.
///
/// Collects `data.text` payloads (user/assistant/turn rows) in seq order and
/// keeps the trailing `tail_messages` entries, joined and truncated to
/// `TAIL_CHAR_CAP` characters (token cap approximation).
pub fn conversation_tail(
    store: &mm_agentstream::EventStore,
    session_id: &str,
    tail_messages: usize,
) -> Vec<String> {
    let events = store.events(session_id, 1, None).unwrap_or_default();
    let mut texts: Vec<String> = events
        .iter()
        .filter_map(|event| {
            event
                .data
                .get("text")
                .and_then(serde_json::Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .map(ToOwned::to_owned)
        })
        .collect();
    if texts.len() > tail_messages {
        texts = texts.split_off(texts.len() - tail_messages);
    }
    // Token cap: keep the tail end under the character budget.
    let mut budgeted: Vec<String> = Vec::with_capacity(texts.len());
    let mut used = 0usize;
    for text in texts.into_iter().rev() {
        let len = text.len();
        if used + len > TAIL_CHAR_CAP && !budgeted.is_empty() {
            break;
        }
        used += len;
        budgeted.push(text);
        if used >= TAIL_CHAR_CAP {
            break;
        }
    }
    budgeted.reverse();
    budgeted
}

/// Builds the secondary topic-classification prompt from the tail.
#[must_use]
pub fn topic_prompt(previous: Option<&str>, tail: &[String]) -> String {
    let previous_line = previous.unwrap_or("<None>");
    let tail_block = if tail.is_empty() {
        "(no conversation yet)".to_owned()
    } else {
        tail.iter()
            .enumerate()
            .map(|(index, line)| format!("{}. {line}", index + 1))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "Determine the current conversation topic from the recent messages below.\n\
         Previous topic: {previous_line}\n\
         The topic should describe the main subject, not the latest individual question.\n\
         A follow-up about a detail of the same subject must not change the topic.\n\
         Reply with strict JSON {{\"topic\": string|null}}: a 3-12 word label, or null when no topic can be established.\n\
         Recent messages:\n{tail_block}"
    )
}

/// Runs one `topic.refresh` cycle: tail → secondary LLM call → validate → store.
///
/// The secondary request carries no tools and requires the strict
/// `topic.refresh.v1` schema. The validated label is written to the
/// conversation graph (`None` clears it) and returned with the previous
/// value for continuity.
///
/// # Errors
///
/// Returns [`mm_core::MmError`] when the tail cannot be read, the LLM call
/// fails, the payload fails schema validation, the label fails the word
/// bounds, or the graph write fails.
pub async fn refresh_topic(
    graph: &Arc<mm_graph::GraphEngine>,
    store: &Arc<mm_agentstream::EventStore>,
    client: &Arc<dyn LlmClient>,
    session_id: &str,
    tail_messages: usize,
) -> mm_core::Result<TopicOutcome> {
    let previous = graph.topic_label()?;
    let tail = conversation_tail(store, session_id, tail_messages);
    let prompt_text = topic_prompt(previous.as_deref(), &tail);
    let schema_id = SchemaId::new(TOPIC_SCHEMA_ID);
    let request = LlmRequest::new(
        Purpose::Extract,
        vec![
            Message::system("You classify the conversation topic. Reply with strict JSON only."),
            Message::user(prompt_text),
        ],
    )
    .with_schema(schema_id.clone());
    // Tools-disabled invariant: the secondary call must offer no tools.
    debug_assert!(request.tools.is_empty());
    if !request.tools.is_empty() {
        return Err(mm_core::MmError::Internal(
            "topic.refresh secondary call must not offer tools".into(),
        ));
    }
    let response = client
        .complete(&request)
        .await
        .map_err(|error| mm_core::MmError::Internal(format!("topic LLM call failed: {error}")))?;
    let registry = topic_registry()
        .map_err(|error| mm_core::MmError::Internal(format!("topic schema: {error}")))?;
    let value = registry
        .validate(&schema_id, &response.text)
        .map_err(|error| mm_core::MmError::Codec(format!("topic schema rejected: {error}")))?;
    let raw = value
        .get("topic")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);
    let topic = validate_topic_label(raw.as_deref())?;
    graph.set_topic_label(topic.as_deref())?;
    Ok(TopicOutcome { topic, previous })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_agentstream::EventStore;
    use mm_graph::BeingSeed;
    use mm_llm::{MockClient, ScriptedResponse};

    fn setup() -> (
        Arc<mm_graph::GraphEngine>,
        Arc<EventStore>,
        Arc<dyn LlmClient>,
    ) {
        let engine = mm_graph::GraphEngine::in_memory().unwrap();
        let seed = BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let dir = tempfile::tempdir().unwrap();
        // Leak the tempdir so the store outlives the function in async tests
        // that only need a scratch session file.
        let dir = Box::leak(Box::new(dir));
        let store = Arc::new(EventStore::new(dir.path()).unwrap());
        store.ensure_session("s", "u", None).unwrap();
        let client: Arc<dyn LlmClient> =
            Arc::new(MockClient::script(vec![ScriptedResponse::text(
                r#"{"topic": "RDF-backed Being Substrate design"}"#,
            )]));
        (Arc::new(engine), store, client)
    }

    #[test]
    fn word_bounds_accept_3_to_12_and_reject_the_rest() {
        assert_eq!(
            validate_topic_label(Some("RDF-backed Being Substrate design")).unwrap(),
            Some("RDF-backed Being Substrate design".into())
        );
        assert_eq!(validate_topic_label(None).unwrap(), None);
        assert_eq!(validate_topic_label(Some("   ")).unwrap(), None);
        assert!(validate_topic_label(Some("too short")).is_err());
        assert!(validate_topic_label(Some(
            "this topic label is far too long to be a valid current topic indeed"
        ))
        .is_err());
    }

    #[test]
    fn topic_schema_is_strict() {
        let registry = topic_registry().unwrap();
        let id = SchemaId::new(TOPIC_SCHEMA_ID);
        let value = registry
            .validate(&id, r#"{"topic": "RDF-backed Being Substrate design"}"#)
            .unwrap();
        assert_eq!(
            value["topic"],
            serde_json::Value::String("RDF-backed Being Substrate design".into())
        );
        registry.validate(&id, r#"{"topic": null}"#).unwrap();
        assert!(registry.validate(&id, r#"{"topic": 1}"#).is_err());
        assert!(registry.validate(&id, r#"{"other": 1}"#).is_err());
    }

    #[test]
    fn tail_keeps_the_last_n_texts() {
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        for index in 0..20 {
            store
                .append(mm_agentstream::user_message(
                    "s",
                    format!("t{index}"),
                    format!("message {index}"),
                ))
                .unwrap();
        }
        let tail = conversation_tail(&store, "s", 12);
        assert_eq!(tail.len(), 12);
        assert!(tail[0].contains("message 8"));
        assert!(tail[11].contains("message 19"));
    }

    #[tokio::test]
    async fn refresh_writes_the_validated_label() {
        let (graph, store, client) = setup();
        store
            .append(mm_agentstream::user_message(
                "s",
                "t1",
                "let us design the Being substrate",
            ))
            .unwrap();
        let outcome = refresh_topic(&graph, &store, &client, "s", 12)
            .await
            .unwrap();
        assert_eq!(
            outcome.topic.as_deref(),
            Some("RDF-backed Being Substrate design")
        );
        assert_eq!(outcome.previous, None);
        assert_eq!(
            graph.topic_label().unwrap().as_deref(),
            Some("RDF-backed Being Substrate design")
        );
    }

    #[tokio::test]
    async fn refresh_null_clears_to_none_sentinel() {
        let (graph, store, _) = setup();
        graph
            .set_topic_label(Some("Old established topic here"))
            .unwrap();
        let null_client: Arc<dyn LlmClient> =
            Arc::new(MockClient::script(vec![ScriptedResponse::text(
                r#"{"topic": null}"#,
            )]));
        let outcome = refresh_topic(&graph, &store, &null_client, "s", 12)
            .await
            .unwrap();
        assert_eq!(outcome.topic, None);
        assert_eq!(
            outcome.previous.as_deref(),
            Some("Old established topic here")
        );
        assert_eq!(graph.topic_label().unwrap(), None);
    }

    #[tokio::test]
    async fn refresh_rejects_overlong_labels() {
        let (graph, store, _) = setup();
        let bad_client: Arc<dyn LlmClient> = Arc::new(MockClient::script(vec![
            ScriptedResponse::text(
                r#"{"topic": "this topic label is far too long to be a valid current topic indeed"}"#,
            ),
        ]));
        let error = refresh_topic(&graph, &store, &bad_client, "s", 12)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("3-12"), "{error}");
        assert_eq!(graph.topic_label().unwrap(), None);
    }

    #[tokio::test]
    async fn secondary_call_offers_no_tools_and_requires_schema() {
        let (graph, store, _) = setup();
        let spy = Arc::new(MockClient::script(vec![ScriptedResponse::text(
            r#"{"topic": null}"#,
        )]));
        let spy_client: Arc<dyn LlmClient> = Arc::clone(&spy) as Arc<dyn LlmClient>;
        refresh_topic(&graph, &store, &spy_client, "s", 12)
            .await
            .unwrap();
        let seen = spy.last().expect("mock records the request");
        assert!(seen.tools.is_empty(), "secondary call must disable tools");
        assert_eq!(
            seen.schema.as_ref().map(SchemaId::as_str),
            Some(TOPIC_SCHEMA_ID)
        );
    }
}
