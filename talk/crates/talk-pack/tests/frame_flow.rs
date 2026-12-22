//! Phase 5 frame flows: new goal, answer, suspend, resume, complete/cancel.

use std::sync::Arc;

use serde_json::json;
use talk_pack::config::FramesConfig;
use talk_pack::conversation::frame::{FrameStatus, NextAction};
use talk_pack::data::DataService;
use talk_pack::data::store::DataSettings;
use talk_pack::runtime::{DataBatchItem, DataStore};
use talk_pack::{ConversationHistory, FrameService, FramesManage, RdfStore};

#[test]
fn frame_avoids_question_answered_by_data_or_history() {
    let (rdf, _frames) = service();
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let frames = FrameService::open(rdf.clone(), &FramesConfig::default())
        .unwrap()
        .with_sources(Some(data.clone()), Some(rdf.clone()));
    let session = "session-sources";
    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Italy",
            "status": "waiting",
            "missing": ["travel_dates", "departure"],
            "next": "ask:travel_dates"
        }),
    );

    // The data tree holds travel_dates. A question about it is not repeated,
    // and the known missing item is dropped when known facts change.
    data.apply(&[DataBatchItem::Set {
        key: "user.travel_dates".into(),
        value: "March".into(),
    }])
    .unwrap();
    apply(
        &frames,
        session,
        json!({"mode": "continue_frame", "known": ["destination=Italy"]}),
    );
    let active = frames.active_frame_model(session).unwrap().unwrap();
    assert_eq!(active.missing, vec!["departure"]);
    assert_eq!(active.next, NextAction::Wait);

    // Recent user history answers departure. Asking it again is rejected.
    rdf.ensure_session(session).unwrap();
    rdf.append_message(session, "user", "My departure city is Rome", None, None)
        .unwrap();
    let error = frames
        .apply_update(
            session,
            &json!({"mode": "continue_frame", "next": "ask:departure"}).to_string(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("departure"), "{error}");
    let active = frames.active_frame_model(session).unwrap().unwrap();
    assert_eq!(active.next, NextAction::Wait);
}

fn service() -> (Arc<RdfStore>, FrameService) {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let frames = FrameService::open(rdf.clone(), &FramesConfig::default()).unwrap();
    (rdf, frames)
}

fn apply(service: &FrameService, session: &str, update: serde_json::Value) {
    service
        .apply_update(session, &update.to_string())
        .unwrap_or_else(|error| panic!("update rejected: {error}"));
}

#[test]
fn frame_new_goal_sets_active() {
    let (_rdf, frames) = service();
    let session = "session-1";
    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Italy",
            "status": "waiting",
            "missing": ["travel_dates", "departure"],
            "next": "ask:travel_dates",
            "plan": ["travel_dates", "departure", "itinerary"]
        }),
    );

    let active = frames.active_frame_model(session).unwrap().unwrap();
    assert!(active.id.starts_with('F'), "{}", active.id);
    assert_eq!(active.goal, "Plan a trip to Italy");
    assert_eq!(active.status, FrameStatus::Waiting);
    assert_eq!(active.missing, vec!["travel_dates", "departure"]);
    assert_eq!(
        active.next,
        NextAction::Ask {
            question: "travel_dates".into()
        }
    );
    assert_eq!(active.plan, vec!["travel_dates", "departure", "itinerary"]);

    let view = frames.active_frame(session).unwrap().unwrap();
    assert_eq!(view["goal"], "Plan a trip to Italy");
    assert_eq!(view["next"], "Ask: travel_dates");
    assert!(frames.suspended_frames(session).unwrap().is_empty());
}

#[test]
fn frame_answer_advances() {
    let (_rdf, frames) = service();
    let session = "session-1";
    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Italy",
            "status": "waiting",
            "missing": ["travel_dates", "departure"],
            "next": "ask:travel_dates",
            "plan": ["travel_dates", "departure", "itinerary"]
        }),
    );
    apply(
        &frames,
        session,
        json!({
            "mode": "continue_frame",
            "known": ["travel_dates=March"],
            "missing": ["departure"],
            "next": "ask:departure",
            "plan": ["travel_dates", "departure", "itinerary"]
        }),
    );
    let active = frames.active_frame_model(session).unwrap().unwrap();
    assert_eq!(active.known.len(), 1);
    assert_eq!(active.known[0].key, "travel_dates");
    assert_eq!(active.known[0].value, "March");
    assert_eq!(active.missing, vec!["departure"]);
    assert_eq!(
        active.next,
        NextAction::Ask {
            question: "departure".into()
        }
    );

    // Asking the answered item again is rejected and changes nothing.
    let repeated = json!({
        "mode": "continue_frame",
        "missing": ["travel_dates", "departure"],
        "next": "ask:travel_dates"
    })
    .to_string();
    assert!(frames.apply_update(session, &repeated).is_err());
    assert_eq!(frames.active_frame_model(session).unwrap().unwrap(), active);
}

