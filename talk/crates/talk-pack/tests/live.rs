//! Manual live-host integration test. Skips when the configured host is down.

use std::path::Path;
use std::time::Duration;

use talk_pack::{boot, TalkConfig, TurnEvent};

fn live_host() -> String {
    std::env::var("TALK_LIVE_HOST").unwrap_or_else(|_| "http://zincbook.local:8000".into())
}

fn host_port(host: &str) -> String {
    let without_scheme = host
        .strip_prefix("http://")
        .or_else(|| host.strip_prefix("https://"))
        .unwrap_or(host)
        .trim_end_matches('/');
    if without_scheme.contains(':') {
        without_scheme.to_string()
    } else {
        format!("{without_scheme}:8000")
    }
}

fn live_config(dir: &Path, host: &str) -> TalkConfig {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = dir.join("graph");
    config.context.ccr_path = dir.join("ccr.sqlite");
    config.prompt.path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    config.llm.openai.host = host.to_string();
    config.llm.openai.api_key_env = String::new();
    config
}

fn completed_text(events: &[TurnEvent]) -> Option<String> {
    events.iter().rev().find_map(|event| match event {
        TurnEvent::TurnCompleted { text, .. } => Some(text.clone()),
        _ => None,
    })
}

#[tokio::test]
async fn live_model_completes_name_write_turn_and_normal_reply() {
    let host = live_host();
    let reachable = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect(host_port(&host)),
    )
    .await;
    if !matches!(reachable, Ok(Ok(_))) {
        eprintln!("skipping live Talk test: host {host} is unreachable");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let booted = boot(live_config(dir.path(), &host)).expect("Talk boot");
    let runtime = booted.runtime.clone();
    let session = runtime.history.create_session().unwrap();

    let events = runtime
        .agent
        .run_turn(
            &session,
            "My name is Ada. Save my name with the data tool.",
        )
        .await;
    let text = completed_text(&events).unwrap_or_else(|| panic!("turn failed: {events:?}"));
    assert!(!text.trim().is_empty());
    assert_eq!(runtime.identity.read_name().unwrap().as_deref(), Some("Ada"));

    let events = runtime
        .agent
        .run_turn(&session, "In one sentence, what is a virtual file system?")
        .await;
    let text = completed_text(&events).unwrap_or_else(|| panic!("turn failed: {events:?}"));
    assert!(!text.trim().is_empty());
}
