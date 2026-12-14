//! Bus tests: verbatim delivery, dedupe, storm bound, queued activation, ack.
//!
//! Phase 2: node-targeted queues (`send_to_node` / `drain_for_node`) so two
//! nodes sharing one primitive never race, plus the stale-mail backstop
//! (`drop_stale_for`).

use mm_primitive_core::{
    MessageId, MessageKind, MessagePayload, NodeId, PrimitiveId, PrimitiveMessage, TaskId,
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

fn node_message(
    from: &PrimitiveId,
    to: &PrimitiveId,
    sender: Option<NodeId>,
    round: u32,
    text: &str,
) -> PrimitiveMessage {
    PrimitiveMessage {
        id: MessageId::new(),
        task_id: TaskId::nil(),
        round,
        from: *from,
        to: *to,
        kind: MessageKind::Requirement,
        payload: MessagePayload::Text(text.into()),
        correlation: sender,
    }
}

/// Phase 2 `same_primitive_two_nodes`: targeted mail reaches only its node.
#[test]
fn node_targeted_delivery_reaches_only_its_node() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    let n1 = NodeId::new();
    let n2 = NodeId::new();
    bus.activate(&to);
    bus.send_to_node(node_message(&from, &to, Some(n1), 0, "for n1"), &n1)
        .expect("send n1");
    bus.send_to_node(node_message(&from, &to, Some(n2), 0, "for n2"), &n2)
        .expect("send n2");
    let got1 = bus.drain_for_node(&to, &n1, &[]);
    assert_eq!(got1.len(), 1);
    assert_eq!(got1[0].payload, MessagePayload::Text("for n1".into()));
    let got2 = bus.drain_for_node(&to, &n2, &[]);
    assert_eq!(got2.len(), 1);
    assert_eq!(got2[0].payload, MessagePayload::Text("for n2".into()));
    assert_eq!(bus.pending_count_for_node(&to, &n1), 0);
    assert_eq!(bus.pending_count_for_node(&to, &n2), 0);
}

/// Phase 2 `same_primitive_two_nodes`: legacy primitive-keyed mail is
/// partitioned by correlation — each node drains only its own senders'
/// mail, broadcasts go to the first drainer, the rest stays queued.
#[test]
fn drain_for_node_partitions_legacy_queue_by_correlation() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    let s1 = NodeId::new();
    let s2 = NodeId::new();
    let n1 = NodeId::new();
    let n2 = NodeId::new();
    bus.activate(&to);
    bus.send(node_message(&from, &to, Some(s1), 0, "mail-one"))
        .expect("send one");
    bus.send(node_message(&from, &to, Some(s2), 0, "mail-two"))
        .expect("send two");
    bus.send(node_message(&from, &to, None, 0, "broadcast"))
        .expect("send broadcast");
    let got1 = bus.drain_for_node(&to, &n1, &[s1]);
    let texts1: Vec<String> = got1
        .iter()
        .filter_map(|message| match &message.payload {
            MessagePayload::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts1.contains(&"mail-one".to_string()), "{texts1:?}");
    assert!(texts1.contains(&"broadcast".to_string()), "{texts1:?}");
    assert!(!texts1.contains(&"mail-two".to_string()), "{texts1:?}");
    // The other sender's mail stays queued for its own node.
    assert_eq!(bus.pending_count(&to), 1, "mail-two waits for n2");
    let got2 = bus.drain_for_node(&to, &n2, &[s2]);
    assert_eq!(got2.len(), 1);
    assert_eq!(got2[0].payload, MessagePayload::Text("mail-two".into()));
    assert_eq!(bus.pending_count(&to), 0);
}

/// Phase 2 `delayed_delivery` backstop: mail older than the previous round
/// drops; current mail survives.
#[test]
fn drop_stale_for_drops_only_old_mail() {
    let bus = MessageBus::new();
    let from = PrimitiveId::new();
    let to = PrimitiveId::new();
    bus.activate(&to);
    bus.send(node_message(&from, &to, None, 0, "stale"))
        .expect("send stale");
    bus.send(node_message(&from, &to, None, 5, "fresh"))
        .expect("send fresh");
    assert_eq!(
        bus.drop_stale_for(&to, 6),
        1,
        "round-0 mail is stale at round 6"
    );
    assert_eq!(bus.pending_count(&to), 1);
    let got = bus.drain_for(&to);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].payload, MessagePayload::Text("fresh".into()));
    assert_eq!(bus.drop_stale_for(&to, 6), 0, "empty queue drops nothing");
}
