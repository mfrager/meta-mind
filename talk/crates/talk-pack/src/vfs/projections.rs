//! Generated read-only VFS projections: name alias, profile, transcripts.

use crate::runtime::{
    ContextManage, ConversationHistory, DataPath, DataStore, FramesManage, IdentityService,
    SchedulesManage, TasksManage,
};
use crate::vfs::tree::VfsSource;
use vfs_projection::VfsError;

/// Text shown when `/user/name.txt` is read with a stored name.
pub const NAME_LABEL: &str = "The user's name is: ";

/// Read one generated projection or data-backed file node.
pub fn read_node_content(
    source: &VfsSource,
    identity: &dyn IdentityService,
    history: &dyn ConversationHistory,
    data: Option<&dyn DataStore>,
    context: Option<&dyn ContextManage>,
    frames: Option<&dyn FramesManage>,
    tasks: Option<&dyn TasksManage>,
    schedules: Option<&dyn SchedulesManage>,
) -> Result<Vec<u8>, VfsError> {
    match source {
        VfsSource::Root | VfsSource::View => {
            Err(VfsError::BadInput("is a directory".into()))
        }
        VfsSource::Fold(fold_id) => {
            let context = context.ok_or_else(|| {
                VfsError::BackendDown("context recall is not available".into())
            })?;
            let original = context.read_fold(fold_id).map_err(map_error)?;
            Ok(original.into_bytes())
        }
        VfsSource::Frame(frame_id) => {
            let text = crate::vfs::frame_view::read_frame_view(frames, frame_id)?;
            Ok(text.into_bytes())
        }
        VfsSource::Process(view) => {
            let tasks = tasks.ok_or_else(|| {
                VfsError::BackendDown("task process views are not available".into())
            })?;
            let text = tasks.process_view(view).map_err(map_error)?;
            Ok(text.into_bytes())
        }
        VfsSource::Scheduler(view) => {
            let schedules = schedules.ok_or_else(|| {
                VfsError::BackendDown("scheduler views are not available".into())
            })?;
            let text = schedules.schedule_view(view).map_err(map_error)?;
            Ok(text.into_bytes())
        }
        VfsSource::NameAlias => {
            let name = match data {
                Some(store) => store
                    .get(&DataPath::new("user.name"))
                    .map_err(map_error)?
                    .map(|value| value.value),
                None => identity.read_name().map_err(map_error)?,
            };
            match name {
                Some(name) => Ok(format!("{NAME_LABEL}{name}").into_bytes()),
                None => Ok(Vec::new()),
            }
        }
        VfsSource::ProfileProjection => Ok(identity
            .profile_turtle()
            .map_err(map_error)?
            .into_bytes()),
        VfsSource::Transcript(session_id) => Ok(history
            .read_transcript_turtle(session_id)
            .map_err(map_error)?
            .into_bytes()),
        VfsSource::Data(path) => {
            let store = data.ok_or_else(|| {
                VfsError::BackendDown("data store is not available".into())
            })?;
            match store.get(&DataPath::new(path.clone())).map_err(map_error)? {
                Some(value) => Ok(value.value.into_bytes()),
                None => Err(VfsError::NotFound(path.clone())),
            }
        }
    }
}

fn map_error(error: crate::error::TalkError) -> VfsError {
    match error {
        crate::error::TalkError::NotFound(message) => VfsError::NotFound(message),
        crate::error::TalkError::InvalidName(message) | crate::error::TalkError::Data(message) => {
            VfsError::BadInput(message)
        }
        other => VfsError::BackendDown(other.to_string()),
    }
}
