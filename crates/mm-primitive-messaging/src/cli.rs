//! `mailbox` CLI (§2.5): `list | show | send | ack`.
//!
//! House style: pure `mailbox_cli` over [`Mailbox`] returning bounded
//! text, machine JSON, and a §2.5 exit code (0 ok, 2 usage).

use mm_primitive_core::{
    MessageId, MessageKind, MessagePayload, PrimitiveId, PrimitiveMessage, TaskId,
};
use ulid::Ulid;

/// Bounded CLI output (text + JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// Exit code (§2.5).
    pub exit_code: i32,
    /// Human-bounded text.
    pub text: String,
    /// Machine payload.
    pub payload: serde_json::Value,
}

/// `mailbox list|show|send|ack` over a [`Mailbox`](crate::Mailbox).
#[must_use]
pub fn mailbox_cli(mailbox: &crate::Mailbox, argv: &[&str]) -> CliOutput {
    match argv {
        ["list", recipient] => {
            let recipient = parse_primitive(recipient);
            let entries = mailbox.list(&recipient);
            let mut text = format!("{} message(s)\n", entries.len());
            for entry in entries.iter().take(5) {
                text.push_str(&format!(
                    "- {} {:?} {}\n",
                    entry.message.id.0,
                    entry.message.kind,
                    if entry.acked { "(acked)" } else { "" },
                ));
            }
            CliOutput {
                exit_code: 0,
                text,
                payload: serde_json::json!({
                    "messages": entries.iter().take(20).map(|entry| serde_json::json!({
                        "id": entry.message.id.0.to_string(),
                        "from": entry.message.from.as_string(),
                        "kind": format!("{:?}", entry.message.kind),
                        "acked": entry.acked,
                    })).collect::<Vec<_>>(),
                    "total": entries.len(),
                }),
            }
        }
        ["show", recipient, id] => {
            let recipient = parse_primitive(recipient);
            match mailbox
                .list(&recipient)
                .into_iter()
                .find(|entry| entry.message.id.0.to_string() == *id)
            {
                None => CliOutput {
                    exit_code: 2,
                    text: format!("unknown message `{id}`\n"),
                    payload: serde_json::json!({}),
                },
                Some(entry) => CliOutput {
                    exit_code: 0,
                    text: serde_json::to_string_pretty(&entry.message)
                        .unwrap_or_default(),
                    payload: serde_json::to_value(&entry.message).unwrap_or_default(),
                },
            }
        }
        ["send", from, to, kind, payload] => {
            let Some(kind) = parse_kind(kind) else {
                return usage(format!("unknown kind `{kind}` (result|requirement|context|warning|revision)"));
            };
            let message = PrimitiveMessage {
                id: MessageId(Ulid::from_datetime(std::time::SystemTime::now())),
                task_id: TaskId::nil(),
                round: 0,
                from: parse_primitive(from),
                to: parse_primitive(to),
                kind,
                payload: MessagePayload::Text((*payload).into()),
                correlation: None,
            };
            match mailbox.send(&message) {
                Ok(()) => CliOutput {
                    exit_code: 0,
                    text: format!("sent {}\n", message.id.0),
                    payload: serde_json::json!({"id": message.id.0.to_string()}),
                },
                Err(error) => CliOutput {
                    exit_code: 7,
                    text: format!("{error}\n"),
                    payload: serde_json::json!({}),
                },
            }
        }
        ["ack", recipient, id] => {
            let recipient = parse_primitive(recipient);
            match mailbox.ack(&recipient, id) {
                Ok(()) => CliOutput {
                    exit_code: 0,
                    text: format!("acked `{id}`\n"),
                    payload: serde_json::json!({"id": id}),
                },
                Err(error) => CliOutput {
                    exit_code: 7,
                    text: format!("{error}\n"),
                    payload: serde_json::json!({}),
                },
            }
        }
        _ => usage("usage: mailbox list <primitive> | show <primitive> <id> | send <from> <to> <kind> <text> | ack <primitive> <id>".into()),
    }
}

fn parse_primitive(text: &str) -> PrimitiveId {
    text.parse().unwrap_or_else(|_| PrimitiveId::nil())
}

fn parse_kind(text: &str) -> Option<MessageKind> {
    match text {
        "result" => Some(MessageKind::Result),
        "requirement" => Some(MessageKind::Requirement),
        "context" => Some(MessageKind::Context),
        "warning" => Some(MessageKind::Warning),
        "revision" => Some(MessageKind::RevisionRequest),
        _ => None,
    }
}

fn usage(message: String) -> CliOutput {
    CliOutput {
        exit_code: 2,
        text: format!(
            "{message}\nusage: mailbox list <primitive> | show <primitive> <id> | send <from> <to> <kind> <text> | ack <primitive> <id>"
        ),
        payload: serde_json::json!({}),
    }
}
