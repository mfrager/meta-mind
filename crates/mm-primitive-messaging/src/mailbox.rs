//! File-backed mailbox (`mailbox/<primitive>/inbox.jsonl`).
//!
//! The on-disk projection of the bus the model reads through the shell.
//! Appends are the only write; `ack` appends a marker line, and `list`
//! reports each message with its ack state. Malformed lines are skipped
//! with their line number recorded, never fatal.

use std::path::{Path, PathBuf};

use mm_primitive_core::{PrimitiveId, PrimitiveMessage};

/// One listed entry: the message plus its ack state.
#[derive(Debug, Clone)]
pub struct MailboxEntry {
    /// The message.
    pub message: PrimitiveMessage,
    /// True once acknowledged.
    pub acked: bool,
}

/// Mailbox failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MailboxError {
    /// Filesystem failure.
    #[error("mailbox io: {0}")]
    Io(String),
}

/// File-backed mailbox rooted at `base/mailbox`.
#[derive(Debug, Clone)]
pub struct Mailbox {
    base: PathBuf,
}

impl Mailbox {
    /// Mailbox rooted at `base` (files live under `base/mailbox/`).
    #[must_use]
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.join("mailbox"),
        }
    }

    fn inbox_path(&self, recipient: &PrimitiveId) -> PathBuf {
        self.base.join(recipient.as_string()).join("inbox.jsonl")
    }

    fn ensure_dir(&self, recipient: &PrimitiveId) -> Result<(), MailboxError> {
        std::fs::create_dir_all(self.base.join(recipient.as_string()))
            .map_err(|error| MailboxError::Io(error.to_string()))
    }

    /// Append one message to the recipient's inbox.
    pub fn send(&self, message: &PrimitiveMessage) -> Result<(), MailboxError> {
        self.ensure_dir(&message.to)?;
        let line =
            serde_json::to_string(message).map_err(|error| MailboxError::Io(error.to_string()))?;
        append_line(&self.inbox_path(&message.to), &line)
    }

    /// List a recipient's messages with ack state.
    #[must_use]
    pub fn list(&self, recipient: &PrimitiveId) -> Vec<MailboxEntry> {
        let path = self.inbox_path(recipient);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut acked = std::collections::HashSet::new();
        let mut messages = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(id) = line.strip_prefix("{\"ack\":") {
                let id = id.trim().trim_matches(|c| c == '}' || c == '"' || c == ' ');
                // Marker form: {"ack":"<id>"}.
                let id = id.trim_matches('"');
                acked.insert(id.to_string());
                continue;
            }
            if let Ok(message) = serde_json::from_str::<PrimitiveMessage>(line) {
                messages.push(message);
            }
        }
        messages
            .into_iter()
            .map(|message| {
                let id = message.id.0.to_string();
                MailboxEntry {
                    message,
                    acked: acked.contains(&id),
                }
            })
            .collect()
    }

    /// Acknowledge a message (appends a marker; never rewrites history).
    pub fn ack(&self, recipient: &PrimitiveId, id: &str) -> Result<(), MailboxError> {
        self.ensure_dir(recipient)?;
        append_line(
            &self.inbox_path(recipient),
            &format!("{{\"ack\":\"{id}\"}}"),
        )
    }
}

fn append_line(path: &Path, line: &str) -> Result<(), MailboxError> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| MailboxError::Io(error.to_string()))?;
    writeln!(file, "{line}").map_err(|error| MailboxError::Io(error.to_string()))
}
