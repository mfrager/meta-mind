//! Phase 5 prompt overlay: active frame and suspended stack in dynamic layer.

mod common;

use std::sync::Arc;

use serde_json::json;
use talk_pack::config::FramesConfig;
use talk_pack::data::DataService;
use talk_pack::{DataSettings, FrameService, FramesManage, PromptService, RdfStore};

#[test]
fn frame_overlay_uses_active_frame() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let frames = Arc::new(FrameService::open(rdf.clone(), &FramesConfig::default()).unwrap());
    let prompt = PromptService::new(rdf.clone(), Some(data), common::template(), 10, 6000)
        .with_frames(frames.clone());
    let session = "session-overlay";

    let before = prompt.compile_for(session);
    assert!(!before.dynamic.contains("ACTIVE CONVERSATIONAL FRAME"));
    assert!(!before.dynamic.contains("SUSPENDED FRAMES"));

    frames
        .apply_update(
            session,
            &json!({
                "mode": "new_frame",
                "goal": "Plan a trip to Italy",
                "status": "waiting",
                "missing": ["travel_dates", "departure"],
                "next": "ask:travel_dates",
                "plan": ["travel_dates", "departure", "itinerary"]
            })
            .to_string(),
        )
        .unwrap();
    let with_frame = prompt.compile_for(session);
    // The stable prefix never includes frame state.
    assert_eq!(before.stable, with_frame.stable);
    assert_eq!(before.stable_hash, with_frame.stable_hash);
    assert!(
        with_frame
            .dynamic
            .contains("ACTIVE CONVERSATIONAL FRAME F"),
        "{}",
        with_frame.dynamic
    );
    assert!(with_frame.dynamic.contains("Goal: Plan a trip to Italy"));
    assert!(with_frame.dynamic.contains("Status: waiting"));
    assert!(with_frame.dynamic.contains("Missing:\n- travel_dates\n- departure"));
    assert!(with_frame.dynamic.contains("Next: Ask: travel_dates"));
    assert!(with_frame.dynamic.contains("Plan:\n- travel_dates\n- departure\n- itinerary"));
    assert!(with_frame.dynamic_sections["frames"].contains("Goal: Plan a trip to Italy"));

    // A state change updates the overlay on the next compile.
    frames
        .apply_update(
            session,
            &json!({
                "mode": "continue_frame",
                "known": ["travel_dates=March"],
                "missing": ["departure"],
                "next": "ask:departure"
            })
            .to_string(),
        )
        .unwrap();
    let advanced = prompt.compile_for(session);
    assert_eq!(before.stable, advanced.stable);
    assert!(advanced.dynamic.contains("Known:\n- travel_dates: March"));
    assert!(advanced.dynamic.contains("Missing:\n- departure"));
    assert!(advanced.dynamic.contains("Next: Ask: departure"));
    assert!(!advanced.dynamic.contains("Next: Ask: travel_dates"));

    // A suspended old frame appears briefly in the overlay.
    frames
        .apply_update(
            session,
            &json!({
                "mode": "interrupt_frame",
                "goal": "Plan a trip to Japan",
                "status": "waiting",
                "next": "ask:dates"
            })
            .to_string(),
        )
        .unwrap();
    let suspended = prompt.compile_for(session);
    assert_eq!(before.stable, suspended.stable);
    assert!(suspended.dynamic.contains("Goal: Plan a trip to Japan"));
    assert!(suspended.dynamic.contains("SUSPENDED FRAMES"));
    assert!(suspended
        .dynamic
        .contains("- Plan a trip to Italy (suspended; read /conversation/frames/suspended for details)"));
}
