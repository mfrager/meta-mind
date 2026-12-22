//! Phase 5 hidden frame control: no public tool event, no tool message, no budget.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use mm_llm::{
    DecoderKind, DeltaSink, LlmError, LlmRequest, LlmResponse, ProviderToolCall, Usage,
};
use serde_json::json;
use talk_pack::config::FramesConfig;
use talk_pack::runtime::EnvironmentFiles;
use talk_pack::{
    AgentManage, AgentService, BashTools, ConversationHistory, DataService, DataSettings,
    DataTools, FrameService, LlmComplete, PromptAssemble, PromptService, RdfStore,
    ToolsDispatcher, ToolsExecute, TurnEvent, VfsFiles,
};

struct ScriptedLlm {
    replies: Mutex<VecDeque<LlmResponse>>,
    requests: Mutex<Vec<Vec<String>>>,
    system_messages: Mutex<Vec<Vec<String>>>,
}

impl ScriptedLlm {
    fn new(replies: Vec<LlmResponse>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            requests: Mutex::new(Vec::new()),
            system_messages: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl LlmComplete for ScriptedLlm {
    async fn complete_stream(
        &self,
        request: &LlmRequest,
        _sink: &mut dyn DeltaSink,
    ) -> Result<LlmResponse, LlmError> {
        self.requests.lock().unwrap().push(
            request
                .tools
                .iter()
                .map(|tool| tool.name.clone())
                .collect(),
        );
        self.system_messages.lock().unwrap().push(
            request
                .messages
                .iter()
                .filter(|message| message.role == mm_llm::Role::System)
                .map(|message| message.content.clone())
                .collect(),
        );
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| LlmError::Transport("script exhausted".into()))
    }
}

fn reply(text: &str, tool_calls: Vec<ProviderToolCall>) -> LlmResponse {
    let finish_reason = if tool_calls.is_empty() {
        "stop"
    } else {
        "tool_calls"
    };
    LlmResponse {
        call_id: ulid::Ulid::from_datetime(SystemTime::now()),
        text: text.into(),
        reasoning_chars: 0,
        reasoning_text: String::new(),
        model: "test-model".into(),
        usage: Usage::default(),
        cached: false,
        schema_valid: true,
        decoder: DecoderKind::None,
        tool_calls,
        finish_reason: Some(finish_reason.into()),
        provider_metadata: Default::default(),
        streamed: false,
    }
}

#[tokio::test]
async fn frame_control_is_hidden() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let frames = Arc::new(FrameService::open(rdf.clone(), &FramesConfig::default()).unwrap());
    let files: Arc<dyn EnvironmentFiles> = Arc::new(
        VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone())
            .unwrap()
            .with_frames(frames.clone()),
    );
    let bash = Arc::new(BashTools::new(files, 8192));
    let data_tools = Arc::new(DataTools::new(data.clone()));
    let tools: Arc<dyn ToolsExecute> = Arc::new(ToolsDispatcher::new(bash, data_tools));
    let prompt: Arc<dyn PromptAssemble> = Arc::new(
        PromptService::new(
            rdf.clone(),
            Some(data),
            talk_pack::PromptTemplate::parse(&std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../talk/prompts/system.md"),
            )
            .unwrap())
            .unwrap(),
            10,
            6000,
        )
        .with_frames(frames.clone()),
    );

    let frame_update = json!({
        "mode": "new_frame",
        "goal": "Plan a trip to Italy",
        "status": "waiting",
        "missing": ["travel_dates"],
        "next": "ask:travel_dates",
        "plan": ["travel_dates", "itinerary"]
    })
    .to_string();
    let llm = ScriptedLlm::new(vec![
        reply(
            "Planning your trip.",
            vec![ProviderToolCall {
                id: "call-frame-1".into(),
                name: "frame".into(),
                arguments: frame_update,
            }],
        ),
        reply("Tell me your travel dates.", Vec::new()),
    ]);

    // max_tool_calls = 0 proves the frame control does not count toward it.
    let agent = AgentService::new(
        prompt,
        rdf.clone(),
        llm.clone(),
        tools,
        "test-model".into(),
        4,
        0,
        Duration::from_secs(30),
        256,
        0.0,
    )
    .with_frames(frames.clone());

    let session = rdf.create_session().unwrap();
    let events = agent
        .run_turn(&session, "Help me plan a trip to Italy.")
        .await;

    assert!(
        events
            .iter()
            .any(|event| matches!(event, TurnEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, TurnEvent::ToolStarted { .. } | TurnEvent::ToolFinished { .. })),
        "hidden frame control must not emit public tool events: {events:?}"
    );

    // The active frame is stored and visible.
    let active = frames.active_frame_model(&session).unwrap().unwrap();
    assert_eq!(active.goal, "Plan a trip to Italy");
    assert_eq!(active.missing, vec!["travel_dates"]);

    // The model receives public tools in fixed order plus hidden frame control.
    let requests = llm.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(
        requests[0],
        vec![
            "bash".to_string(),
            "data".to_string(),
            "request".to_string(),
            "frame".to_string(),
        ]
    );

    // The frame control is never stored as an ordinary tool message.
    let transcript = rdf.recent_messages(&session, 20).unwrap();
    assert_eq!(
        transcript
            .iter()
            .map(|message| message.role.as_str())
            .collect::<Vec<_>>(),
        vec!["user", "assistant", "assistant"]
    );
    assert!(transcript.iter().all(|message| message.role != "tool"));
    assert!(transcript
        .iter()
        .all(|message| message.tool_name.as_deref() != Some("frame")));
    assert!(transcript
        .iter()
        .all(|message| !message.content.contains("ask:travel_dates")));
}

