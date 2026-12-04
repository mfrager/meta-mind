//! Collaboration: typed requirement templates over verbatim directed
//! messages. The sender never edits the recipient's file; the recipient
//! decides its own change and may apply it in the same round (P6 design 5).

/// Template kinds (P6 design 5).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DevMessageKind {
    /// An interface changed; dependents must follow.
    InterfaceChange,
    /// A dependency changed; consumers must adapt.
    DependencyChange,
    /// A field was added.
    FieldAdded,
    /// A field was removed.
    FieldRemoved,
    /// A representation changed (e.g. `i64` → `Ulid`).
    RepresentationChange,
    /// A behavior is required of the recipient.
    BehaviorRequirement,
    /// A test is required of the recipient.
    TestRequirement,
}

impl DevMessageKind {
    /// Wire name.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::InterfaceChange => "interface_change",
            Self::DependencyChange => "dependency_change",
            Self::FieldAdded => "field_added",
            Self::FieldRemoved => "field_removed",
            Self::RepresentationChange => "representation_change",
            Self::BehaviorRequirement => "behavior_requirement",
            Self::TestRequirement => "test_requirement",
        }
    }

    /// Parse a wire name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "interface_change" => Some(Self::InterfaceChange),
            "dependency_change" => Some(Self::DependencyChange),
            "field_added" => Some(Self::FieldAdded),
            "field_removed" => Some(Self::FieldRemoved),
            "representation_change" => Some(Self::RepresentationChange),
            "behavior_requirement" => Some(Self::BehaviorRequirement),
            "test_requirement" => Some(Self::TestRequirement),
            _ => None,
        }
    }
}

/// One typed collaboration message (payload of a `PrimitiveMessage`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DevMessage {
    /// Template kind.
    pub kind: DevMessageKind,
    /// Subject (symbol, type, or path the change concerns).
    pub subject: String,
    /// Detail (old → new, or the requirement text).
    pub detail: String,
}

/// Render a typed message as message text (`kind|subject|detail`).
#[must_use]
pub fn render_message(message: &DevMessage) -> String {
    format!(
        "{}|{}|{}",
        message.kind.name(),
        message.subject,
        message.detail
    )
}

/// Parse rendered text back. Returns `None` when the text contradicts the
/// issue template contract (the recipient flags a conflict).
#[must_use]
pub fn parse_message(text: &str) -> Option<DevMessage> {
    let mut parts = text.splitn(3, '|');
    let kind = DevMessageKind::parse(parts.next()?)?;
    Some(DevMessage {
        kind,
        subject: parts.next()?.to_string(),
        detail: parts.next()?.to_string(),
    })
}

/// Wrap a typed message as a verbatim `PrimitiveMessage`.
#[must_use]
pub fn wrap_message(
    task: mm_primitive_core::TaskId,
    round: u32,
    from: mm_primitive_core::PrimitiveId,
    to: mm_primitive_core::PrimitiveId,
    message: &DevMessage,
    node: Option<mm_primitive_core::NodeId>,
) -> mm_primitive_core::PrimitiveMessage {
    mm_primitive_core::PrimitiveMessage {
        id: mm_primitive_core::MessageId::new(),
        task_id: task,
        round,
        from,
        to,
        kind: mm_primitive_core::MessageKind::Requirement,
        payload: mm_primitive_core::MessagePayload::Text(render_message(message)),
        correlation: node,
    }
}
