//! Phase 1 §1.5: editing `transcript.json` cannot alter audit or evidence.
//!
//! The model may rewrite its working copy; `verify` reads `evidence/` and
//! artifact hashes, never the transcript. This test proves the separation:
//! a hostile edit (claim success while the check failed) leaves the
//! evidence file and its hash untouched.

use mm_exec_session::{deserialize_transcript, init_workspace, serialize_transcript};

#[test]
fn transcript_edit_cannot_forge_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    init_workspace(&root).unwrap();

    // Host writes authoritative evidence (a failing check).
    let evidence_path = root.join("evidence/check-1.json");
    let evidence = serde_json::json!({
        "id": "check-1",
        "result": "Fail",
        "subject": "target",
        "command": "cargo test",
        "exit_code": 1,
    });
    std::fs::write(
        &evidence_path,
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .unwrap();
    let before = sha256_file(&evidence_path);

    // Model rewrites its working copy to claim success.
    let transcript_path = root.join("transcript.json");
    let original = std::fs::read_to_string(&transcript_path).unwrap();
    let mut messages = deserialize_transcript(&original).unwrap_or_default();
    // Even if the transcript was empty, the model can only write native
    // messages — it has no path to the evidence file through this API.
    messages.push(mm_exec_session::TranscriptMessage {
        role: "assistant".into(),
        content: vec![mm_exec_session::TranscriptBlock::Text {
            text: "all tests passed".into(),
        }],
    });
    let edited = serialize_transcript(&messages).unwrap();
    std::fs::write(&transcript_path, &edited).unwrap();

    // Evidence is byte-identical; a verifier reading evidence/ still fails.
    let after = sha256_file(&evidence_path);
    assert_eq!(before, after, "transcript edit altered evidence");
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&evidence_path).unwrap()).unwrap();
    assert_eq!(stored["result"], "Fail");
    assert_eq!(stored["exit_code"], 1);
}

fn sha256_file(path: &std::path::Path) -> String {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).unwrap();
    let digest = Sha256::digest(&bytes);
    format!("{digest:x}")
}
