//! Phase 5 frame persistence: restart, retention, malformed records, faults.

use std::sync::Arc;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};
use serde_json::json;
use talk_pack::config::FramesConfig;
use talk_pack::conversation::frame::{now_secs, FrameStatus};
use talk_pack::conversation::store::FRAMES_GRAPH;
use talk_pack::{FrameService, FramesManage, RdfStore, TalkError};

fn apply(service: &FrameService, session: &str, update: serde_json::Value) {
    service
        .apply_update(session, &update.to_string())
        .unwrap_or_else(|error| panic!("update rejected: {error}"));
}

#[test]
fn frame_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    let session = "session-restart";
    let config = FramesConfig::default();

    let (active_id, suspended_id) = {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let service = FrameService::open(rdf, &config).unwrap();
        apply(
            &service,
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
        let italy_id = service.active_frame_model(session).unwrap().unwrap().id;
        apply(
            &service,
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
        let japan_id = service.active_frame_model(session).unwrap().unwrap().id;
        (japan_id, italy_id)
    };

    let rdf = Arc::new(RdfStore::open(&graph).unwrap());
    let reopened = FrameService::open(rdf, &config).unwrap();
    let active = reopened.active_frame_model(session).unwrap().unwrap();
    assert_eq!(active.id, active_id);
    assert_eq!(active.goal, "Plan a trip to Japan");
    assert_eq!(active.status, FrameStatus::Waiting);
    assert_eq!(active.missing, vec!["dates"]);
    assert_eq!(active.plan, vec!["dates", "itinerary"]);

    let suspended = reopened.suspended_frames_model(session).unwrap();
    assert_eq!(suspended.len(), 1);
    assert_eq!(suspended[0].id, suspended_id);
    assert_eq!(suspended[0].goal, "Plan a trip to Italy");
    assert_eq!(suspended[0].status, FrameStatus::Suspended);
    assert_eq!(suspended[0].known[0].key, "destination");
    assert_eq!(suspended[0].plan, vec!["travel_dates", "itinerary"]);
}

#[test]
fn frame_record_keeps_archive_state_and_context_refs() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    let session = "session-refs";
    let config = FramesConfig::default();

    {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let service = FrameService::open(rdf.clone(), &config).unwrap();
        apply(
            &service,
            session,
            json!({
                "mode": "new_frame",
                "goal": "Plan a trip to Italy",
                "status": "ready",
                "known": ["destination=Italy"],
                "next": "execute"
            }),
        );
        talk_pack::context::ccr::save_fold_entry(
            rdf.as_ref(),
            &talk_pack::context::ccr::FoldEntry {
                id: "fold-1".into(),
                session_id: session.into(),
                summary: "trip details".into(),
            },
        )
        .unwrap();
        apply(
            &service,
            session,
            json!({"mode": "continue_frame", "status": "executing", "next": "execute"}),
        );
        apply(
            &service,
            session,
            json!({"mode": "interrupt_frame", "next": "complete"}),
        );
        let archived = service.archive_model(session).unwrap();
        assert!(archived[0].archived);
        assert_eq!(archived[0].context_refs, vec!["fold-1".to_string()]);
    }

    let rdf = Arc::new(RdfStore::open(&graph).unwrap());
    let reopened = FrameService::open(rdf, &config).unwrap();
    let archived = reopened.archive_model(session).unwrap();
    assert_eq!(archived.len(), 1);
    assert!(archived[0].archived);
    assert_eq!(archived[0].context_refs, vec!["fold-1".to_string()]);
}

#[test]
fn frame_archive_retention() {
    let dir = tempfile::tempdir().unwrap();
    let rdf = Arc::new(RdfStore::open(&dir.path().join("graph")).unwrap());
    let config = FramesConfig {
        completed_retention_seconds: 10,
        ..FramesConfig::default()
    };
    let session = "session-archive";

    {
        let service = FrameService::open(rdf.clone(), &config).unwrap();
        apply(
            &service,
            session,
            json!({
                "mode": "new_frame",
                "goal": "Plan a trip to Italy",
                "status": "ready",
                "known": ["destination=Italy"],
                "next": "execute"
            }),
        );
        apply(
            &service,
            session,
            json!({"mode": "interrupt_frame", "next": "complete"}),
        );
        assert_eq!(service.archive_model(session).unwrap().len(), 1);
    }

    // Before retention ends the archive reloads.
    let still_fresh = FrameService::open_at(rdf.clone(), &config, now_secs()).unwrap();
    assert_eq!(still_fresh.archive_model(session).unwrap().len(), 1);

    // Past retention the archive record is purged from RDF.
    let expired = FrameService::open_at(
        rdf.clone(),
        &config,
        now_secs().saturating_add(config.completed_retention_seconds + 5),
    )
    .unwrap();
    assert!(expired.archive_model(session).unwrap().is_empty());
    let reopened = FrameService::open(rdf, &config).unwrap();
    assert!(reopened.all_frames().unwrap().is_empty());
}

#[test]
fn malformed_persisted_frame_fails_boot() {
    let dir = tempfile::tempdir().unwrap();
    let rdf = Arc::new(RdfStore::open(&dir.path().join("graph")).unwrap());
    let graph = GraphName::Iri(Id::new(FRAMES_GRAPH).unwrap());
    let quad = Quad {
        subject: Term::Iri(Id::new("urn:talk:frame:BROKEN").unwrap()),
        predicate: Id::new("urn:talk:goal").unwrap(),
        object: Term::string("Goal without required fields"),
        graph,
    };
    rdf.apply_quads_transactional(&[], &[quad]).unwrap();

    let error = FrameService::open(rdf, &FramesConfig::default()).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("malformed persisted frame"), "{message}");
    assert!(message.contains("BROKEN"), "{message}");
}

#[test]
fn frame_strict_persistence_failure() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let config = FramesConfig {
        strict: true,
        ..FramesConfig::default()
    };
    let service = FrameService::open(rdf.clone(), &config).unwrap();
    let session = "session-strict";
    rdf.fail_next_commit();
    let update = json!({
        "mode": "new_frame",
        "goal": "Plan a trip to Italy",
        "next": "ask:travel_dates"
    })
    .to_string();
    let error = service.apply_update(session, &update).unwrap_err();
    assert!(matches!(error, TalkError::Persistence(_)), "{error:?}");
    assert!(service.active_frame_model(session).unwrap().is_none());
    assert!(service
        .last_diagnostic()
        .unwrap()
        .contains("persistence failed"));
}

#[test]
fn frame_nonstrict_persistence_diagnostic() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let config = FramesConfig {
        strict: false,
        ..FramesConfig::default()
    };
    let service = FrameService::open(rdf.clone(), &config).unwrap();
    let session = "session-nonstrict";
    rdf.fail_next_commit();
    let update = json!({
        "mode": "new_frame",
        "goal": "Plan a trip to Italy",
        "next": "ask:travel_dates"
    })
    .to_string();
    service.apply_update(session, &update).unwrap();
    // The last good state stays in memory and the turn can continue.
    assert!(service.active_frame_model(session).unwrap().is_none());
    assert!(service
        .last_diagnostic()
        .unwrap()
        .contains("persistence failed"));
}
