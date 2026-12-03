//! `topic.refresh`: derive the current topic from the conversation tail.
//!
//! The LLM never supplies the topic string. The tool reads the last N
//! messages (default 12, token-capped) plus the previous topic, makes one
//! secondary structured-output LLM call **with tools disabled**, validates a
//! 1–12 word label (or null), writes it to the conversation graph, and
//! returns it. Null clears the label; the controller renders `<None>`.

use std::sync::Arc;

use mm_llm::{LlmClient, LlmError, LlmRequest, Message, Purpose, SchemaId, SchemaRegistry};

/// Structured-output schema id for the secondary topic call.
pub const TOPIC_SCHEMA_ID: &str = "topic.refresh.v1";
/// Default conversation tail length (plan §4 recommended setting).
pub const DEFAULT_TAIL_MESSAGES: usize = 12;
/// Approximate token cap for the tail, in characters (~4 chars/token).
pub const TAIL_CHAR_CAP: usize = 6000;
/// Topic label bounds, in words (plan §4 said 3–12; lowered to 1–12 so short
/// subjects like "spruce trees" validate).
pub const TOPIC_MIN_WORDS: usize = 1;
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

/// Validates a decoded topic label: null clears, otherwise 1–12 words.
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

/// Pushes one conversation line, skipping blanks and consecutive duplicates.
fn push_line(out: &mut Vec<String>, raw: &str) {
    if raw.trim().is_empty() {
        return;
    }
    if out.last().is_some_and(|last| last == raw) {
        return;
    }
    out.push(raw.to_owned());
}

