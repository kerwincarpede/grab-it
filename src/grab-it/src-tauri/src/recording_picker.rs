use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::State;

use crate::library::{LibraryState, Shot};
use crate::recording_editor::RecordingEditorState;
use crate::rt::WebviewWindow;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordingChoice {
    pub id: i64,
    pub path: PathBuf,
    pub source: String,
    pub captured_at: i64,
    pub duration_ms: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub bytes: Option<u64>,
    pub edited_at: Option<i64>,
    pub thumb_stale: bool,
}

fn choices(
    videos: Vec<Shot>,
    joinable: impl Fn(&Path) -> Option<String>,
) -> Vec<RecordingChoice> {
    videos
        .into_iter()
        .filter_map(|shot| {
            Some(RecordingChoice {
                source: joinable(&shot.path)?,
                id: shot.id,
                path: shot.path,
                captured_at: shot.captured_at,
                duration_ms: shot.duration_ms,
                width: shot.width,
                height: shot.height,
                bytes: shot.bytes,
                edited_at: shot.edited_at,
                thumb_stale: shot.thumb_stale,
            })
        })
        .collect()
}

#[tauri::command(async)]
#[specta::specta]
pub fn recording_choices(
    window: WebviewWindow,
    editors: State<'_, RecordingEditorState>,
    library: State<'_, LibraryState>,
) -> Result<Vec<RecordingChoice>, String> {
    let joinable = editors.joinable(window.label())?;
    let videos = library.lock().videos().map_err(|err| err.to_string())?;
    Ok(choices(videos, joinable))
}
