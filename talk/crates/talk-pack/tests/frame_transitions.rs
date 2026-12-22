//! Phase 5 frame transition table and safe invalid updates.

use std::sync::Arc;

use talk_pack::config::FramesConfig;
use talk_pack::conversation::questions::AnswerContext;
use talk_pack::conversation::frame::{FrameLimits, FrameStatus};
use talk_pack::conversation::manager::FrameState;
use talk_pack::conversation::planner::{parse_update, FrameMode};
use talk_pack::conversation::transitions::{allowed, validate_transition};
use talk_pack::{FrameService, FramesManage, RdfStore};

const ALL: [FrameStatus; 7] = [
    FrameStatus::Active,
    FrameStatus::Waiting,
    FrameStatus::Ready,
    FrameStatus::Executing,
    FrameStatus::Suspended,
    FrameStatus::Completed,
    FrameStatus::Cancelled,
];

#[test]
fn frame_transition_state_table() {
    use FrameStatus::*;
    // Every non-terminal open state may move to any other state.
    for from in [Active, Waiting, Ready, Executing] {
        for to in ALL {
            let expected = to != from;
            assert_eq!(
                allowed(from, to),
                expected,
                "from {} to {}",
                from.as_str(),
                to.as_str()
            );
        }
    }
    // Suspended may only resume to active or be cancelled.
    for to in ALL {
        assert_eq!(
            allowed(Suspended, to),
            matches!(to, Active | Cancelled),
            "from suspended to {}",
            to.as_str()
        );
    }
    // Terminal states cannot leave.
    for from in [Completed, Cancelled] {
        for to in ALL {
            assert!(!allowed(from, to), "terminal {} -> {}", from.as_str(), to.as_str());
            if from != to {
                assert!(
                    validate_transition(from, to).is_err(),
                    "terminal {} -> {}",
                    from.as_str(),
                    to.as_str()
                );
            }
        }
    }
}

#[test]
fn frame_invalid_transition_is_safe() {
    let dir = tempfile::tempdir().unwrap();
    let rdf = Arc::new(RdfStore::open(&dir.path().join("graph")).unwrap());
    let config = FramesConfig::default();
    let service = FrameService::open(rdf.clone(), &config).unwrap();
    let limits = FrameLimits::from(&config);
    let session = "session-1";

    service
        .apply_update(
            session,
            &serde_json::json!({
                "mode": "new_frame",
                "goal": "Plan a trip to Italy",
                "missing": ["travel_dates"],
                "next": "ask:travel_dates"
            })
            .to_string(),
        )
        .unwrap();
    let before = service.active_frame_model(session).unwrap().unwrap();

    // Malformed update and oversized update leave state unchanged.
    assert!(service.apply_update(session, "{bad json").is_err());
    assert_eq!(service.active_frame_model(session).unwrap().unwrap(), before);
    let oversized = "x".repeat(config.max_update_bytes + 10);
    assert!(service.apply_update(session, &oversized).is_err());
    assert_eq!(service.active_frame_model(session).unwrap().unwrap(), before);

    // A repeated question is rejected without changing state.
    let repeated = serde_json::json!({
        "mode": "continue_frame",
        "known": ["travel_dates=March"],
        "missing": ["travel_dates"],
        "next": "ask:travel_dates"
    })
    .to_string();
    assert!(service.apply_update(session, &repeated).is_err());
    assert_eq!(service.active_frame_model(session).unwrap().unwrap(), before);

    // Terminal frames cannot return to active.
    service
        .apply_update(
            session,
            &serde_json::json!({"mode": "interrupt_frame", "next": "complete"}).to_string(),
        )
        .unwrap();
    assert!(service.active_frame_model(session).unwrap().is_none());
    let completed_id = service.archive_model(session).unwrap()[0].id.clone();
    let revive = serde_json::json!({
        "mode": "continue_frame",
        "frame_id": completed_id,
        "status": "active",
        "next": "ask:dates"
    })
    .to_string();
    assert!(service.apply_update(session, &revive).is_err());
    assert!(service.active_frame_model(session).unwrap().is_none());

    // Stack full leaves the previous state intact and never drops a suspended frame.
    let state_limits = FrameLimits::from(&FramesConfig {
        max_suspended: 1,
        ..FramesConfig::default()
    });
    let mut state = FrameState::default();
    let new_a = parse_update(
        r#"{"mode":"new_frame","goal":"Goal A"}"#,
        &state_limits,
    )
    .unwrap();
    state.apply(session, &new_a, &state_limits, true, 1, &AnswerContext::default(), &[]).unwrap();
    let new_b = parse_update(
        r#"{"mode":"new_frame","goal":"Goal B"}"#,
        &state_limits,
    )
    .unwrap();
    state.apply(session, &new_b, &state_limits, true, 2, &AnswerContext::default(), &[]).unwrap();
    assert_eq!(state.suspended(session).len(), 1);
    assert_eq!(state.active(session).unwrap().goal, "Goal B");

    let new_c = parse_update(
        r#"{"mode":"new_frame","goal":"Goal C"}"#,
        &state_limits,
    )
    .unwrap();
    assert_eq!(new_c.mode, FrameMode::NewFrame);
    let error = state.apply(session, &new_c, &state_limits, true, 3, &AnswerContext::default(), &[]).unwrap_err();
    assert!(error.to_string().contains("stack is full"), "{error}");
    assert_eq!(state.active(session).unwrap().goal, "Goal B");
    assert_eq!(state.suspended(session)[0].goal, "Goal A");
    let _ = limits;
}
