use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::{Child, ChildStdout, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use image::RgbaImage;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{
    Emitter, EventTarget, Manager, State,
    http::{Request, Response, StatusCode, header},
    ipc::InvokeBody,
};

use crate::rt::{AppHandle, WebviewWindow};
use crate::{
    capture::sidecar_path,
    commands::{SettingsState, lock},
    editor::percent_decode,
    export_frames::{self, FrameWriter, Output},
    ffmpeg::{self, Video, VideoSpec},
    fragments::is_cut_short,
    media::is_month_folder,
    quick::{self, QuickItem},
    record::{RECORDINGS_DIR, SoundSource, cursor_path, sound_path},
    settings::RecordingFormat,
    zoom::{self, CursorPath, View, Zoom},
};

pub const VIDEO_SCHEME: &str = "grab-it-video";
pub const EDITS_VERSION: u64 = VOLUME_VERSION;
pub const CAPTIONS_VERSION: u64 = 5;
pub const TRACKS_VERSION: u64 = 6;
pub const VOLUME_VERSION: u64 = 7;
const FULL_VOLUME: f64 = 100.0;
pub const EDITS_SUFFIX: &str = ".edits.json";
pub const EXPORT_PLAN_HEADER: &str = "x-recording-export";
pub const EXPORT_PROGRESS_EVENT: &str = "recording-export-progress";
pub const MAX_CHUNK: u64 = 4 * 1024 * 1024;
const DEFAULT_FPS: u32 = 30;
const MAX_EXPORT_SIDE: u32 = 4096;
const MAX_SOURCE_SIDE: u32 = 8192;
const MIX_STALL_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct RecordingEditorState {
    editors: Mutex<HashMap<String, RecordingFile>>,
    exports: Mutex<HashMap<String, ActiveExport>>,
    undoable: Mutex<HashMap<String, HashSet<String>>>,
}

#[derive(Clone)]
struct RecordingFile {
    path: PathBuf,
    source: String,
    recordings_folder: PathBuf,
}

pub(crate) const EXPORTING_SUFFIX: &str = ".exporting.mp4";
const EDITED_SUFFIX: &str = ".edited.muxing.mp4";

struct ActiveExport {
    original: PathBuf,
    cancelled: Arc<AtomicBool>,
}

impl RecordingEditorState {
    fn editors(&self) -> MutexGuard<'_, HashMap<String, RecordingFile>> {
        self.editors.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(crate) fn register(
        &self,
        label: &str,
        path: &Path,
        configured_root: &Path,
    ) -> io::Result<()> {
        let recording = recording_reference(configured_root, path)
            .or_else(|| recording_reference(named_recordings_root(path)?, path))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the recording is outside the recordings folder",
                )
            })?;
        self.editors().insert(label.to_owned(), recording);
        Ok(())
    }

    pub(crate) fn remove(&self, label: &str) {
        self.editors().remove(label);
        self.undoable().remove(label);
    }

    fn undoable(&self) -> MutexGuard<'_, HashMap<String, HashSet<String>>> {
        self.undoable.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn remember_sources(&self, label: &str, video: &Path, edits: &Value) {
        self.undoable()
            .entry(label.to_owned())
            .or_insert_with(|| crate::joins::sources_saved(video))
            .extend(crate::joins::sources_of(edits.clone()));
    }

    pub(crate) fn undo_could_restore(&self, video: &Path) -> Option<PathBuf> {
        let undoable = self.undoable();
        self.editors()
            .iter()
            .filter(|(_, open)| open.path != video)
            .find(|(label, open)| {
                crate::joins::source_beside(&open.path, video).is_some_and(|source| {
                    undoable
                        .get(*label)
                        .is_some_and(|sources| sources.contains(&source))
                })
            })
            .map(|(_, open)| open.path.clone())
    }

    pub(crate) fn label_for(&self, path: &Path) -> Option<String> {
        let canonical = fs::canonicalize(path).ok();
        self.editors()
            .iter()
            .find(|(_, open)| open.path == path || Some(&open.path) == canonical.as_ref())
            .map(|(label, _)| label.clone())
    }

    pub(crate) fn open_recordings(&self) -> Vec<PathBuf> {
        self.editors()
            .values()
            .map(|open| open.path.clone())
            .collect()
    }

    fn recording_for(&self, label: &str) -> Result<RecordingFile, String> {
        self.editors()
            .get(label)
            .cloned()
            .ok_or_else(|| "this window is not an editor".to_owned())
    }

    pub(crate) fn joinable(&self, label: &str) -> Result<impl Fn(&Path) -> Option<String>, String> {
        let root = self.recording_for(label)?.recordings_folder;
        Ok(move |path: &Path| recording_reference(&root, path).map(|found| found.source))
    }

    pub(crate) fn source_for(&self, label: &str, source: &str) -> Result<PathBuf, String> {
        let recording = self.recording_for(label)?;
        source_file(&recording.recordings_folder, source)
    }

    pub(crate) fn begin_export(
        &self,
        label: &str,
        original: &Path,
    ) -> Result<Arc<AtomicBool>, String> {
        let mut exports = self.exports.lock().unwrap_or_else(|err| err.into_inner());
        if exports.contains_key(label) || exports.values().any(|export| export.original == original)
        {
            return Err("An export is already running".into());
        }
        let flag = Arc::new(AtomicBool::new(false));
        exports.insert(
            label.to_owned(),
            ActiveExport {
                original: original.to_owned(),
                cancelled: flag.clone(),
            },
        );
        Ok(flag)
    }

    fn cancel_export(&self, label: &str) {
        if let Some(export) = self
            .exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(label)
        {
            export.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn cancel_all(&self) {
        for export in self
            .exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .values()
        {
            export.cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn all_cancelled(&self) -> bool {
        self.exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .values()
            .all(|export| export.cancelled.load(Ordering::Relaxed))
    }

    pub(crate) fn exporting_window(&self) -> Option<String> {
        self.exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .keys()
            .next()
            .cloned()
    }

    pub(crate) fn exporting(&self) -> bool {
        !self
            .exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .is_empty()
    }

    pub(crate) fn is_exporting(&self, path: &Path) -> bool {
        self.exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .values()
            .any(|export| crate::library::same_file(&export.original, path))
    }

    pub(crate) fn finish_export(&self, label: &str) {
        self.exports
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(label);
    }
}

fn check_cancelled(flag: &AtomicBool) -> Result<(), String> {
    if flag.load(Ordering::Relaxed) {
        Err("Export cancelled".into())
    } else {
        Ok(())
    }
}

pub fn edits_path(video: &Path) -> PathBuf {
    sidecar_path(video, EDITS_SUFFIX)
}

pub fn validate_edits(value: &Value) -> Result<(), String> {
    let Some(version @ 1..=EDITS_VERSION) = value.get("version").and_then(Value::as_u64) else {
        return Err(format!(
            "unsupported edits version {}",
            value.get("version").unwrap_or(&Value::Null)
        ));
    };
    if !matches!(
        value.get("zooms"),
        None | Some(Value::Null | Value::Array(_))
    ) {
        return Err("the zooms must be a list".to_owned());
    }
    match value.get("clips") {
        None | Some(Value::Null) => {}
        Some(Value::Array(clips)) if version >= 2 => {
            clips
                .iter()
                .try_for_each(|clip| validate_clip(clip, version))?;
        }
        Some(Value::Array(_)) => return Err("clips need edits version 2".to_owned()),
        Some(_) => return Err("the clips must be a list".to_owned()),
    }
    validate_captions(value.get("captions"), version)?;
    match value.get("tracks") {
        None | Some(Value::Null) => {}
        Some(Value::Array(tracks)) if version >= VOLUME_VERSION => {
            tracks.iter().try_for_each(validate_track_sound)?;
        }
        Some(Value::Array(_)) if version >= TRACKS_VERSION => {}
        Some(Value::Array(_)) => {
            return Err(format!("tracks need edits version {TRACKS_VERSION}"));
        }
        Some(_) => return Err("the tracks must be a list".to_owned()),
    }
    match value.get("trim") {
        None | Some(Value::Null) => Ok(()),
        Some(trim) => {
            let ms = |key: &str| trim.get(key).and_then(Value::as_f64);
            match (ms("startMs"), ms("endMs")) {
                (Some(start), Some(end)) if start >= 0.0 && end > start => Ok(()),
                _ => Err("the trim needs a startMs before its endMs".to_owned()),
            }
        }
    }
}

fn validate_track_sound(track: &Value) -> Result<(), String> {
    validate_sound(track)?;
    ["clips", "hidden"]
        .into_iter()
        .filter_map(|key| track.get(key).and_then(Value::as_array))
        .flatten()
        .try_for_each(validate_sound)
}

fn validate_sound(value: &Value) -> Result<(), String> {
    if !matches!(value.get("muted"), None | Some(Value::Bool(_))) {
        return Err("muted must be true or false".to_owned());
    }
    match value.get("volume") {
        None => Ok(()),
        Some(volume)
            if volume
                .as_f64()
                .is_some_and(|percent| (0.0..=FULL_VOLUME).contains(&percent)) =>
        {
            Ok(())
        }
        Some(_) => Err("a volume must be from 0 to 100".to_owned()),
    }
}

fn validate_captions(captions: Option<&Value>, version: u64) -> Result<(), String> {
    let captions = match captions {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(captions)) => captions,
        Some(_) => return Err("the captions must be an object".to_owned()),
    };
    if !matches!(captions.get("burnIn"), None | Some(Value::Bool(_))) {
        return Err("burnIn must be true or false".to_owned());
    }
    if !matches!(
        captions.get("style"),
        None | Some(Value::Null | Value::Object(_))
    ) {
        return Err("the caption style must be an object".to_owned());
    }
    let cues = match captions.get("cues") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Array(cues)) => cues,
        Some(_) => return Err("the cues must be a list".to_owned()),
    };
    if !cues.is_empty() && version < CAPTIONS_VERSION {
        return Err(format!("cues need edits version {CAPTIONS_VERSION}"));
    }
    cues.iter().try_for_each(|cue| {
        let text = |key: &str| cue.get(key).and_then(Value::as_str);
        if text("id").is_none_or(str::is_empty) {
            return Err("a cue needs an id".to_owned());
        }
        if text("text").is_none() {
            return Err("a cue needs its text".to_owned());
        }
        match cue.get("source") {
            None | Some(Value::Null) => {}
            Some(Value::String(source)) if is_source(source) => {}
            Some(_) => {
                return Err(
                    "a cue's source must be a recording in the recordings folder".to_owned(),
                );
            }
        }
        let ms = |key: &str| cue.get(key).and_then(Value::as_f64);
        match (ms("startMs"), ms("endMs")) {
            (Some(start), Some(end)) if start >= 0.0 && end > start => Ok(()),
            _ => Err("a cue needs a startMs before its endMs".to_owned()),
        }
    })
}

fn validate_clip(clip: &Value, version: u64) -> Result<(), String> {
    let text = |key: &str| {
        clip.get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    if text("id").is_none() {
        return Err("a clip needs an id".to_owned());
    }
    if let Some(gap) = clip.get("gapMs") {
        if version < 3 {
            return Err("gaps need edits version 3".to_owned());
        }
        return match gap.as_f64() {
            Some(ms) if ms > 0.0 => Ok(()),
            _ => Err("a gap needs a gapMs above 0".to_owned()),
        };
    }
    let valid_source = text("source").is_some_and(|source| {
        if version >= 4 {
            is_source(source)
        } else {
            !source.contains(['/', '\\']) && source != ".."
        }
    });
    if !valid_source {
        return Err("a clip needs the name of a recording in the recordings folder".to_owned());
    }
    let ms = |key: &str| clip.get(key).and_then(Value::as_f64);
    match (ms("startMs"), ms("endMs")) {
        (Some(start), Some(end)) if start >= 0.0 && end > start => Ok(()),
        _ => Err("a clip needs a startMs before its endMs".to_owned()),
    }
}

pub fn read_edits(video: &Path) -> Result<Option<Value>, String> {
    let path = edits_path(video);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("could not read {}: {err}", path.display())),
    };
    let value: Value = serde_json::from_str(&text)
        .map_err(|err| format!("could not parse {}: {err}", path.display()))?;
    validate_edits(&value)?;
    Ok(Some(value))
}

pub fn write_edits(video: &Path, edits: &Value) -> Result<(), String> {
    validate_edits(edits)?;
    let path = edits_path(video);
    let tmp = path.with_extension("tmp");
    let mut json = serde_json::to_string_pretty(edits).map_err(|err| err.to_string())?;
    json.push('\n');
    let saved = fs::write(&tmp, json)
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|err| format!("could not save the edits: {err}"));
    EDITS_SAVED.fetch_add(1, Ordering::SeqCst);
    saved
}

static EDITS_SAVED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn edits_saved() -> u64 {
    EDITS_SAVED.load(Ordering::SeqCst)
}

pub fn recording_fps(video: &Path) -> u32 {
    sidecar_fps(video).unwrap_or(DEFAULT_FPS)
}

fn sidecar_fps(video: &Path) -> Option<u32> {
    fs::read(cursor_path(video))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.get("fps").and_then(Value::as_u64))
        .and_then(|fps| u32::try_from(fps).ok())
        .filter(|fps| (1..=240).contains(fps))
}

pub fn parse_stream_fps(said: &str) -> Option<u32> {
    said.lines()
        .filter(|line| line.contains("Stream #") && line.contains("Video:"))
        .find_map(|line| {
            let said = |unit: &str| {
                let number = line.split_once(unit)?.0.rsplit([' ', ',']).next()?;
                match number.strip_suffix('k') {
                    Some(thousands) => Some(thousands.parse::<f64>().ok()? * 1000.0),
                    None => number.parse::<f64>().ok(),
                }
            };
            let average = said(" fps").filter(|fps| (1.0..=240.0).contains(fps))?;
            let steps = said(" tbr").unwrap_or(average);
            Some(smooth_fps(average, steps).round() as u32)
        })
}

fn smooth_fps(average: f64, steps: f64) -> f64 {
    const USUAL: [f64; 2] = [30.0, 60.0];
    let is_uneven = steps > average * 1.01;
    if !is_uneven {
        average
    } else if steps <= USUAL[1] {
        steps
    } else {
        USUAL
            .into_iter()
            .find(|usual| average <= usual * 1.01)
            .unwrap_or(average)
    }
}

fn export_fps(ffmpeg: &Path, video: &Path) -> u32 {
    if let Some(fps) = sidecar_fps(video) {
        return fps;
    }
    let probed = ffmpeg::command(ffmpeg)
        .arg("-hide_banner")
        .arg("-i")
        .arg(video)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .and_then(|mut child| {
            let reader = child.stderr.take().map(|mut stderr| {
                thread::spawn(move || {
                    let mut text = String::new();
                    let _ = stderr.read_to_string(&mut text);
                    text
                })
            });
            ffmpeg::wait_for(&mut child, Duration::from_secs(10));
            reader.and_then(|reader| reader.join().ok())
        });
    probed
        .as_deref()
        .and_then(parse_stream_fps)
        .unwrap_or(DEFAULT_FPS)
}

pub fn edited_path(original: &Path, format: ExportFormat) -> PathBuf {
    let stem = original
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Recording".to_owned());
    let mut counter = 1;
    loop {
        let name = match counter {
            1 => format!("{stem} (edited).{}", format.extension()),
            n => format!("{stem} (edited {n}).{}", format.extension()),
        };
        let path = original.with_file_name(name);
        if unused(&path.with_extension(ExportFormat::Mp4.extension())) {
            return path;
        }
        counter += 1;
    }
}

fn unused(video: &Path) -> bool {
    [video.to_path_buf(), video.with_extension("gif")]
        .into_iter()
        .chain(crate::library::recording_files(video))
        .all(|file| fs::symlink_metadata(file).is_err())
}

