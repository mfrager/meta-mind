//! Bus tests: verbatim delivery, dedupe, storm bound, queued activation, ack.

use mm_primitive_core::{
    MessageId, MessageKind, MessagePayload, PrimitiveId, PrimitiveMessage, TaskId,
};
use mm_primitive_messaging::{MessageBus, SendOutcome};

fn message(from: &PrimitiveId, to: &PrimitiveId, text: &str) -> PrimitiveMessage {
    PrimitiveMessage {
        id: MessageId::new(),
        task_id: TaskId::nil(),
        round: 1,
        from: *from,
        to: *to,
        kind: MessageKind::Requirement,
        payload: MessagePayload::Text(text.into()),
        correlation: None,
    }
}

#[test]
fn verbatim_delivery_to_activated_recipient() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    bus.activate(&to);
    let sent = message(&from, &to, "change `user_id` to Ulid, verbatim: <>&\"");
    let payload = sent.payload.clone();
    assert_eq!(bus.send(sent).expect("send"), SendOutcome::Delivered);
    let got = bus.drain_for(&to);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].payload, payload, "payload must arrive verbatim");
    assert!(bus.drain_for(&to).is_empty(), "drain removes");
}

#[test]
fn unactivated_recipient_queues_with_warning_then_delivers() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    let outcome = bus.send(message(&from, &to, "requirement")).expect("send");
    let warning = match outcome {
        SendOutcome::QueuedUnactivated { warning } => warning,
        other => panic!("expected queue, got {other:?}"),
    };
    assert!(warning.contains("not activated"), "{warning}");
    assert_eq!(bus.pending_count(&to), 1);
    bus.activate(&to);
    assert_eq!(bus.drain_for(&to).len(), 1, "delivered on activation");
}

#[test]
fn duplicate_id_dropped() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    bus.activate(&to);
    let first = message(&from, &to, "once");
    let id = first.id;
    assert_eq!(bus.send(first).expect("send"), SendOutcome::Delivered);
    let mut second = message(&from, &to, "twice");
    second.id = id;
    assert_eq!(bus.send(second).expect("send"), SendOutcome::Duplicate);
    assert_eq!(bus.drain_for(&to).len(), 1);
}

#[test]
fn storm_bounded() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    bus.activate(&to);
    for _ in 0..mm_primitive_messaging::bus::MAX_QUEUE_PER_RECIPIENT {
        bus.send(message(&from, &to, "flood")).expect("send");
    }
    let error = bus
        .send(message(&from, &to, "one too many"))
        .expect_err("storm");
    assert!(error.to_string().contains("storm"), "{error}");
}

#[test]
fn ack_tracks_reads() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    bus.activate(&to);
    let sent = message(&from, &to, "read me");
    let id = sent.id.0.to_string();
    bus.send(sent).expect("send");
    assert!(!bus.is_acked(&to, &id));
    bus.ack(&to, &id);
    assert!(bus.is_acked(&to, &id));
    assert!(
        bus.drain_for(&to).is_empty(),
        "acked message leaves the queue"
    );
}