#[test]
fn frame_topic_change_suspends() {
    let (_rdf, frames) = service();
    let session = "session-1";
    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Italy",
            "status": "waiting",
            "known": ["destination=Italy"],
            "missing": ["travel_dates"],
            "next": "ask:travel_dates",
            "plan": ["travel_dates", "itinerary"]
        }),
    );
    let italy_id = frames.active_frame_model(session).unwrap().unwrap().id;

    apply(
        &frames,
        session,
        json!({
            "mode": "interrupt_frame",
            "goal": "Plan a trip to Japan",
            "status": "waiting",
            "missing": ["dates"],
            "next": "ask:dates",
            "plan": ["dates", "itinerary"]
        }),
    );

    let active = frames.active_frame_model(session).unwrap().unwrap();
    assert_eq!(active.goal, "Plan a trip to Japan");
    let suspended = frames.suspended_frames_model(session).unwrap();
    assert_eq!(suspended.len(), 1);
    assert_eq!(suspended[0].id, italy_id);
    assert_eq!(suspended[0].goal, "Plan a trip to Italy");
    assert_eq!(suspended[0].status, FrameStatus::Suspended);
    assert_eq!(suspended[0].known[0].value, "Italy");
    assert!(suspended[0].plan.contains(&"itinerary".to_string()));
}

#[test]
fn frame_resume_restores() {
    let (_rdf, frames) = service();
    let session = "session-1";
    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Italy",
            "status": "waiting",
            "known": ["destination=Italy"],
            "missing": ["travel_dates"],
            "next": "ask:travel_dates",
            "plan": ["travel_dates", "itinerary"]
        }),
    );
    let italy_id = frames.active_frame_model(session).unwrap().unwrap().id;
    apply(
        &frames,
        session,
        json!({
            "mode": "interrupt_frame",
            "goal": "Plan a trip to Japan",
            "status": "waiting",
            "missing": ["dates"],
            "next": "ask:dates",
            "plan": ["dates"]
        }),
    );

    apply(
        &frames,
        session,
        json!({
            "mode": "interrupt_frame",
            "next": format!("resume:{italy_id}")
        }),
    );
    let active = frames.active_frame_model(session).unwrap().unwrap();
    assert_eq!(active.id, italy_id);
    assert_eq!(active.goal, "Plan a trip to Italy");
    assert_eq!(active.status, FrameStatus::Active);
    assert_eq!(active.known[0].key, "destination");
    assert_eq!(active.plan, vec!["travel_dates", "itinerary"]);
    let suspended = frames.suspended_frames_model(session).unwrap();
    assert_eq!(suspended.len(), 1);
    assert_eq!(suspended[0].goal, "Plan a trip to Japan");

    // Resuming a missing frame is a clear error and invents nothing.
    let missing = frames
        .apply_update(
            session,
            &json!({"mode": "interrupt_frame", "next": "resume:Fmissing"}).to_string(),
        )
        .unwrap_err();
    assert!(matches!(missing, talk_pack::TalkError::NotFound(_)), "{missing:?}");
}

#[test]
fn frame_complete_and_cancel_terminal() {
    let (rdf, frames) = service();
    let session = "session-1";
    let data = DataService::open(rdf.clone(), DataSettings::default(), None).unwrap();
    let applied = data
        .apply(&[DataBatchItem::Set {
            key: "knowledge.trip".into(),
            value: "Italy in March".into(),
        }])
        .unwrap();
    assert!(applied.ok);

    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Italy",
            "status": "ready",
            "known": ["destination=Italy"],
            "plan": ["dates", "itinerary"],
            "next": "execute"
        }),
    );
    let first_id = frames.active_frame_model(session).unwrap().unwrap().id;
    apply(
        &frames,
        session,
        json!({"mode": "interrupt_frame", "next": "complete"}),
    );
    assert!(frames.active_frame_model(session).unwrap().is_none());
    let archive = frames.archive_model(session).unwrap();
    assert_eq!(archive.len(), 1);
    assert_eq!(archive[0].id, first_id);
    assert_eq!(archive[0].status, FrameStatus::Completed);
    assert!(archive[0].plan.is_empty(), "completed frame drops the working plan");
    assert_eq!(archive[0].next, NextAction::Complete);

    // Completed is terminal and cannot return to active.
    let revive = json!({
        "mode": "continue_frame",
        "frame_id": first_id,
        "status": "active",
        "next": "ask:dates"
    })
    .to_string();
    assert!(frames.apply_update(session, &revive).is_err());
    assert!(frames.active_frame_model(session).unwrap().is_none());

    // Cancel a frame that holds a durable known decision.
    apply(
        &frames,
        session,
        json!({
            "mode": "new_frame",
            "goal": "Plan a trip to Japan",
            "status": "waiting",
            "known": ["destination=Japan"],
            "missing": ["dates"],
            "next": "ask:dates"
        }),
    );
    let second_id = frames.active_frame_model(session).unwrap().unwrap().id;
    apply(
        &frames,
        session,
        json!({"mode": "interrupt_frame", "next": "cancel"}),
    );
    assert!(frames.active_frame_model(session).unwrap().is_none());
    let archive = frames.archive_model(session).unwrap();
    assert!(archive.iter().any(|frame| frame.id == second_id
        && frame.status == FrameStatus::Cancelled));
    let revive = json!({
        "mode": "interrupt_frame",
        "next": format!("resume:{second_id}")
    })
    .to_string();
    assert!(frames.apply_update(session, &revive).is_err());

    // Durable facts stay readable in the data tree after cancellation.
    let value = data
        .get(&talk_pack::DataPath::new("knowledge.trip"))
        .unwrap()
        .unwrap();
    assert_eq!(value.value, "Italy in March");
}