fn publish(finished: &Path, original: &Path, format: ExportFormat) -> Result<PathBuf, String> {
    let moved = loop {
        let output = edited_path(original, format);
        match File::create_new(&output) {
            Ok(claimed) => {
                drop(claimed);
                break fs::rename(finished, &output)
                    .inspect_err(|_| {
                        let _ = fs::remove_file(&output);
                    })
                    .map(|()| output);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => break Err(err),
        }
    };
    moved.map_err(|err| {
        let _ = fs::remove_file(finished);
        format!("could not save the export: {err}")
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum AudioKind {
    Microphone,
    System,
    Mixed,
}

impl From<SoundSource> for AudioKind {
    fn from(source: SoundSource) -> Self {
        match source {
            SoundSource::Microphone => Self::Microphone,
            SoundSource::System => Self::System,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSource {
    pub kind: AudioKind,
    pub file: PathBuf,
    pub stream: usize,
}

fn sidecar_field(video: &Path, key: &str) -> Option<Value> {
    fs::read(cursor_path(video))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|mut value| value.get_mut(key).map(Value::take))
}

fn sidecar_audio(video: &Path) -> Option<Vec<SoundSource>> {
    sidecar_field(video, "audio").and_then(|audio| serde_json::from_value(audio).ok())
}

pub fn sidecar_remove_noise(video: &Path) -> bool {
    sidecar_field(video, "removeNoise").and_then(|value| value.as_bool()) == Some(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptSound {
    pub file: PathBuf,
    pub system: bool,
}

fn kept_sound_in(video: &Path, sources: &[AudioSource]) -> Option<KeptSound> {
    match sources {
        [microphone, rest @ ..]
            if microphone.kind == AudioKind::Microphone
                && microphone.stream == 0
                && microphone.file != video =>
        {
            Some(KeptSound {
                file: microphone.file.clone(),
                system: rest.first().is_some_and(|system| {
                    system.kind == AudioKind::System
                        && system.stream == 1
                        && system.file == microphone.file
                }),
            })
        }
        _ => None,
    }
}

pub fn kept_sound(video: &Path) -> Option<KeptSound> {
    kept_sound_in(video, &audio_sources_with(video, || false))
}

pub fn audio_sources(video: &Path, ffmpeg: Option<&Path>) -> Vec<AudioSource> {
    audio_sources_with(video, || {
        ffmpeg.is_none_or(|ffmpeg| ffmpeg::probe_file(ffmpeg, video).audio)
    })
}

fn audio_sources_with(video: &Path, has_audio: impl FnOnce() -> bool) -> Vec<AudioSource> {
    let in_video = |kind: AudioKind| AudioSource {
        kind,
        file: video.to_path_buf(),
        stream: 0,
    };
    match sidecar_audio(video) {
        Some(sources) => {
            let sound = sound_path(video);
            if !sources.is_empty() && sound.is_file() {
                sources
                    .into_iter()
                    .enumerate()
                    .map(|(stream, source)| AudioSource {
                        kind: source.into(),
                        file: sound.clone(),
                        stream,
                    })
                    .collect()
            } else {
                match sources.as_slice() {
                    [] => Vec::new(),
                    [only] => vec![in_video((*only).into())],
                    _ => vec![in_video(AudioKind::Mixed)],
                }
            }
        }
        None if has_audio() => vec![in_video(AudioKind::Mixed)],
        None => Vec::new(),
    }
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordingInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub source: String,
    pub recordings_folder: PathBuf,
    pub edits: Option<Value>,
    pub fps: u32,
    pub cursor: Option<CursorPath>,
    pub audio: Vec<AudioKind>,
    pub remove_noise: bool,
    pub separate_microphone: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn recording_info(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, RecordingEditorState>,
) -> Result<RecordingInfo, String> {
    let RecordingFile {
        path,
        source,
        recordings_folder,
    } = state.recording_for(window.label())?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let edits = read_edits(&path)?;
    let fps = recording_fps(&path);
    let cursor = CursorPath::load(&path);
    let ffmpeg = ffmpeg::ready(&app).map(|ready| ready.path);
    let video = path.clone();
    let (audio, separate_microphone) = tauri::async_runtime::spawn_blocking(move || {
        let sources = audio_sources(&video, ffmpeg.as_deref());
        let separate = kept_sound_in(&video, &sources).is_some();
        (
            sources.into_iter().map(|source| source.kind).collect(),
            separate,
        )
    })
    .await
    .map_err(|err| format!("could not read the recording's sound: {err}"))?;
    Ok(RecordingInfo {
        remove_noise: sidecar_remove_noise(&path),
        path,
        file_name,
        source,
        recordings_folder,
        edits,
        fps,
        cursor,
        audio,
        separate_microphone,
    })
}

#[tauri::command]
#[specta::specta]
pub fn recording_save_edits(
    edits: Value,
    window: WebviewWindow,
    state: State<'_, RecordingEditorState>,
) -> Result<(), String> {
    let recording = state.recording_for(window.label())?;
    state.remember_sources(window.label(), &recording.path, &edits);
    write_edits(&recording.path, &edits)
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename = "RecordingClipSource", rename_all = "camelCase")]
pub struct RecordingSource {
    pub path: PathBuf,
    pub file_name: String,
    pub source: String,
    pub fps: u32,
    pub cursor: Option<CursorPath>,
    pub has_audio: bool,
    pub audio: Vec<AudioKind>,
    pub remove_noise: bool,
    pub separate_microphone: bool,
}

fn is_source(source: &str) -> bool {
    let file = match source.split_once('/') {
        Some((month, file)) if is_month_folder(month.as_ref()) => file,
        Some(_) => return false,
        None => source,
    };
    !(file.contains(['/', '\\', '\0']) || cfg!(windows) && file.contains(':'))
        && Path::new(file).file_name() == Some(file.as_ref())
        && is_mp4(Path::new(file))
}

fn source_file(recordings: &Path, source: &str) -> Result<PathBuf, String> {
    if is_source(source)
        && let Some(path) = allowed_video(recordings, &recordings.join(source))
    {
        return Ok(path);
    }
    Err(format!(
        "{source} is not a recording in the recordings folder"
    ))
}

fn named_recordings_root(original: &Path) -> Option<&Path> {
    let parent = original.parent()?;
    let root = if parent.file_name().is_some_and(is_month_folder) {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    };
    root.file_name()
        .filter(|name| name.eq_ignore_ascii_case(RECORDINGS_DIR))
        .map(|_| root)
}

#[tauri::command]
#[specta::specta]
pub async fn recording_source(
    file_name: String,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, RecordingEditorState>,
) -> Result<RecordingSource, String> {
    let path = state.source_for(window.label(), &file_name)?;
    load_source(&app, path, file_name).await
}

#[tauri::command]
#[specta::specta]
pub async fn recording_pick_source(
    path: PathBuf,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, RecordingEditorState>,
) -> Result<RecordingSource, String> {
    let original = state.recording_for(window.label())?;
    let RecordingFile { path, source, .. } =
        recording_reference(&original.recordings_folder, &path)
            .ok_or_else(|| "Only recordings in the recordings folder can be added.".to_owned())?;
    load_source(&app, path, source).await
}

async fn load_source(
    app: &AppHandle,
    path: PathBuf,
    source: String,
) -> Result<RecordingSource, String> {
    let ffmpeg = ffmpeg::ready(app).map(|ready| ready.path);
    tauri::async_runtime::spawn_blocking(move || {
        let has_audio = ffmpeg
            .as_deref()
            .is_none_or(|ffmpeg| ffmpeg::probe_file(ffmpeg, &path).audio);
        let audio = audio_sources(&path, ffmpeg.as_deref())
            .into_iter()
            .map(|source| source.kind)
            .collect();
        RecordingSource {
            fps: recording_fps(&path),
            cursor: CursorPath::load(&path),
            file_name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            source,
            has_audio,
            audio,
            remove_noise: sidecar_remove_noise(&path),
            separate_microphone: kept_sound(&path).is_some(),
            path,
        }
    })
    .await
    .map_err(|err| format!("could not read the recording: {err}"))
}

pub fn allowed_video(recordings: &Path, requested: &Path) -> Option<PathBuf> {
    recording_reference(recordings, requested).map(|recording| recording.path)
}

fn is_mp4(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
}

fn recording_reference(recordings: &Path, requested: &Path) -> Option<RecordingFile> {
    if !is_mp4(requested) {
        return None;
    }
    let root = fs::canonicalize(recordings).ok()?;
    let file = fs::canonicalize(requested).ok()?;
    let mut relative = file.strip_prefix(&root).ok()?.components();
    let Some(Component::Normal(first)) = relative.next() else {
        return None;
    };
    let reference = match relative.next() {
        None => first.to_str()?.to_owned(),
        Some(Component::Normal(name)) if is_month_folder(first) && relative.next().is_none() => {
            format!("{}/{}", first.to_str()?, name.to_str()?)
        }
        _ => return None,
    };
    (is_source(&reference) && file.is_file()).then_some(RecordingFile {
        path: file,
        source: reference,
        recordings_folder: root,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsatisfiable;

pub fn parse_range(header: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, Unsatisfiable> {
    let Some(header) = header else {
        return Ok(None);
    };
    let spec = header.trim().strip_prefix("bytes=").ok_or(Unsatisfiable)?;
    let spec = spec.split(',').next().unwrap_or("").trim();
    let (start, end) = spec.split_once('-').ok_or(Unsatisfiable)?;
    let (start, end) = (start.trim(), end.trim());
    if len == 0 {
        return Err(Unsatisfiable);
    }
    let last = len - 1;
    let (from, to) = if start.is_empty() {
        let suffix: u64 = end.parse().map_err(|_| Unsatisfiable)?;
        if suffix == 0 {
            return Err(Unsatisfiable);
        }
        (len.saturating_sub(suffix), last)
    } else {
        let from: u64 = start.parse().map_err(|_| Unsatisfiable)?;
        let to = if end.is_empty() {
            from.saturating_add(MAX_CHUNK - 1)
        } else {
            end.parse().map_err(|_| Unsatisfiable)?
        };
        (from, to.min(last))
    };
    if from > last || from > to {
        return Err(Unsatisfiable);
    }
    Ok(Some((from, to)))
}

fn read_span(path: &Path, from: u64, to: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = vec![0; (to - from + 1) as usize];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn plain(status: StatusCode, message: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(message.as_bytes().to_vec())
        .unwrap_or_default()
}

pub fn video_response(path: &Path, range: Option<&str>) -> Response<Vec<u8>> {
    let len = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(_) => return plain(StatusCode::NOT_FOUND, "no such recording"),
    };
    let span = match parse_range(range, len) {
        Ok(Some(span)) => Some(span),
        Ok(None) if len > MAX_CHUNK => Some((0, MAX_CHUNK - 1)),
        Ok(None) => None,
        Err(Unsatisfiable) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Vec::new())
                .unwrap_or_default();
        }
    };
    let (from, to) = span.unwrap_or((0, len.saturating_sub(1)));
    let bytes = if len == 0 {
        Ok(Vec::new())
    } else {
        read_span(path, from, to)
    };
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(err) => {
            return plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("could not read the recording: {err}"),
            );
        }
    };
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Range, Content-Length, Accept-Ranges",
        );
    let builder = match span {
        Some((from, to)) => builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{len}")),
        None => builder.status(StatusCode::OK),
    };
    builder.body(bytes).unwrap_or_default()
}

pub fn requested_path(uri_path: &str) -> Option<PathBuf> {
    let encoded = uri_path.strip_prefix('/').unwrap_or(uri_path);
    percent_decode(encoded)
        .ok()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub fn serve_video(app: &AppHandle, label: &str, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    if request.method() == tauri::http::Method::OPTIONS {
        return preflight();
    }
    let original = app
        .try_state::<RecordingEditorState>()
        .and_then(|state| state.recording_for(label).ok());
    let allowed = original.zip(requested_path(request.uri().path()));
    let Some(path) =
        allowed.and_then(|(original, path)| allowed_video(&original.recordings_folder, &path))
    else {
        return plain(StatusCode::FORBIDDEN, "not a recording");
    };
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    video_response(&path, range)
}

pub fn preflight() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
        .body(Vec::new())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportClip {
    pub source: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub source_width: u32,
    pub source_height: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub zooms: Vec<Zoom>,
}

impl ExportClip {
    pub fn check(&self, (video_width, video_height): (u32, u32)) -> Result<(), String> {
        if self.width == 0
            || self.height == 0
            || self.x.saturating_add(self.width) > video_width
            || self.y.saturating_add(self.height) > video_height
        {
            return Err(format!("{} does not fit inside the video", self.source));
        }
        if self.end_ms <= self.start_ms {
            return Err(format!(
                "{} has an empty or backwards time range",
                self.source
            ));
        }
        let fits = |side: u32| (1..=MAX_SOURCE_SIDE).contains(&side);
        if !fits(self.source_width) || !fits(self.source_height) {
            return Err(format!("the export needs the size of {}", self.source));
        }
        self.zooms.iter().try_for_each(Zoom::check)
    }

    pub fn decode_size(&self) -> (u32, u32) {
        if self.zooms.is_empty() {
            return (self.width, self.height);
        }
        let (source_w, source_h) = (f64::from(self.source_width), f64::from(self.source_height));
        let needed = (f64::from(self.width) / source_w).max(f64::from(self.height) / source_h)
            * zoom::max_scale(&self.zooms);
        let factor = needed.min(1.0);
        let side = |source: f64| ((source * factor).round() as u32).max(1);
        (side(source_w), side(source_h))
    }

    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportGap {
    pub gap_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ExportEntry {
    Gap(ExportGap),
    Clip(ExportClip),
}

impl From<ExportClip> for ExportEntry {
    fn from(clip: ExportClip) -> Self {
        Self::Clip(clip)
    }
}

impl ExportEntry {
    pub fn clip(&self) -> Option<&ExportClip> {
        match self {
            Self::Clip(clip) => Some(clip),
            Self::Gap(_) => None,
        }
    }

    pub fn check(&self, video: (u32, u32)) -> Result<(), String> {
        match self {
            Self::Clip(clip) => clip.check(video),
            Self::Gap(gap) if gap.gap_ms == 0 => Err("a gap is too short to export".to_owned()),
            Self::Gap(_) => Ok(()),
        }
    }

    pub fn duration_ms(&self) -> u64 {
        match self {
            Self::Clip(clip) => clip.duration_ms(),
            Self::Gap(gap) => gap.gap_ms,
        }
    }
}

fn frames_until(ms: u64, fps: u32) -> u64 {
    u64::try_from((u128::from(ms) * u128::from(fps)).div_ceil(1000)).unwrap_or(u64::MAX)
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlan {
    pub clips: Vec<ExportEntry>,
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    pub video_width: u32,
    pub video_height: u32,
    pub backdrop_bytes: usize,
    #[serde(default)]
    pub remove_noise: bool,
    #[serde(default)]
    pub overlays: Vec<ExportOverlay>,
    #[serde(default)]
    pub audio: Option<Vec<ExportAudio>>,
    #[serde(default)]
    pub format: ExportFormat,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Mp4,
    Gif,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOverlay {
    pub start_ms: u64,
    pub end_ms: u64,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

impl ExportOverlay {
    fn check(&self, (width, height): (u32, u32)) -> Result<(), String> {
        if self.start_ms >= self.end_ms {
            return Err("an overlay must end after it starts".to_owned());
        }
        if self.width == 0
            || self.height == 0
            || self.bytes == 0
            || self.x.saturating_add(self.width) > width
            || self.y.saturating_add(self.height) > height
        {
            return Err("an overlay does not fit inside the export".to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlayImage {
    pub start_ms: u64,
    pub end_ms: u64,
    pub x: u32,
    pub y: u32,
    pub png: Vec<u8>,
    pub image: Option<RgbaImage>,
}

impl OverlayImage {
    fn shows_at(&self, ms: u64) -> bool {
        (self.start_ms..self.end_ms).contains(&ms)
    }

    fn decoded(&mut self) -> Result<&RgbaImage, String> {
        match &mut self.image {
            Some(image) => Ok(image),
            empty => Ok(empty.insert(decode_png(&self.png, "overlay")?)),
        }
    }

    fn draw(image: &RgbaImage, x: u32, y: u32, frame: &mut RgbaImage) {
        let (left, top) = (x, y);
        let (frame_width, frame_height) = frame.dimensions();
        for (col, row, pixel) in image.enumerate_pixels() {
            let (x, y) = (left + col, top + row);
            if x >= frame_width || y >= frame_height {
                continue;
            }
            let alpha = u32::from(pixel.0[3]);
            if alpha == 0 {
                continue;
            }
            let under = frame.get_pixel_mut(x, y);
            for channel in 0..3 {
                let below = u32::from(under.0[channel]);
                let over = u32::from(pixel.0[channel]);
                under.0[channel] = ((over * alpha + below * (255 - alpha) + 127) / 255) as u8;
            }
            let below = u32::from(under.0[3]);
            under.0[3] = (alpha + (below * (255 - alpha) + 127) / 255) as u8;
        }
    }
}

fn draw_overlays(
    frame: &mut RgbaImage,
    overlays: &mut [OverlayImage],
    ms: u64,
) -> Result<(), String> {
    for overlay in overlays.iter_mut() {
        if ms >= overlay.end_ms {
            overlay.image = None;
        } else if overlay.shows_at(ms) {
            let (x, y) = (overlay.x, overlay.y);
            OverlayImage::draw(overlay.decoded()?, x, y, frame);
        }
    }
    Ok(())
}

fn frame_ms(index: u64, fps: u32) -> u64 {
    index * 1000 / u64::from(fps.max(1))
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportAudio {
    pub source: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub at_ms: u64,
    #[serde(default = "full_gain")]
    pub gain: f32,
}

fn full_gain() -> f32 {
    1.0
}

impl ExportPlan {
    pub fn check(&self) -> Result<(), String> {
        let even = |side: u32| side >= 2 && side.is_multiple_of(2) && side <= MAX_EXPORT_SIDE;
        if !even(self.width) || !even(self.height) {
            return Err(format!(
                "the export size {}×{} is not an even size up to {MAX_EXPORT_SIDE}",
                self.width, self.height
            ));
        }
        if self.video_width == 0
            || self.video_height == 0
            || self.x.saturating_add(self.video_width) > self.width
            || self.y.saturating_add(self.video_height) > self.height
        {
            return Err("the video does not fit inside the export".to_owned());
        }
        if !self.clips.iter().any(|entry| entry.clip().is_some()) {
            return Err("there is nothing to export".to_owned());
        }
        self.overlays
            .iter()
            .try_for_each(|overlay| overlay.check((self.width, self.height)))?;
        self.clips
            .iter()
            .try_for_each(|entry| entry.check((self.video_width, self.video_height)))?;
        self.clips
            .iter()
            .try_fold(0u64, |ms, entry| ms.checked_add(entry.duration_ms()))
            .ok_or("the export duration is too long")?;
        if self
            .audio
            .iter()
            .flatten()
            .any(|clip| clip.end_ms <= clip.start_ms)
        {
            return Err("an audio clip has an empty or backwards time range".to_owned());
        }
        if self
            .audio
            .iter()
            .flatten()
            .any(|clip| !(0.0..=1.0).contains(&clip.gain))
        {
            return Err("an audio clip's volume must be from 0 to 1".to_owned());
        }
        if self.format == ExportFormat::Gif && self.duration_ms() > MAX_GIF_MS {
            return Err(format!(
                "a GIF can be up to {} seconds long",
                MAX_GIF_MS / 1000
            ));
        }
        Ok(())
    }

    fn keep_audible_placements(&mut self) {
        let end_ms = self.duration_ms();
        if let Some(audio) = &mut self.audio {
            audio.retain(|clip| clip.at_ms < end_ms);
        }
    }

    pub fn frames(&self, fps: u32) -> u64 {
        frames_until(self.duration_ms(), fps)
    }

    pub fn duration_ms(&self) -> u64 {
        self.clips.iter().map(ExportEntry::duration_ms).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportStage {
    Frames,
    Sound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExportProgress {
    pub stage: ExportStage,
    pub done: u64,
    pub total: u64,
}

const GIF_FPS: u32 = 10;
const MAX_GIF_MS: u64 = 60_000;
const PROGRESS_EVERY: Duration = Duration::from_millis(500);

struct Reporter<F> {
    progress: F,
    last: Option<(ExportStage, u64, Instant)>,
}

impl<F: FnMut(ExportProgress)> Reporter<F> {
    fn new(progress: F) -> Self {
        Self {
            progress,
            last: None,
        }
    }

    fn report(&mut self, stage: ExportStage, done: u64, total: u64) {
        let percent = (done * 100).checked_div(total).unwrap_or(100);
        let now = Instant::now();
        let known = self.last.is_some_and(|(was, shown, at)| {
            was == stage && shown == percent && now.duration_since(at) < PROGRESS_EVERY
        });
        if known {
            return;
        }
        self.last = Some((stage, percent, now));
        (self.progress)(ExportProgress {
            stage,
            done: done.min(total),
            total,
        });
    }
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

const TICKS_PER_FRAME: u128 = 1_000_000;
const SEEK_MARGIN_MS: u64 = 1000;

fn decode_args(
    source: &ClipSource,
    clip: &ExportClip,
    fps: u32,
    first_sample_tick: u128,
    count: u64,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-xerror",
        "-copyts",
        "-start_at_zero",
        "-ss",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let ticks_per_second = u128::from(fps) * TICKS_PER_FRAME;
    let first_ms = (first_sample_tick / (ticks_per_second / 1000)) as u64;
    args.push(seconds(first_ms.saturating_sub(SEEK_MARGIN_MS)).into());
    args.push("-noaccurate_seek".into());
    args.push("-i".into());
    args.push(source.path.as_os_str().to_owned());
    let mut push = |arg: &str| args.push(OsString::from(arg));
    push("-frames:v");
    push(&count.to_string());
    for arg in ["-map", "0:v:0", "-an", "-vf"] {
        push(arg);
    }
    let (width, height) = clip.decode_size();
    let hold = if source.cut_short {
        ""
    } else {
        "tpad=stop=-1:stop_mode=clone,"
    };
    let matrix = if source.untagged_hd {
        ":in_color_matrix=bt709"
    } else {
        ""
    };
    push(&format!(
        "settb=1/{ticks_per_second},setpts=PTS-{first_sample_tick},{hold}fps={fps}:start_time=0:round=up,scale={width}:{height}:flags=bicubic{matrix},format=rgba"
    ));
    for arg in ["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"] {
        push(arg);
    }
    args
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundFrom<'a> {
    Silence,
    Video(&'a Path),
    Kept {
        kept: &'a KeptSound,
        noise_model: Option<&'a Path>,
    },
}

pub struct ClipSound<'a> {
    pub start_ms: u64,
    pub end_ms: u64,
    pub gain: f32,
    pub from: SoundFrom<'a>,
}

impl<'a> ClipSound<'a> {
    pub fn of(entry: &ExportEntry, from: SoundFrom<'a>) -> Self {
        match entry {
            ExportEntry::Clip(clip) => Self {
                start_ms: clip.start_ms,
                end_ms: clip.end_ms,
                gain: 1.0,
                from,
            },
            ExportEntry::Gap(gap) => Self {
                start_ms: 0,
                end_ms: gap.gap_ms,
                gain: 1.0,
                from: SoundFrom::Silence,
            },
        }
    }

    fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

fn sound_from<'a>(
    source: Option<&'a ClipSource>,
    remove_noise: bool,
    noise_model: Option<&'a Path>,
) -> Result<SoundFrom<'a>, String> {
    let Some(source) = source.filter(|source| source.has_audio) else {
        return Ok(SoundFrom::Silence);
    };
    match &source.kept {
        Some(kept) if source.remove_noise != remove_noise => {
            if remove_noise && noise_model.is_none() {
                return Err(NO_NOISE_MODEL.to_owned());
            }
            Ok(SoundFrom::Kept {
                kept,
                noise_model: noise_model.filter(|_| remove_noise),
            })
        }
        _ => Ok(SoundFrom::Video(&source.path)),
    }
}

pub(crate) const NO_NOISE_MODEL: &str = "the background noise model is missing from this install of \
     Grab-it; reinstall it, or turn off Remove background noise";

pub fn clip_sound_file<'a>(clip: &ClipSound<'a>) -> Option<&'a Path> {
    match clip.from {
        SoundFrom::Silence => None,
        SoundFrom::Video(file) => Some(file),
        SoundFrom::Kept { kept, .. } => Some(kept.file.as_path()),
    }
}

const STEREO: &str = "aformat=sample_fmts=fltp:channel_layouts=mono|stereo,\
     pan=stereo|FL<FL+FC|FR<FR+FC";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtSoundEnd {
    Silence,
    Stop,
}

pub fn push_clip_sound(
    filters: &mut Vec<String>,
    clip: &ClipSound<'_>,
    input: Option<usize>,
    index: usize,
    at_end: AtSoundEnd,
) {
    match input {
        Some(inputs) => {
            let start = seconds(clip.start_ms);
            let trim = |stream: usize| {
                format!(
                    "[{inputs}:a:{stream}]atrim=start={start}:end={},asetpts=PTS-{start}/TB,",
                    seconds(clip.end_ms),
                )
            };
            let sound = match clip.from {
                SoundFrom::Kept { kept, noise_model } => {
                    let denoise = noise_model
                        .map(|model| format!("{},", ffmpeg::noise_filter(model)))
                        .unwrap_or_default();
                    if kept.system {
                        filters.push(format!(
                            "{}{denoise}{}[m{index}]",
                            trim(0),
                            ffmpeg::MIX_FORMAT
                        ));
                        filters.push(format!("{}{}[s{index}]", trim(1), ffmpeg::MIX_FORMAT));
                        format!("[m{index}][s{index}]{},", ffmpeg::mix(2))
                    } else {
                        format!("{}{denoise}", trim(0))
                    }
                }
                _ => trim(0),
            };
            let volume = if clip.gain == 1.0 {
                String::new()
            } else {
                format!("volume={},", clip.gain)
            };
            let fill = match at_end {
                AtSoundEnd::Silence => "apad,",
                AtSoundEnd::Stop => "",
            };
            filters.push(format!(
                "{sound}aresample=48000:first_pts=0,{STEREO},{volume}\
                 {fill}atrim=duration={}[a{index}]",
                seconds(clip.duration_ms())
            ));
        }
        None => filters.push(format!(
            "anullsrc=r=48000:cl=stereo,atrim=duration={},\
             aformat=sample_fmts=fltp:channel_layouts=stereo[a{index}]",
            seconds(clip.duration_ms())
        )),
    }
}

pub struct PlacedSound<'a> {
    pub at_ms: u64,
    pub sound: ClipSound<'a>,
}

impl PlacedSound<'_> {
    fn is_heard(&self) -> bool {
        self.sound.gain > 0.0 && !matches!(self.sound.from, SoundFrom::Silence)
    }
}

const SAMPLES_PER_MS: u64 = 48;
const SAMPLE_BYTES: usize = 8;
const BLOCK_SAMPLES: u64 = 4800;

pub fn clip_sound_args(clip: &ClipSound<'_>, at_end: AtSoundEnd) -> Option<Vec<OsString>> {
    let file = clip_sound_file(clip)?;
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let seek_ms = clip.start_ms.saturating_sub(SEEK_MARGIN_MS);
    if seek_ms > 0 {
        args.push("-ss".into());
        args.push(seconds(seek_ms).into());
    }
    args.push("-i".into());
    args.push(file.as_os_str().to_owned());
    let mut filters = Vec::new();
    let after_seek = ClipSound {
        start_ms: clip.start_ms - seek_ms,
        end_ms: clip.end_ms - seek_ms,
        gain: clip.gain,
        from: clip.from,
    };
    push_clip_sound(&mut filters, &after_seek, Some(0), 0, at_end);
    args.push("-filter_complex".into());
    args.push(filters.join(";").into());
    for arg in ["-map", "[a0]", "-c:a", "pcm_f32le", "-f", "f32le", "pipe:1"] {
        args.push(arg.into());
    }
    Some(args)
}

pub fn mux_sound_args(video: &Path, output: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-y", "-i"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.push(video.as_os_str().to_owned());
    for arg in [
        "-f",
        "f32le",
        "-ar",
        "48000",
        "-ac",
        "2",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-c:v",
        "copy",
        "-c:a",
        "aac",
        "-b:a",
        ffmpeg::AUDIO_BITRATE,
        "-movflags",
        "+faststart",
    ] {
        args.push(arg.into());
    }
    args.push(output.as_os_str().to_owned());
    args
}

#[derive(Default)]
struct Decoders {
    running: Vec<(usize, Child)>,
    stopped: bool,
}

impl Decoders {
    fn stop(&mut self) {
        self.stopped = true;
        for (_, child) in &mut self.running {
            let _ = child.kill();
        }
    }
}

impl Drop for Decoders {
    fn drop(&mut self) {
        self.stop();
        for (_, child) in &mut self.running {
            let _ = child.wait();
        }
    }
}

fn held(decoders: &Mutex<Decoders>) -> MutexGuard<'_, Decoders> {
    decoders
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

enum SoundError {
    Read(String),
    Write(io::Error),
}

struct PlayingSound {
    index: usize,
    at: u64,
    end: u64,
    stdout: ChildStdout,
    said: thread::JoinHandle<String>,
    at_end: AtSoundEnd,
}

impl PlayingSound {
    fn start(
        ffmpeg_path: &Path,
        index: usize,
        placed: &PlacedSound<'_>,
        decoders: &Mutex<Decoders>,
    ) -> Result<Option<Self>, String> {
        let Some(file) = clip_sound_file(&placed.sound) else {
            return Ok(None);
        };
        let at_end = if is_cut_short(file) {
            AtSoundEnd::Stop
        } else {
            AtSoundEnd::Silence
        };
        let Some(args) = clip_sound_args(&placed.sound, at_end) else {
            return Ok(None);
        };
        let mut decoders = held(decoders);
        if decoders.stopped {
            return Err("the sound was stopped".to_owned());
        }
        let mut child = ffmpeg::command(ffmpeg_path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("could not start ffmpeg: {err}"))?;
        let stdout = child.stdout.take();
        let said = ffmpeg::text_of(child.stderr.take());
        decoders.running.push((index, child));
        let at = placed.at_ms * SAMPLES_PER_MS;
        Ok(Some(Self {
            index,
            at,
            end: at + placed.sound.duration_ms() * SAMPLES_PER_MS,
            stdout: stdout.ok_or("ffmpeg gave no sound")?,
            said,
            at_end,
        }))
    }

    fn add_to(&mut self, mix: &mut [f32], bytes: &mut Vec<u8>) -> io::Result<bool> {
        bytes.clear();
        let wanted = mix.len() * 4;
        (&mut self.stdout).take(wanted as u64).read_to_end(bytes)?;
        for (sum, sample) in mix.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *sum += f32::from_le_bytes(*sample);
        }
        Ok(bytes.len() == wanted)
    }

    fn finish(self, ended_early: bool, decoders: &Mutex<Decoders>) -> Result<(), String> {
        let child = {
            let mut decoders = held(decoders);
            let at = decoders
                .running
                .iter()
                .position(|(index, _)| *index == self.index);
            at.map(|at| decoders.running.swap_remove(at).1)
        };
        drop(self.stdout);
        let Some(mut child) = child else {
            return Ok(());
        };
        if !ended_early {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        let status = ffmpeg::wait_for(&mut child, Duration::from_secs(10));
        let said = self.said.join().unwrap_or_default();
        match status {
            Some(status) if status.success() && self.at_end == AtSoundEnd::Stop => {
                Err("the recording is damaged and its sound ends too early".to_owned())
            }
            Some(status) if status.success() => Ok(()),
            _ => Err(ffmpeg::last_line(&said).unwrap_or("it stopped").to_owned()),
        }
    }
}

fn mix_sounds(
    ffmpeg_path: &Path,
    sounds: &[PlacedSound<'_>],
    duration_ms: u64,
    decoders: &Mutex<Decoders>,
    mut write: impl FnMut(&[u8]) -> io::Result<()>,
) -> Result<(), SoundError> {
    let mut waiting: Vec<(usize, &PlacedSound<'_>)> = sounds.iter().enumerate().collect();
    waiting.sort_by_key(|(_, placed)| std::cmp::Reverse(placed.at_ms));
    let total = duration_ms * SAMPLES_PER_MS;
    let mut playing: Vec<PlayingSound> = Vec::new();
    let mut mix = Vec::new();
    let mut heard = Vec::new();
    let mut block = Vec::new();
    let mut from = 0;
    while from < total {
        let to = total.min(from + BLOCK_SAMPLES);
        while let Some((index, placed)) =
            waiting.pop_if(|(_, placed)| placed.at_ms * SAMPLES_PER_MS < to)
        {
            let started = PlayingSound::start(ffmpeg_path, index, placed, decoders);
            playing.extend(started.map_err(SoundError::Read)?);
        }
        mix.clear();
        mix.resize((to - from) as usize * SAMPLE_BYTES / 4, 0f32);
        let mut still_playing = Vec::with_capacity(playing.len());
        for mut sound in playing {
            let start = (sound.at.max(from) - from) as usize * SAMPLE_BYTES / 4;
            let end = (sound.end.min(to) - from) as usize * SAMPLE_BYTES / 4;
            let whole = sound
                .add_to(&mut mix[start..end], &mut heard)
                .map_err(|err| SoundError::Read(err.to_string()))?;
            if whole && sound.end > to {
                still_playing.push(sound);
            } else {
                sound.finish(!whole, decoders).map_err(SoundError::Read)?;
            }
        }
        playing = still_playing;
        block.clear();
        block.extend(mix.iter().flat_map(|sample| sample.to_le_bytes()));
        write(&block).map_err(SoundError::Write)?;
        from = to;
    }
    Ok(())
}

fn add_sound(
    ffmpeg_path: &Path,
    video: &Path,
    sounds: &[PlacedSound<'_>],
    duration_ms: u64,
    output: &Path,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    let total = (duration_ms * SAMPLES_PER_MS).div_ceil(BLOCK_SAMPLES);
    let mut muxer = ffmpeg::command(ffmpeg_path)
        .args(mux_sound_args(video, output))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("could not start ffmpeg: {err}"))?;
    let said = ffmpeg::text_of(muxer.stderr.take());
    let stdin = muxer.stdin.take();
    let decoders = Mutex::new(Decoders::default());
    let blocks = AtomicU64::new(0);
    let mut stalled = false;
    let mixed = thread::scope(|scope| {
        let mixing = scope.spawn(|| {
            let mut stdin = stdin;
            mix_sounds(ffmpeg_path, sounds, duration_ms, &decoders, |block| {
                blocks.fetch_add(1, Ordering::Relaxed);
                match stdin.as_mut() {
                    Some(stdin) => stdin.write_all(block),
                    None => Err(io::ErrorKind::BrokenPipe.into()),
                }
            })
        });
        let mut moved = (0, Instant::now());
        while !mixing.is_finished() {
            let done = blocks.load(Ordering::Relaxed);
            if done != moved.0 {
                moved = (done, Instant::now());
                progress(done, total);
            }
            stalled = moved.1.elapsed() >= MIX_STALL_TIMEOUT;
            if stalled || cancelled.load(Ordering::Relaxed) {
                held(&decoders).stop();
                let _ = muxer.kill();
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        mixing
            .join()
            .unwrap_or_else(|_| Err(SoundError::Read("mixing it failed".to_owned())))
    });
    if matches!(mixed, Err(SoundError::Read(_))) {
        let _ = muxer.kill();
    }
    let limit = ffmpeg::Limit::Stalled;
    let status = limit.wait(&mut muxer, output, || cancelled.load(Ordering::Relaxed));
    let said = said.join().unwrap_or_default();
    if stalled || status.is_none() {
        return Err(limit.exceeded());
    }
    match (mixed, status) {
        (Err(SoundError::Read(reason)), _) => Err(reason),
        (Ok(()), Some(status)) if status.success() => Ok(()),
        (Err(SoundError::Write(err)), _) => {
            Err(ffmpeg::last_line(&said).map_or_else(|| err.to_string(), str::to_owned))
        }
        _ => Err(ffmpeg::last_line(&said).unwrap_or("it stopped").to_owned()),
    }
}

pub fn place_in_box(frame: &[u8], clip: &ExportClip, boxed: &mut [u8], video_width: u32) {
    let (bw, cw) = (video_width as usize, clip.width as usize);
    let (cx, cy) = (clip.x as usize, clip.y as usize);
    for row in 0..clip.height as usize {
        let src = row * cw * 4;
        let dst = ((cy + row) * bw + cx) * 4;
        boxed[dst..dst + cw * 4].copy_from_slice(&frame[src..src + cw * 4]);
    }
}

fn black(width: u32, height: u32) -> Vec<u8> {
    [0u8, 0, 0, 255].repeat(width as usize * height as usize)
}

const ROWS_PER_JOB: usize = 16;

pub struct Composer {
    backdrop: RgbaImage,
    mask: Vec<u8>,
    solid: Vec<(usize, usize)>,
    plan: ExportPlan,
}

fn solid_run(mask: &[u8]) -> (usize, usize) {
    let is_solid = |&alpha: &u8| alpha == 255;
    let start = mask.iter().position(is_solid).unwrap_or(mask.len());
    let length = mask[start..].iter().take_while(|alpha| is_solid(alpha));
    (start, start + length.count())
}

fn blend_through(mask: &[u8], over: &[u8], under: &mut [u8]) {
    let pixels = under.as_chunks_mut::<4>().0.iter_mut();
    for ((below, above), &alpha) in pixels.zip(over.as_chunks::<4>().0).zip(mask) {
        if alpha == 0 {
            continue;
        }
        let alpha = u32::from(alpha);
        for channel in 0..3 {
            let (above, under) = (u32::from(above[channel]), u32::from(below[channel]));
            below[channel] = ((above * alpha + under * (255 - alpha) + 127) / 255) as u8;
        }
        below[3] = 255;
    }
}

impl Composer {
    pub fn new(backdrop: RgbaImage, mask: &RgbaImage, plan: &ExportPlan) -> Result<Self, String> {
        let size = (plan.width, plan.height);
        if backdrop.dimensions() != size || mask.dimensions() != size {
            return Err(format!(
                "the backdrop and mask must be {}×{}",
                plan.width, plan.height
            ));
        }
        let (x, y) = (plan.x as usize, plan.y as usize);
        let (width, rows) = (plan.video_width as usize, plan.video_height as usize);
        let mask: Vec<u8> = mask
            .rows()
            .skip(y)
            .take(rows)
            .flat_map(|row| row.skip(x).take(width).map(|pixel| pixel.0[3]))
            .collect();
        Ok(Self {
            backdrop,
            solid: mask.chunks_exact(width).map(solid_run).collect(),
            mask,
            plan: plan.clone(),
        })
    }

    pub fn compose_into(&self, frame: &[u8], out: &mut RgbaImage) {
        let line = self.plan.width as usize * 4;
        let (left, top) = (self.plan.x as usize * 4, self.plan.y as usize);
        let video_width = self.plan.video_width as usize;
        let pixels: &mut [u8] = out;
        pixels
            .par_chunks_mut(line * ROWS_PER_JOB)
            .zip(self.backdrop.par_chunks(line * ROWS_PER_JOB))
            .enumerate()
            .for_each(|(job, (lines, unders))| {
                let rows = lines.chunks_exact_mut(line).zip(unders.chunks_exact(line));
                for (at, (out, under)) in rows.enumerate() {
                    let row = (job * ROWS_PER_JOB + at).wrapping_sub(top);
                    let Some(&(start, end)) = self.solid.get(row) else {
                        out.copy_from_slice(under);
                        continue;
                    };
                    let over = &frame[row * video_width * 4..(row + 1) * video_width * 4];
                    let mask = &self.mask[row * video_width..(row + 1) * video_width];
                    let (from, to) = (left + start * 4, left + end * 4);
                    out[..from].copy_from_slice(&under[..from]);
                    out[from..to].copy_from_slice(&over[start * 4..end * 4]);
                    out[to..].copy_from_slice(&under[to..]);
                    blend_through(&mask[..start], over, &mut out[left..from]);
                    blend_through(&mask[end..], &over[end * 4..], &mut out[to..]);
                }
            });
    }
}

fn decode_png(bytes: &[u8], what: &str) -> Result<RgbaImage, String> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map(|image| image.into_rgba8())
        .map_err(|err| format!("could not read the {what}: {err}"))
}

fn png_size(bytes: &[u8]) -> Result<(u32, u32), String> {
    image::ImageReader::with_format(io::Cursor::new(bytes), image::ImageFormat::Png)
        .into_dimensions()
        .map_err(|err| format!("could not read the overlay: {err}"))
}

type ExportBody = (Option<(RgbaImage, RgbaImage)>, Vec<OverlayImage>);

fn read_body(body: &[u8], plan: &ExportPlan) -> Result<ExportBody, String> {
    let overlay_bytes = plan
        .overlays
        .iter()
        .try_fold(0usize, |total, overlay| total.checked_add(overlay.bytes))
        .filter(|&total| total <= body.len())
        .ok_or("the export is missing its overlays")?;
    let (layers, mut rest) = body.split_at(body.len() - overlay_bytes);
    let layers = backdrop_and_mask(layers, plan)?;
    let overlays = plan
        .overlays
        .iter()
        .map(|overlay| {
            let (png, next) = rest.split_at(overlay.bytes);
            rest = next;
            if png_size(png)? != (overlay.width, overlay.height) {
                return Err(format!(
                    "an overlay must be {}×{}",
                    overlay.width, overlay.height
                ));
            }
            Ok(OverlayImage {
                start_ms: overlay.start_ms,
                end_ms: overlay.end_ms,
                x: overlay.x,
                y: overlay.y,
                png: png.to_vec(),
                image: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((layers, overlays))
}

fn backdrop_and_mask(
    body: &[u8],
    plan: &ExportPlan,
) -> Result<Option<(RgbaImage, RgbaImage)>, String> {
    if plan.backdrop_bytes == 0 {
        if !body.is_empty() {
            return Err("the export has a mask without a backdrop".to_owned());
        }
        return Ok(None);
    }
    if plan.backdrop_bytes >= body.len() {
        return Err("the export is missing its mask".to_owned());
    }
    let (backdrop, mask) = body.split_at(plan.backdrop_bytes);
    Ok(Some((
        decode_png(backdrop, "backdrop")?,
        decode_png(mask, "mask")?,
    )))
}

#[derive(Default)]
struct ClipSource {
    path: PathBuf,
    cursor: Option<CursorPath>,
    has_audio: bool,
    remove_noise: bool,
    kept: Option<KeptSound>,
    cut_short: bool,
    untagged_hd: bool,
}

struct ExportJob<'a> {
    output: &'a Path,
    plan: ExportPlan,
    sources: Vec<Option<ClipSource>>,
    audio_sources: Vec<ClipSource>,
    layers: Option<(RgbaImage, RgbaImage)>,
    overlays: Vec<OverlayImage>,
    fps: u32,
    bits_per_pixel: f64,
    noise_model: Option<PathBuf>,
}

#[allow(clippy::too_many_arguments)]
fn decode_clip(
    ffmpeg_path: &Path,
    source: &ClipSource,
    clip: &ExportClip,
    fps: u32,
    first_sample_tick: u128,
    count: u64,
    cancelled: &AtomicBool,
    frame: impl FnMut(&[u8], u64) -> Result<(), String>,
) -> Result<u64, String> {
    let mut decoder = ffmpeg::command(ffmpeg_path)
        .args(decode_args(source, clip, fps, first_sample_tick, count))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("could not start ffmpeg: {err}"))?;
    let said = ffmpeg::text_of(decoder.stderr.take());
    let stdout = decoder.stdout.take().ok_or("ffmpeg gave no frames")?;
    let (width, height) = clip.decode_size();
    let frame_bytes = width as usize * height as usize * 4;
    let decoded = export_frames::read_frames(stdout, frame_bytes, cancelled, frame);
    if decoded.is_err() {
        let _ = decoder.kill();
    }
    let status = ffmpeg::wait_for(&mut decoder, Duration::from_secs(10));
    let said = ffmpeg::said_by(said);
    let done = decoded?;
    match status {
        Some(status) if status.success() => Ok(done),
        _ => Err(format!(
            "ffmpeg could not read {}: {}",
            clip.source,
            ffmpeg::last_line(&said).unwrap_or("it stopped")
        )),
    }
}

fn export_sound<'a>(
    plan: &ExportPlan,
    sources: &'a [Option<ClipSource>],
    audio_sources: &'a [ClipSource],
    noise_model: Option<&'a Path>,
) -> Result<Vec<PlacedSound<'a>>, String> {
    let Some(audio) = &plan.audio else {
        let mut end_ms = 0;
        return plan
            .clips
            .iter()
            .zip(sources)
            .map(|(entry, source)| {
                let at_ms = end_ms;
                end_ms += entry.duration_ms();
                sound_from(source.as_ref(), plan.remove_noise, noise_model).map(|from| {
                    PlacedSound {
                        at_ms,
                        sound: ClipSound::of(entry, from),
                    }
                })
            })
            .collect();
    };
    if audio_sources.len() != audio.len() {
        return Err("every sound needs its recording".to_owned());
    }
    audio
        .iter()
        .zip(audio_sources)
        .map(|(clip, source)| {
            sound_from(Some(source), plan.remove_noise, noise_model).map(|from| PlacedSound {
                at_ms: clip.at_ms,
                sound: ClipSound {
                    start_ms: clip.start_ms,
                    end_ms: clip.end_ms,
                    gain: clip.gain,
                    from,
                },
            })
        })
        .collect()
}

fn render(
    ready: &ffmpeg::Ready,
    job: ExportJob<'_>,
    cancelled: &AtomicBool,
    progress: impl FnMut(ExportProgress),
) -> Result<(), String> {
    check_cancelled(cancelled)?;
    let ExportJob {
        output,
        plan,
        sources,
        audio_sources,
        layers,
        mut overlays,
        fps,
        bits_per_pixel,
        noise_model,
    } = job;
    let plan = &plan;
    if sources.len() != plan.clips.len() {
        return Err("every clip needs its recording".to_owned());
    }
    let sound = export_sound(plan, &sources, &audio_sources, noise_model.as_deref())?;
    let composer = layers
        .map(|(backdrop, mask)| Composer::new(backdrop, &mask, plan))
        .transpose()?;
    if composer.is_none() && (plan.video_width, plan.video_height) != (plan.width, plan.height) {
        return Err("an export without a backdrop must be the video's size".to_owned());
    }
    let format = plan.format;
    let silent = sidecar_path(output, EXPORTING_SUFFIX);
    let result = (|| -> Result<(), String> {
        let size = (plan.width, plan.height);
        let frames = match format {
            ExportFormat::Mp4 => {
                let spec = VideoSpec {
                    input: size,
                    input_format: ready.encoder.pixel_format(),
                    output: size,
                    fps,
                    bits_per_pixel,
                };
                let video = Video::start(&ready.path, ready.encoder, &spec, &silent)
                    .map_err(|err| err.to_string())?;
                Output::video(video, size, spec.input_format)
            }
            ExportFormat::Gif => Output::gif(&silent, fps)?,
        };
        let crew = export_frames::crew()?;
        let mut writer = FrameWriter::new(frames, size, cancelled);
        let total = plan.frames(fps);
        let video_box = (plan.video_width, plan.video_height);
        let mut done: u64 = 0;
        let mut reporter = Reporter::new(progress);
        let mut show = |shown: &[u8], done: u64| -> Result<(), String> {
            let ms = frame_ms(done, fps);
            let mut canvas = writer.canvas();
            match &composer {
                Some(composer) => crew.install(|| composer.compose_into(shown, &mut canvas)),
                None => canvas.copy_from_slice(shown),
            }
            draw_overlays(&mut canvas, &mut overlays, ms)?;
            writer.write(canvas)
        };
        let mut end_ms = 0;
        for (entry, source) in plan.clips.iter().zip(&sources) {
            check_cancelled(cancelled)?;
            end_ms += entry.duration_ms();
            let count = frames_until(end_ms, fps) - done;
            if count == 0 {
                continue;
            }
            let (clip, source) = match (entry, source) {
                (ExportEntry::Clip(clip), Some(source)) => (clip, source),
                (ExportEntry::Gap(_), _) => {
                    let empty = black(plan.video_width, plan.video_height);
                    for _ in 0..count {
                        check_cancelled(cancelled)?;
                        show(&empty, done)?;
                        done += 1;
                        reporter.report(ExportStage::Frames, done, total);
                    }
                    continue;
                }
                (ExportEntry::Clip(_), None) => {
                    return Err("every clip needs its recording".to_owned());
                }
            };
            let decoded_size = clip.decode_size();
            let clip_size = (clip.width, clip.height);
            let mut zoomed = vec![0; clip.width as usize * clip.height as usize * 4];
            let fills = clip_size == video_box;
            let mut boxed = if fills {
                Vec::new()
            } else {
                black(plan.video_width, plan.video_height)
            };
            let first_frame = done;
            let start_ms = end_ms - entry.duration_ms();
            let ticks_per_ms = u128::from(fps) * TICKS_PER_FRAME / 1000;
            let first_sample = u128::from(clip.start_ms) * ticks_per_ms
                + (u128::from(first_frame) * TICKS_PER_FRAME - u128::from(start_ms) * ticks_per_ms);
            let mut render = |buffer: &[u8], index: u64| {
                check_cancelled(cancelled)?;
                let ms = (first_sample + u128::from(index) * TICKS_PER_FRAME) as f64
                    / ticks_per_ms as f64;
                let view = zoom::view_at(&clip.zooms, ms, source.cursor.as_ref());
                let mut shown = buffer;
                if view != View::FULL || decoded_size != clip_size {
                    crew.install(|| {
                        zoom::draw_view(buffer, decoded_size, view, &mut zoomed, clip_size);
                    });
                    shown = &zoomed;
                }
                if !fills {
                    place_in_box(shown, clip, &mut boxed, plan.video_width);
                    shown = &boxed;
                }
                show(shown, done)?;
                done += 1;
                reporter.report(ExportStage::Frames, done, total);
                Ok(())
            };
            let frames = decode_clip(
                &ready.path,
                source,
                clip,
                fps,
                first_sample,
                count,
                cancelled,
                &mut render,
            )?;
            if frames < count {
                return Err(format!(
                    "the trimmed stretch of {} holds too few frames",
                    clip.source
                ));
            }
            debug_assert_eq!(done, first_frame + count);
        }
        check_cancelled(cancelled)?;
        let finished = writer.finish(|| cancelled.load(Ordering::Relaxed));
        check_cancelled(cancelled)?;
        finished?;
        if format == ExportFormat::Gif || !sound.iter().any(PlacedSound::is_heard) {
            return fs::rename(&silent, output)
                .map_err(|err| format!("could not save the export: {err}"));
        }
        let mux = add_sound(
            &ready.path,
            &silent,
            &sound,
            plan.duration_ms(),
            output,
            cancelled,
            &mut |done, total| reporter.report(ExportStage::Sound, done, total),
        );
        check_cancelled(cancelled)?;
        mux.map_err(|err| format!("could not add the sound: {err}"))
    })();
    let _ = fs::remove_file(&silent);
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

#[cfg(feature = "bench")]
pub fn export_silent_clip(
    ffmpeg_path: &Path,
    encoder: ffmpeg::Encoder,
    input: &Path,
    plan: ExportPlan,
    layers: Option<(RgbaImage, RgbaImage)>,
    fps: u32,
    output: &Path,
) -> Result<(), String> {
    plan.check()?;
    let sources = plan
        .clips
        .iter()
        .map(|entry| {
            entry.clip().map(|_| ClipSource {
                path: input.to_path_buf(),
                ..ClipSource::default()
            })
        })
        .collect();
    let job = ExportJob {
        output,
        plan,
        sources,
        audio_sources: Vec::new(),
        layers,
        overlays: Vec::new(),
        fps,
        bits_per_pixel: 0.1,
        noise_model: None,
    };
    let ready = ffmpeg::Ready {
        path: ffmpeg_path.to_path_buf(),
        encoder,
    };
    render(&ready, job, &AtomicBool::new(false), |_| {})
}

#[tauri::command]
#[specta::specta]
pub fn recording_export_cancel(window: WebviewWindow, state: State<'_, RecordingEditorState>) {
    state.cancel_export(window.label());
}

#[tauri::command]
pub async fn recording_export(
    request: tauri::ipc::Request<'_>,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, RecordingEditorState>,
) -> Result<PathBuf, String> {
    let original = state.recording_for(window.label())?;
    let plan = request
        .headers()
        .get(EXPORT_PLAN_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or("missing export plan")
        .and_then(|value| percent_decode(value).map_err(|_| "bad export plan"))?;
    let plan: ExportPlan =
        serde_json::from_str(&plan).map_err(|err| format!("bad export plan: {err}"))?;
    plan.check()?;
    let body = match request.body() {
        InvokeBody::Raw(bytes) => bytes.clone(),
        _ => Vec::new(),
    };
    let Some(ready) = ffmpeg::ready(&app) else {
        ffmpeg::prepare_in_background(&app);
        return Err(
            "ffmpeg is not ready yet; see Settings → Recording, then export again".to_owned(),
        );
    };
    let label = window.label().to_owned();
    let path = allowed_video(&original.recordings_folder, &original.path)
        .ok_or("the recording is no longer in the recordings folder")?;
    let cancelled = state.begin_export(&label, &path)?;
    if crate::record::closing(&app) {
        state.finish_export(&label);
        return Err(crate::record::CLOSING.to_owned());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        export(&app, &ready, &original, plan, &body, &label, &cancelled)
    })
    .await;
    state.finish_export(window.label());
    result.map_err(|err| format!("the export stopped: {err}"))?
}

fn clip_sources(
    ffmpeg_path: &Path,
    recordings: &Path,
    plan: &ExportPlan,
    cancelled: &AtomicBool,
) -> Result<Vec<Option<ClipSource>>, String> {
    plan.clips
        .iter()
        .map(|entry| {
            check_cancelled(cancelled)?;
            let Some(clip) = entry.clip() else {
                return Ok(None);
            };
            probe_source(ffmpeg_path, recordings, &clip.source, cancelled).map(Some)
        })
        .collect()
}

fn sound_sources(
    ffmpeg_path: &Path,
    recordings: &Path,
    plan: &ExportPlan,
    cancelled: &AtomicBool,
) -> Result<Vec<ClipSource>, String> {
    plan.audio
        .iter()
        .flatten()
        .map(|clip| {
            check_cancelled(cancelled)?;
            probe_source(ffmpeg_path, recordings, &clip.source, cancelled)
        })
        .collect()
}

fn probe_source(
    ffmpeg_path: &Path,
    recordings: &Path,
    source: &str,
    cancelled: &AtomicBool,
) -> Result<ClipSource, String> {
    let path = source_file(recordings, source)?;
    let probe =
        ffmpeg::probe_file_cancellable(ffmpeg_path, &path, || cancelled.load(Ordering::Relaxed));
    check_cancelled(cancelled)?;
    Ok(ClipSource {
        cursor: CursorPath::load(&path),
        has_audio: probe.audio,
        remove_noise: sidecar_remove_noise(&path),
        kept: kept_sound(&path),
        cut_short: is_cut_short(&path),
        untagged_hd: probe.untagged_hd,
        path,
    })
}

fn export(
    app: &AppHandle,
    ready: &ffmpeg::Ready,
    recording: &RecordingFile,
    mut plan: ExportPlan,
    body: &[u8],
    label: &str,
    cancelled: &AtomicBool,
) -> Result<PathBuf, String> {
    plan.keep_audible_placements();
    let original = &recording.path;
    let fps = match plan.format {
        ExportFormat::Mp4 => export_fps(&ready.path, original),
        ExportFormat::Gif => GIF_FPS,
    };
    let report = |progress: ExportProgress| {
        let _ = app.emit_to(
            EventTarget::webview_window(label),
            EXPORT_PROGRESS_EVENT,
            progress,
        );
    };
    report(ExportProgress {
        done: 0,
        total: plan.frames(fps),
        stage: ExportStage::Frames,
    });
    let (layers, overlays) = read_body(body, &plan)?;
    let bits_per_pixel = app
        .try_state::<SettingsState>()
        .map(|state| lock(&state).get().recording.quality.bits_per_pixel())
        .unwrap_or_else(|| crate::settings::RecordingQuality::High.bits_per_pixel());
    let sources = clip_sources(&ready.path, &recording.recordings_folder, &plan, cancelled)?;
    let audio_sources = sound_sources(&ready.path, &recording.recordings_folder, &plan, cancelled)?;
    let noise_model = if plan.remove_noise {
        crate::noise::bundled_model(app)
    } else {
        None
    };
    let format = plan.format;
    let unfinished = sidecar_path(original, EDITED_SUFFIX);
    let duration_ms = plan.duration_ms();
    let job = ExportJob {
        output: &unfinished,
        plan,
        sources,
        audio_sources,
        layers,
        overlays,
        fps,
        bits_per_pixel,
        noise_model,
    };
    render(ready, job, cancelled, report)?;
    let output = publish(&unfinished, original, format)?;
    let unlisted = crate::library::record_recording(app, &output, duration_ms);
    let bytes = fs::metadata(&output).map(|meta| meta.len()).unwrap_or(0);
    quick::show(
        app,
        QuickItem::Recorded {
            file_name: output
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: output.clone(),
            duration_ms,
            bytes,
            format: match format {
                ExportFormat::Mp4 => RecordingFormat::Mp4,
                ExportFormat::Gif => RecordingFormat::Gif,
            },
            fallback: unlisted,
        },
    );
    Ok(output)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubtitleFormat {
    Srt,
    WebVtt,
}

impl SubtitleFormat {
    fn of(path: &Path) -> Result<Self, String> {
        match path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("srt") => Ok(Self::Srt),
            Some("vtt") => Ok(Self::WebVtt),
            _ => Err("subtitles are saved as .srt or .vtt".to_owned()),
        }
    }
}

fn subtitle_time(ms: u64, separator: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn subtitle_lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

fn without_arrows(line: &str) -> String {
    let mut line = line.to_owned();
    while line.contains("-->") {
        line = line.replace("-->", "->");
    }
    line
}

fn subtitles(format: SubtitleFormat, cues: &[SubtitleCue]) -> String {
    let mut cues: Vec<&SubtitleCue> = cues
        .iter()
        .filter(|cue| cue.end_ms > cue.start_ms && !subtitle_lines(&cue.text).is_empty())
        .collect();
    cues.sort_by_key(|cue| (cue.start_ms, cue.end_ms));
    let mut out = String::new();
    if format == SubtitleFormat::WebVtt {
        out.push_str("WEBVTT\n\n");
    }
    for (index, cue) in cues.iter().enumerate() {
        let separator = if format == SubtitleFormat::Srt {
            ','
        } else {
            '.'
        };
        if format == SubtitleFormat::Srt {
            out.push_str(&format!("{}\n", index + 1));
        }
        out.push_str(&format!(
            "{} --> {}\n",
            subtitle_time(cue.start_ms, separator),
            subtitle_time(cue.end_ms, separator)
        ));
        for line in subtitle_lines(&cue.text) {
            match format {
                SubtitleFormat::Srt => out.push_str(&without_arrows(line)),
                SubtitleFormat::WebVtt => out.push_str(
                    &line
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;"),
                ),
            }
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

#[tauri::command]
#[specta::specta]
pub fn recording_save_subtitles(
    path: PathBuf,
    cues: Vec<SubtitleCue>,
    window: WebviewWindow,
    state: State<'_, RecordingEditorState>,
) -> Result<(), String> {
    state.recording_for(window.label())?;
    if !path.is_absolute() {
        return Err("subtitles are saved to an absolute path".to_owned());
    }
    let format = SubtitleFormat::of(&path)?;
    write_subtitles(&path, &subtitles(format, &cues))
}

fn write_subtitles(path: &Path, text: &str) -> Result<(), String> {
    let mut name = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|err| {
            let _ = fs::remove_file(&tmp);
            err.to_string()
        })
}

#[cfg(test)]
mod tests {

    use super::*;
    use image::Rgba;
    use serde_json::json;

    fn recording_with(cursor: Option<&str>, sound: bool) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        fs::write(&video, b"mp4").unwrap();
        if let Some(cursor) = cursor {
            fs::write(cursor_path(&video), cursor).unwrap();
        }
        if sound {
            fs::write(sound_path(&video), b"m4a").unwrap();
        }
        (dir, video)
    }

    fn source(kind: AudioKind, file: &Path, stream: usize) -> AudioSource {
        AudioSource {
            kind,
            file: file.to_path_buf(),
            stream,
        }
    }

    #[test]
    fn kept_sources_are_read_from_the_sound_sidecar_in_order() {
        let both = r#"{"version":1,"fps":30,"audio":["microphone","system"]}"#;
        let (_dir, video) = recording_with(Some(both), true);
        let sound = sound_path(&video);
        assert_eq!(
            audio_sources_with(&video, || panic!("not probed")),
            [
                source(AudioKind::Microphone, &sound, 0),
                source(AudioKind::System, &sound, 1),
            ]
        );

        let (_dir, video) = recording_with(Some(r#"{"audio":["microphone"]}"#), true);
        assert_eq!(
            audio_sources_with(&video, || panic!("not probed")),
            [source(AudioKind::Microphone, &sound_path(&video), 0)]
        );
    }

    #[test]
    fn without_the_sound_sidecar_the_videos_one_track_is_used() {
        let (_dir, video) = recording_with(Some(r#"{"audio":["microphone","system"]}"#), false);
        assert_eq!(
            audio_sources_with(&video, || panic!("not probed")),
            [source(AudioKind::Mixed, &video, 0)]
        );
        let (_dir, video) = recording_with(Some(r#"{"audio":["system"]}"#), false);
        assert_eq!(
            audio_sources_with(&video, || panic!("not probed")),
            [source(AudioKind::System, &video, 0)]
        );
    }

    #[test]
    fn a_recording_whose_sound_failed_has_no_sources() {
        let (_dir, video) = recording_with(Some(r#"{"audio":[]}"#), false);
        assert!(audio_sources_with(&video, || panic!("not probed")).is_empty());
    }

    #[test]
    fn an_older_recording_is_mixed_when_ffmpeg_hears_sound() {
        let (_dir, video) = recording_with(Some(r#"{"version":1,"fps":30}"#), false);
        assert_eq!(
            audio_sources_with(&video, || true),
            [source(AudioKind::Mixed, &video, 0)]
        );
        assert!(audio_sources_with(&video, || false).is_empty());
        let (_dir, video) = recording_with(None, false);
        assert_eq!(
            audio_sources_with(&video, || true),
            [source(AudioKind::Mixed, &video, 0)]
        );
        let (_dir, video) = recording_with(Some("not json"), true);
        assert!(audio_sources_with(&video, || false).is_empty());
        let (_dir, video) = recording_with(Some(r#"{"audio":["speaker"]}"#), true);
        assert_eq!(
            audio_sources_with(&video, || true),
            [source(AudioKind::Mixed, &video, 0)]
        );
        assert_eq!(
            audio_sources(&video, None),
            [source(AudioKind::Mixed, &video, 0)]
        );
    }

    #[test]
    fn audio_kinds_serialize_for_the_page() {
        assert_eq!(
            serde_json::to_value([AudioKind::Microphone, AudioKind::System, AudioKind::Mixed])
                .unwrap(),
            json!(["microphone", "system", "mixed"])
        );
    }

    #[test]
    fn the_kept_microphone_and_noise_removal_come_from_the_sidecars() {
        let both = r#"{"version":1,"fps":30,"audio":["microphone","system"]}"#;
        let (_dir, video) = recording_with(Some(both), true);
        assert_eq!(
            kept_sound(&video),
            Some(KeptSound {
                file: sound_path(&video),
                system: true,
            })
        );
        assert!(!sidecar_remove_noise(&video));

        let denoised = r#"{"audio":["microphone"],"removeNoise":true}"#;
        let (_dir, video) = recording_with(Some(denoised), true);
        assert_eq!(
            kept_sound(&video),
            Some(KeptSound {
                file: sound_path(&video),
                system: false,
            })
        );
        assert!(sidecar_remove_noise(&video));

        let (_dir, video) = recording_with(Some(r#"{"audio":["system"]}"#), true);
        assert_eq!(kept_sound(&video), None);
        let (_dir, video) = recording_with(Some(both), false);
        assert_eq!(kept_sound(&video), None);
        let (_dir, video) = recording_with(None, false);
        assert_eq!(kept_sound(&video), None);
        assert!(!sidecar_remove_noise(&video));
        let (_dir, video) = recording_with(Some(r#"{"removeNoise":"yes"}"#), false);
        assert!(!sidecar_remove_noise(&video));
    }

    fn sounding(remove_noise: bool, kept: bool) -> ClipSource {
        ClipSource {
            path: PathBuf::from("/rec/clip.mp4"),
            has_audio: true,
            remove_noise,
            kept: kept.then(|| KeptSound {
                file: PathBuf::from("/rec/clip.sound.m4a"),
                system: true,
            }),
            ..ClipSource::default()
        }
    }

    #[test]
    fn the_kept_sound_is_used_only_when_the_toggle_differs_from_the_mp4() {
        let model = Path::new("/opt/bd.rnnn");
        let video = Path::new("/rec/clip.mp4");
        for remove_noise in [false, true] {
            let source = sounding(remove_noise, true);
            assert_eq!(
                sound_from(Some(&source), remove_noise, Some(model)),
                Ok(SoundFrom::Video(video))
            );
        }
        let plain = sounding(false, true);
        assert_eq!(
            sound_from(Some(&plain), true, Some(model)),
            Ok(SoundFrom::Kept {
                kept: plain.kept.as_ref().unwrap(),
                noise_model: Some(model),
            })
        );
        let denoised = sounding(true, true);
        assert_eq!(
            sound_from(Some(&denoised), false, Some(model)),
            Ok(SoundFrom::Kept {
                kept: denoised.kept.as_ref().unwrap(),
                noise_model: None,
            })
        );
        let older = sounding(false, false);
        assert_eq!(
            sound_from(Some(&older), true, Some(model)),
            Ok(SoundFrom::Video(video))
        );
        assert_eq!(sound_from(None, true, Some(model)), Ok(SoundFrom::Silence));
        let silent = ClipSource {
            has_audio: false,
            ..sounding(false, true)
        };
        assert_eq!(
            sound_from(Some(&silent), true, Some(model)),
            Ok(SoundFrom::Silence)
        );
    }

    #[test]
    fn removing_noise_without_the_model_is_refused() {
        let plain = sounding(false, true);
        assert_eq!(
            sound_from(Some(&plain), true, None),
            Err(NO_NOISE_MODEL.to_owned())
        );
        let denoised = sounding(true, true);
        assert!(sound_from(Some(&denoised), false, None).is_ok());
    }

    #[test]
    fn noise_removal_comes_with_the_plan_and_is_off_without_it() {
        let json = |extra: &str| {
            format!(
                r#"{{"clips":[{{"source":"a.mp4","startMs":0,"endMs":5000,
                    "sourceWidth":1920,"sourceHeight":1080,"x":0,"y":0,"width":1920,"height":1080}}],
                    "width":1920,"height":1080,"x":0,"y":0,
                    "videoWidth":1920,"videoHeight":1080,"backdropBytes":0{extra}}}"#
            )
        };
        let plan = |extra: &str| serde_json::from_str::<ExportPlan>(&json(extra)).unwrap();
        assert!(!plan("").remove_noise);
        assert!(plan(r#","removeNoise":true"#).remove_noise);
    }

    #[test]
    fn noise_is_removed_from_the_kept_microphone_and_mixed_with_system_sound() {
        let kept = KeptSound {
            file: PathBuf::from("/rec/clip.sound.m4a"),
            system: true,
        };
        let sound = ClipSound::of(
            &clip().into(),
            SoundFrom::Kept {
                kept: &kept,
                noise_model: Some(Path::new("/opt/bd.rnnn")),
            },
        );
        assert_eq!(
            strings(clip_sound_args(&sound, AtSoundEnd::Silence).unwrap()),
            "-hide_banner -loglevel error -ss 0.250 \
             -i /rec/clip.sound.m4a -filter_complex \
             [0:a:0]atrim=start=1.000:end=9.250,asetpts=PTS-1.000/TB,\
             aresample=48000,asetnsamples=n=480:p=1,arnndn=m=/opt/bd.rnnn,\
             aformat=sample_rates=48000:channel_layouts=stereo[m0];\
             [0:a:1]atrim=start=1.000:end=9.250,asetpts=PTS-1.000/TB,\
             aformat=sample_rates=48000:channel_layouts=stereo[s0];\
             [m0][s0]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0,\
             aresample=48000:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=mono|stereo,\
             pan=stereo|FL<FL+FC|FR<FR+FC,\
             apad,atrim=duration=8.250[a0] \
             -map [a0] -c:a pcm_f32le -f f32le pipe:1"
        );
    }

    #[test]
    fn a_denoised_clip_of_any_length_ends_cleanly() {
        let Some(ready) = ffmpeg::testing::installed() else {
            return;
        };
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("noise-models/bd.rnnn");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.wav");
        ffmpeg::testing::tone(&file, 4_000, 48_000);
        let kept = KeptSound {
            file,
            system: false,
        };
        for end_ms in [2_302, 2_303, 2_853] {
            let sound = ClipSound {
                start_ms: 0,
                end_ms,
                gain: 1.0,
                from: SoundFrom::Kept {
                    kept: &kept,
                    noise_model: Some(&model),
                },
            };
            for _ in 0..10 {
                let output = ffmpeg::command(&ready.path)
                    .args(clip_sound_args(&sound, AtSoundEnd::Silence).unwrap())
                    .output()
                    .unwrap();
                assert_eq!(
                    output.stdout.len() as u64,
                    end_ms * SAMPLES_PER_MS * SAMPLE_BYTES as u64
                );
                let loudest = ffmpeg::testing::loudest_of(&output.stdout);
                assert!(loudest < 1.0, "{loudest}");
            }
        }
    }

    #[test]
    fn a_kept_microphone_alone_is_exported_unfiltered_when_turned_off() {
        let kept = KeptSound {
            file: PathBuf::from("/rec/clip.sound.m4a"),
            system: false,
        };
        let sound = ClipSound {
            start_ms: 500,
            end_ms: 9500,
            gain: 1.0,
            from: SoundFrom::Kept {
                kept: &kept,
                noise_model: None,
            },
        };
        assert_eq!(
            strings(clip_sound_args(&sound, AtSoundEnd::Silence).unwrap()),
            "-hide_banner -loglevel error -i /rec/clip.sound.m4a -filter_complex \
             [0:a:0]atrim=start=0.500:end=9.500,asetpts=PTS-0.500/TB,\
             aresample=48000:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=mono|stereo,\
             pan=stereo|FL<FL+FC|FR<FR+FC,\
             apad,atrim=duration=9.000[a0] \
             -map [a0] -c:a pcm_f32le -f f32le pipe:1"
        );
    }

    #[test]
    fn export_plans_may_carry_audio() {
        let plan: ExportPlan = serde_json::from_value(serde_json::json!({
            "clips": [], "width": 2, "height": 2, "x": 0, "y": 0,
            "videoWidth": 2, "videoHeight": 2, "backdropBytes": 0,
            "audio": [{ "source": "a.mp4", "startMs": 0, "endMs": 1000, "atMs": 500 }],
        }))
        .unwrap();
        assert_eq!(
            plan.audio,
            Some(vec![ExportAudio {
                source: "a.mp4".to_owned(),
                start_ms: 0,
                end_ms: 1000,
                at_ms: 500,
                gain: 1.0,
            }])
        );
    }

    #[test]
    fn an_audio_clips_gain_must_be_from_nothing_to_full() {
        for (gain, valid) in [
            (0.0, true),
            (0.36, true),
            (1.0, true),
            (-0.1, false),
            (1.01, false),
            (f32::NAN, false),
        ] {
            let mut plan = plan();
            plan.audio = Some(vec![ExportAudio {
                source: "a.mp4".to_owned(),
                start_ms: 0,
                end_ms: 500,
                at_ms: 0,
                gain,
            }]);
            assert_eq!(plan.check().is_ok(), valid, "{gain}");
        }
    }

    #[test]
    fn a_quieter_clip_is_scaled_after_its_sounds_are_mixed() {
        let kept = KeptSound {
            file: PathBuf::from("/rec/clip.sound.m4a"),
            system: true,
        };
        let sound = ClipSound {
            start_ms: 0,
            end_ms: 1000,
            gain: 0.25,
            from: SoundFrom::Kept {
                kept: &kept,
                noise_model: None,
            },
        };
        let mut filters = Vec::new();
        push_clip_sound(&mut filters, &sound, Some(0), 0, AtSoundEnd::Silence);
        assert!(
            filters[2].ends_with(
                "pan=stereo|FL<FL+FC|FR<FR+FC,volume=0.25,\
                 apad,atrim=duration=1.000[a0]"
            ),
            "{}",
            filters[2]
        );
    }

    #[test]
    fn mixed_audio_requires_a_positive_source_interval() {
        for end_ms in [500, 400] {
            let mut plan = plan();
            plan.audio = Some(vec![ExportAudio {
                source: "a.mp4".to_owned(),
                start_ms: 500,
                end_ms,
                at_ms: 0,
                gain: 1.0,
            }]);
            assert_eq!(
                plan.check(),
                Err("an audio clip has an empty or backwards time range".to_owned())
            );
        }
    }

    #[test]
    fn mixed_audio_at_or_past_the_output_end_does_not_need_a_source_probe() {
        let mut plan = plan();
        let end_ms = plan.duration_ms();
        let at_end = ExportAudio {
            source: "gone.mp4".to_owned(),
            start_ms: 0,
            end_ms: 1000,
            at_ms: end_ms,
            gain: 1.0,
        };
        plan.audio = Some(vec![
            at_end.clone(),
            ExportAudio {
                at_ms: end_ms + 1,
                ..at_end
            },
        ]);
        assert_eq!(plan.check(), Ok(()));
        plan.keep_audible_placements();
        let cancelled = AtomicBool::new(true);
        assert!(
            sound_sources(Path::new("unused"), Path::new("unused"), &plan, &cancelled)
                .unwrap()
                .is_empty()
        );
        assert_eq!(plan.audio, Some(Vec::new()));
    }

    fn strings(args: Vec<OsString>) -> String {
        args.into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn clip() -> ExportClip {
        ExportClip {
            source: "clip.mp4".to_owned(),
            start_ms: 1250,
            end_ms: 9500,
            source_width: 1920,
            source_height: 1080,
            x: 0,
            y: 0,
            width: 960,
            height: 540,
            zooms: Vec::new(),
        }
    }

    fn plan() -> ExportPlan {
        ExportPlan {
            clips: vec![clip().into()],
            width: 1080,
            height: 1920,
            x: 60,
            y: 656,
            video_width: 960,
            video_height: 540,
            backdrop_bytes: 10,
            remove_noise: false,
            overlays: Vec::new(),
            audio: None,
            format: ExportFormat::Mp4,
        }
    }

    fn ffmpeg_boundary_export(
        input_fps: u32,
        output_fps: u32,
        len: u32,
        start_ms: u64,
        end_ms: u64,
        audio_tail: bool,
        last_packet_ticks: Option<u32>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let ready = ffmpeg::Ready {
            path: std::env::var_os(ffmpeg::FFMPEG_ENV)
                .map_or_else(|| "ffmpeg".into(), PathBuf::from),
            encoder: ffmpeg::X264,
        };
        let input = dir.path().join("clip.mp4");
        let output = dir.path().join("edited.mp4");
        let timescale = (input_fps * 200).to_string();
        ffmpeg::run(
            &ready.path,
            vec![
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!("color=red:s=32x32:r={input_fps}").into(),
                "-frames:v".into(),
                len.to_string().into(),
                "-vf".into(),
                format!("drawbox=c=lime:t=fill:enable=eq(n\\,{})", len - 1).into(),
                "-c:v".into(),
                "libx264".into(),
                "-bf".into(),
                "0".into(),
                "-video_track_timescale".into(),
                timescale.clone().into(),
                input.as_os_str().to_owned(),
            ],
            Duration::from_secs(10),
        )
        .unwrap();
        if audio_tail {
            let mixed = dir.path().join("longer-audio.mp4");
            ffmpeg::run(
                &ready.path,
                vec![
                    "-i".into(),
                    input.as_os_str().to_owned(),
                    "-f".into(),
                    "lavfi".into(),
                    "-i".into(),
                    "sine=d=8".into(),
                    "-c:v".into(),
                    "copy".into(),
                    mixed.as_os_str().to_owned(),
                ],
                Duration::from_secs(10),
            )
            .unwrap();
            fs::rename(mixed, &input).unwrap();
        }
        if let Some(ticks) = last_packet_ticks {
            let shortened = dir.path().join("shortened.mp4");
            ffmpeg::run(
                &ready.path,
                vec![
                    "-i".into(),
                    input.as_os_str().to_owned(),
                    "-c".into(),
                    "copy".into(),
                    "-bsf:v".into(),
                    format!(
                        "setts=duration=if(eq(N\\,{})\\,{ticks}\\,DURATION)",
                        len - 1
                    )
                    .into(),
                    "-video_track_timescale".into(),
                    timescale.into(),
                    shortened.as_os_str().to_owned(),
                ],
                Duration::from_secs(10),
            )
            .unwrap();
            fs::rename(shortened, &input).unwrap();
        }
        let cut = ExportClip {
            start_ms,
            end_ms,
            width: 32,
            height: 32,
            source_width: 32,
            source_height: 32,
            ..clip()
        };
        let cancelled = AtomicBool::new(false);
        let job = |cut: ExportClip, gap_ms| {
            let mut clips = Vec::new();
            if gap_ms > 0 {
                clips.push(ExportEntry::Gap(ExportGap { gap_ms }));
            }
            clips.push(cut.into());
            let plan = ExportPlan {
                clips,
                width: 32,
                height: 32,
                video_width: 32,
                video_height: 32,
                x: 0,
                y: 0,
                backdrop_bytes: 0,
                ..plan()
            };
            let sources = clip_sources(&ready.path, dir.path(), &plan, &cancelled).unwrap();
            ExportJob {
                output: &output,
                plan,
                sources,
                audio_sources: vec![],
                layers: None,
                overlays: vec![],
                fps: output_fps,
                bits_per_pixel: 0.1,
                noise_model: None,
            }
        };
        let expected = frames_until(end_ms - start_ms, output_fps);
        let mut done = 0;
        render(&ready, job(cut.clone(), 0), &cancelled, |progress| {
            if progress.stage == ExportStage::Frames {
                assert_eq!(progress.total, expected);
                done = progress.done;
            }
        })
        .unwrap();
        assert_eq!(done, expected);
        let ends_on_last_frame = |expected: u64| {
            let raw = dir.path().join("edited.rgba");
            make(
                &ready.path,
                &[
                    "-y",
                    "-i",
                    output.to_str().unwrap(),
                    "-map",
                    "0:v:0",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                ],
                &raw,
            );
            let frames = fs::read(raw).unwrap();
            assert_eq!(frames.len() as u64, expected * 32 * 32 * 4);
            let last = &frames[frames.len() - 4..];
            assert!(last[1] > 200 && last[0] < 40, "last pixel: {last:?}");
        };
        ends_on_last_frame(expected);
        let exported = ffmpeg::probe_file_cancellable(&ready.path, &output, || false);
        assert_eq!(exported.audio, audio_tail);
        fs::remove_file(&output).unwrap();

        if audio_tail {
            for (start_ms, end_ms) in [(start_ms, 7900), (3000, 4000)] {
                let tail = ExportClip {
                    start_ms,
                    end_ms,
                    ..cut.clone()
                };
                render(&ready, job(tail, 1), &cancelled, |_| {}).unwrap();
                ends_on_last_frame(frames_until(end_ms - start_ms + 1, output_fps));
                fs::remove_file(&output).unwrap();
            }
        }
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_recovers_the_last_frame_past_the_rounded_probe_duration() {
        ffmpeg_boundary_export(30, 30, 31, 1020, 1033, false, None);
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_fills_a_multi_frame_deficit_at_a_low_fps_cut() {
        ffmpeg_boundary_export(10, 30, 20, 1701, 2000, false, None);
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_recovers_a_slow_tail_and_stops_at_video_eof() {
        ffmpeg_boundary_export(5, 30, 10, 1850, 2000, true, None);
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_exports_all_frames_of_a_non_integral_cut() {
        ffmpeg_boundary_export(30, 30, 32, 520, 1067, false, None);
        ffmpeg_boundary_export(60, 60, 64, 520, 1067, false, None);
    }

    fn sets_packet_durations() -> bool {
        let path = std::env::var_os(ffmpeg::FFMPEG_ENV).unwrap_or_else(|| "ffmpeg".into());
        let help = std::process::Command::new(path)
            .args(["-hide_banner", "-h", "bsf=setts"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&help.stdout)
            .lines()
            .any(|line| line.trim_start().starts_with("-duration "))
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_recovers_only_the_last_sample_at_the_rounded_end() {
        ffmpeg_boundary_export(30, 30, 32, 0, 1067, false, None);
        if sets_packet_durations() {
            ffmpeg_boundary_export(30, 30, 32, 0, 1067, false, Some(199));
        }
    }

    fn installed_ffmpeg() -> PathBuf {
        std::env::var_os(ffmpeg::FFMPEG_ENV).map_or_else(|| "ffmpeg".into(), PathBuf::from)
    }

    fn make(ffmpeg: &Path, args: &[&str], output: &Path) {
        let args = args
            .iter()
            .map(OsString::from)
            .chain([output.as_os_str().to_owned()])
            .collect();
        ffmpeg::run(ffmpeg, args, Duration::from_secs(60)).unwrap();
    }

    fn samples_of(ffmpeg: &Path, file: &Path) -> Vec<f32> {
        let raw = file.with_extension("f32");
        make(
            ffmpeg,
            &[
                "-y",
                "-i",
                file.to_str().unwrap(),
                "-map",
                "0:a:0",
                "-af",
                "pan=mono|c0=0.5*c0+0.5*c1",
                "-ar",
                "48000",
                "-f",
                "f32le",
            ],
            &raw,
        );
        fs::read(raw)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect()
    }

    fn loudness(samples: &[f32], from_ms: usize, to_ms: usize) -> f32 {
        let part = &samples[from_ms * 48..to_ms * 48];
        (part.iter().map(|sample| sample * sample).sum::<f32>() / part.len() as f32).sqrt()
    }

    fn sides_of(ffmpeg: &Path, sound: &ClipSound<'_>) -> [Vec<f32>; 2] {
        let heard = ffmpeg::command(ffmpeg)
            .args(clip_sound_args(sound, AtSoundEnd::Silence).unwrap())
            .output()
            .unwrap();
        let samples: Vec<f32> = heard
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        [0, 1].map(|side| samples.iter().skip(side).step_by(2).copied().collect())
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_keeps_the_level_of_a_sound_with_one_channel() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.wav");
        for (sides, wanted) in [
            ("0.4*sin(2*PI*440*t)", [0.283, 0.283]),
            ("0.4*sin(2*PI*440*t)|0.2*sin(2*PI*440*t)", [0.283, 0.141]),
        ] {
            make(
                &ffmpeg,
                &["-y", "-f", "lavfi", "-i", &format!("aevalsrc={sides}:d=1")],
                &file,
            );
            let sound = ClipSound {
                start_ms: 0,
                end_ms: 1000,
                gain: 1.0,
                from: SoundFrom::Video(&file),
            };
            for (side, wanted) in sides_of(&ffmpeg, &sound).iter().zip(wanted) {
                let heard = loudness(side, 100, 900);
                assert!((heard - wanted).abs() < 0.01, "{sides}: {heard}");
            }
        }
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_keeps_a_sound_that_starts_late_in_step_with_the_picture() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=red:s=32x32:r=30:d=6",
                "-itsoffset",
                "3",
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.4*sin(2*PI*440*t)|0.4*sin(2*PI*440*t):d=3",
                "-c:v",
                "libx264",
            ],
            &file,
        );
        for (start_ms, sound_at) in [(0, 3000), (500, 2500), (2500, 500), (4000, 0)] {
            let sound = ClipSound {
                start_ms,
                end_ms: 6000,
                gain: 1.0,
                from: SoundFrom::Video(&file),
            };
            let [left, _] = sides_of(&ffmpeg, &sound);
            assert_eq!(left.len() as u64, (6000 - start_ms) * SAMPLES_PER_MS);
            let first = left.iter().position(|sample| sample.abs() > 0.1).unwrap();
            assert!(
                first.abs_diff(sound_at * 48) < 48 * 30,
                "from {start_ms} ms the sound starts at sample {first}"
            );
        }
    }

    const TONE_IN_ODD_SECONDS: &str = "aevalsrc=0.4*sin(2*PI*440*t)*gte(mod(t\\,2)\\,1):s=48000:d=";

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_adds_the_sound_of_hundreds_of_clips_at_their_places() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("clip.mp4");
        let silent = dir.path().join("edited.exporting.mp4");
        let output = dir.path().join("edited.mp4");
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=red:s=32x32:r=10:d=400",
                "-f",
                "lavfi",
                "-i",
                &format!("{TONE_IN_ODD_SECONDS}400"),
                "-c:v",
                "libx264",
            ],
            &input,
        );
        let sounds: Vec<PlacedSound<'_>> = (0..200)
            .map(|index| {
                let start_ms = (199 - index) * 2000 + if index % 2 == 0 { 1000 } else { 0 };
                PlacedSound {
                    at_ms: index * 200,
                    sound: ClipSound {
                        start_ms: start_ms + 300,
                        end_ms: start_ms + 500,
                        gain: 1.0,
                        from: SoundFrom::Video(&input),
                    },
                }
            })
            .collect();
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=red:s=32x32:r=10:d=40",
                "-c:v",
                "libx264",
            ],
            &silent,
        );
        let cancelled = AtomicBool::new(false);
        add_sound(
            &ffmpeg,
            &silent,
            &sounds,
            40_000,
            &output,
            &cancelled,
            &mut |_, _| {},
        )
        .unwrap();
        let samples = samples_of(&ffmpeg, &output);
        assert!(
            samples.len().abs_diff(40_000 * 48) <= 2048,
            "{}",
            samples.len()
        );
        for index in 0..200 {
            let heard = loudness(&samples, index * 200 + 40, index * 200 + 160);
            assert_eq!(heard > 0.2, index % 2 == 0, "clip {index}: {heard}");
            assert!(index % 2 == 0 || heard < 0.02, "clip {index}: {heard}");
        }
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_mixes_overlapping_sound_and_is_silent_past_its_end() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let short = dir.path().join("short.m4a");
        let silent = dir.path().join("edited.exporting.mp4");
        let output = dir.path().join("edited.mp4");
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.2*sin(2*PI*440*t):s=48000:d=4",
            ],
            &short,
        );
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=red:s=32x32:r=10:d=6",
                "-c:v",
                "libx264",
            ],
            &silent,
        );
        let placed = |at_ms, start_ms, end_ms| PlacedSound {
            at_ms,
            sound: ClipSound {
                start_ms,
                end_ms,
                gain: 1.0,
                from: SoundFrom::Video(&short),
            },
        };
        let sounds = [
            placed(3000, 9000, 10_000),
            placed(1000, 1000, 3000),
            placed(2000, 2000, 3000),
            placed(5000, 0, 4000),
        ];
        let cancelled = AtomicBool::new(false);
        add_sound(
            &ffmpeg,
            &silent,
            &sounds,
            6000,
            &output,
            &cancelled,
            &mut |_, _| {},
        )
        .unwrap();
        let samples = samples_of(&ffmpeg, &output);
        let near = |from_ms, to_ms, wanted: f32| {
            let heard = loudness(&samples, from_ms, to_ms);
            assert!((heard - wanted).abs() < 0.02, "{from_ms} ms: {heard}");
        };
        near(100, 900, 0.0);
        near(1100, 1900, 0.141);
        near(2100, 2900, 0.283);
        near(3100, 4900, 0.0);
        near(5100, 5900, 0.141);

        let mut quieter = [placed(1000, 0, 2000), placed(3000, 0, 2000)];
        quieter[0].sound.gain = 0.5;
        quieter[1].sound.gain = 0.0;
        add_sound(
            &ffmpeg,
            &silent,
            &quieter,
            6000,
            &output,
            &cancelled,
            &mut |_, _| {},
        )
        .unwrap();
        let samples = samples_of(&ffmpeg, &output);
        for (from_ms, to_ms, wanted) in [(1100, 2900, 0.0707), (3100, 4900, 0.0)] {
            let heard = loudness(&samples, from_ms, to_ms);
            assert!((heard - wanted).abs() < 0.005, "{from_ms} ms: {heard}");
        }

        fs::write(&short, b"not sound").unwrap();
        let broken = add_sound(
            &ffmpeg,
            &silent,
            &sounds,
            6000,
            &output,
            &cancelled,
            &mut |_, _| {},
        );
        assert!(broken.unwrap_err().contains("Invalid data"));
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_exports_a_gif_with_its_own_palette() {
        let dir = tempfile::tempdir().unwrap();
        let ready = ffmpeg::Ready {
            path: std::env::var_os(ffmpeg::FFMPEG_ENV)
                .map_or_else(|| "ffmpeg".into(), PathBuf::from),
            encoder: ffmpeg::X264,
        };
        let input = dir.path().join("clip.mp4");
        let made = std::process::Command::new(&ready.path)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=320x180:rate=30:duration=2")
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&input)
            .status()
            .unwrap();
        assert!(made.success());
        let clip = ExportClip {
            source_width: 320,
            source_height: 180,
            width: 160,
            height: 90,
            start_ms: 500,
            end_ms: 1500,
            ..clip()
        };
        let output = dir.path().join("edited.gif");
        let job = ExportJob {
            output: &output,
            plan: ExportPlan {
                clips: vec![clip.into(), ExportEntry::Gap(ExportGap { gap_ms: 500 })],
                width: 160,
                height: 90,
                video_width: 160,
                video_height: 90,
                x: 0,
                y: 0,
                backdrop_bytes: 0,
                format: ExportFormat::Gif,
                ..plan()
            },
            sources: vec![
                Some(ClipSource {
                    path: input,
                    ..ClipSource::default()
                }),
                None,
            ],
            audio_sources: vec![],
            layers: None,
            overlays: Vec::new(),
            fps: GIF_FPS,
            bits_per_pixel: 0.1,
            noise_model: None,
        };
        let mut stages = Vec::new();
        render(&ready, job, &AtomicBool::new(false), |progress| {
            stages.push(progress.stage);
            assert_eq!(progress.total, 15);
        })
        .unwrap();
        assert_eq!(stages.first(), Some(&ExportStage::Frames));
        assert_eq!(stages.last(), Some(&ExportStage::Frames));
        let reader = std::io::BufReader::new(fs::File::open(&output).unwrap());
        let decoder = image::codecs::gif::GifDecoder::new(reader).unwrap();
        let frames = image::AnimationDecoder::into_frames(decoder)
            .collect_frames()
            .unwrap();
        assert_eq!(frames[0].buffer().dimensions(), (160, 90));
        let shown_ms: u32 = frames
            .iter()
            .map(|frame| {
                let (ms, parts) = frame.delay().numer_denom_ms();
                ms / parts
            })
            .sum();
        assert_eq!(shown_ms, 1500);
        assert!(!sidecar_path(&output, EXPORTING_SUFFIX).exists());
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_rejects_a_damaged_video_stream() {
        let ffmpeg =
            std::env::var_os(ffmpeg::FFMPEG_ENV).map_or_else(|| "ffmpeg".into(), PathBuf::from);
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("clip.mp4");
        ffmpeg::run(
            &ffmpeg,
            vec![
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                "testsrc2=s=32x32:r=30:d=2".into(),
                "-c:v".into(),
                "libx264".into(),
                input.as_os_str().to_owned(),
            ],
            Duration::from_secs(10),
        )
        .unwrap();
        let mut bytes = fs::read(&input).unwrap();
        let tag = bytes.windows(4).position(|chunk| chunk == b"mdat").unwrap();
        let size = u32::from_be_bytes(bytes[tag - 4..tag].try_into().unwrap()) as usize;
        bytes[tag + size / 3..tag + size * 2 / 3].fill(0);
        fs::write(&input, bytes).unwrap();
        let cut = ExportClip {
            start_ms: 0,
            end_ms: 2000,
            width: 32,
            height: 32,
            source_width: 32,
            source_height: 32,
            ..clip()
        };
        let source = ClipSource {
            path: input,
            ..ClipSource::default()
        };
        let going = AtomicBool::new(false);
        let error =
            decode_clip(&ffmpeg, &source, &cut, 30, 0, 60, &going, |_, _| Ok(())).unwrap_err();
        assert!(
            error.starts_with("ffmpeg could not read clip.mp4:"),
            "{error}"
        );
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_rejects_a_recording_that_was_cut_short() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("clip.mp4");
        let silent = dir.path().join("edited.exporting.mp4");
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=32x32:r=30:d=4",
                "-f",
                "lavfi",
                "-i",
                "sine=d=4",
                "-c:v",
                "libx264",
                "-movflags",
                "+faststart",
            ],
            &input,
        );
        fs::copy(&input, &silent).unwrap();
        let bytes = fs::read(&input).unwrap();
        let media = bytes.windows(4).position(|chunk| chunk == b"mdat").unwrap();
        let cancelled = AtomicBool::new(false);
        let exports = |end_ms: u64| {
            let source = probe_source(&ffmpeg, dir.path(), "clip.mp4", &cancelled).unwrap();
            let cut = ExportClip {
                start_ms: 0,
                end_ms,
                width: 32,
                height: 32,
                source_width: 32,
                source_height: 32,
                ..clip()
            };
            let count = frames_until(end_ms, 30);
            let frames = decode_clip(
                &ffmpeg,
                &source,
                &cut,
                30,
                0,
                count,
                &AtomicBool::new(false),
                |_, _| Ok(()),
            );
            let sound = add_sound(
                &ffmpeg,
                &silent,
                &[PlacedSound {
                    at_ms: 0,
                    sound: ClipSound {
                        start_ms: 0,
                        end_ms,
                        gain: 1.0,
                        from: SoundFrom::Video(&input),
                    },
                }],
                end_ms,
                &dir.path().join("edited.mp4"),
                &cancelled,
                &mut |_, _| {},
            );
            (frames == Ok(count), sound.is_ok())
        };
        assert_eq!(exports(4000), (true, true));
        for part in 20..40 {
            let end = media + (bytes.len() - media) * part / 41;
            fs::write(&input, &bytes[..end]).unwrap();
            assert_eq!(exports(4000), (false, false), "cut at {end}");
        }
        assert_eq!(exports(1000), (true, true));
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_starts_a_clip_just_before_a_keyframe_on_its_own_frame() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("clip.mp4");
        make(
            &ffmpeg,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=black:s=32x32:r=30:d=3,format=gray,geq=lum=16+2*N,format=yuv420p",
                "-c:v",
                "libx264",
                "-g",
                "30",
                "-bf",
                "3",
                "-movflags",
                "frag_keyframe+empty_moov",
            ],
            &input,
        );
        let source = ClipSource {
            path: input,
            ..ClipSource::default()
        };
        for frame in [57, 58, 59, 60, 61] {
            let start_ms = frame * 1000_u64 / 30;
            let cut = ExportClip {
                start_ms,
                end_ms: start_ms + 100,
                width: 32,
                height: 32,
                source_width: 32,
                source_height: 32,
                ..clip()
            };
            let first_sample = u128::from(frame) * TICKS_PER_FRAME;
            let mut shown = Vec::new();
            decode_clip(
                &ffmpeg,
                &source,
                &cut,
                30,
                first_sample,
                3,
                &AtomicBool::new(false),
                |picture, _| {
                    shown.push(f64::from(picture[0]));
                    Ok(())
                },
            )
            .unwrap();
            for (at, level) in shown.iter().enumerate() {
                let expected = (16 + 2 * (frame + at as u64)) as f64;
                assert!((level - expected).abs() < 1.2, "from {frame}: {shown:?}");
            }
        }
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_reads_the_colours_of_an_hd_video_without_tags() {
        let ffmpeg = installed_ffmpeg();
        let dir = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        for (size, matrix) in [("1280x720", "bt709"), ("640x480", "bt601")] {
            make(
                &ffmpeg,
                &[
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=0x28b43c:s={size}:r=30:d=1,format=rgb24"),
                    "-vf",
                    &format!(
                        "scale=out_color_matrix={matrix},format=yuv420p,setparams=colorspace=unknown"
                    ),
                    "-c:v",
                    "libx264",
                ],
                &dir.path().join("clip.mp4"),
            );
            let source = probe_source(&ffmpeg, dir.path(), "clip.mp4", &cancelled).unwrap();
            let cut = ExportClip {
                start_ms: 0,
                end_ms: 100,
                width: 32,
                height: 32,
                source_width: 1280,
                source_height: 720,
                ..clip()
            };
            decode_clip(
                &ffmpeg,
                &source,
                &cut,
                30,
                0,
                1,
                &AtomicBool::new(false),
                |picture, _| {
                    for (shown, drawn) in picture.iter().zip([0x28, 0xb4, 0x3c]) {
                        assert!(shown.abs_diff(drawn) < 10, "{size}: {:?}", &picture[..3]);
                    }
                    Ok(())
                },
            )
            .unwrap();
        }
    }

    #[test]
    fn cancellation_is_scoped_to_one_window_and_one_export() {
        let state = RecordingEditorState::default();
        let first = state.begin_export("first", Path::new("first.mp4")).unwrap();
        let second = state
            .begin_export("second", Path::new("second.mp4"))
            .unwrap();
        assert!(state.exporting());
        assert!(state.begin_export("first", Path::new("first.mp4")).is_err());
        assert!(
            state
                .begin_export("reopened", Path::new("first.mp4"))
                .is_err()
        );
        state.cancel_export("first");
        assert!(check_cancelled(&first).is_err());
        assert!(check_cancelled(&second).is_ok());
        state.finish_export("first");
        assert!(
            check_cancelled(
                &state
                    .begin_export("reopened", Path::new("first.mp4"))
                    .unwrap()
            )
            .is_ok()
        );
    }

    #[test]
    fn quitting_asks_about_a_running_export_and_waits_for_it() {
        let app = tauri::test::mock_app();
        app.manage(RecordingEditorState::default());
        let app = app.handle();
        let state = app.state::<RecordingEditorState>();
        state
            .begin_export("editor", Path::new("first.mp4"))
            .unwrap();
        let (ask, asked) = std::sync::mpsc::channel();
        let (quit, quitted) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                crate::record::finish_before_quitting(app, || ask.send(()).unwrap());
                quit.send(()).unwrap();
            });
            asked.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(state.exporting_window().as_deref(), Some("editor"));
            assert!(quitted.recv_timeout(Duration::from_millis(100)).is_err());
            state.finish_export("editor");
            quitted.recv_timeout(Duration::from_secs(10)).unwrap();
        });
    }

    #[test]
    fn quitting_at_once_cancels_every_export_and_lets_them_tidy_up() {
        let app = tauri::test::mock_app();
        app.manage(RecordingEditorState::default());
        let app = app.handle();
        let state = app.state::<RecordingEditorState>();
        let first = state.begin_export("first", Path::new("first.mp4")).unwrap();
        let second = state
            .begin_export("second", Path::new("second.mp4"))
            .unwrap();
        assert!(!state.all_cancelled());
        let (quit, quitted) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                crate::record::finish_before_quitting(app, || {
                    app.state::<RecordingEditorState>().cancel_all();
                });
                quit.send(()).unwrap();
            });
            assert!(quitted.recv_timeout(Duration::from_millis(100)).is_err());
            assert!(check_cancelled(&first).is_err() && check_cancelled(&second).is_err());
            assert!(state.all_cancelled());
            state.finish_export("first");
            state.finish_export("second");
            quitted.recv_timeout(Duration::from_secs(10)).unwrap();
        });
    }

    #[test]
    fn cancelled_render_stops_before_starting_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("edited.mp4");
        let ready = ffmpeg::Ready {
            path: dir.path().join("no-ffmpeg"),
            encoder: ffmpeg::X264,
        };
        let job = ExportJob {
            output: &output,
            plan: plan(),
            layers: None,
            overlays: Vec::new(),
            sources: vec![],
            audio_sources: vec![],
            fps: 30,
            bits_per_pixel: 0.1,
            noise_model: None,
        };
        assert_eq!(
            render(&ready, job, &AtomicBool::new(true), |_| panic!(
                "unexpected frame"
            )),
            Err("Export cancelled".into())
        );
        assert!(!output.exists());
        assert!(!sidecar_path(&output, ".exporting.mp4").exists());
    }

    #[cfg(unix)]
    fn render_fixture(dir: &Path) -> ffmpeg::Ready {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("ffmpeg");
        fs::write(
            &path,
            r#"#!/bin/sh
for output do :; done
if [ "$#" = 3 ] && [ "$2" = -i ]; then
    : > "$output.probing"
    exec sleep 30
fi
case "$output" in
    pipe:1) exec dd if=/dev/zero bs=262144 count=4 2>/dev/null ;;
    *.exporting.mp4)
        if [ -f "$output.hold" ]; then
            cat > "$output"
            : > "$output.finishing"
            exec sleep 30
        fi
        exec cat > "$output"
        ;;
    *) : > "$output"; exec sleep 30 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        ffmpeg::Ready {
            path,
            encoder: ffmpeg::X264,
        }
    }

    #[cfg(unix)]
    fn fixture_job(output: &Path, gap: bool) -> ExportJob<'_> {
        let (entry, source) = if gap {
            (ExportEntry::Gap(ExportGap { gap_ms: 1000 }), None)
        } else {
            let clip = ExportClip {
                source_width: 256,
                source_height: 256,
                width: 256,
                height: 256,
                start_ms: 0,
                end_ms: 1000,
                ..clip()
            };
            (
                clip.into(),
                Some(ClipSource {
                    path: output.with_file_name("clip.mp4"),
                    ..ClipSource::default()
                }),
            )
        };
        ExportJob {
            output,
            plan: ExportPlan {
                clips: vec![entry],
                width: 256,
                height: 256,
                video_width: 256,
                video_height: 256,
                x: 0,
                y: 0,
                backdrop_bytes: 0,
                remove_noise: false,
                overlays: Vec::new(),
                audio: None,
                format: ExportFormat::Mp4,
            },
            sources: vec![source],
            audio_sources: vec![],
            layers: None,
            overlays: Vec::new(),
            fps: 4,
            bits_per_pixel: 0.1,
            noise_model: None,
        }
    }

    #[test]
    fn a_gif_is_named_like_the_video_and_kept_to_a_minute() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        let first = edited_path(&video, ExportFormat::Gif);
        assert_eq!(first, dir.path().join("clip (edited).gif"));
        fs::write(&first, b"gif").unwrap();
        for (format, name) in [
            (ExportFormat::Gif, "clip (edited 2).gif"),
            (ExportFormat::Mp4, "clip (edited 2).mp4"),
        ] {
            assert_eq!(edited_path(&video, format), dir.path().join(name));
        }

        let lasting = |ms: u64, format| ExportPlan {
            clips: vec![
                ExportClip {
                    start_ms: 0,
                    end_ms: ms,
                    ..clip()
                }
                .into(),
            ],
            format,
            ..plan()
        };
        assert_eq!(lasting(60_000, ExportFormat::Gif).check(), Ok(()));
        assert_eq!(lasting(60_001, ExportFormat::Mp4).check(), Ok(()));
        assert_eq!(
            lasting(60_001, ExportFormat::Gif).check(),
            Err("a GIF can be up to 60 seconds long".to_owned())
        );
    }

    #[test]
    fn sound_is_heard_unless_it_is_muted_or_there_is_none() {
        let path = PathBuf::from("clip.mp4");
        let heard = |gain, from| {
            PlacedSound {
                at_ms: 0,
                sound: ClipSound {
                    start_ms: 0,
                    end_ms: 1000,
                    gain,
                    from,
                },
            }
            .is_heard()
        };
        assert!(heard(0.1, SoundFrom::Video(&path)));
        assert!(!heard(0.0, SoundFrom::Video(&path)));
        assert!(!heard(1.0, SoundFrom::Silence));
    }

    #[test]
    fn a_plan_names_its_format_or_means_an_mp4() {
        let read = |extra: &str| {
            let text = format!(
                r#"{{"clips":[],"width":2,"height":2,"x":0,"y":0,"videoWidth":2,"videoHeight":2,"backdropBytes":0{extra}}}"#
            );
            serde_json::from_str::<ExportPlan>(&text).map(|plan| plan.format)
        };
        assert_eq!(read("").unwrap(), ExportFormat::Mp4);
        assert_eq!(read(r#","format":"gif""#).unwrap(), ExportFormat::Gif);
        assert!(read(r#","format":"webm""#).is_err());
        let progress = ExportProgress {
            stage: ExportStage::Sound,
            done: 1,
            total: 2,
        };
        assert_eq!(
            serde_json::to_value(progress).unwrap(),
            serde_json::json!({ "stage": "sound", "done": 1, "total": 2 })
        );
    }

    #[test]
    fn progress_is_reported_when_its_percentage_or_stage_changes() {
        let mut reported = Vec::new();
        let mut reporter = Reporter::new(|progress: ExportProgress| {
            reported.push((progress.stage, progress.done));
        });
        for done in [1, 2, 3, 100] {
            reporter.report(ExportStage::Frames, done, 300);
        }
        reporter.report(ExportStage::Sound, 1, 300);
        reporter.report(ExportStage::Sound, 400, 300);
        reporter.report(ExportStage::Sound, 0, 0);
        assert_eq!(
            reported,
            [
                (ExportStage::Frames, 1),
                (ExportStage::Frames, 3),
                (ExportStage::Frames, 100),
                (ExportStage::Sound, 1),
                (ExportStage::Sound, 300),
                (ExportStage::Sound, 0),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_after_a_frame_stops_clips_and_gaps_and_removes_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let ready = render_fixture(dir.path());
        let output = dir.path().join("edited.mp4");
        let silent = sidecar_path(&output, ".exporting.mp4");
        for gap in [false, true] {
            let cancelled = AtomicBool::new(false);
            let mut frames = Vec::new();
            let result = render(&ready, fixture_job(&output, gap), &cancelled, |progress| {
                frames.push(progress.done);
                cancel_when_created(&silent, &cancelled);
            });
            assert_eq!(result, Err("Export cancelled".into()));
            assert_eq!(frames, [1]);
            assert!(!silent.exists());
            assert!(!output.exists());
        }
    }

    #[cfg(unix)]
    fn cancel_when_created(path: &Path, cancelled: &AtomicBool) {
        let start = std::time::Instant::now();
        while !path.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "ffmpeg never created {}",
                path.display()
            );
            thread::sleep(Duration::from_millis(10));
        }
        cancelled.store(true, Ordering::Relaxed);
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_during_source_probe_stops_preflight() {
        let dir = tempfile::tempdir().unwrap();
        let ready = render_fixture(dir.path());
        fs::write(dir.path().join("clip.mp4"), []).unwrap();
        let probing = dir.path().join("clip.mp4.probing");
        let cancelled = AtomicBool::new(false);
        let start = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| cancel_when_created(&probing, &cancelled));
            let result = clip_sources(&ready.path, dir.path(), &plan(), &cancelled);
            assert_eq!(result.err().as_deref(), Some("Export cancelled"));
        });
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_during_audio_probe_stops_preflight() {
        let dir = tempfile::tempdir().unwrap();
        let ready = render_fixture(dir.path());
        fs::write(dir.path().join("clip.mp4"), []).unwrap();
        let probing = dir.path().join("clip.mp4.probing");
        let cancelled = AtomicBool::new(false);
        let plan = ExportPlan {
            audio: Some(vec![ExportAudio {
                source: "clip.mp4".to_owned(),
                start_ms: 0,
                end_ms: 1000,
                at_ms: 0,
                gain: 1.0,
            }]),
            ..plan()
        };
        let start = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| cancel_when_created(&probing, &cancelled));
            let result = sound_sources(&ready.path, dir.path(), &plan, &cancelled);
            assert_eq!(result.err().as_deref(), Some("Export cancelled"));
        });
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(
            sound_sources(&ready.path, dir.path(), &self::plan(), &cancelled)
                .is_ok_and(|sources| sources.is_empty())
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_during_encoder_finish_removes_unfinished_video() {
        let dir = tempfile::tempdir().unwrap();
        let ready = render_fixture(dir.path());
        let output = dir.path().join("edited.mp4");
        let silent = sidecar_path(&output, ".exporting.mp4");
        fs::write(dir.path().join("edited.exporting.mp4.hold"), []).unwrap();
        let finishing = dir.path().join("edited.exporting.mp4.finishing");
        let cancelled = AtomicBool::new(false);
        let start = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| cancel_when_created(&finishing, &cancelled));
            let result = render(&ready, fixture_job(&output, true), &cancelled, |_| {});
            assert_eq!(result, Err("Export cancelled".into()));
        });
        assert!(start.elapsed() < Duration::from_secs(20));
        assert!(!silent.exists());
        assert!(!output.exists());
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_during_mux_reaps_ffmpeg_and_removes_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let ready = render_fixture(dir.path());
        let output = dir.path().join("edited.mp4");
        let cancelled = AtomicBool::new(false);
        let start = std::time::Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| cancel_when_created(&output, &cancelled));
            let mut job = fixture_job(&output, true);
            job.plan.audio = Some(vec![ExportAudio {
                source: "clip.mp4".to_owned(),
                start_ms: 0,
                end_ms: 1000,
                at_ms: 0,
                gain: 1.0,
            }]);
            job.audio_sources.push(ClipSource {
                path: dir.path().join("clip.mp4"),
                has_audio: true,
                ..ClipSource::default()
            });
            let result = render(&ready, job, &cancelled, |_| {});
            assert_eq!(result, Err("Export cancelled".into()));
        });
        assert!(start.elapsed() < Duration::from_secs(20));
        assert!(!output.exists());
        assert!(!sidecar_path(&output, ".exporting.mp4").exists());
    }

    #[test]
    fn the_edits_sidecar_sits_beside_the_video() {
        assert_eq!(
            edits_path(Path::new(
                "/shots/recordings/Grab-it 2026-03-07 09-05-01.mp4"
            )),
            PathBuf::from("/shots/recordings/Grab-it 2026-03-07 09-05-01.edits.json")
        );
    }

    #[test]
    fn edits_round_trip_and_leave_the_video_alone() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        fs::write(&video, b"video").unwrap();
        assert_eq!(read_edits(&video), Ok(None));
        let edits = json!({
            "version": 1,
            "trim": { "startMs": 1250, "endMs": 9500 },
            "backdrop": { "fill": "ocean", "padding": 64, "radius": 36, "shadow": true, "aspect": "9:16" },
        });
        write_edits(&video, &edits).unwrap();
        assert!(dir.path().join("clip.edits.json").is_file());
        assert!(!dir.path().join("clip.edits.tmp").exists());
        assert_eq!(read_edits(&video), Ok(Some(edits)));
        assert_eq!(fs::read(&video).unwrap(), b"video");
    }

    #[test]
    fn captions_need_valid_cues_and_the_captions_version() {
        let cue = json!({ "id": "c1", "startMs": 0, "endMs": 1500, "text": "Hello" });
        let with =
            |version: u64, captions: Value| json!({ "version": version, "captions": captions });
        assert!(
            validate_edits(&with(
                CAPTIONS_VERSION,
                json!({ "burnIn": true, "cues": [cue.clone()] })
            ))
            .is_ok()
        );
        assert!(
            validate_edits(&with(
                CAPTIONS_VERSION - 1,
                json!({ "burnIn": true, "cues": [cue.clone()] })
            ))
            .is_err()
        );
        assert!(validate_edits(&with(1, json!({ "burnIn": false, "cues": [] }))).is_ok());
        assert!(validate_edits(&with(CAPTIONS_VERSION, json!([]))).is_err());
        assert!(validate_edits(&with(CAPTIONS_VERSION, json!({ "burnIn": "yes" }))).is_err());
        assert!(validate_edits(&with(CAPTIONS_VERSION, json!({ "cues": {} }))).is_err());
        assert!(validate_edits(&with(CAPTIONS_VERSION, json!({ "style": 3 }))).is_err());
        let bad = |change: Value| {
            let mut cue = cue.clone();
            cue.as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            validate_edits(&with(CAPTIONS_VERSION, json!({ "cues": [cue] }))).is_err()
        };
        assert!(bad(json!({ "id": "" })));
        assert!(bad(json!({ "text": 3 })));
        assert!(bad(json!({ "endMs": 0 })));
        assert!(bad(json!({ "startMs": -1 })));
        assert!(bad(json!({ "source": "../escape.mp4" })));
        assert!(!bad(json!({ "source": "2026-05/talk.mp4" })));
    }

    #[test]
    fn unknown_or_broken_edits_are_refused() {
        assert!(validate_edits(&json!({ "version": EDITS_VERSION + 1 })).is_err());
        assert!(validate_edits(&json!({ "version": EDITS_VERSION })).is_ok());
        assert!(validate_edits(&json!({})).is_err());
        assert!(validate_edits(&json!({ "version": 1 })).is_ok());
        assert!(validate_edits(&json!({ "version": 1, "trim": null })).is_ok());
        assert!(validate_edits(&json!({ "version": 1, "zooms": [] })).is_ok());
        assert!(validate_edits(&json!({ "version": 1, "zooms": { "startMs": 0 } })).is_err());
        assert!(
            validate_edits(&json!({ "version": 1, "trim": { "startMs": 5, "endMs": 5 } })).is_err()
        );
        assert!(
            validate_edits(&json!({ "version": 1, "trim": { "startMs": -1, "endMs": 5 } }))
                .is_err()
        );

        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        fs::write(dir.path().join("clip.edits.json"), "{").unwrap();
        assert!(read_edits(&video).is_err());
        assert!(write_edits(&video, &json!({ "version": 9 })).is_err());
    }

    #[test]
    fn edits_hold_tracks_from_tracks_version() {
        let clip =
            json!({ "id": "c1", "source": "a.mp4", "startMs": 0, "endMs": 4000, "link": "l" });
        let sound =
            json!({ "id": "s1", "source": "a.mp4", "startMs": 0, "endMs": 4000, "atMs": 500 });
        let tracks = |main: Value, audio: Value| {
            json!({ "version": TRACKS_VERSION, "tracks": [
                { "id": "video-1", "name": "Video 1", "kind": "video", "clips": main },
                { "id": "audio-1", "name": "Audio 1", "kind": "audio", "locked": true, "clips": audio },
            ] })
        };
        assert!(
            validate_edits(&tracks(
                json!([clip.clone(), { "id": "g", "gapMs": 500 }]),
                json!([sound.clone()])
            ))
            .is_ok()
        );
        let mut older = tracks(json!([clip.clone()]), json!([]));
        older["version"] = json!(TRACKS_VERSION - 1);
        assert!(validate_edits(&older).is_err());
        assert!(validate_edits(&tracks(json!([clip.clone()]), json!([clip.clone()]))).is_ok());
        assert!(
            validate_edits(
                &json!({ "version": TRACKS_VERSION, "tracks": [{ "id": "t", "kind": "text", "clips": [] }] })
            )
            .is_ok()
        );
        assert!(validate_edits(&json!({ "version": TRACKS_VERSION, "tracks": {} })).is_err());
    }

    #[test]
    fn edits_hold_volumes_from_volume_version() {
        let tracks = |version: u64, audio: Value| {
            json!({ "version": version, "tracks": [
                { "id": "audio-1", "name": "Audio 1", "kind": "audio", "clips": [audio] },
            ] })
        };
        let clip = |key: &str, value: Value| {
            let mut clip =
                json!({ "id": "s1", "source": "a.mp4", "startMs": 0, "endMs": 4000, "atMs": 0 });
            clip[key] = value;
            clip
        };
        let track = |key: &str, value: Value| {
            let mut edits = tracks(VOLUME_VERSION, clip("atMs", json!(0)));
            edits["tracks"][0][key] = value;
            edits
        };
        for (key, value, valid) in [
            ("volume", json!(0), true),
            ("volume", json!(62.5), true),
            ("volume", json!(100), true),
            ("volume", json!(101), false),
            ("volume", json!(-1), false),
            ("volume", json!("50"), false),
            ("muted", json!(true), true),
            ("muted", json!("yes"), false),
        ] {
            let on_clip = tracks(VOLUME_VERSION, clip(key, value.clone()));
            assert_eq!(validate_edits(&on_clip).is_ok(), valid, "{key} {value}");
            assert_eq!(
                validate_edits(&track(key, value.clone())).is_ok(),
                valid,
                "track {key} {value}"
            );
        }
        let unknown_before = tracks(TRACKS_VERSION, clip("volume", json!("loud")));
        assert!(validate_edits(&unknown_before).is_ok());
    }

    fn heard_at(path: &str, kept: Option<KeptSound>) -> ClipSource {
        ClipSource {
            path: PathBuf::from(path),
            has_audio: true,
            kept,
            ..ClipSource::default()
        }
    }

    #[test]
    fn export_sound_mixes_the_plans_audio_through_sound_from() {
        let audio = |at_ms| ExportAudio {
            source: "clip.mp4".to_owned(),
            start_ms: 0,
            end_ms: 2000,
            at_ms,
            gain: 0.5,
        };
        let plan = ExportPlan {
            remove_noise: true,
            audio: Some(vec![audio(500), audio(3000)]),
            ..plan()
        };
        let kept = KeptSound {
            file: PathBuf::from("/rec/clip.sound.m4a"),
            system: false,
        };
        let model = Path::new("/opt/grab-it/noise-models/bd.rnnn");
        let sources = [Some(heard_at("/rec/clip.mp4", None))];
        let audio_sources = [
            heard_at("/rec/clip.mp4", Some(kept.clone())),
            heard_at("/rec/other.mp4", None),
        ];
        let placed = export_sound(&plan, &sources, &audio_sources, Some(model)).unwrap();
        assert_eq!(
            placed.iter().map(|each| each.at_ms).collect::<Vec<_>>(),
            [500, 3000]
        );
        assert_eq!(
            placed[0].sound.from,
            SoundFrom::Kept {
                kept: &kept,
                noise_model: Some(model)
            }
        );
        assert_eq!(
            export_sound(&plan, &sources, &audio_sources[..1], Some(model))
                .err()
                .as_deref(),
            Some("every sound needs its recording")
        );
        let mut joined = self::plan();
        joined
            .clips
            .push(ExportEntry::Gap(ExportGap { gap_ms: 1500 }));
        joined.clips.push(clip().into());
        let sources = [
            Some(heard_at("/rec/clip.mp4", None)),
            None,
            Some(heard_at("/rec/clip.mp4", None)),
        ];
        let placed = export_sound(&joined, &sources, &[], None).unwrap();
        assert_eq!(
            placed
                .iter()
                .map(|each| (each.at_ms, each.sound.from))
                .collect::<Vec<_>>(),
            [
                (0, SoundFrom::Video(Path::new("/rec/clip.mp4"))),
                (8250, SoundFrom::Silence),
                (9750, SoundFrom::Video(Path::new("/rec/clip.mp4"))),
            ]
        );
    }

    #[test]
    fn version_3_clips_may_hold_gaps() {
        let clip = json!({ "id": "c1", "source": "a.mp4", "startMs": 0, "endMs": 4000 });
        let gap = |ms: f64| json!({ "id": "g1", "gapMs": ms });
        assert!(validate_edits(&json!({ "version": 3 })).is_ok());
        assert!(
            validate_edits(&json!({ "version": 3, "clips": [clip.clone(), gap(1500.0)] })).is_ok()
        );
        assert!(validate_edits(&json!({ "version": 3, "clips": [clip.clone()] })).is_ok());
        assert!(
            validate_edits(&json!({ "version": 2, "clips": [clip.clone(), gap(1500.0)] })).is_err()
        );
        assert!(validate_edits(&json!({ "version": 3, "clips": [gap(0.0)] })).is_err());
        assert!(validate_edits(&json!({ "version": 3, "clips": [gap(-5.0)] })).is_err());
        assert!(validate_edits(&json!({ "version": 3, "clips": [{ "gapMs": 1000 }] })).is_err());
        assert!(
            validate_edits(&json!({ "version": 3, "clips": [{ "id": "g", "gapMs": "1" }] }))
                .is_err()
        );
    }

    #[test]
    fn version_2_edits_hold_a_list_of_clips() {
        let clip = |source: &str, start: f64, end: f64| json!({ "id": "c1", "source": source, "startMs": start, "endMs": end });
        assert!(validate_edits(&json!({ "version": 2 })).is_ok());
        assert!(
            validate_edits(&json!({
                "version": 2,
                "clips": [clip("a.mp4", 0.0, 4000.0), clip("b.mp4", 500.0, 2500.0)],
            }))
            .is_ok()
        );
        assert!(
            validate_edits(&json!({ "version": 1, "clips": [clip("a.mp4", 0.0, 1.0)] })).is_err()
        );
        assert!(validate_edits(&json!({ "version": 2, "clips": {} })).is_err());
        for source in ["../a.mp4", "sub/a.mp4", "C:\\a.mp4", ""] {
            assert!(
                validate_edits(&json!({ "version": 2, "clips": [clip(source, 0.0, 1.0)] }))
                    .is_err(),
                "{source}"
            );
        }
        assert!(
            validate_edits(&json!({ "version": 2, "clips": [clip("a.mp4", 5.0, 5.0)] })).is_err()
        );
        assert!(
            validate_edits(
                &json!({ "version": 2, "clips": [{ "source": "a.mp4", "startMs": 0, "endMs": 1 }] })
            )
            .is_err()
        );
    }

    #[test]
    fn version_4_round_trips_flat_and_month_qualified_recording_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("own.mp4");
        let edits = json!({
            "version": 4,
            "clips": [
                { "id": "c1", "source": "2026-03/same.mp4", "startMs": 0, "endMs": 1500 },
                { "id": "g1", "gapMs": 200 },
                { "id": "c2", "source": "2026-04/same.MP4", "startMs": 500, "endMs": 1800 },
                { "id": "c3", "source": "legacy.mp4", "startMs": 500, "endMs": 1800 },
            ],
            "zooms": [{
                "id": "z1", "source": "2026-04/same.MP4", "startMs": 500, "endMs": 1800,
                "scale": 2, "focus": { "kind": "cursor" },
            }],
        });
        write_edits(&path, &edits).unwrap();
        assert_eq!(read_edits(&path).unwrap(), Some(edits.clone()));
        let mut legacy_version = edits.clone();
        legacy_version["version"] = json!(3);
        assert!(validate_edits(&legacy_version).is_err());
        let mut invalid = edits;
        invalid["clips"][0]["source"] = json!("2026-03/../own.mp4");
        assert!(validate_edits(&invalid).is_err());
    }

    #[test]
    fn the_frame_rate_comes_from_the_pointer_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        assert_eq!(recording_fps(&video), 30);
        fs::write(
            dir.path().join("clip.cursor.json"),
            r#"{"version":1,"fps":60}"#,
        )
        .unwrap();
        assert_eq!(recording_fps(&video), 60);
        fs::write(dir.path().join("clip.cursor.json"), r#"{"fps":0}"#).unwrap();
        assert_eq!(recording_fps(&video), 30);
    }

    #[test]
    fn a_video_without_a_sidecar_has_its_own_frame_rate() {
        let said = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip (edited).mp4':\n  \
                    Duration: 00:00:08.25, start: 0.000000, bitrate: 4016 kb/s\n  \
                    Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(progressive), \
                    1080x1920, 3858 kb/s, 60 fps, 60 tbr, 15360 tbn (default)\n  \
                    Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, mono, fltp, 159 kb/s\n\
                    At least one output file must be specified\n";
        assert_eq!(parse_stream_fps(said), Some(60));
        assert_eq!(
            parse_stream_fps("  Stream #0:0: Video: h264, yuv420p, 640x480, 29.97 fps, 29.97 tbr"),
            Some(30)
        );
        for (rates, fps) in [
            ("6.26 fps, 30 tbr, 15360 tbn", 30),
            ("10 fps, 90k tbr, 90k tbn", 30),
            ("29.98 fps, 30 tbr, 600 tbn", 30),
            ("29.97 fps, 600 tbr, 600 tbn", 30),
            ("44.1 fps, 60 tbr, 90k tbn", 60),
            ("48.3 fps, 1k tbr, 16k tbn", 60),
            ("120 fps, 120 tbr, 15360 tbn", 120),
            ("119.8 fps, 240 tbr, 15360 tbn", 120),
            ("24 fps, 24 tbr, 12288 tbn", 24),
            ("25 fps", 25),
        ] {
            let line = format!("  Stream #0:0: Video: h264, yuv420p, 640x480, 9 kb/s, {rates}");
            assert_eq!(parse_stream_fps(&line), Some(fps), "{rates}");
        }
        assert_eq!(
            parse_stream_fps("  Stream #0:1: Audio: aac, 48000 Hz"),
            None
        );
        assert_eq!(parse_stream_fps(""), None);
    }

    #[test]
    fn exports_never_overwrite_the_original_or_an_earlier_export() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("Grab-it 2026-03-07 09-05-01.mp4");
        fs::write(&video, b"video").unwrap();
        let first = edited_path(&video, ExportFormat::Mp4);
        assert_eq!(
            first,
            dir.path().join("Grab-it 2026-03-07 09-05-01 (edited).mp4")
        );
        fs::write(&first, b"edited").unwrap();
        assert_eq!(
            edited_path(&video, ExportFormat::Mp4),
            dir.path()
                .join("Grab-it 2026-03-07 09-05-01 (edited 2).mp4")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_given_the_exports_name_meanwhile_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let ready = render_fixture(dir.path());
        let original = dir.path().join("tour.mp4");
        let named = dir.path().join("tour (edited).mp4");
        let unfinished = sidecar_path(&original, EDITED_SUFFIX);
        let left = || {
            let mut names: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with("tour"))
                .collect();
            names.sort();
            names
        };

        let cancelled = AtomicBool::new(false);
        let stopped = render(&ready, fixture_job(&unfinished, true), &cancelled, |_| {
            fs::write(&named, b"another recording").unwrap();
            cancelled.store(true, Ordering::Relaxed);
        });
        assert_eq!(stopped, Err("Export cancelled".into()));
        assert_eq!(left(), ["tour (edited).mp4"]);

        fs::remove_file(&named).unwrap();
        let running = AtomicBool::new(false);
        render(&ready, fixture_job(&unfinished, true), &running, |_| {
            fs::write(&named, b"another recording").unwrap();
        })
        .unwrap();
        let output = publish(&unfinished, &original, ExportFormat::Mp4).unwrap();
        assert_eq!(output, dir.path().join("tour (edited 2).mp4"));
        assert_eq!(fs::read(&named).unwrap(), b"another recording");
        assert!(fs::metadata(&output).unwrap().len() > 0);
        assert_eq!(left(), ["tour (edited 2).mp4", "tour (edited).mp4"]);
    }

    #[test]
    fn exports_take_no_name_whose_edits_or_thumbnail_are_still_there() {
        let dir = tempfile::tempdir().unwrap();
        let recordings = dir.path().join("recordings");
        fs::create_dir_all(&recordings).unwrap();
        let video = recordings.join("clip.mp4");
        let first = recordings.join("clip (edited).mp4");
        let next = recordings.join("clip (edited 2).mp4");
        for left in [
            edits_path(&first),
            crate::record::cursor_path(&first),
            crate::record::sound_path(&first),
            crate::transcribe::transcript_path(&first),
            crate::library::thumb_path(&first),
            crate::capture::meta_path(&first),
            crate::capture::annotations_path(&first),
            first.with_extension("gif"),
        ] {
            assert_eq!(edited_path(&video, ExportFormat::Mp4), first);
            fs::create_dir_all(left.parent().unwrap()).unwrap();
            fs::write(&left, b"old").unwrap();
            assert_eq!(
                edited_path(&video, ExportFormat::Mp4),
                next,
                "{}",
                left.display()
            );
            fs::remove_file(&left).unwrap();
        }
    }

    #[test]
    fn only_mp4s_in_the_recordings_folder_are_served() {
        let dir = tempfile::tempdir().unwrap();
        let recordings = dir.path().join("recordings");
        fs::create_dir_all(&recordings).unwrap();
        let clip = recordings.join("clip.MP4");
        fs::write(&clip, b"video").unwrap();
        fs::write(recordings.join("clip.cursor.json"), b"{}").unwrap();
        fs::write(dir.path().join("secret.mp4"), b"no").unwrap();

        assert_eq!(
            allowed_video(&recordings, &clip),
            Some(fs::canonicalize(&clip).unwrap())
        );
        assert_eq!(
            allowed_video(&recordings, &recordings.join("..").join("secret.mp4")),
            None
        );
        assert_eq!(
            allowed_video(&recordings, &recordings.join("clip.cursor.json")),
            None
        );
        assert_eq!(
            allowed_video(&recordings, &recordings.join("gone.mp4")),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_the_recordings_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let recordings = dir.path().join("recordings");
        fs::create_dir_all(&recordings).unwrap();
        let outside = dir.path().join("outside.mp4");
        fs::write(&outside, b"no").unwrap();
        let link = recordings.join("link.mp4");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert_eq!(allowed_video(&recordings, &link), None);

        std::os::unix::fs::symlink(dir.path(), recordings.join("2026-04")).unwrap();
        assert!(source_file(&recordings, "2026-04/outside.mp4").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn registered_alias_uses_the_original_root_for_legacy_joins() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("video archive");
        let configured = dir.path().join(RECORDINGS_DIR);
        fs::create_dir(&target).unwrap();
        symlink(&target, &configured).unwrap();
        let own = target.join("original.mp4");
        let another = target.join("another.mp4");
        for path in [&own, &another] {
            fs::write(path, b"video").unwrap();
        }
        let edits = json!({
            "version": 2,
            "clips": [
                { "id": "own", "source": "original.mp4", "startMs": 0, "endMs": 4000 },
                { "id": "other", "source": "another.mp4", "startMs": 500, "endMs": 2500 }
            ],
        });
        write_edits(&own, &edits).unwrap();

        let state = RecordingEditorState::default();
        let own = fs::canonicalize(own).unwrap();
        state.register("editor", &own, &configured).unwrap();
        let recording = state.recording_for("editor").unwrap();
        assert_eq!(recording.source, "original.mp4");
        assert_eq!(
            recording.recordings_folder,
            fs::canonicalize(&target).unwrap()
        );
        assert_eq!(read_edits(&recording.path).unwrap(), Some(edits));

        fs::remove_file(configured).unwrap();
        assert_eq!(
            state.source_for("editor", "another.mp4").unwrap(),
            fs::canonicalize(another).unwrap()
        );
    }

    #[test]
    fn request_paths_are_uri_decoded() {
        assert_eq!(
            requested_path("/%2Fshots%2Frecordings%2FGrab-it%202026.mp4"),
            Some(PathBuf::from("/shots/recordings/Grab-it 2026.mp4"))
        );
        assert_eq!(requested_path("/"), None);
        assert_eq!(requested_path("/%zz"), None);
    }

    #[test]
    fn ranges_are_read_as_players_send_them() {
        let len = 10 * MAX_CHUNK;
        assert_eq!(parse_range(None, len), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-99"), len), Ok(Some((0, 99))));
        assert_eq!(
            parse_range(Some("bytes=100-"), len),
            Ok(Some((100, 100 + MAX_CHUNK - 1)))
        );
        assert_eq!(parse_range(Some("bytes=100-"), 500), Ok(Some((100, 499))));
        assert_eq!(parse_range(Some("bytes=10-9999"), 500), Ok(Some((10, 499))));
        assert_eq!(parse_range(Some("bytes=-100"), 500), Ok(Some((400, 499))));
        assert_eq!(parse_range(Some("bytes=0-1, 5-9"), 500), Ok(Some((0, 1))));
        assert_eq!(parse_range(Some("bytes=500-"), 500), Err(Unsatisfiable));
        assert_eq!(parse_range(Some("bytes=9-3"), 500), Err(Unsatisfiable));
        assert_eq!(parse_range(Some("items=0-1"), 500), Err(Unsatisfiable));
        assert_eq!(parse_range(Some("bytes=-0"), 500), Err(Unsatisfiable));
    }

    #[test]
    fn a_range_is_answered_with_just_those_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("clip.mp4");
        fs::write(&clip, b"0123456789").unwrap();

        let part = video_response(&clip, Some("bytes=2-5"));
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.body(), b"2345");
        assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 2-5/10");
        assert_eq!(part.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(part.headers()[header::CONTENT_TYPE], "video/mp4");

        let whole = video_response(&clip, None);
        assert_eq!(whole.status(), StatusCode::OK);
        assert_eq!(whole.body(), b"0123456789");

        assert!(
            part.headers()[header::ACCESS_CONTROL_EXPOSE_HEADERS]
                .to_str()
                .unwrap()
                .contains("Content-Range")
        );
        let asked = preflight();
        assert_eq!(asked.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            asked.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS],
            "Range"
        );

        let past = video_response(&clip, Some("bytes=20-"));
        assert_eq!(past.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(past.headers()[header::CONTENT_RANGE], "bytes */10");
    }

    #[test]
    fn plans_must_fit_and_be_even() {
        assert_eq!(plan().check(), Ok(()));
        assert!(
            ExportPlan {
                width: 1081,
                ..plan()
            }
            .check()
            .is_err()
        );
        assert!(
            ExportPlan {
                height: 8192,
                ..plan()
            }
            .check()
            .is_err()
        );
        assert!(ExportPlan { x: 200, ..plan() }.check().is_err());
        assert!(
            ExportPlan {
                video_height: 0,
                ..plan()
            }
            .check()
            .is_err()
        );
        assert!(
            ExportPlan {
                clips: Vec::new(),
                ..plan()
            }
            .check()
            .is_err()
        );
        let with = |clip: ExportClip| ExportPlan {
            clips: vec![self::clip().into(), clip.into()],
            ..plan()
        };
        assert!(
            with(ExportClip {
                end_ms: 1250,
                ..clip()
            })
            .check()
            .is_err()
        );
        assert!(with(ExportClip { x: 2, ..clip() }).check().is_err());
        assert!(
            with(ExportClip {
                source_width: 0,
                ..clip()
            })
            .check()
            .is_err()
        );
        assert_eq!(plan().frames(60), 495);
        assert!(
            with(ExportClip {
                end_ms: 1249,
                ..clip()
            })
            .check()
            .is_err()
        );
    }

    #[test]
    fn gaps_come_with_the_plan_and_count_their_frames() {
        let plan: ExportPlan = serde_json::from_str(
            r#"{"clips":[{"gapMs":1000},{"source":"a.mp4","startMs":0,"endMs":5000,
                "sourceWidth":1920,"sourceHeight":1080,"x":0,"y":0,"width":1920,"height":1080},
                {"gapMs":2500}],
                "width":1920,"height":1080,"x":0,"y":0,
                "videoWidth":1920,"videoHeight":1080,"backdropBytes":0}"#,
        )
        .unwrap();
        assert_eq!(plan.clips[0], ExportEntry::Gap(ExportGap { gap_ms: 1000 }));
        assert!(plan.clips[1].clip().is_some());
        assert_eq!(plan.check(), Ok(()));
        assert_eq!(plan.duration_ms(), 8500);
        assert_eq!(plan.frames(30), 30 + 150 + 75);
        let gaps = ExportPlan {
            clips: vec![ExportEntry::Gap(ExportGap { gap_ms: 1000 })],
            ..plan.clone()
        };
        assert!(gaps.check().is_err());
        let short = ExportPlan {
            clips: vec![
                plan.clips[1].clone(),
                ExportEntry::Gap(ExportGap { gap_ms: 0 }),
            ],
            ..plan
        };
        assert!(short.check().is_err());
    }

    #[test]
    fn flattened_picture_accepts_short_clips_and_gaps_without_rounding_each_up() {
        let plan = ExportPlan {
            clips: vec![
                ExportClip {
                    end_ms: 1300,
                    ..clip()
                }
                .into(),
                ExportEntry::Gap(ExportGap { gap_ms: 50 }),
                ExportClip {
                    end_ms: 1251,
                    ..clip()
                }
                .into(),
            ],
            ..plan()
        };
        assert_eq!(plan.check(), Ok(()));
        assert_eq!(plan.duration_ms(), 101);
        assert_eq!(frames_until(50, 30), 2);
        assert_eq!(frames_until(100, 30), 3);
        assert_eq!(plan.frames(30), 4);
    }

    #[test]
    fn a_gap_plays_silence() {
        let gap = ExportEntry::Gap(ExportGap { gap_ms: 1500 });
        let sound = ClipSound::of(&gap, SoundFrom::Video(Path::new("/rec/clip.mp4")));
        assert_eq!(sound.duration_ms(), 1500);
        assert_eq!(clip_sound_args(&sound, AtSoundEnd::Silence), None);
    }

    #[test]
    fn the_sequence_runs_over_all_its_clips() {
        let second = ExportClip {
            source: "other.mp4".to_owned(),
            start_ms: 0,
            end_ms: 2000,
            source_width: 1280,
            source_height: 1024,
            x: 142,
            y: 0,
            width: 676,
            height: 540,
            zooms: Vec::new(),
        };
        let plan = ExportPlan {
            clips: vec![clip().into(), second.into()],
            ..plan()
        };
        assert_eq!(plan.check(), Ok(()));
        assert_eq!(plan.duration_ms(), 10_250);
        assert_eq!(plan.frames(30), 248 + 60);
        assert_eq!(plan.clips[1].clip().unwrap().decode_size(), (676, 540));
    }

    #[test]
    fn a_narrower_clip_sits_in_black_bars() {
        let narrow = ExportClip {
            x: 1,
            y: 0,
            width: 2,
            height: 2,
            ..clip()
        };
        let mut boxed = black(4, 2);
        place_in_box(&[9u8; 16], &narrow, &mut boxed, 4);
        let pixel = |x: usize, y: usize| &boxed[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(1, 0), [9, 9, 9, 9]);
        assert_eq!(pixel(2, 1), [9, 9, 9, 9]);
        assert_eq!(pixel(3, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn trimmed_frames_are_decoded_at_the_size_they_take_on_the_backdrop() {
        assert_eq!(
            strings(decode_args(
                &sounding(false, false),
                &clip(),
                60,
                75_000_000,
                495
            )),
            "-hide_banner -loglevel error -xerror -copyts -start_at_zero -ss 0.250 -noaccurate_seek \
             -i /rec/clip.mp4 -frames:v 495 -map 0:v:0 -an \
             -vf settb=1/60000000,setpts=PTS-75000000,tpad=stop=-1:stop_mode=clone,fps=60:start_time=0:round=up,scale=960:540:flags=bicubic,format=rgba \
             -f rawvideo -pix_fmt rgba pipe:1"
        );
    }

    fn zoomed(zooms: Vec<Zoom>) -> ExportClip {
        ExportClip { zooms, ..clip() }
    }

    fn area_zoom(scale: f64) -> Zoom {
        Zoom {
            start_ms: 2000.0,
            end_ms: 4000.0,
            scale,
            focus: zoom::Focus::Area { x: 0.5, y: 0.5 },
        }
    }

    #[test]
    fn clips_come_with_the_plan() {
        let plan: ExportPlan = serde_json::from_str(
            r#"{"clips":[{"source":"a.mp4","startMs":0,"endMs":5000,
                "sourceWidth":1920,"sourceHeight":1080,"x":0,"y":0,"width":1920,"height":1080,
                "zooms":[{"id":"z1","startMs":1000,"endMs":3000,"scale":2,"focus":{"kind":"cursor"}}]},
                {"source":"b.mp4","startMs":500,"endMs":1500,
                "sourceWidth":640,"sourceHeight":480,"x":240,"y":0,"width":1440,"height":1080}],
                "width":1920,"height":1080,"x":0,"y":0,
                "videoWidth":1920,"videoHeight":1080,"backdropBytes":0}"#,
        )
        .unwrap();
        assert_eq!(plan.clips.len(), 2);
        assert_eq!(plan.clips[0].clip().unwrap().zooms.len(), 1);
        assert!(plan.clips[1].clip().unwrap().zooms.is_empty());
        assert_eq!(plan.check(), Ok(()));
    }

    #[test]
    fn zoomed_clips_need_sound_zooms() {
        let plan = |zooms| ExportPlan {
            clips: vec![zoomed(zooms).into()],
            ..plan()
        };
        assert_eq!(plan(vec![area_zoom(2.0)]).check(), Ok(()));
        assert!(plan(vec![area_zoom(12.0)]).check().is_err());
    }

    #[test]
    fn zoomed_frames_are_decoded_large_enough_to_stay_sharp() {
        assert_eq!(clip().decode_size(), (960, 540));
        assert_eq!(zoomed(vec![area_zoom(2.0)]).decode_size(), (1920, 1080));
        assert_eq!(zoomed(vec![area_zoom(1.5)]).decode_size(), (1440, 810));
        assert_eq!(zoomed(vec![area_zoom(4.0)]).decode_size(), (1920, 1080));
        assert!(
            strings(decode_args(
                &sounding(false, false),
                &zoomed(vec![area_zoom(1.5)]),
                60,
                75_000_000,
                495
            ))
            .contains("scale=1440:810:flags=bicubic,format=rgba")
        );
    }

    #[test]
    fn clip_sources_are_bare_names_of_recordings() {
        let dir = tempfile::tempdir().unwrap();
        let recordings = dir.path().join("recordings");
        fs::create_dir_all(recordings.join("sub")).unwrap();
        fs::write(recordings.join("a.mp4"), b"video").unwrap();
        fs::write(recordings.join("sub").join("b.mp4"), b"video").unwrap();
        fs::write(recordings.join("a.gif"), b"gif").unwrap();
        fs::write(dir.path().join("outside.mp4"), b"video").unwrap();
        assert_eq!(
            source_file(&recordings, "a.mp4"),
            Ok(fs::canonicalize(recordings.join("a.mp4")).unwrap())
        );
        for refused in ["gone.mp4", "a.gif", "../outside.mp4", "sub/b.mp4", "", ".."] {
            assert!(source_file(&recordings, refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn frames_are_laid_over_the_backdrop_through_the_mask() {
        let plan = ExportPlan {
            width: 4,
            height: 2,
            x: 1,
            y: 0,
            video_width: 2,
            video_height: 2,
            backdrop_bytes: 1,
            remove_noise: false,
            ..plan()
        };
        let backdrop = RgbaImage::from_pixel(4, 2, Rgba([0, 0, 200, 255]));
        let mut mask = RgbaImage::new(4, 2);
        mask.put_pixel(1, 0, Rgba([255, 255, 255, 255]));
        mask.put_pixel(2, 0, Rgba([255, 255, 255, 255]));
        mask.put_pixel(1, 1, Rgba([255, 255, 255, 255]));
        mask.put_pixel(2, 1, Rgba([255, 255, 255, 128]));
        let composer = Composer::new(backdrop, &mask, &plan).unwrap();
        let red = [255, 0, 0, 255].repeat(4);
        let mut out = RgbaImage::from_pixel(4, 2, Rgba([9, 9, 9, 9]));
        composer.compose_into(&red, &mut out);
        assert_eq!(out.get_pixel(0, 0), &Rgba([0, 0, 200, 255]));
        assert_eq!(out.get_pixel(1, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(out.get_pixel(2, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(out.get_pixel(1, 1), &Rgba([255, 0, 0, 255]));
        assert_eq!(out.get_pixel(2, 1), &Rgba([128, 0, 100, 255]));
        assert_eq!(out.get_pixel(3, 1), &Rgba([0, 0, 200, 255]));

        let wrong = RgbaImage::new(2, 2);
        assert!(Composer::new(wrong, &mask, &plan).is_err());
    }

    #[test]
    fn the_body_is_the_backdrop_then_the_mask() {
        let png = |colour: [u8; 4]| {
            let mut bytes = Vec::new();
            RgbaImage::from_pixel(2, 2, Rgba(colour))
                .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
                .unwrap();
            bytes
        };
        let backdrop = png([1, 2, 3, 255]);
        let mask = png([255, 255, 255, 0]);
        let plan = ExportPlan {
            backdrop_bytes: backdrop.len(),
            remove_noise: false,
            ..plan()
        };
        let body = [backdrop.clone(), mask].concat();
        let (read_backdrop, read_mask) = backdrop_and_mask(&body, &plan).unwrap().unwrap();
        assert_eq!(read_backdrop.get_pixel(0, 0), &Rgba([1, 2, 3, 255]));
        assert_eq!(read_mask.get_pixel(1, 1).0[3], 0);

        assert_eq!(
            backdrop_and_mask(
                &[],
                &ExportPlan {
                    backdrop_bytes: 0,
                    remove_noise: false,
                    ..self::plan()
                }
            ),
            Ok(None)
        );
        assert!(backdrop_and_mask(&backdrop, &plan).is_err());
    }

    fn overlay(start_ms: u64, end_ms: u64) -> ExportOverlay {
        ExportOverlay {
            start_ms,
            end_ms,
            x: 10,
            y: 1800,
            width: 200,
            height: 100,
            bytes: 64,
        }
    }

    #[test]
    fn overlays_come_with_the_plan_and_are_none_without_them() {
        let json = |extra: &str| {
            format!(
                r#"{{"clips":[{{"source":"a.mp4","startMs":0,"endMs":5000,
                    "sourceWidth":1920,"sourceHeight":1080,"x":0,"y":0,"width":1920,"height":1080}}],
                    "width":1920,"height":1080,"x":0,"y":0,
                    "videoWidth":1920,"videoHeight":1080,"backdropBytes":0{extra}}}"#
            )
        };
        let plan = |extra: &str| serde_json::from_str::<ExportPlan>(&json(extra)).unwrap();
        assert!(plan("").overlays.is_empty());
        assert_eq!(
            plan(
                r#","overlays":[{"startMs":100,"endMs":900,"x":4,"y":8,"width":20,"height":10,"bytes":55}]"#
            )
            .overlays,
            vec![ExportOverlay {
                start_ms: 100,
                end_ms: 900,
                x: 4,
                y: 8,
                width: 20,
                height: 10,
                bytes: 55,
            }]
        );
    }

    #[test]
    fn overlays_must_fit_and_show_for_a_while() {
        let with = |overlay: ExportOverlay| ExportPlan {
            overlays: vec![overlay],
            ..plan()
        };
        assert_eq!(with(overlay(0, 1000)).check(), Ok(()));
        assert_eq!(
            with(ExportOverlay {
                x: 880,
                y: 1820,
                ..overlay(0, 1000)
            })
            .check(),
            Ok(())
        );
        for refused in [
            overlay(1000, 1000),
            overlay(2000, 1000),
            ExportOverlay {
                x: 881,
                ..overlay(0, 1000)
            },
            ExportOverlay {
                y: 1821,
                ..overlay(0, 1000)
            },
            ExportOverlay {
                width: 0,
                ..overlay(0, 1000)
            },
            ExportOverlay {
                bytes: 0,
                ..overlay(0, 1000)
            },
            ExportOverlay {
                x: u32::MAX,
                ..overlay(0, 1000)
            },
        ] {
            assert!(with(refused.clone()).check().is_err(), "{refused:?}");
        }
    }

    #[test]
    fn overlay_pngs_follow_the_mask_in_the_body() {
        let png = |colour: [u8; 4], width: u32, height: u32| {
            let mut bytes = Vec::new();
            RgbaImage::from_pixel(width, height, Rgba(colour))
                .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
                .unwrap();
            bytes
        };
        let backdrop = png([1, 2, 3, 255], 2, 2);
        let mask = png([255, 255, 255, 0], 2, 2);
        let first = png([9, 9, 9, 255], 3, 1);
        let second = png([7, 7, 7, 128], 1, 2);
        let overlays = vec![
            ExportOverlay {
                width: 3,
                height: 1,
                bytes: first.len(),
                ..overlay(0, 500)
            },
            ExportOverlay {
                width: 1,
                height: 2,
                bytes: second.len(),
                ..overlay(500, 900)
            },
        ];
        let plan = ExportPlan {
            backdrop_bytes: backdrop.len(),
            overlays: overlays.clone(),
            ..plan()
        };
        let body = [
            backdrop.clone(),
            mask.clone(),
            first.clone(),
            second.clone(),
        ]
        .concat();
        let (layers, read) = read_body(&body, &plan).unwrap();
        let (read_backdrop, read_mask) = layers.unwrap();
        assert_eq!(read_backdrop.get_pixel(0, 0), &Rgba([1, 2, 3, 255]));
        assert_eq!(read_mask.get_pixel(1, 1).0[3], 0);
        assert_eq!(read.len(), 2);
        assert!(read.iter().all(|overlay| overlay.image.is_none()));
        assert_eq!(read[0].png, first);
        assert_eq!((read[1].start_ms, read[1].end_ms), (500, 900));
        let mut second_read = read[1].clone();
        assert_eq!(
            second_read.decoded().unwrap().get_pixel(0, 1),
            &Rgba([7, 7, 7, 128])
        );

        let alone = ExportPlan {
            backdrop_bytes: 0,
            ..plan.clone()
        };
        let (layers, read) = read_body(&[first.clone(), second.clone()].concat(), &alone).unwrap();
        assert!(layers.is_none());
        assert_eq!(read.len(), 2);

        assert!(
            read_body(
                &[backdrop.clone(), mask.clone(), first.clone()].concat(),
                &plan
            )
            .is_err()
        );
        let wrong_size = ExportPlan {
            overlays: vec![ExportOverlay {
                width: 2,
                ..overlays[0].clone()
            }],
            ..plan.clone()
        };
        assert!(read_body(&[backdrop, mask, first].concat(), &wrong_size).is_err());
    }

    #[test]
    fn overlays_are_laid_over_the_frames_they_show_on() {
        let mut image = RgbaImage::new(2, 1);
        image.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
        image.put_pixel(1, 0, Rgba([255, 255, 255, 128]));
        let mut png = Vec::new();
        image
            .write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut overlays = [OverlayImage {
            start_ms: 1000,
            end_ms: 2000,
            x: 1,
            y: 1,
            png,
            image: None,
        }];
        let frame = || RgbaImage::from_pixel(4, 2, Rgba([0, 0, 0, 255]));

        let mut before = frame();
        draw_overlays(&mut before, &mut overlays, 999).unwrap();
        assert_eq!(before, frame());
        assert!(overlays[0].image.is_none());

        let mut shown = frame();
        draw_overlays(&mut shown, &mut overlays, 1000).unwrap();
        assert!(overlays[0].image.is_some());
        assert_eq!(shown.get_pixel(0, 1), &Rgba([0, 0, 0, 255]));
        assert_eq!(shown.get_pixel(1, 1), &Rgba([255, 255, 255, 255]));
        assert_eq!(shown.get_pixel(2, 1), &Rgba([128, 128, 128, 255]));
        assert_eq!(shown.get_pixel(3, 1), &Rgba([0, 0, 0, 255]));
        assert_eq!(shown.get_pixel(1, 0), &Rgba([0, 0, 0, 255]));

        let mut after = frame();
        draw_overlays(&mut after, &mut overlays, 2000).unwrap();
        assert_eq!(after, frame());
        assert!(overlays[0].image.is_none());
    }

    #[test]
    fn an_overlay_whose_pixels_cannot_be_read_fails_the_frame() {
        let mut png = Vec::new();
        RgbaImage::new(2, 2)
            .write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png.truncate(png.len() - 16);
        assert_eq!(png_size(&png), Ok((2, 2)));
        let mut overlays = [OverlayImage {
            start_ms: 0,
            end_ms: 100,
            x: 0,
            y: 0,
            png,
            image: None,
        }];
        let mut frame = RgbaImage::new(2, 2);
        assert!(draw_overlays(&mut frame, &mut overlays, 0).is_err());
    }

    #[test]
    fn frames_are_timed_in_the_output() {
        assert_eq!(frame_ms(0, 30), 0);
        assert_eq!(frame_ms(30, 30), 1000);
        assert_eq!(frame_ms(45, 30), 1500);
        assert_eq!(frame_ms(5, 4), 1250);
    }
    #[test]
    fn subtitles_are_written_as_srt_or_webvtt_in_start_order() {
        let cues = [
            SubtitleCue {
                start_ms: 3_725_042,
                end_ms: 3_727_000,
                text: "Later <b> & on\n\nsecond --> line".to_owned(),
            },
            SubtitleCue {
                start_ms: 1500,
                end_ms: 2500,
                text: "Hello".to_owned(),
            },
            SubtitleCue {
                start_ms: 100,
                end_ms: 900,
                text: "  ".to_owned(),
            },
            SubtitleCue {
                start_ms: 900,
                end_ms: 900,
                text: "No time".to_owned(),
            },
        ];
        assert_eq!(
            subtitles(SubtitleFormat::Srt, &cues),
            "1\n00:00:01,500 --> 00:00:02,500\nHello\n\n\
             2\n01:02:05,042 --> 01:02:07,000\nLater <b> & on\nsecond -> line\n\n"
        );
        assert_eq!(
            subtitles(SubtitleFormat::WebVtt, &cues),
            "WEBVTT\n\n00:00:01.500 --> 00:00:02.500\nHello\n\n\
             01:02:05.042 --> 01:02:07.000\nLater &lt;b&gt; &amp; on\nsecond --&gt; line\n\n"
        );
        assert_eq!(subtitles(SubtitleFormat::WebVtt, &[]), "WEBVTT\n\n");
    }

    #[test]
    fn srt_text_never_holds_an_arrow() {
        assert_eq!(without_arrows("a --> b"), "a -> b");
        assert_eq!(without_arrows("a ---> b"), "a -> b");
        assert_eq!(without_arrows("a ----> b --> c"), "a -> b -> c");
        assert_eq!(without_arrows("a -> b"), "a -> b");
        let cue = |text: &str| SubtitleCue {
            start_ms: 0,
            end_ms: 1000,
            text: text.to_owned(),
        };
        for text in ["a ---> b", "a ----> b"] {
            assert!(
                !subtitles(SubtitleFormat::Srt, &[cue(text)])
                    .lines()
                    .skip(2)
                    .any(|line| line.contains("-->"))
            );
        }
    }

    #[test]
    fn subtitles_replace_an_existing_file_whole_and_leave_it_when_saving_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("talk.srt");
        fs::write(&path, "old subtitles").unwrap();
        write_subtitles(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert!(!dir.path().join("talk.srt.tmp").exists());
        let folder = dir.path().join("folder.srt");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("inside"), "kept").unwrap();
        assert!(write_subtitles(&folder, "new").is_err());
        assert_eq!(fs::read_to_string(folder.join("inside")).unwrap(), "kept");
        assert!(!dir.path().join("folder.srt.tmp").exists());
    }

    #[test]
    fn subtitle_formats_follow_the_extension() {
        assert_eq!(
            SubtitleFormat::of(Path::new("/a/talk.SRT")),
            Ok(SubtitleFormat::Srt)
        );
        assert_eq!(
            SubtitleFormat::of(Path::new("/a/talk.vtt")),
            Ok(SubtitleFormat::WebVtt)
        );
        assert!(SubtitleFormat::of(Path::new("/a/talk.txt")).is_err());
        assert!(SubtitleFormat::of(Path::new("/a/talk")).is_err());
    }
}
