//! Read-only VFS views for conversation frames under `/conversation/frames`.

use vfs_projection::VfsError;

use crate::error::TalkError;
use crate::runtime::FramesManage;
use crate::vfs::tree::{VfsSource, VfsTree};

/// Map one frame status to its read-only VFS bucket.
#[must_use]
pub fn bucket_for_status(status: &str) -> &'static str {
    match status {
        "active" | "waiting" | "ready" | "executing" => "active",
        "suspended" => "suspended",
        _ => "completed",
    }
}

/// Add read-only frame view nodes for all visible frames.
pub fn insert_frame_views(
    tree: &mut VfsTree,
    frames: &dyn FramesManage,
) -> Result<(), VfsError> {
    for view in frames.frame_views().map_err(map_error)? {
        let bucket = bucket_for_status(&view.status);
        let summary = frames
            .read_frame(&view.id)
            .map_err(map_error)?
            .lines()
            .find_map(|line| line.strip_prefix("Goal: "))
            .unwrap_or("Conversation frame")
            .to_string();
        tree.insert_file(
            &format!("/conversation/frames/{bucket}/{}", view.id),
            Some(format!(
                "Read-only view of frame {} ({summary}).",
                view.status
            )),
            VfsSource::Frame(view.id),
            "text/plain",
        );
    }
    Ok(())
}

/// Read one frame view as safe read-only text. Missing frames are never invented.
pub fn read_frame_view(
    frames: Option<&dyn FramesManage>,
    frame_id: &str,
) -> Result<String, VfsError> {
    let frames = frames.ok_or_else(|| {
        VfsError::BackendDown("conversation frame views are not available".into())
    })?;
    frames.read_frame(frame_id).map_err(map_error)
}

fn map_error(error: TalkError) -> VfsError {
    match error {
        TalkError::NotFound(message) => VfsError::NotFound(message),
        TalkError::Data(message) | TalkError::InvalidName(message) => {
            VfsError::BadInput(message)
        }
        other => VfsError::BackendDown(other.to_string()),
    }
}