/// Extracts the last `tail_messages` text lines from a session's events.
///
/// Collects conversation text in seq order from every normalized shape that
/// carries it: `data.text` (the `run.started` user input, `llm.response`
/// assistant text, and legacy user/turn/agent rows), `data.reply` (the
/// terminal `run.completed` reply holding prior final answers), and
/// `data.messages` (the `llm.request` provider payload, whose user and
/// assistant entries hold the in-progress turn's current message even when
/// its `run.started` row is absent). System and tool roles are skipped, as
/// are repeats of lines already collected. The trailing `tail_messages`
/// entries are kept, truncated to `TAIL_CHAR_CAP` characters.
pub fn conversation_tail(
    store: &mm_agentstream::EventStore,
    session_id: &str,
    tail_messages: usize,
) -> Vec<String> {
    let events = store.events(session_id, 1, None).unwrap_or_default();
    let mut texts: Vec<String> = Vec::new();
    for event in &events {
        if let Some(text) = event.data.get("text").and_then(serde_json::Value::as_str) {
            push_line(&mut texts, text);
        }
        if let Some(reply) = event.data.get("reply").and_then(serde_json::Value::as_str) {
            push_line(&mut texts, reply);
        }
        if let Some(messages) = event.data.get("messages").and_then(|v| v.as_array()) {
            for message in messages {
                let role = message.get("role").and_then(serde_json::Value::as_str);
                if !matches!(role, Some("user" | "assistant")) {
                    continue;
                }
                if let Some(content) = message.get("content").and_then(serde_json::Value::as_str) {
                    // `llm.request` replays the whole history plus the current
                    // task, so its leading entries duplicate the `run.*` rows
                    // already collected. Skip repeats; the topic prompt needs
                    // each line once, not once per journaled copy.
                    if content.trim().is_empty() || texts.iter().any(|line| line == content) {
                        continue;
                    }
                    push_line(&mut texts, content);
                }
            }
        }
    }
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
         Messages are in chronological order; the last items below are the most recent.\n\
         The topic must describe the subject of the latest message(s), not the first message.\n\
         When the latest message changes the subject, adopt the new subject and do not keep the previous topic.\n\
         Only keep the previous topic when the latest messages continue the same subject.\n\
         Reply with strict JSON {{\"topic\": string|null}}: a 1-12 word label, or null when no topic can be established.\n\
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
    tool_log: &mut mm_core::ToolLog,
) -> mm_core::Result<TopicOutcome> {
    let previous = graph.topic_label()?;
    tool_log.log(format!(
        "previous topic: {}",
        previous.as_deref().unwrap_or("<None>")
    ));
    let tail = conversation_tail(store, session_id, tail_messages);
    let tail_chars: usize = tail.iter().map(|line| line.len()).sum();
    tool_log.log(format!(
        "tail: {} messages, {} chars (cap {})",
        tail.len(),
        tail_chars,
        TAIL_CHAR_CAP
    ));
    if tail.is_empty() {
        tool_log.log("tail[empty]: (no conversation yet)".to_owned());
    } else {
        for (index, line) in tail.iter().enumerate() {
            tool_log.log(format!("tail[{}]: {line}", index + 1));
        }
    }
    let prompt_text = topic_prompt(previous.as_deref(), &tail);
    let schema_id = SchemaId::new(TOPIC_SCHEMA_ID);
    let mut request = LlmRequest::new(
        Purpose::Extract,
        vec![
            Message::system("You classify the conversation topic. Reply with strict JSON only."),
            Message::user(prompt_text),
        ],
    )
    .with_schema(schema_id.clone())
    .with_thinking_disabled();
    // The gateway never applies the per-purpose budget table, so the builder
    // default (1024) would stand. A thinking model spends that on reasoning
    // and hits `length` before emitting the JSON; 2048 matches
    // `config/llm.toml [defaults.max_tokens_by_purpose] extract`.
    if request.max_tokens < 2048 {
        request.max_tokens = 2048;
    }
    // Tools-disabled invariant: the secondary call must offer no tools.
    debug_assert!(request.tools.is_empty());
    if !request.tools.is_empty() {
        tool_log.log("secondary call refused: tools must stay disabled");
        return Err(mm_core::MmError::Internal(
            "topic.refresh secondary call must not offer tools".into(),
        ));
    }
    tool_log.log(format!(
        "secondary LLM call: purpose=extract schema={} tools=disabled prompt_chars={}",
        TOPIC_SCHEMA_ID,
        request
            .messages
            .iter()
            .map(|m| m.content.len())
            .sum::<usize>()
    ));
    let response = match client.complete(&request).await {
        Ok(response) => response,
        Err(LlmError::ReasoningOnly {
            reasoning_chars,
            finish_reason,
        }) => {
            // The model spent its budget thinking instead of answering. Keep
            // the previous topic so the turn continues; the log carries the
            // budget outcome for the operator.
            tool_log.log(format!(
                "secondary LLM reply was reasoning-only: {reasoning_chars} reasoning chars, no visible text (finish_reason: {finish_reason}); keeping previous topic"
            ));
            return Ok(TopicOutcome {
                topic: previous.clone(),
                previous,
            });
        }
        Err(error) => {
            tool_log.log(format!("secondary LLM call failed: {error}"));
            return Err(mm_core::MmError::Internal(format!(
                "topic LLM call failed: {error}"
            )));
        }
    };
    tool_log.log(format!(
        "secondary LLM reply: {} chars: {}",
        response.text.len(),
        response.text.chars().take(300).collect::<String>()
    ));
    let registry = topic_registry()
        .map_err(|error| mm_core::MmError::Internal(format!("topic schema: {error}")))?;
    let value = match registry.validate(&schema_id, &response.text) {
        Ok(value) => value,
        Err(error) => {
            tool_log.log(format!("topic schema rejected: {error}"));
            return Err(mm_core::MmError::Codec(format!(
                "topic schema rejected: {error}"
            )));
        }
    };
    let raw = value
        .get("topic")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);
    let topic = match validate_topic_label(raw.as_deref()) {
        Ok(topic) => topic,
        Err(error) => {
            tool_log.log(format!("label rejected: {error}"));
            return Err(error);
        }
    };
    tool_log.log(format!(
        "validated: {} -> {}",
        previous.as_deref().unwrap_or("<None>"),
        topic.as_deref().unwrap_or("<None>")
    ));
    match graph.set_topic_label(topic.as_deref()) {
        Ok(()) => {
            tool_log.log(format!(
                "stored topic: {}",
                topic.as_deref().unwrap_or("<None>")
            ));
        }
        Err(error) => {
            tool_log.log(format!("graph write failed: {error}"));
            return Err(error);
        }
    }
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
    fn word_bounds_accept_1_to_12_and_reject_the_rest() {
        assert_eq!(
            validate_topic_label(Some("RDF-backed Being Substrate design")).unwrap(),
            Some("RDF-backed Being Substrate design".into())
        );
        assert_eq!(validate_topic_label(None).unwrap(), None);
        assert_eq!(validate_topic_label(Some("   ")).unwrap(), None);
        assert_eq!(
            validate_topic_label(Some("spruce")).unwrap(),
            Some("spruce".into())
        );
        assert_eq!(
            validate_topic_label(Some("spruce trees")).unwrap(),
            Some("spruce trees".into())
        );
        assert!(
            validate_topic_label(Some(
                "this topic label is far too long to be a valid current topic indeed"
            ))
            .is_err()
        );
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

    #[test]
    fn tail_reads_the_in_progress_message_from_llm_request() {
        // Regression: `topic.refresh` runs mid-turn, after the gateway has
        // journaled the triggering `llm.request` but before any terminal
        // row for that turn exists. The current user message lives in
        // `llm.request{data.messages}`, not in any `data.text` row, so a
        // text-only tail reads an empty conversation and the refresh fails.
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        store
            .append(mm_agentstream::llm_request(
                "s",
                Some("t".into()),
                "call-1",
                Some("agent-loop"),
                1,
                1,
                "test",
                "converse",
                None,
                None,
                None,
                serde_json::json!({}),
                serde_json::json!([
                    {"role": "system", "content": "you are a test being"},
                    {"role": "user", "content": "help me debug the auth refresh flake"},
                ]),
                serde_json::json!([]),
            ))
            .unwrap();
        let tail = conversation_tail(&store, "s", 12);
        assert_eq!(
            tail,
            vec!["help me debug the auth refresh flake".to_owned()]
        );
    }

    #[test]
    fn tail_reads_prior_replies_and_dedupes_run_started() {
        // Prior assistant answers live in `run.completed{reply}` (no `text`
        // field); the current task is both `run.started{text}` and the
        // closing `llm.request` user entry and must appear once.
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        store
            .append(mm_agentstream::run_started(
                "s",
                "prev",
                "r-prev",
                "yoagent",
                "bashkit",
                "default",
                "m",
                "first question",
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_completed(
                "s",
                "prev",
                serde_json::json!({ "reply": "first answer here" }),
            ))
            .unwrap();
        store
            .append(mm_agentstream::run_started(
                "s",
                "t",
                "r-cur",
                "yoagent",
                "bashkit",
                "default",
                "m",
                "follow-up here",
            ))
            .unwrap();
        store
            .append(mm_agentstream::llm_request(
                "s",
                Some("t".into()),
                "call-2",
                Some("agent-loop"),
                1,
                1,
                "test",
                "converse",
                None,
                None,
                None,
                serde_json::json!({}),
                serde_json::json!([
                    {"role": "user", "content": "first question"},
                    {"role": "assistant", "content": "first answer here"},
                    {"role": "user", "content": "follow-up here"},
                ]),
                serde_json::json!([]),
            ))
            .unwrap();
        let tail = conversation_tail(&store, "s", 12);
        assert_eq!(
            tail,
            vec![
                "first question".to_owned(),
                "first answer here".to_owned(),
                "follow-up here".to_owned(),
            ]
        );
    }

    #[test]
    fn tail_skips_system_and_tool_messages() {
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::new(dir.path()).unwrap();
        store.ensure_session("s", "u", None).unwrap();
        store
            .append(mm_agentstream::llm_request(
                "s",
                Some("t".into()),
                "call-1",
                Some("agent-loop"),
                1,
                1,
                "test",
                "converse",
                None,
                None,
                None,
                serde_json::json!({}),
                serde_json::json!([
                    {"role": "system", "content": "very long system prompt"},
                    {"role": "user", "content": "real user question here"},
                    {"role": "tool", "content": "{\"tool\": 1}", "name": "bash", "tool_call_id": "c1"},
                ]),
                serde_json::json!([]),
            ))
            .unwrap();
        let tail = conversation_tail(&store, "s", 12);
        assert_eq!(tail, vec!["real user question here".to_owned()]);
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
        let mut tool_log = mm_core::ToolLog::new();
        let outcome = refresh_topic(&graph, &store, &client, "s", 12, &mut tool_log)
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
        assert!(!tool_log.is_empty());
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
        let mut tool_log = mm_core::ToolLog::new();
        let outcome = refresh_topic(&graph, &store, &null_client, "s", 12, &mut tool_log)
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
        let mut tool_log = mm_core::ToolLog::new();
        let error = refresh_topic(&graph, &store, &bad_client, "s", 12, &mut tool_log)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("1-12"), "{error}");
        assert_eq!(graph.topic_label().unwrap(), None);
    }

    #[tokio::test]
    async fn secondary_call_offers_no_tools_and_requires_schema() {
        let (graph, store, _) = setup();
        let spy = Arc::new(MockClient::script(vec![ScriptedResponse::text(
            r#"{"topic": null}"#,
        )]));
        let spy_client: Arc<dyn LlmClient> = Arc::clone(&spy) as Arc<dyn LlmClient>;
        let mut tool_log = mm_core::ToolLog::new();
        refresh_topic(&graph, &store, &spy_client, "s", 12, &mut tool_log)
            .await
            .unwrap();
        let seen = spy.last().expect("mock records the request");
        assert!(seen.tools.is_empty(), "secondary call must disable tools");
        assert_eq!(
            seen.schema.as_ref().map(SchemaId::as_str),
            Some(TOPIC_SCHEMA_ID)
        );
        // A trivial extract must not spend its budget on reasoning: a
        // thinking model fills 1024 tokens with `reasoning_content` and hits
        // `length` before emitting the JSON (production incident).
        assert!(
            seen.disable_thinking,
            "secondary call must ask the provider to skip reasoning"
        );
        assert!(
            seen.max_tokens >= 2048,
            "secondary call needs room past the 1024 builder default, saw {}",
            seen.max_tokens
        );
    }

    #[tokio::test]
    async fn reasoning_only_secondary_call_keeps_the_previous_topic() {
        let (graph, store, _) = setup();
        graph
            .set_topic_label(Some("Old established topic here"))
            .unwrap();
        let reasoning_client: Arc<dyn LlmClient> =
            Arc::new(MockClient::script(vec![ScriptedResponse::reasoning_only(
                3624, "length",
            )]));
        let mut tool_log = mm_core::ToolLog::new();
        let outcome = refresh_topic(&graph, &store, &reasoning_client, "s", 12, &mut tool_log)
            .await
            .unwrap();
        // The tool succeeds with the topic unchanged instead of failing the
        // turn; the log carries the budget outcome for the operator.
        assert_eq!(
            outcome.topic.as_deref(),
            Some("Old established topic here")
        );
        assert_eq!(
            outcome.previous.as_deref(),
            Some("Old established topic here")
        );
        assert_eq!(
            graph.topic_label().unwrap().as_deref(),
            Some("Old established topic here")
        );
        assert!(
            tool_log.to_string_joined().contains("reasoning-only"),
            "log must name the fallback, got: {}",
            tool_log.to_string_joined()
        );
    }
}
