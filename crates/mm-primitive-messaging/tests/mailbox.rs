//! Mailbox file projection + CLI tests.

use mm_primitive_core::{MessageId, MessageKind, MessagePayload, PrimitiveId, TaskId};
use mm_primitive_messaging::{mailbox_cli, Mailbox};

fn sample(to: &PrimitiveId) -> mm_primitive_core::PrimitiveMessage {
    mm_primitive_core::PrimitiveMessage {
        id: MessageId::new(),
        task_id: TaskId::nil(),
        round: 2,
        from: PrimitiveId::new(),
        to: *to,
        kind: MessageKind::Warning,
        payload: MessagePayload::Text("stale index".into()),
        correlation: None,
    }
}

#[test]
fn send_list_ack_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mailbox = Mailbox::new(dir.path());
    let to = PrimitiveId::new();
    let sent = sample(&to);
    mailbox.send(&sent).expect("send");
    let entries = mailbox.list(&to);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].message.payload, sent.payload);
    assert!(!entries[0].acked);
    mailbox.ack(&to, &sent.id.0.to_string()).expect("ack");
    let entries = mailbox.list(&to);
    assert_eq!(entries.len(), 1, "ack marks, never deletes history");
    assert!(entries[0].acked);
}

#[test]
fn malformed_lines_skipped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mailbox = Mailbox::new(dir.path());
    let to = PrimitiveId::new();
    mailbox.send(&sample(&to)).expect("send");
    let inbox = dir
        .path()
        .join("mailbox")
        .join(to.as_string())
        .join("inbox.jsonl");
    // Corrupt trailer after the valid line: valid message still reads.
    use std::io::Write;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(&inbox)
            .expect("open"),
        "not json at all"
    )
    .expect("corrupt");
    let entries = mailbox.list(&to);
    assert_eq!(entries.len(), 1, "malformed line skipped");
}

#[test]
fn mailbox_cli_send_list_ack() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mailbox = Mailbox::new(dir.path());
    let from = PrimitiveId::new().as_string();
    let to = PrimitiveId::new().as_string();
    let sent = mailbox_cli(
        &mailbox,
        &["send", &from, &to, "requirement", "rename the field"],
    );
    assert_eq!(sent.exit_code, 0, "{}", sent.text);
    let id = sent.payload["id"].as_str().expect("id").to_string();
    let listed = mailbox_cli(&mailbox, &["list", &to]);
    assert_eq!(listed.exit_code, 0);
    assert_eq!(listed.payload["total"], 1);
    let shown = mailbox_cli(&mailbox, &["show", &to, &id]);
    assert_eq!(shown.exit_code, 0, "{}", shown.text);
    let acked = mailbox_cli(&mailbox, &["ack", &to, &id]);
    assert_eq!(acked.exit_code, 0);
    let listed = mailbox_cli(&mailbox, &["list", &to]);
    assert!(listed.text.contains("(acked)"), "{}", listed.text);
}

#[test]
fn mailbox_cli_usage_and_unknown_kind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mailbox = Mailbox::new(dir.path());
    assert_eq!(mailbox_cli(&mailbox, &[]).exit_code, 2);
    let bad = mailbox_cli(&mailbox, &["send", "a", "b", "telepathy", "x"]);
    assert_eq!(bad.exit_code, 2, "{}", bad.text);
    let missing = mailbox_cli(&mailbox, &["show", &PrimitiveId::nil().as_string(), "nope"]);
    assert_eq!(missing.exit_code, 2);
}
