//! Phase 5 read-only VFS frame views under `/conversation/frames`.

use std::sync::Arc;

use serde_json::json;
use talk_pack::config::FramesConfig;
use talk_pack::data::DataService;
use talk_pack::runtime::EnvironmentFiles;
use talk_pack::{DataSettings, FrameService, FramesManage, RdfStore, VfsFiles};
use vfs_projection::VfsError;

#[test]
fn frame_vfs_views() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let frames = Arc::new(FrameService::open(rdf.clone(), &FramesConfig::default()).unwrap());
    let files = VfsFiles::with_data(rdf.clone(), rdf.clone(), data)
        .unwrap()
        .with_frames(frames.clone());
    let session = "session-vfs";

    frames
        .apply_update(
            session,
            &json!({
                "mode": "new_frame",
                "goal": "Plan a trip to Italy",
                "status": "waiting",
                "known": ["destination=Italy"],
                "missing": ["travel_dates"],
                "next": "ask:travel_dates",
                "plan": ["travel_dates", "itinerary"]
            })
            .to_string(),
        )
        .unwrap();
    let italy_id = frames.active_frame_model(session).unwrap().unwrap().id;
    frames
        .apply_update(
            session,
            &json!({
                "mode": "interrupt_frame",
                "goal": "Plan a trip to Japan",
                "status": "waiting",
                "missing": ["dates"],
                "next": "ask:dates"
            })
            .to_string(),
        )
        .unwrap();
    let japan_id = frames.active_frame_model(session).unwrap().unwrap().id;

    let suspended = files.list("/conversation/frames/suspended").unwrap();
    assert!(suspended.contains(&italy_id), "{suspended:?}");
    let active = files.list("/conversation/frames/active").unwrap();
    assert!(active.contains(&japan_id), "{active:?}");

    let path = format!("/conversation/frames/suspended/{italy_id}");
    let content = String::from_utf8(files.read(&path).unwrap()).unwrap();
    assert!(content.contains("Goal: Plan a trip to Italy"), "{content}");
    assert!(content.contains("Status: suspended"), "{content}");
    assert!(content.contains("- destination: Italy"), "{content}");
    assert!(content.contains("- travel_dates"), "{content}");
    assert!(content.contains("Next: Ask: travel_dates"), "{content}");
    assert!(!content.contains("urn:talk"), "{content}");
    assert!(!content.contains("session-vfs"), "{content}");

    let info = files
        .lsinfo(
            "/conversation/frames/suspended",
            &talk_pack::LsInfoOptions::default(),
        )
        .unwrap();
    assert!(info.contains(&italy_id), "{info}");
    assert!(info.contains("Plan a trip to Italy"), "{info}");
    assert!(!info.contains("urn:talk"), "{info}");

    // Writes are denied; missing frames are not invented.
    assert!(matches!(
        files.write(&path, b"x"),
        Err(VfsError::Denied(_))
    ));
    assert!(matches!(
        files.read("/conversation/frames/suspended/Fmissing"),
        Err(VfsError::NotFound(_))
    ));

    // Completed frames move to the completed archive view.
    frames
        .apply_update(
            session,
            &json!({"mode": "interrupt_frame", "next": "complete"}).to_string(),
        )
        .unwrap();
    let completed = files.list("/conversation/frames/completed").unwrap();
    assert!(completed.contains(&japan_id), "{completed:?}");
    assert!(files
        .list("/conversation/frames/active")
        .unwrap()
        .is_empty());
}