#[tokio::test]
async fn frame_overlay_refreshes_within_turn_without_context() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let frames = Arc::new(FrameService::open(rdf.clone(), &FramesConfig::default()).unwrap());
    let files: Arc<dyn EnvironmentFiles> = Arc::new(
        VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone())
            .unwrap()
            .with_frames(frames.clone()),
    );
    let bash = Arc::new(BashTools::new(files, 8192));
    let data_tools = Arc::new(DataTools::new(data.clone()));
    let tools: Arc<dyn ToolsExecute> = Arc::new(ToolsDispatcher::new(bash, data_tools));
    let prompt: Arc<dyn PromptAssemble> = Arc::new(
        PromptService::new(
            rdf.clone(),
            Some(data),
            talk_pack::PromptTemplate::parse(&std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../talk/prompts/system.md"),
            )
            .unwrap())
            .unwrap(),
            10,
            6000,
        )
        .with_frames(frames.clone()),
    );

    let frame_update = json!({
        "mode": "new_frame",
        "goal": "Plan a trip to Italy",
        "status": "waiting",
        "next": "ask:travel_dates"
    })
    .to_string();
    let llm = ScriptedLlm::new(vec![
        reply(
            "Planning your trip.",
            vec![ProviderToolCall {
                id: "call-frame-1".into(),
                name: "frame".into(),
                arguments: frame_update,
            }],
        ),
        reply("Tell me your travel dates.", Vec::new()),
    ]);

    let agent = AgentService::new(
        prompt,
        rdf.clone(),
        llm.clone(),
        tools,
        "test-model".into(),
        4,
        0,
        Duration::from_secs(30),
        256,
        0.0,
    )
    .with_frames(frames.clone());

    let session = rdf.create_session().unwrap();
    let events = agent
        .run_turn(&session, "Help me plan a trip to Italy.")
        .await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TurnEvent::TurnCompleted { .. })),
        "{events:?}"
    );

    let requests = llm.system_messages.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(requests[0]
        .iter()
        .all(|content| !content.contains("ACTIVE CONVERSATIONAL FRAME")));
    assert!(
        requests[1]
            .iter()
            .any(|content| content.contains("ACTIVE CONVERSATIONAL FRAME")),
        "{requests:?}"
    );
    assert!(requests[1]
        .iter()
        .any(|content| content.contains("Goal: Plan a trip to Italy")));
}
