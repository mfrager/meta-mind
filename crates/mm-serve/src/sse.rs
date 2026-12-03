//! SSE framing for the agentstream.

use axum::response::sse::Event as SseEvent;
use mm_agentstream::Event;

use crate::dto::EventPage;

/// One SSE frame. `id:` is the per-session cursor, `event:` the event type, and
/// `data:` the persisted record unchanged.
pub fn frame(event: &Event) -> SseEvent {
    let mut frame = SseEvent::default().event(event.event_type.as_str());
    // A delta is live-only and has no cursor; an `id: 0` would rewind a client.
    if event.event_type.is_persisted() {
        frame = frame.id(event.seq.to_string());
    }
    frame
        .json_data(event)
        .unwrap_or_else(|_| SseEvent::default().data("{}"))
}

/// One `being.status` frame (`id:` is the status revision).
pub fn being_status(status: &crate::dto::BeingStatus) -> SseEvent {
    SseEvent::default()
        .event("being.status")
        .id(status.revision.to_string())
        .json_data(status)
        .unwrap_or_else(|_| SseEvent::default().data("{}"))
}

/// One `graph.updated` frame (`id:` is the graph revision).
pub fn graph_updated(export: &crate::dto::GraphExport) -> SseEvent {
    SseEvent::default()
        .event("graph.updated")
        .id(export.rev.to_string())
        .json_data(export)
        .unwrap_or_else(|_| SseEvent::default().data("{}"))
}

/// A snapshot sent when the cursor is below the retained segment start.
pub fn resync(page: &EventPage) -> SseEvent {
    SseEvent::default()
        .event("resync")
        .json_data(page)
        .unwrap_or_else(|_| SseEvent::default().data("{}"))
}
