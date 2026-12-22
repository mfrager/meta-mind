//! Phase 5 frame model limits and compact/expanded plan parsing.

use talk_pack::config::FramesConfig;
use talk_pack::conversation::frame::{FrameLimits, FrameStatus, NextAction};
use talk_pack::conversation::planner::parse_update;

fn limits() -> FrameLimits {
    FrameLimits::from(&FramesConfig::default())
}

#[test]
fn frame_model_field_limits() {
    let limits = limits();

    // Empty frame and empty goal are rejected.
    assert!(parse_update(r#"{"mode":"continue_frame"}"#, &limits).is_err());
    assert!(parse_update(r#"{"mode":"new_frame","goal":"   "}"#, &limits).is_err());
    assert!(parse_update(r#"{"mode":"new_frame","goal":"x"}"#, &limits).is_ok());
    assert!(parse_update(r#"{"mode":"new_frame"}"#, &limits).is_err());

    // Goal too long.
    let long_goal = "a".repeat(limits.max_goal_chars + 1);
    let raw = serde_json::json!({"mode": "new_frame", "goal": long_goal}).to_string();
    assert!(parse_update(&raw, &limits).is_err());

    // Too many known facts, missing items, and plan milestones.
    let known: Vec<String> = (0..=limits.max_known).map(|i| format!("k{i}=v")).collect();
    let raw = serde_json::json!({
        "mode": "new_frame",
        "goal": "Goal",
        "known": known
    })
    .to_string();
    assert!(parse_update(&raw, &limits).is_err());

    let missing: Vec<String> = (0..=limits.max_missing).map(|i| format!("m{i}")).collect();
    let raw = serde_json::json!({
        "mode": "new_frame",
        "goal": "Goal",
        "missing": missing
    })
    .to_string();
    assert!(parse_update(&raw, &limits).is_err());

    let plan: Vec<String> = (0..=limits.max_plan).map(|i| format!("p{i}")).collect();
    let raw = serde_json::json!({
        "mode": "new_frame",
        "goal": "Goal",
        "plan": plan
    })
    .to_string();
    assert!(parse_update(&raw, &limits).is_err());

    let long_item = "m".repeat(limits.max_plan_item_chars + 1);
    let raw = serde_json::json!({
        "mode": "new_frame",
        "goal": "Goal",
        "plan": [long_item]
    })
    .to_string();
    assert!(parse_update(&raw, &limits).is_err());

    // Update payload over the configured byte limit.
    let tight = FrameLimits::from(&FramesConfig {
        max_update_bytes: 256,
        ..FramesConfig::default()
    });
    let padded = serde_json::json!({
        "mode": "new_frame",
        "goal": "Goal",
        "plan": ["x".repeat(300)]
    })
    .to_string();
    assert!(padded.len() > 256);
    assert!(parse_update(&padded, &tight).is_err());
}

#[test]
fn frame_plan_parsing_compact_and_expanded() {
    let limits = limits();
    let compact = serde_json::json!({
        "mode": "continue_frame",
        "frame_id": "F102",
        "goal": "Plan a trip to Italy",
        "status": "waiting",
        "known": ["destination=Italy"],
        "missing": ["travel_dates", "departure"],
        "next": "ask:travel_dates",
        "plan": ["travel_dates", "departure", "preferences", "itinerary"]
    })
    .to_string();
    let parsed = parse_update(&compact, &limits).unwrap();
    assert_eq!(parsed.frame_id.as_deref(), Some("F102"));
    assert_eq!(parsed.status, Some(FrameStatus::Waiting));
    assert_eq!(parsed.known.as_ref().unwrap()[0].key, "destination");
    assert_eq!(parsed.known.as_ref().unwrap()[0].value, "Italy");
    assert_eq!(
        parsed.next,
        Some(NextAction::Ask {
            question: "travel_dates".into()
        })
    );
    assert_eq!(parsed.plan.as_ref().unwrap().len(), 4);

    let expanded = serde_json::json!({
        "mode": "interrupt_frame",
        "known": [{"key": "destination", "value": "Italy"}],
        "next": {"action": "ask", "question": "When are you thinking of traveling?"},
        "plan": ["dates", "itinerary"]
    })
    .to_string();
    let parsed = parse_update(&expanded, &limits).unwrap();
    assert_eq!(
        parsed.next,
        Some(NextAction::Ask {
            question: "When are you thinking of traveling?".into()
        })
    );

    let quoted = serde_json::json!({
        "mode": "continue_frame",
        "next": "ask:\"When are you thinking of traveling?\""
    })
    .to_string();
    assert_eq!(
        parse_update(&quoted, &limits).unwrap().next,
        Some(NextAction::Ask {
            question: "When are you thinking of traveling?".into()
        })
    );

    // Malformed, oversized, unknown fields, and invalid modes/statuses fail.
    assert!(parse_update("not json", &limits).is_err());
    assert!(parse_update("[]", &limits).is_err());
    assert!(parse_update(r#"{"mode":"bogus","goal":"x"}"#, &limits).is_err());
    assert!(parse_update(
        r#"{"mode":"new_frame","goal":"x","status":"sleeping"}"#,
        &limits
    )
    .is_err());
    assert!(parse_update(
        r#"{"mode":"new_frame","goal":"x","extra":1}"#,
        &limits
    )
    .is_err());
    assert!(parse_update(r#"{"mode":"continue_frame","next":"dance"}"#, &limits).is_err());
}
