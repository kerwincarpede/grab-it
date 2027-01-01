use std::{
    cell::Cell,
    fs::{self, File},
    io::{BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Local};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::rt::AppHandle;
use crate::{
    actions,
    audio::{self, Captured, Gap, Input, Sound},
    capture::{self, Rect},
    commands::{SettingsState, lock},
    ffmpeg::{self, FileProgress, FileWatch, Video, VideoSpec},
    fragments::{keep_whole, write_length},
    frame_overlays::{Hidden, Overlays},
    frames::{self, FrameSource, NativeGrab},
    gif_writer::GifWriter,
    media::SaveDestination,
    pixel_format::FrameConverter,
    quick::{self, QuickItem},
    recording_editor::RecordingEditorState,
    screen::MonitorInfo,
    settings::{RecordingFormat, RecordingSettings, Removal},
    storage::disk_space,
    unfinished::Journal,
};

pub const RECORDINGS_DIR: &str = "recordings";
const FRAME_INTERVAL: Duration = Duration::from_millis(100);
const GIF_FPS: u32 = 10;
pub const CURSOR_SUFFIX: &str = ".cursor.json";
pub const SOUND_SUFFIX: &str = ".sound.m4a";
const SETTLE_DELAY: Duration = Duration::from_millis(200);
const STOP_PATIENCE: Duration = Duration::from_secs(5 * 60);
const STOP_POLL: Duration = Duration::from_millis(500);
const CANCEL_PATIENCE: Duration = Duration::from_secs(10);
pub(crate) const CLOSING: &str = "Grab-it is about to close.";
pub const MAX_DURATION: Duration = Duration::from_secs(60);
const MAX_WIDTH: u32 = 1280;

const PAUSE_POLL: Duration = Duration::from_millis(20);

#[derive(Debug, Default)]
pub struct Controls {
    stop: AtomicBool,
    discard: AtomicBool,
    restart: AtomicBool,
    start_now: AtomicBool,
    paused: AtomicBool,
    microphone_muted: AtomicBool,
    system_muted: AtomicBool,
    hidden: Arc<Hidden>,
    meter: Mutex<Option<audio::Meter>>,
    ended_early: Mutex<Option<&'static str>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Choices {
    microphone_muted: bool,
    system_muted: bool,
    webcam: bool,
    kept_previous: bool,
}

impl Controls {
    fn with(choices: Choices) -> Self {
        Self {
            microphone_muted: AtomicBool::new(choices.microphone_muted),
            system_muted: AtomicBool::new(choices.system_muted),
            ..Self::default()
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    fn muted(&self, input: &Input) -> bool {
        match input {
            Input::Microphone(_) => self.microphone_muted.load(Ordering::SeqCst),
            Input::System => self.system_muted.load(Ordering::SeqCst),
        }
    }

    fn end_early(&self, why: &'static str, err: &str) {
        eprintln!("Grab-it: recording ended early: {err}");
        *self
            .ended_early
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(why);
    }

    fn ended_early(&self) -> Option<String> {
        let why = *self
            .ended_early
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        why.map(|why| format!("The recording ended early: {why}."))
    }

    fn wait_while_paused(&self) -> Duration {
        let began = Instant::now();
        while self.paused() && !self.stopped() {
            std::thread::sleep(PAUSE_POLL);
        }
        began.elapsed()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Countdown,
    Recording,
    Saving,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BarStatus {
    pub phase: Phase,
    pub countdown_ends_at: Option<u64>,
    pub started_at: Option<u64>,
    pub paused_ms: u64,
    pub paused_at: Option<u64>,
    pub max_seconds: Option<u64>,
    pub format: RecordingFormat,
    pub microphone: Option<bool>,
    pub microphone_lost: bool,
    pub system: Option<bool>,
    pub system_lost: bool,
    pub webcam: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentOptions {
    pub format: RecordingFormat,
    pub fps: u32,
    pub show_cursor: bool,
}

impl AgentOptions {
    pub fn apply(&self, settings: RecordingSettings) -> RecordingSettings {
        RecordingSettings {
            format: self.format,
            fps: self.fps,
            show_cursor: self.show_cursor,
            show_clicks: false,
            show_keystrokes: false,
            audio: crate::settings::RecordingAudio::None,
            show_webcam: false,
            countdown: 0,
            ..settings
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finished {
    pub path: PathBuf,
    pub duration_ms: u64,
    pub format: RecordingFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
}

pub struct Session {
    controls: Arc<Controls>,
    monitor: MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    recording: RecordingSettings,
    status: Mutex<BarStatus>,
    path: PathBuf,
    agent: Option<AgentOptions>,
    outcome: Mutex<Option<Result<Finished, String>>>,
    ended: Condvar,
}

impl Session {
    pub fn status(&self) -> BarStatus {
        lock_status(&self.status).clone()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn by_agent(&self) -> bool {
        self.agent.is_some()
    }

    pub fn format(&self) -> RecordingFormat {
        lock_status(&self.status).format
    }

    fn choices(&self) -> Choices {
        Choices {
            microphone_muted: self.controls.microphone_muted.load(Ordering::SeqCst),
            system_muted: self.controls.system_muted.load(Ordering::SeqCst),
            webcam: self.status().webcam,
            kept_previous: false,
        }
    }

    pub fn request_stop(&self, app: &AppHandle) {
        let counting = self.status().phase == Phase::Countdown;
        if counting {
            self.controls.discard.store(true, Ordering::SeqCst);
        }
        self.controls.stop.store(true, Ordering::SeqCst);
        self.controls.paused.store(false, Ordering::SeqCst);
        self.update(app, |status| status.phase = Phase::Saving);
    }

    pub fn wait(&self, timeout: Duration) -> Option<Result<Finished, String>> {
        let outcome = self
            .outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (outcome, _) = self
            .ended
            .wait_timeout_while(outcome, timeout, |outcome| outcome.is_none())
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        outcome.clone()
    }

    fn end(&self, outcome: Result<Finished, String>) {
        *self
            .outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(outcome);
        self.ended.notify_all();
    }

    fn update(&self, app: &AppHandle, change: impl FnOnce(&mut BarStatus)) {
        let status = {
            let mut status = lock_status(&self.status);
            change(&mut status);
            status.clone()
        };
        crate::record_bar::changed(app, &status);
    }
}

fn lock_status(status: &Mutex<BarStatus>) -> MutexGuard<'_, BarStatus> {
    status
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

#[derive(Default)]
pub struct RecordState {
    session: Mutex<Option<Arc<Session>>>,
    latest: Mutex<Option<Arc<Session>>>,
    closing: AtomicBool,
    quitting: AtomicBool,
    generation: AtomicU64,
    generation_changed: Condvar,
}

impl RecordState {
    fn lock(&self) -> MutexGuard<'_, Option<Arc<Session>>> {
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_latest(&self) -> MutexGuard<'_, Option<Arc<Session>>> {
        self.latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn refuse_new(&self) {
        let _session = self.lock();
        self.closing.store(true, Ordering::SeqCst);
    }

    fn refuse_new_unless_running(&self) -> Option<Arc<Session>> {
        let session = self.lock();
        if session.is_none() {
            self.closing.store(true, Ordering::SeqCst);
        }
        session.clone()
    }

    fn unsaved(&self) -> Option<Arc<Session>> {
        self.lock_latest()
            .clone()
            .filter(|session| session.wait(Duration::ZERO).is_none())
    }

    fn start(&self, session: Arc<Session>) -> Result<(), crate::scroll::StartError> {
        let mut current = self.lock();
        if current.is_some() {
            return Err(crate::scroll::StartError::Busy);
        }
        if self.closing.load(Ordering::SeqCst) {
            return Err(crate::scroll::StartError::Failed(CLOSING.to_owned()));
        }
        *self.lock_latest() = Some(Arc::clone(&session));
        self.generation.fetch_add(1, Ordering::Release);
        *current = Some(session);
        self.generation_changed.notify_all();
        Ok(())
    }
}

pub fn session(app: &AppHandle) -> Option<Arc<Session>> {
    app.try_state::<RecordState>()
        .and_then(|state| state.lock().clone())
}

pub(crate) fn is_unsaved(app: &AppHandle, path: &Path) -> bool {
    app.try_state::<RecordState>()
        .and_then(|state| state.unsaved())
        .is_some_and(|session| crate::library::same_file(session.path(), path))
}

pub(crate) fn playback_ticket(app: &AppHandle) -> Option<u64> {
    match app.try_state::<RecordState>() {
        Some(state) => {
            let session = state.lock();
            session
                .is_none()
                .then(|| state.generation.load(Ordering::Acquire))
        }
        None => Some(0),
    }
}

pub(crate) fn playback_current(app: &AppHandle, ticket: u64) -> bool {
    app.try_state::<RecordState>()
        .is_none_or(|state| state.generation.load(Ordering::Acquire) == ticket)
}

pub(crate) fn wait_for_playback(app: &AppHandle, ticket: u64, drain: Duration) -> bool {
    let Some(state) = app.try_state::<RecordState>() else {
        std::thread::sleep(drain);
        return true;
    };
    let _wait = state
        .generation_changed
        .wait_timeout_while(state.lock(), drain, |_| {
            state.generation.load(Ordering::Acquire) == ticket
        })
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.generation.load(Ordering::Acquire) == ticket
}

#[cfg(test)]
pub(crate) fn mark_test_recording(app: &AppHandle, paused_at: Option<u64>) {
    app.state::<RecordState>()
        .start(Arc::new(test_session(paused_at)))
        .unwrap();
}

#[cfg(test)]
pub(crate) fn mark_test_agent_recording(app: &AppHandle) {
    app.state::<RecordState>()
        .start(Arc::new(Session {
            agent: Some(AgentOptions {
                format: RecordingFormat::Gif,
                fps: 30,
                show_cursor: false,
            }),
            ..test_session(None)
        }))
        .unwrap();
}

#[cfg(test)]
fn test_session(paused_at: Option<u64>) -> Session {
    Session {
        controls: Arc::new(Controls::default()),
        monitor: MonitorInfo {
            index: 0,
            name: "Test".into(),
            x: 0,
            y: 0,
            width: 640,
            height: 480,
            scale_factor: 1.0,
            is_primary: true,
        },
        image_size: (640, 480),
        rect: Rect {
            x: 0,
            y: 0,
            width: 640,
            height: 480,
        },
        recording: RecordingSettings::default(),
        status: Mutex::new(BarStatus {
            phase: Phase::Recording,
            countdown_ends_at: None,
            started_at: Some(0),
            paused_ms: 0,
            paused_at,
            max_seconds: None,
            format: RecordingFormat::Gif,
            microphone: None,
            microphone_lost: false,
            system: None,
            system_lost: false,
            webcam: false,
        }),
        path: PathBuf::new(),
        agent: None,
        outcome: Mutex::new(None),
        ended: Condvar::new(),
    }
}

pub fn stop(app: &AppHandle) -> bool {
    let Some(session) = session(app) else {
        return false;
    };
    session.request_stop(app);
    true
}

pub(crate) fn stop_and_wait(app: &AppHandle) -> bool {
    stop(app);
    let Some(session) = app
        .try_state::<RecordState>()
        .and_then(|state| state.unsaved())
    else {
        return true;
    };
    let path = session.path();
    let files = vec![
        path.to_path_buf(),
        capture::sidecar_path(path, ffmpeg::MUXING_SUFFIX),
        sound_path(path),
    ];
    let watch = FileWatch::start(files, STOP_POLL);
    let mut progress = FileProgress::new(Instant::now(), STOP_PATIENCE);
    while session.wait(STOP_POLL).is_none() {
        if progress.stalled(watch.latest(), Instant::now()) {
            eprintln!("Grab-it: gave up waiting for {}", path.display());
            return false;
        }
    }
    true
}

pub(crate) fn closing(app: &AppHandle) -> bool {
    app.try_state::<RecordState>()
        .is_some_and(|state| state.closing.load(Ordering::SeqCst))
}

pub(crate) fn stay_open(app: &AppHandle) {
    if let Some(state) = app.try_state::<RecordState>()
        && !state.quitting.load(Ordering::SeqCst)
    {
        state.closing.store(false, Ordering::SeqCst);
    }
}

fn exporting(app: &AppHandle) -> bool {
    app.try_state::<RecordingEditorState>()
        .is_some_and(|state| state.exporting())
}

pub(crate) fn go_on_after_quitting(app: &AppHandle) {
    if let Some(state) = app.try_state::<RecordState>() {
        state.quitting.store(false, Ordering::SeqCst);
        state.closing.store(false, Ordering::SeqCst);
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn unfinished(app: &AppHandle) -> bool {
    app.try_state::<RecordState>()
        .is_some_and(|state| state.unsaved().is_some())
        || exporting(app)
}

fn wait_for_exports(app: &AppHandle) {
    let mut cancelled_at = None;
    while exporting(app) {
        if app.state::<RecordingEditorState>().all_cancelled()
            && cancelled_at.get_or_insert_with(Instant::now).elapsed() >= CANCEL_PATIENCE
        {
            eprintln!("Grab-it: gave up waiting for a cancelled export");
            return;
        }
        std::thread::sleep(STOP_POLL);
    }
}

pub(crate) fn begin_quitting(app: &AppHandle) -> bool {
    app.try_state::<RecordState>()
        .is_none_or(|state| !state.quitting.swap(true, Ordering::SeqCst))
}

pub(crate) fn finish_before_quitting(app: &AppHandle, ask_about_exports: impl FnOnce()) {
    if let Some(state) = app.try_state::<RecordState>() {
        state.refuse_new();
    }
    stop_and_wait(app);
    if exporting(app) {
        ask_about_exports();
    }
    wait_for_exports(app);
}

#[cfg(target_os = "linux")]
fn cancel_exports(app: &AppHandle) {
    if let Some(state) = app.try_state::<RecordingEditorState>() {
        state.cancel_all();
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn finish_on_sigterm(app: &AppHandle) {
    let app = app.clone();
    gtk::glib::unix_signal_add(libc::SIGTERM, move || {
        let app = app.clone();
        std::thread::spawn(move || {
            cancel_exports(&app);
            if begin_quitting(&app) {
                finish_before_quitting(&app, || cancel_exports(&app));
                crate::steps::finish(&app, crate::steps::Trigger::Keys);
                crate::closing::save_windows(&app);
                app.exit(0);
            }
        });
        gtk::glib::ControlFlow::Continue
    });
}

pub(crate) fn finish_before_update(app: &AppHandle) -> Result<(), String> {
    if let Some(state) = app.try_state::<RecordState>() {
        while let Some(running) = state.refuse_new_unless_running() {
            running.wait(STOP_POLL);
        }
    }
    if !stop_and_wait(app) {
        return Err("a recording is still being saved".to_owned());
    }
    wait_for_exports(app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn record_stop(app: AppHandle) {
    stop(&app);
}

#[tauri::command]
#[specta::specta]
pub fn record_pause(paused: bool, app: AppHandle) {
    let Some(session) = session(&app) else {
        return;
    };
    if session.status().phase != Phase::Recording {
        return;
    }
    let was = session.controls.paused.swap(paused, Ordering::SeqCst);
    if was == paused {
        return;
    }
    let now = now_ms();
    session.update(&app, |status| {
        if paused {
            status.paused_at = Some(now);
        } else if let Some(at) = status.paused_at.take() {
            status.paused_ms += now.saturating_sub(at);
        }
    });
}

pub fn toggle_pause(app: &AppHandle) {
    let Some(session) = session(app) else {
        return;
    };
    if session.status().phase == Phase::Countdown {
        record_start_now(app.clone());
    } else {
        record_pause(!session.controls.paused(), app.clone());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MutedInput {
    Microphone,
    System,
}

#[tauri::command]
#[specta::specta]
pub fn record_mute(input: MutedInput, muted: bool, app: AppHandle) {
    let Some(session) = session(&app) else {
        return;
    };
    let flag = match input {
        MutedInput::Microphone => &session.controls.microphone_muted,
        MutedInput::System => &session.controls.system_muted,
    };
    flag.store(muted, Ordering::SeqCst);
    session.update(&app, |status| {
        let shown = match input {
            MutedInput::Microphone => &mut status.microphone,
            MutedInput::System => &mut status.system,
        };
        if shown.is_some() {
            *shown = Some(muted);
        }
    });
}

pub(crate) fn settings_changed(
    app: &AppHandle,
    before: &RecordingSettings,
    now: &RecordingSettings,
) {
    let Some(session) = session(app) else {
        return;
    };
    session
        .controls
        .hidden
        .set(!now.show_clicks, !now.show_keystrokes);
    if before.audio.microphone() != now.audio.microphone() {
        record_mute(MutedInput::Microphone, !now.audio.microphone(), app.clone());
    }
    if before.audio.system() != now.audio.system() {
        record_mute(MutedInput::System, !now.audio.system(), app.clone());
    }
    if before.show_webcam && !now.show_webcam && session.status().webcam {
        record_webcam(false, app.clone());
    }
}

fn still_wanted(inputs: Vec<Input>, now: &RecordingSettings) -> Vec<Input> {
    inputs
        .into_iter()
        .filter_map(|input| match input {
            Input::Microphone(_) => now
                .audio
                .microphone()
                .then(|| Input::Microphone(now.microphone.clone())),
            Input::System => now.audio.system().then_some(Input::System),
        })
        .collect()
}

#[tauri::command]
#[specta::specta]
pub fn record_webcam(shown: bool, app: AppHandle) {
    let Some(session) = session(&app) else {
        return;
    };
    std::thread::spawn(move || {
        show_webcam(&app, &session, shown, || {
            crate::webcam::open(
                &app,
                &session.monitor,
                session.image_size,
                session.rect,
                &session.recording,
            );
        });
    });
}

fn webcam_turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn show_webcam(app: &AppHandle, of: &Arc<Session>, shown: bool, open: impl FnOnce()) {
    let _turn = webcam_turn();
    if !session(app).is_some_and(|current| Arc::ptr_eq(&current, of)) {
        return;
    }
    if shown {
        open();
    } else {
        crate::webcam::close(app);
    }
    of.update(app, |status| status.webcam = shown);
}

fn no_longer_current(app: &AppHandle) {
    let _turn = webcam_turn();
    crate::webcam::close(app);
    *app.state::<RecordState>().lock() = None;
}

#[tauri::command]
#[specta::specta]
pub fn record_discard(app: AppHandle) {
    if let Some(session) = session(&app) {
        session.controls.discard.store(true, Ordering::SeqCst);
    }
    stop(&app);
}

#[tauri::command]
#[specta::specta]
pub fn record_start_now(app: AppHandle) {
    if let Some(session) = session(&app)
        && session.status().phase == Phase::Countdown
    {
        session.controls.start_now.store(true, Ordering::SeqCst);
    }
}

#[tauri::command]
#[specta::specta]
pub fn record_restart(app: AppHandle) {
    if let Some(session) = session(&app) {
        session.controls.restart.store(true, Ordering::SeqCst);
    }
    stop(&app);
}

#[tauri::command]
#[specta::specta]
pub fn record_bar_status(app: AppHandle) -> Option<BarStatus> {
    session(&app).map(|session| session.status())
}

#[tauri::command]
#[specta::specta]
pub fn record_bar_level(app: AppHandle) -> Option<f32> {
    let session = session(&app)?;
    let meter = session
        .controls
        .meter
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()?;
    Some(meter.take())
}

pub(crate) fn reserve_recording(
    destination: &SaveDestination,
    time: &DateTime<Local>,
    app_name: Option<&str>,
    format: RecordingFormat,
) -> Result<PathBuf, String> {
    destination
        .reserve(RECORDINGS_DIR, time, app_name, format.extension())
        .map(|(path, _)| path)
        .map_err(|err| {
            format!(
                "could not create a recording in {}: {err}",
                destination.folder.display()
            )
        })
}

pub fn frame_size(region: (u32, u32)) -> (u32, u32) {
    let (width, height) = (region.0.max(1), region.1.max(1));
    if width <= MAX_WIDTH {
        return (width, height);
    }
    let scaled = (f64::from(height) * f64::from(MAX_WIDTH) / f64::from(width)).round() as u32;
    (MAX_WIDTH, scaled.max(1))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pacer {
    fps: u64,
    frames: u64,
    dropped: u64,
    missed: u64,
    gaps: Vec<Gap>,
}

const NANOS_PER_SECOND: u128 = 1_000_000_000;
const MISSED_SHARE: u64 = 50;
const SLEPT_SECONDS: u64 = 10;

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self {
            fps: u64::from(fps.max(1)),
            frames: 0,
            dropped: 0,
            missed: 0,
            gaps: Vec::new(),
        }
    }

    pub fn max_repeats(&self) -> u64 {
        (self.fps / 2).max(1)
    }

    pub fn wrote_frame(&mut self, elapsed: Duration) -> u64 {
        self.frames += 1;
        let current = (elapsed.as_nanos() * u128::from(self.fps) / NANOS_PER_SECOND) as u64;
        let behind = current.saturating_sub(self.frames + self.dropped);
        let repeats = behind.min(self.max_repeats());
        let dropped = behind - repeats;
        if dropped > 0 {
            let first = self.frames + repeats + self.dropped;
            self.gaps.push(Gap {
                start: self.at(first),
                length: self.at(first + dropped) - self.at(first),
            });
        }
        self.dropped += dropped;
        if dropped < self.fps * SLEPT_SECONDS {
            self.missed += dropped;
        }
        repeats
    }

    pub fn resume(&mut self, elapsed: Duration) {
        let current = (elapsed.as_nanos() * u128::from(self.fps) / NANOS_PER_SECOND) as u64;
        let next = self.frames + self.dropped;
        if current <= next {
            return;
        }
        self.gaps.push(Gap {
            start: self.at(next),
            length: self.at(current) - self.at(next),
        });
        self.dropped += current - next;
    }

    pub fn gaps(&self) -> &[Gap] {
        &self.gaps
    }

    pub fn repeated(&mut self) {
        self.frames += 1;
    }

    pub fn next_frame_at(&self) -> Duration {
        self.at(self.frames + self.dropped)
    }

    pub fn duration(&self) -> Duration {
        self.at(self.frames)
    }

    fn missing_seconds(&self) -> Option<u64> {
        let noticed = self.missed * MISSED_SHARE > self.frames + self.missed;
        let seconds = self.at(self.missed).as_secs_f64().round() as u64;
        (noticed && seconds > 0).then_some(seconds)
    }

    fn at(&self, frames: u64) -> Duration {
        let nanos = u128::from(frames) * NANOS_PER_SECOND / u128::from(self.fps);
        Duration::from_nanos(nanos.min(u128::from(u64::MAX)) as u64)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorTrack {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub positions: Vec<Option<[i32; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Vec<SoundSource>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remove_noise: bool,
    #[serde(skip)]
    grabbed: (u32, u32),
}

impl CursorTrack {
    pub fn new(grabbed: (u32, u32), spec: &VideoSpec) -> Self {
        Self {
            version: 1,
            width: spec.output.0,
            height: spec.output.1,
            fps: spec.fps,
            positions: Vec::new(),
            audio: None,
            remove_noise: false,
            grabbed,
        }
    }

    pub fn push(&mut self, pointer: Option<(i32, i32)>, count: u64) {
        let scale = |value: i32, from: u32, to: u32| {
            (f64::from(value) * f64::from(to) / f64::from(from.max(1))).round() as i32
        };
        let position = pointer.map(|(x, y)| {
            [
                scale(x, self.grabbed.0, self.width),
                scale(y, self.grabbed.1, self.height),
            ]
        });
        for _ in 0..count {
            self.positions.push(position);
        }
    }

    pub fn save(&self, video: &Path) -> Result<(), String> {
        let path = cursor_path(video);
        let json = serde_json::to_vec(self).map_err(|err| err.to_string())?;
        fs::write(&path, json).map_err(|err| format!("could not write {}: {err}", path.display()))
    }
}

pub fn cursor_path(video: &Path) -> PathBuf {
    capture::sidecar_path(video, CURSOR_SUFFIX)
}

pub fn sound_path(video: &Path) -> PathBuf {
    capture::sidecar_path(video, SOUND_SUFFIX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SoundSource {
    Microphone,
    System,
}

impl SoundSource {
    pub(crate) fn of(input: &Input) -> Self {
        match input {
            Input::Microphone(_) => Self::Microphone,
            Input::System => Self::System,
        }
    }
}

pub const STEPS_RUNNING: &str = "Stop the step capture before recording.";

fn refuse_during_steps(steps_running: bool) -> Result<(), crate::scroll::StartError> {
    if steps_running {
        Err(crate::scroll::StartError::Failed(STEPS_RUNNING.to_owned()))
    } else {
        Ok(())
    }
}

enum Output {
    Gif,
    Mp4(ffmpeg::Ready),
}

pub fn start(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    app_name: Option<String>,
) -> Result<(), crate::scroll::StartError> {
    start_with(app, monitor, image_size, rect, app_name, None).map(|_| ())
}

pub fn start_with(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    app_name: Option<String>,
    agent: Option<AgentOptions>,
) -> Result<Arc<Session>, crate::scroll::StartError> {
    start_session(app, monitor, image_size, rect, app_name, agent, None)
}

fn start_session(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    app_name: Option<String>,
    agent: Option<AgentOptions>,
    restarted: Option<Choices>,
) -> Result<Arc<Session>, crate::scroll::StartError> {
    let _gate = crate::scroll::start_lock();
    crate::scroll::ensure_idle(session(app).is_some(), crate::scroll::active(app))?;
    refuse_during_steps(crate::steps::is_running())?;
    let (destination, mut recording) = {
        let state = app.state::<SettingsState>();
        let store = lock(&state);
        let settings = store.get();
        let recording = settings.recording.clone();
        (
            SaveDestination::from_settings(settings),
            match agent {
                Some(options) => options.apply(recording),
                None => recording,
            },
        )
    };
    let choices = restarted.unwrap_or(Choices {
        microphone_muted: false,
        system_muted: false,
        webcam: recording.show_webcam,
        kept_previous: false,
    });
    recording.show_webcam = choices.webcam;
    let mut fallback = None;
    let output = match recording.format {
        RecordingFormat::Gif => Output::Gif,
        RecordingFormat::Mp4 => match ffmpeg::ready(app) {
            Some(ready) => Output::Mp4(ready),
            None => {
                fallback = Some(ffmpeg::fallback_reason(&ffmpeg::status(app)));
                ffmpeg::prepare_in_background(app);
                Output::Gif
            }
        },
    };
    let format = match output {
        Output::Gif => RecordingFormat::Gif,
        Output::Mp4(..) => RecordingFormat::Mp4,
    };
    let path = reserve_recording(&destination, &Local::now(), app_name.as_deref(), format)?;
    let session = Arc::new(Session {
        controls: Arc::new(Controls::with(choices)),
        monitor: monitor.clone(),
        image_size,
        rect,
        recording: recording.clone(),
        status: Mutex::new(BarStatus {
            phase: if recording.countdown > 0 {
                Phase::Countdown
            } else {
                Phase::Recording
            },
            countdown_ends_at: None,
            started_at: None,
            paused_ms: 0,
            paused_at: None,
            max_seconds: match format {
                RecordingFormat::Gif => Some(MAX_DURATION.as_secs()),
                RecordingFormat::Mp4 => None,
            },
            format,
            microphone: None,
            microphone_lost: false,
            system: None,
            system_lost: false,
            webcam: recording.show_webcam,
        }),
        path: path.clone(),
        agent,
        outcome: Mutex::new(None),
        ended: Condvar::new(),
    });
    let state = app.state::<RecordState>();
    if let Err(err) = state.start(Arc::clone(&session)) {
        let _ = fs::remove_file(&path);
        return Err(err);
    }
    crate::tray::set_recording(app, true);
    crate::hotkeys::hold_recording(app);

    let mp4 = format == RecordingFormat::Mp4;
    let microphone = mp4 && recording.audio.microphone();
    let noise_model = if microphone && recording.remove_noise {
        crate::noise::bundled_model(app)
    } else {
        None
    };
    let system = mp4 && recording.audio.system();
    let mut inputs = Vec::new();
    let mut refused = Vec::new();
    if microphone {
        if crate::permissions::ensure_microphone(app) {
            inputs.push(Input::Microphone(recording.microphone.clone()));
        } else {
            refused.push((
                Input::Microphone(None).what(),
                "Grab-it may not use the microphone".to_owned(),
            ));
        }
    }
    if system {
        if audio::system_available() {
            inputs.push(Input::System);
        } else {
            refused.push((
                Input::System.what(),
                "it needs macOS 13 or later".to_owned(),
            ));
        }
    }
    {
        let mut status = lock_status(&session.status);
        status.microphone = inputs
            .iter()
            .any(|input| matches!(input, Input::Microphone(_)))
            .then_some(choices.microphone_muted);
        status.system = inputs
            .contains(&Input::System)
            .then_some(choices.system_muted);
    }

    let wants_input = recording.show_clicks || recording.show_keystrokes;
    let input_allowed = wants_input && crate::permissions::ensure_input_monitoring(app);
    if wants_input && !input_allowed && fallback.is_none() {
        fallback = Some(
            "Saved without clicks or keystrokes: Grab-it may not watch the mouse and keyboard."
                .to_owned(),
        );
    }
    if recording.countdown > 0 {
        lock_status(&session.status).countdown_ends_at =
            ends_in(Duration::from_secs(u64::from(recording.countdown)));
    }
    crate::record_bar::show(app, monitor, image_size, rect, &session.status());
    crate::record_frame::show(
        app,
        monitor,
        image_size,
        rect,
        crate::record_frame::shape_for(rect, image_size, recording.source),
        recording.countdown > 0,
    );
    if recording.show_webcam {
        crate::webcam::open(app, monitor, image_size, rect, &recording);
    }

    let handle = app.clone();
    let recorder = Arc::clone(&session);
    let spawned = std::thread::Builder::new()
        .name("grab-it-record".into())
        .spawn(move || {
            let session = recorder;
            let controls = Arc::clone(&session.controls);
            let queued_at = Instant::now();
            let countdown = Duration::from_secs(u64::from(recording.countdown));
            if !countdown.is_zero() {
                session.update(&handle, |status| {
                    status.countdown_ends_at = ends_in(countdown)
                });
            }
            let counted = count_down(&controls, countdown);
            let result = if counted {
                let number_gone = (NUMBER_IS_RECORDED && !countdown.is_zero()).then(|| {
                    session.update(&handle, |status| status.countdown_ends_at = None);
                    crate::record_frame::hide_number(&handle);
                    Instant::now()
                });
                std::thread::sleep(settle_left(
                    queued_at.elapsed(),
                    number_gone.map(|gone| gone.elapsed()),
                ));
                let inputs = {
                    let settings = handle.state::<SettingsState>();
                    let store = lock(&settings);
                    let now = &store.get().recording;
                    controls.hidden.set(!now.show_clicks, !now.show_keystrokes);
                    still_wanted(inputs, now)
                };
                session.update(&handle, |status| {
                    if !inputs
                        .iter()
                        .any(|input| matches!(input, Input::Microphone(_)))
                    {
                        status.microphone = None;
                    }
                    if !inputs.contains(&Input::System) {
                        status.system = None;
                    }
                    status.phase = if controls.stopped() {
                        Phase::Saving
                    } else {
                        Phase::Recording
                    };
                    status.countdown_ends_at = None;
                    status.started_at = Some(now_ms());
                });
                let mut overlays = if input_allowed {
                    Overlays::start(
                        recording.show_clicks,
                        recording.show_keystrokes,
                        session.monitor.scale_factor,
                    )
                    .hiding(Arc::clone(&controls.hidden))
                } else {
                    Overlays::none()
                };
                let monitor = &session.monitor;
                let result = match &output {
                    Output::Gif => {
                        frames::open_lasting(monitor, rect, GIF_FPS, recording.show_cursor)
                            .and_then(|mut source| {
                                record_gif(source.as_mut(), &path, &controls, &mut overlays)
                            })
                            .map(|duration| (duration, None))
                    }
                    Output::Mp4(ready) => {
                        frames::open_lasting(monitor, rect, recording.fps, recording.show_cursor)
                            .and_then(|mut source| {
                                let unfinished_dir = crate::unfinished::dir(&handle);
                                record_mp4(
                                    source.as_mut(),
                                    &path,
                                    &controls,
                                    ready,
                                    &recording,
                                    inputs,
                                    refused,
                                    noise_model.as_deref(),
                                    unfinished_dir.as_deref(),
                                    &mut overlays,
                                    &mut |lost| {
                                        session.update(&handle, |status| {
                                            status.microphone_lost =
                                                lost.contains(&SoundSource::Microphone);
                                            status.system_lost =
                                                lost.contains(&SoundSource::System);
                                        });
                                    },
                                )
                            })
                    }
                };
                drop(overlays);
                Some(result)
            } else {
                None
            };
            crate::hotkeys::release_recording(&handle);
            no_longer_current(&handle);
            crate::tray::set_recording(&handle, false);
            let restart = controls.restart.load(Ordering::SeqCst);
            let discard = restart || controls.discard.load(Ordering::SeqCst);
            if !restart {
                crate::record_bar::close(&handle);
                crate::record_frame::close(&handle);
            }
            let thrown_away = discard
                && matches!(result, Some(Ok(_)))
                && discard_recording(&path, &crate::storage::remove_files);
            let mut kept_this = false;
            if (thrown_away || result.is_none()) && !restart && choices.kept_previous {
                show_kept(&handle, PREVIOUS_NOT_TRASHED);
            }
            let outcome = match result {
                None => {
                    let _ = fs::remove_file(&path);
                    Err("the recording was stopped before it began".to_owned())
                }
                Some(Ok(_)) if thrown_away => Err(if restart {
                    "the recording was restarted from its toolbar".to_owned()
                } else {
                    "the recording was discarded".to_owned()
                }),
                Some(Ok(_)) if !path.is_file() => {
                    let message = folder_gone(microphone || system);
                    actions::report_failure(&handle, &message);
                    Err(message)
                }
                Some(Ok((duration, _))) if discard => {
                    crate::library::record_recording(&handle, &path, duration.as_millis() as u64);
                    kept_this = true;
                    if !restart {
                        show_kept(&handle, NOT_TRASHED);
                    }
                    Err("the recording could not be moved to the Trash, so it was kept".to_owned())
                }
                Some(Ok((duration, _))) if session.agent.is_some() => {
                    let duration_ms = duration.as_millis() as u64;
                    let id = crate::agent::add_recording(&handle, &path, duration_ms);
                    Ok(Finished {
                        path: path.clone(),
                        duration_ms,
                        format,
                        id,
                    })
                }
                Some(Ok((duration, note))) => {
                    let unlisted = crate::library::record_recording(
                        &handle,
                        &path,
                        duration.as_millis() as u64,
                    );
                    let bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                    quick::show(
                        &handle,
                        QuickItem::Recorded {
                            file_name: path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            path: path.clone(),
                            duration_ms: duration.as_millis() as u64,
                            bytes,
                            format,
                            fallback: join_notes(
                                controls.ended_early(),
                                join_notes(
                                    join_notes(unlisted, fallback.or(note)),
                                    choices
                                        .kept_previous
                                        .then(|| PREVIOUS_NOT_TRASHED.to_owned()),
                                ),
                            ),
                        },
                    );
                    Ok(Finished {
                        path: path.clone(),
                        duration_ms: duration.as_millis() as u64,
                        format,
                        id: None,
                    })
                }
                Some(Err(err)) => {
                    remove_recording(&path);
                    let message = format!("the recording failed: {err}");
                    if !restart {
                        actions::report_failure(&handle, &message);
                    }
                    Err(message)
                }
            };
            session.end(outcome);
            if restart
                && let Err(err) = start_session(
                    &handle,
                    &session.monitor,
                    session.image_size,
                    session.rect,
                    app_name,
                    session.agent,
                    Some(Choices {
                        kept_previous: kept_this || choices.kept_previous,
                        ..session.choices()
                    }),
                )
            {
                crate::record_bar::close(&handle);
                crate::record_frame::close(&handle);
                crate::scroll::report_start_failure(err, |message| {
                    actions::report_failure(&handle, message)
                });
            }
        });
    if let Err(err) = spawned {
        let _ = fs::remove_file(session.path());
        crate::webcam::close(app);
        crate::record_bar::close(app);
        crate::record_frame::close(app);
        crate::hotkeys::release_recording(app);
        *state.lock() = None;
        crate::tray::set_recording(app, false);
        let message = format!("could not start recording: {err}");
        session.end(Err(message.clone()));
        return Err(message.into());
    }
    Ok(session)
}

const NUMBER_IS_RECORDED: bool = cfg!(target_os = "linux");

fn ends_in(countdown: Duration) -> Option<u64> {
    Some(now_ms() + countdown.as_millis() as u64)
}

fn settle_left(since_queued: Duration, since_number_gone: Option<Duration>) -> Duration {
    SETTLE_DELAY.saturating_sub(since_number_gone.unwrap_or(since_queued))
}

fn count_down(controls: &Controls, length: Duration) -> bool {
    let deadline = Instant::now() + length;
    while Instant::now() < deadline {
        if controls.stopped() {
            return false;
        }
        if controls.start_now.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(PAUSE_POLL);
    }
    !controls.stopped()
}

fn remove_recording(path: &Path) {
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(cursor_path(path));
    let _ = fs::remove_file(sound_path(path));
}

const NOT_TRASHED: &str = "It could not be moved to the Trash, so it is still in your Library.";
const PREVIOUS_NOT_TRASHED: &str =
    "The recording before it could not be moved to the Trash, so it is still in your Library.";

fn show_kept(app: &AppHandle, message: &str) {
    quick::show(
        app,
        QuickItem::Notice {
            title: "Recording kept".to_owned(),
            message: message.to_owned(),
        },
    );
}

fn discard_recording(path: &Path, remove: &crate::storage::RemoveFiles) -> bool {
    let files = [path.to_path_buf(), cursor_path(path), sound_path(path)];
    remove(&files, Removal::Trash)
        .inspect_err(|err| {
            eprintln!("Grab-it: could not move the recording to the Trash: {err}");
        })
        .is_ok()
}

const AREA_CHANGED: &str = "the recorded area changed size";
const SCREEN_LOST: &str = "the screen could no longer be recorded";

fn join_notes(ended_early: Option<String>, note: Option<String>) -> Option<String> {
    match (ended_early, note) {
        (Some(ended), Some(note)) => Some(format!("{ended} {note}")),
        (ended, note) => ended.or(note),
    }
}

fn too_slow_note(seconds: u64, fps: u32, width: u32) -> String {
    let missing = if seconds == 1 {
        "1 second is".to_owned()
    } else {
        format!("{seconds} seconds are")
    };
    let smaller = crate::settings::RecordingSize::Standard.max_width();
    let fix = match (fps > 30, width > smaller) {
        (true, true) => "Try 30 fps or Up to 1080p.",
        (true, false) => "Try 30 fps.",
        (false, true) => "Try Up to 1080p.",
        (false, false) => "Try a smaller area, or close other apps.",
    };
    format!("Your computer couldn't keep up, so {missing} missing. {fix}")
}

fn no_sound(why: &str) -> String {
    format!("Saved without sound: {why}.")
}

fn sound_note(kept: bool, failed: &[(&str, String)]) -> Option<String> {
    let (what, why) = failed.first()?;
    Some(if kept {
        format!("Saved without {what}: {why}.")
    } else {
        no_sound(why)
    })
}

fn partial_note(stopped: &[(&str, String)]) -> Option<String> {
    match stopped {
        [(one, why), (other, same)] if why == same => {
            Some(format!("Recorded only part of {one} and {other}: {why}."))
        }
        _ => stopped
            .iter()
            .map(|(what, why)| format!("Recorded only part of {what}: {why}."))
            .reduce(|notes, note| format!("{notes} {note}")),
    }
}

fn final_note(failed: &[(&str, String)], kept: bool, muxed: Result<(), String>) -> Option<String> {
    match muxed {
        Err(err) if kept => Some(no_sound(&err)),
        _ => sound_note(kept, failed),
    }
}

const DISK_FULL: &str = "the disk is full";
const DISK_NEARLY_FULL: &str = "the disk is almost full";
const WRITING_STOPPED: &str = "the file could not be written any further";
const FULL_BELOW: u64 = 1_000_000;

fn disk_is_full(path: &Path, err: &str, needed: u64) -> bool {
    err.contains("No space left") || disk_space(path).is_some_and(|disk| disk.free < needed)
}

fn why_writing_stopped(path: &Path, err: &str) -> &'static str {
    if disk_is_full(path, err, FULL_BELOW) {
        DISK_FULL
    } else {
        WRITING_STOPPED
    }
}

fn why_sound_was_not_added(path: &Path, err: String) -> String {
    let second_copy = fs::metadata(path).map_or(0, |video| video.len());
    if disk_is_full(path, &err, second_copy.max(FULL_BELOW)) {
        DISK_FULL.to_owned()
    } else {
        err
    }
}

fn folder_gone(had_sound: bool) -> String {
    let without = if had_sound { ", without its sound" } else { "" };
    format!(
        "the save folder is no longer there. What was recorded is still in that folder{without}, \
         and shows in the Library once the folder is back."
    )
}

const ROOM_INTERVAL: Duration = Duration::from_secs(1);
const RESERVE_SECONDS: u64 = 10;
const SOUND_BYTES_PER_SECOND: u64 = 60_000;

struct Room {
    reserve: u64,
    sound: bool,
    look_at: Duration,
    watched: bool,
}

impl Room {
    fn new(spec: &VideoSpec, sound: bool) -> Self {
        Self {
            reserve: spec.bitrate() / 8 * RESERVE_SECONDS,
            sound,
            look_at: Duration::ZERO,
            watched: true,
        }
    }

    fn needed(&self, written: u64, length: Duration) -> u64 {
        let second_copy = if self.sound {
            written + length.as_secs() * SOUND_BYTES_PER_SECOND
        } else {
            0
        };
        self.reserve + second_copy
    }

    fn runs_out(&mut self, length: Duration, path: &Path, has: impl Fn(u64) -> bool) -> bool {
        if !self.watched || length < self.look_at {
            return false;
        }
        let first = self.look_at.is_zero();
        self.look_at = length + ROOM_INTERVAL;
        let short = fs::metadata(path).is_ok_and(|file| !has(self.needed(file.len(), length)));
        if first && short {
            self.watched = false;
        }
        short && self.watched
    }
}

fn has_room(path: &Path, needed: u64) -> bool {
    disk_space(path).is_none_or(|disk| disk.free >= needed) || can_be_freed(path, needed)
}

#[cfg(target_os = "macos")]
fn can_be_freed(path: &Path, needed: u64) -> bool {
    use objc2_foundation::{
        NSNumber, NSURL, NSURLVolumeAvailableCapacityForImportantUsageKey as CAPACITY,
    };
    objc2::rc::autoreleasepool(|_| {
        let Some(url) = NSURL::from_file_path(path) else {
            return false;
        };
        let mut value = None;
        let key = unsafe { CAPACITY };
        unsafe { url.getResourceValue_forKey_error(&mut value, key) }.is_ok()
            && value
                .and_then(|value| value.downcast::<NSNumber>().ok())
                .is_some_and(|free| free.as_u64() >= needed)
    })
}

#[cfg(not(target_os = "macos"))]
fn can_be_freed(_path: &Path, _needed: u64) -> bool {
    false
}

#[allow(clippy::too_many_arguments)]
fn record_mp4(
    source: &mut dyn FrameSource,
    path: &Path,
    controls: &Controls,
    ready: &ffmpeg::Ready,
    recording: &RecordingSettings,
    inputs: Vec<Input>,
    refused: Vec<(&'static str, String)>,
    noise_model: Option<&Path>,
    unfinished_dir: Option<&Path>,
    overlays: &mut Overlays,
    on_lost: &mut dyn FnMut(&[SoundSource]),
) -> Result<(Duration, Option<String>), String> {
    let mut failed: Vec<(&str, String)> = refused;
    let sounds: Vec<Sound> = inputs
        .into_iter()
        .filter_map(|input| {
            let what = input.what();
            match Sound::start(&ready.path, input) {
                Ok(sound) => Some(sound),
                Err(err) => {
                    eprintln!("Grab-it: recording without {what}: {err}");
                    failed.push((what, err));
                    None
                }
            }
        })
        .collect();
    if let Some(sound) = sounds
        .iter()
        .find(|sound| matches!(sound.input(), Input::Microphone(_)))
    {
        *controls
            .meter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(sound.meter());
    }
    let mute = |sounds: &[Sound]| {
        for sound in sounds {
            sound.set_muted(controls.muted(sound.input()));
        }
    };
    mute(&sounds);
    let mut lost = Vec::new();
    let NativeGrab::Frame {
        mut frame,
        mut pointer,
        generation: mut last_generation,
    } = source.grab_native(None)?
    else {
        return Err("the display sent no initial frame".to_owned());
    };
    let mut had_overlay = overlays.apply_native(&mut frame, pointer, Instant::now());
    let grabbed_size = frame.dimensions();
    let output_size = ffmpeg::video_size(grabbed_size, recording.size.max_width());
    let target_format = ready.encoder.pixel_format();
    let spec = VideoSpec {
        input: output_size,
        input_format: target_format,
        output: output_size,
        fps: recording.fps,
        bits_per_pixel: recording.quality.bits_per_pixel(),
    };
    let mut converter = FrameConverter::new(grabbed_size, output_size, target_format);
    let mut encoded_frame = vec![0u8; converter.output_bytes()];
    converter.convert(&frame, &mut encoded_frame);
    let mut video = Video::start_recording(&ready.path, ready.encoder, &spec, path)
        .map_err(|err| err.to_string())?;
    let mut room = Room::new(&spec, !sounds.is_empty());
    let mut track = CursorTrack::new(grabbed_size, &spec);
    let started = Instant::now();
    let mut pacer = Pacer::new(spec.fps);
    let mut journal = unfinished_dir
        .filter(|_| !sounds.is_empty())
        .and_then(|dir| {
            Journal::start(dir, path, spec.fps, noise_model.is_some(), &sounds)
                .inspect_err(|err| {
                    eprintln!("Grab-it: this recording's sound is lost if Grab-it ends: {err}");
                })
                .ok()
        });
    let written = 'recording: loop {
        if let Err(err) = video.write_raw(&mut encoded_frame) {
            break Err(err);
        }
        track.push(pointer, 1);
        for _ in 0..pacer.wrote_frame(started.elapsed()) {
            if controls.stopped() {
                break;
            }
            if let Err(err) = video.write_raw(&mut encoded_frame) {
                break 'recording Err(err);
            }
            pacer.repeated();
            track.push(pointer, 1);
        }
        if controls.stopped() {
            break Ok(());
        }
        if room.runs_out(pacer.duration(), path, |needed| has_room(path, needed)) {
            controls.end_early(DISK_NEARLY_FULL, DISK_NEARLY_FULL);
            break Ok(());
        }
        if controls.paused() {
            controls.wait_while_paused();
            overlays.skip_input();
            pacer.resume(started.elapsed());
            if controls.stopped() {
                break Ok(());
            }
        }
        mute(&sounds);
        if let Some(journal) = &mut journal {
            journal.update(started, pacer.gaps(), &sounds);
        }
        let now_lost: Vec<SoundSource> = sounds
            .iter()
            .filter(|sound| sound.lost().is_some())
            .map(|sound| SoundSource::of(sound.input()))
            .collect();
        if now_lost != lost {
            lost = now_lost;
            on_lost(&lost);
        }
        let due = started + pacer.next_frame_at();
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        }
        let reuse_generation = if !had_overlay && !overlays.may_draw() {
            last_generation
        } else {
            None
        };
        match source.grab_native(reuse_generation) {
            Ok(NativeGrab::Unchanged { pointer: new_ptr }) => {
                pointer = new_ptr;
            }
            Ok(NativeGrab::Frame {
                frame: mut next,
                pointer: new_ptr,
                generation,
            }) if next.dimensions() == grabbed_size => {
                had_overlay = overlays.apply_native(&mut next, new_ptr, Instant::now());
                converter.convert(&next, &mut encoded_frame);
                source.recycle(next);
                pointer = new_ptr;
                last_generation = generation;
            }
            Ok(NativeGrab::Frame { .. }) => {
                controls.end_early(AREA_CHANGED, AREA_CHANGED);
                break Ok(());
            }
            Err(_) if source.interrupted() => last_generation = None,
            Err(_) if source.stopped_by_user() => break Ok(()),
            Err(err) => {
                controls.end_early(SCREEN_LOST, &err);
                break Ok(());
            }
        }
    };
    let mut length = pacer.duration();
    if let Err(err) = written.and_then(|()| video.finish()) {
        let err = err.to_string();
        match keep_whole(path) {
            Ok(0) => return Err(err),
            Ok(frames) => {
                length = length.min(Duration::from_secs_f64(frames as f64 / f64::from(spec.fps)));
                track.positions.truncate(frames as usize);
            }
            Err(unread) => eprintln!("Grab-it: could not check {}: {unread}", path.display()),
        }
        controls.end_early(why_writing_stopped(path, &err), &err);
    }
    let mut captured = Vec::new();
    let mut stopped = Vec::new();
    let sharing_stopped = source.stopped_by_user();
    for sound in sounds {
        let what = sound.what();
        let source = SoundSource::of(sound.input());
        let prepared = sound.stop().and_then(|mut sound| {
            let offset = audio::offset(started, sound.first_sample);
            sound
                .cut(pacer.gaps(), offset, path.parent().unwrap_or(path))
                .map_err(|err| format!("could not cut the sound to the video: {err}"))?;
            Ok((source, sound, offset))
        });
        match prepared {
            Ok(track) => {
                let expected = sharing_stopped && track.0 == SoundSource::System;
                if let Some(why) = track.1.lost.as_ref().filter(|_| !expected) {
                    eprintln!("Grab-it: {what} stopped partway: {why}");
                    stopped.push((what, why.clone()));
                }
                captured.push(track);
            }
            Err(err) => {
                eprintln!("Grab-it: the recording is without {what}: {err}");
                failed.push((what, err));
            }
        }
    }
    captured.sort_by_key(|(source, _, _)| *source);
    let sources: Vec<SoundSource> = captured.iter().map(|(source, _, _)| *source).collect();
    let kept = !captured.is_empty();
    let muxed = if kept {
        let (muxed, denoised) = add_sounds(&ready.path, path, &captured, noise_model, length);
        track.remove_noise = denoised;
        muxed
    } else {
        Ok(())
    };
    drop(journal);
    if (!kept || muxed.is_err())
        && let Err(err) = ffmpeg::join_fragments(&ready.path, path)
    {
        eprintln!("Grab-it: the recording stays in fragments: {err}");
        match write_length(path, length) {
            Ok(true) => {}
            Ok(false) => eprintln!("Grab-it: its header is not one that can take its length"),
            Err(err) => eprintln!("Grab-it: could not write its length: {err}"),
        }
    }
    track.audio = Some(if muxed.is_ok() { sources } else { Vec::new() });
    let stopped = partial_note(&stopped).filter(|_| muxed.is_ok());
    let too_slow = pacer
        .missing_seconds()
        .map(|seconds| too_slow_note(seconds, spec.fps, output_size.0));
    let sound = join_notes(final_note(&failed, kept, muxed), stopped);
    let note = join_notes(too_slow, sound);
    if let Err(err) = track.save(path) {
        eprintln!("Grab-it: no pointer sidecar: {err}");
    }
    Ok((length, note))
}

fn add_sounds(
    ffmpeg: &Path,
    path: &Path,
    captured: &[(SoundSource, Captured, f64)],
    noise_model: Option<&Path>,
    length: Duration,
) -> (Result<(), String>, bool) {
    let tracks: Vec<ffmpeg::AudioTrack<'_>> = captured
        .iter()
        .map(|(source, sound, offset)| ffmpeg::AudioTrack {
            wav: &sound.wav,
            offset: *offset,
            microphone: *source == SoundSource::Microphone,
        })
        .collect();
    let has_mic = captured
        .iter()
        .any(|(source, _, _)| *source == SoundSource::Microphone);
    let noise_for_mux = noise_model.filter(|_| has_mic);
    let sidecar = sound_path(path);
    let ((muxed, denoised), sidecar_err) = std::thread::scope(|scope| {
        let sidecar_job = has_mic.then(|| {
            let tracks = &tracks;
            let sidecar = &sidecar;
            scope.spawn(move || ffmpeg::write_sound(ffmpeg, tracks, length, sidecar))
        });
        let mux_result = mux_removing_noise(noise_for_mux, |model| {
            ffmpeg::add_audio(ffmpeg, path, &tracks, model, length)
        });
        let sidecar_err = sidecar_job.and_then(|job| match job.join() {
            Ok(Ok(())) => None,
            Ok(Err(err)) => Some(err.to_string()),
            Err(_) => Some("sound sidecar worker panicked".to_owned()),
        });
        (mux_result, sidecar_err)
    });
    let muxed = muxed.map_err(|err| why_sound_was_not_added(path, err));
    if muxed.is_err() {
        if has_mic {
            let _ = fs::remove_file(&sidecar);
        }
    } else if let Some(err) = sidecar_err {
        eprintln!("Grab-it: no sound sidecar: {err}");
    }
    (muxed, denoised)
}

pub(crate) fn add_left_behind(
    ffmpeg: &Path,
    path: &Path,
    mut captured: Vec<(SoundSource, Captured, f64)>,
    noise_model: Option<&Path>,
    fps: u32,
    length: Duration,
) -> Result<(), String> {
    captured.sort_by_key(|(source, _, _)| *source);
    let (muxed, remove_noise) = add_sounds(ffmpeg, path, &captured, noise_model, length);
    muxed?;
    if let Some((width, height)) = ffmpeg::probe_file(ffmpeg, path).size {
        let frames = (length.as_secs_f64() * f64::from(fps)).round() as usize;
        let track = CursorTrack {
            version: 1,
            width,
            height,
            fps,
            positions: vec![None; frames],
            audio: Some(captured.iter().map(|(source, _, _)| *source).collect()),
            remove_noise,
            grabbed: (width, height),
        };
        if let Err(err) = track.save(path) {
            eprintln!("Grab-it: no pointer sidecar: {err}");
        }
    }
    Ok(())
}

fn mux_removing_noise<E: std::fmt::Display>(
    noise_model: Option<&Path>,
    mut mux: impl FnMut(Option<&Path>) -> Result<(), E>,
) -> (Result<(), String>, bool) {
    if let Some(model) = noise_model {
        match mux(Some(model)) {
            Ok(()) => return (Ok(()), true),
            Err(err) => eprintln!("Grab-it: recording without noise removal: {err}"),
        }
    }
    let muxed = mux(None).map_err(|err| {
        eprintln!("Grab-it: the recording has no sound: {err}");
        err.to_string()
    });
    (muxed, false)
}

pub fn record_gif(
    source: &mut dyn FrameSource,
    path: &Path,
    controls: &Controls,
    overlays: &mut Overlays,
) -> Result<Duration, String> {
    record_gif_paced(source, path, controls, overlays, FRAME_INTERVAL)
}

const MAX_COALESCED_DELAY: Duration = Duration::from_secs(60);

pub fn record_gif_paced(
    source: &mut dyn FrameSource,
    path: &Path,
    controls: &Controls,
    overlays: &mut Overlays,
    interval: Duration,
) -> Result<Duration, String> {
    record_gif_by(&Instant::now, source, path, controls, overlays, interval)
}

struct Awake {
    seen: Instant,
}

impl Awake {
    fn slept(&mut self, now: Instant) -> Duration {
        let away = now.saturating_duration_since(self.seen);
        self.seen = now;
        if away >= Duration::from_secs(SLEPT_SECONDS) {
            away
        } else {
            Duration::ZERO
        }
    }
}

fn record_gif_by(
    clock: &dyn Fn() -> Instant,
    source: &mut dyn FrameSource,
    path: &Path,
    controls: &Controls,
    overlays: &mut Overlays,
    interval: Duration,
) -> Result<Duration, String> {
    let mut gif = GifFile::create(path)?;
    let mut last = LastGrab::default();

    let mut started = clock();
    let mut awake = Awake { seen: started };
    let mut pending: Option<(RgbaImage, Instant)> = None;
    let stopped = loop {
        let grabbed_at = clock();
        let slept = awake.slept(grabbed_at);
        started += slept;
        if let Some((_, since)) = pending.as_mut() {
            *since += slept;
        }
        let frame = match grab(source, overlays, &mut last) {
            Ok(frame) => frame,
            Err(err) if pending.is_none() => return Err(err),
            Err(_) if source.interrupted() => {
                last = LastGrab::default();
                None
            }
            Err(_) if source.stopped_by_user() => break None,
            Err(err) => {
                controls.end_early(SCREEN_LOST, &err);
                break None;
            }
        };
        pending = match (pending, frame) {
            (None, frame) => frame.map(|frame| (frame, grabbed_at)),
            (Some((previous, since)), frame) => {
                if frame
                    .as_ref()
                    .is_some_and(|frame| frame.dimensions() != previous.dimensions())
                {
                    controls.end_early(AREA_CHANGED, AREA_CHANGED);
                    pending = Some((previous, since));
                    break None;
                }
                let elapsed = grabbed_at.saturating_duration_since(since);
                match frame.filter(|frame| *frame != previous) {
                    Some(frame) => {
                        if let Err(err) = gif.write(previous, elapsed) {
                            pending = None;
                            break Some(err);
                        }
                        Some((frame, grabbed_at))
                    }
                    None if elapsed >= MAX_COALESCED_DELAY => {
                        if let Err(err) = gif.write(previous.clone(), elapsed) {
                            pending = None;
                            break Some(err);
                        }
                        Some((previous, grabbed_at))
                    }
                    None => Some((previous, since)),
                }
            }
        };

        let mut away = awake.slept(clock());
        if controls.paused() {
            away += controls.wait_while_paused();
            overlays.skip_input();
            awake.seen = clock();
        }
        started += away;
        if let Some((_, since)) = pending.as_mut() {
            *since += away;
        }
        if controls.stopped() || clock().saturating_duration_since(started) >= MAX_DURATION {
            break None;
        }
        let spent = clock().saturating_duration_since(grabbed_at);
        if spent < interval {
            std::thread::sleep(interval - spent);
        }
    };
    let written = match (stopped, pending) {
        (Some(err), _) => Err(err),
        (None, Some((last, since))) => {
            let shown = clock().saturating_duration_since(since);
            gif.write(last, shown.max(FRAME_INTERVAL))
        }
        (None, None) => Ok(()),
    };
    let GifFile { writer, whole, .. } = gif;
    let finished = match written {
        Ok(()) => writer.finish(),
        Err(err) => {
            drop(writer);
            Err(err)
        }
    };
    match finished {
        Ok(()) => Ok(whole.last().map_or(Duration::ZERO, |(_, shown)| *shown)),
        Err(err) => {
            let kept = keep_whole_frames(path, &whole).ok_or_else(|| err.clone())?;
            controls.end_early(why_writing_stopped(path, &err), &err);
            Ok(kept)
        }
    }
}

struct Counted {
    out: BufWriter<File>,
    bytes: Rc<Cell<u64>>,
}

impl Write for Counted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.out.write(bytes)?;
        self.bytes.set(self.bytes.get() + written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

struct GifFile {
    writer: GifWriter<Counted>,
    bytes: Rc<Cell<u64>>,
    whole: Vec<(u64, Duration)>,
}

impl GifFile {
    fn create(path: &Path) -> Result<Self, String> {
        let file = File::create(path).map_err(|err| format!("could not create the file: {err}"))?;
        let bytes = Rc::new(Cell::new(0));
        Ok(Self {
            writer: GifWriter::new(Counted {
                out: BufWriter::new(file),
                bytes: Rc::clone(&bytes),
            }),
            bytes,
            whole: Vec::new(),
        })
    }

    fn write(&mut self, image: RgbaImage, shown: Duration) -> Result<(), String> {
        let shown = self.writer.write(image, shown)?;
        let before = self
            .whole
            .last()
            .map_or(Duration::ZERO, |(_, total)| *total);
        self.whole.push((self.bytes.get(), before + shown));
        Ok(())
    }
}

const GIF_TRAILER: u8 = 0x3b;

fn keep_whole_frames(path: &Path, whole: &[(u64, Duration)]) -> Option<Duration> {
    let Ok(mut file) = File::options().write(true).open(path) else {
        return whole.last().map(|(_, shown)| *shown);
    };
    let length = file.metadata().ok()?.len();
    let (end, shown) = *whole.iter().rfind(|(end, _)| *end <= length)?;
    let ended = file
        .set_len(end)
        .and_then(|()| file.seek(SeekFrom::Start(end)))
        .and_then(|_| file.write_all(&[GIF_TRAILER]));
    if let Err(err) = ended {
        eprintln!("Grab-it: could not end {}: {err}", path.display());
    }
    Some(shown)
}

fn downscale_rgba(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let (src_w, src_h) = src.dimensions();
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return RgbaImage::new(dst_w.max(1), dst_h.max(1));
    }
    let src_raw = src.as_raw();
    let src_stride = src_w as usize * 4;
    let dst_w_u = dst_w as usize;
    let dst_h_u = dst_h as usize;

    let mut x_map = Vec::with_capacity(dst_w_u);
    let max_x = (src_w - 1) as usize;
    for dx in 0..dst_w_u {
        let sx = ((dx as f64 + 0.5) * f64::from(src_w) / f64::from(dst_w) - 0.5)
            .clamp(0.0, max_x as f64);
        let x0 = sx.floor() as usize;
        let x1 = (x0 + 1).min(max_x);
        let fx = ((sx - x0 as f64) * 256.0).round() as u32;
        x_map.push((x0 * 4, x1 * 4, fx));
    }

    let mut out = vec![0u8; dst_w_u * dst_h_u * 4];
    let max_y = (src_h - 1) as usize;
    for dy in 0..dst_h_u {
        let sy = ((dy as f64 + 0.5) * f64::from(src_h) / f64::from(dst_h) - 0.5)
            .clamp(0.0, max_y as f64);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(max_y);
        let fy = ((sy - y0 as f64) * 256.0).round() as u32;
        let inv_fy = 256 - fy;
        let row0 = &src_raw[y0 * src_stride..(y0 + 1) * src_stride];
        let row1 = &src_raw[y1 * src_stride..(y1 + 1) * src_stride];
        let dst_row = &mut out[dy * dst_w_u * 4..(dy + 1) * dst_w_u * 4];

        for (dx, &(x0, x1, fx)) in x_map.iter().enumerate() {
            let inv_fx = 256 - fx;
            let dst = &mut dst_row[dx * 4..dx * 4 + 4];
            for c in 0..4 {
                let top = u32::from(row0[x0 + c]) * inv_fx + u32::from(row0[x1 + c]) * fx;
                let bot = u32::from(row1[x0 + c]) * inv_fx + u32::from(row1[x1 + c]) * fx;
                dst[c] = ((top * inv_fy + bot * fy + 32768) >> 16) as u8;
            }
        }
    }
    RgbaImage::from_raw(dst_w, dst_h, out).expect("buffer size matches dst_w * dst_h * 4")
}

#[derive(Default)]
struct LastGrab {
    generation: Option<u64>,
    had_overlay: bool,
}

fn grab(
    source: &mut dyn FrameSource,
    overlays: &mut Overlays,
    last: &mut LastGrab,
) -> Result<Option<RgbaImage>, String> {
    let reuse = last
        .generation
        .filter(|_| !last.had_overlay && !overlays.may_draw());
    let (mut frame, pointer, generation) = match source.grab_native(reuse)? {
        NativeGrab::Unchanged { .. } => return Ok(None),
        NativeGrab::Frame {
            frame,
            pointer,
            generation,
        } => (frame, pointer, generation),
    };
    last.had_overlay = overlays.apply_native(&mut frame, pointer, Instant::now());
    last.generation = generation;
    let size = frame_size(frame.dimensions());
    let image = frame.into_rgba();
    Ok(Some(if size == image.dimensions() {
        image
    } else {
        downscale_rgba(&image, size.0, size.1)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::Grabbed;
    use image::{AnimationDecoder, Rgba, codecs::gif::GifDecoder};

    fn app_with_a_recording() -> (tauri::App<crate::rt::Rt>, Arc<Session>) {
        let app = tauri::test::mock_app();
        app.manage(RecordState::default());
        app.manage(RecordingEditorState::default());
        let session = Arc::new(test_session(None));
        app.state::<RecordState>()
            .start(Arc::clone(&session))
            .unwrap();
        (app, session)
    }

    fn refused(app: &AppHandle) -> bool {
        app.state::<RecordState>()
            .start(Arc::new(test_session(None)))
            .is_err()
    }

    const STILL_WAITING: Duration = Duration::from_millis(100);
    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn quitting_waits_until_the_recording_is_saved_and_refuses_another() {
        let (app, session) = app_with_a_recording();
        let app = app.handle();
        assert!(unfinished(app));
        let (quit, quitted) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                finish_before_quitting(app, || panic!("nothing is being exported"));
                quit.send(()).unwrap();
            });
            assert!(quitted.recv_timeout(STILL_WAITING).is_err());
            assert!(session.controls.stopped());
            *app.state::<RecordState>().lock() = None;
            assert!(
                quitted.recv_timeout(STILL_WAITING).is_err(),
                "the file is not in the Library yet"
            );
            session.end(Err("saved".into()));
            quitted.recv_timeout(SOON).unwrap();
        });
        assert!(!unfinished(app));
        assert!(refused(app));
    }

    #[test]
    fn a_webcam_belongs_to_its_recording_and_is_closed_after_it_has_opened() {
        let (app, session) = app_with_a_recording();
        let app = app.handle();
        let opened = AtomicU64::new(0);
        let open = || {
            opened.fetch_add(1, Ordering::SeqCst);
        };
        let (opening, begun) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                show_webcam(app, &session, true, || {
                    opening.send(()).unwrap();
                    std::thread::sleep(STILL_WAITING);
                    open();
                });
            });
            begun.recv_timeout(SOON).unwrap();
            no_longer_current(app);
            assert_eq!(opened.load(Ordering::SeqCst), 1, "it closed too early");
        });
        show_webcam(app, &session, true, open);
        assert_eq!(opened.load(Ordering::SeqCst), 1, "its recording had ended");

        let next = Arc::new(test_session(None));
        *app.state::<RecordState>().lock() = Some(Arc::clone(&next));
        show_webcam(app, &next, true, open);
        show_webcam(app, &session, false, open);
        assert!(next.status().webcam);
        assert_eq!(opened.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_rescan_leaves_a_recording_out_until_it_is_saved_or_discarded() {
        use crate::library::{Library, LibraryState, rescan_now};
        let dir = tempfile::tempdir().unwrap();
        let recordings = dir.path().join(RECORDINGS_DIR);
        fs::create_dir(&recordings).unwrap();
        let path = recordings.join("2026-03-07 09-05-01.mp4");
        fs::write(&path, b"unfinished").unwrap();
        fs::write(recordings.join("older.mp4"), b"finished").unwrap();
        let app = tauri::test::mock_app();
        app.manage(RecordState::default());
        app.manage(LibraryState::new(Library::open_in_memory().unwrap()));
        let session = Arc::new(Session {
            path,
            ..test_session(None)
        });
        let state = app.state::<RecordState>();
        state.start(Arc::clone(&session)).unwrap();
        let listed = || {
            rescan_now(app.handle(), dir.path());
            app.state::<LibraryState>().lock().count().unwrap()
        };
        assert_eq!(listed(), 1);
        *state.lock() = None;
        assert_eq!(listed(), 1, "it may still be discarded");
        session.end(Err("saved".into()));
        assert_eq!(listed(), 2);
    }

    #[test]
    fn only_the_first_quit_waits_and_a_failed_update_does_not_undo_it() {
        let (app, _session) = app_with_a_recording();
        let app = app.handle();
        assert!(begin_quitting(app));
        assert!(!begin_quitting(app));
        app.state::<RecordState>().refuse_new();
        stay_open(app);
        assert!(closing(app));
        go_on_after_quitting(app);
        assert!(!closing(app));
        assert!(begin_quitting(app), "quitting can be tried again");
    }

    #[test]
    fn an_update_lets_a_recording_started_meanwhile_go_on_to_its_end() {
        let (app, session) = app_with_a_recording();
        let app = app.handle();
        let (update, ready) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || update.send(finish_before_update(app)).unwrap());
            assert!(ready.recv_timeout(STILL_WAITING).is_err());
            assert!(!session.controls.stopped());
            *app.state::<RecordState>().lock() = None;
            session.end(Err("saved".into()));
            assert_eq!(ready.recv_timeout(SOON).unwrap(), Ok(()));
        });
        assert!(refused(app));
        stay_open(app);
        assert!(!refused(app), "a failed update lets recordings start again");
    }

    struct Withdrawn(usize);

    impl FrameSource for Withdrawn {
        fn grab(&mut self) -> Result<Grabbed, String> {
            self.0 += 1;
            if self.0 > 3 {
                return Err("the stream was stopped by the user".into());
            }
            Ok(Grabbed {
                image: RgbaImage::from_pixel(256, 256, Rgba([200, 40, 40, 255])),
                pointer: None,
            })
        }

        fn stopped_by_user(&self) -> bool {
            self.0 > 3
        }
    }

    #[test]
    fn stop_sharing_ends_a_recording_like_stop() {
        let dir = tempfile::tempdir().unwrap();
        let gif = dir.path().join("a.gif");
        let controls = Controls::default();
        let length = record_gif_paced(
            &mut Withdrawn(0),
            &gif,
            &controls,
            &mut Overlays::none(),
            Duration::ZERO,
        )
        .unwrap();
        assert!(length > Duration::ZERO);
        assert_eq!(controls.ended_early(), None);
    }

    struct Unreadable {
        left: usize,
        controls: Arc<Controls>,
        recovers: bool,
    }

    impl FrameSource for Unreadable {
        fn grab(&mut self) -> Result<Grabbed, String> {
            self.left = self.left.saturating_sub(1);
            if self.left == 0 {
                self.controls.stop.store(true, Ordering::SeqCst);
            }
            if (3..6).contains(&self.left) {
                return Err("the secure desktop is showing".into());
            }
            Ok(Grabbed {
                image: RgbaImage::from_pixel(256, 256, Rgba([200, 40, 40, 255])),
                pointer: None,
            })
        }

        fn interrupted(&mut self) -> bool {
            self.recovers
        }
    }

    fn unreadable_for_a_while(recovers: bool) -> (Unreadable, Arc<Controls>) {
        let controls = Arc::new(Controls::default());
        let source = Unreadable {
            left: 8,
            controls: Arc::clone(&controls),
            recovers,
        };
        (source, controls)
    }

    #[test]
    fn a_recording_goes_on_after_the_screen_could_not_be_read() {
        let dir = tempfile::tempdir().unwrap();
        for recovers in [true, false] {
            let gif = dir.path().join("a.gif");
            let (mut source, controls) = unreadable_for_a_while(recovers);
            record_gif_paced(
                &mut source,
                &gif,
                &controls,
                &mut Overlays::none(),
                Duration::ZERO,
            )
            .unwrap();
            assert_eq!(controls.stopped(), recovers);
            assert_eq!(controls.ended_early().is_none(), recovers);
        }
        let Some((path, encoder)) = ffmpeg::find_in(
            &ffmpeg::system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
                std::env::var_os(var)
            }),
            ffmpeg::executable_name(),
        )
        .into_iter()
        .find_map(|path| ffmpeg::choose_encoder(&path).map(|encoder| (path, encoder))) else {
            return;
        };
        let ready = ffmpeg::Ready { path, encoder };
        for recovers in [true, false] {
            let mp4 = dir.path().join("a.mp4");
            let (mut source, controls) = unreadable_for_a_while(recovers);
            record_mp4(
                &mut source,
                &mp4,
                &controls,
                &ready,
                &RecordingSettings::default(),
                Vec::new(),
                Vec::new(),
                None,
                None,
                &mut Overlays::none(),
                &mut |_| {},
            )
            .unwrap();
            assert_eq!(controls.stopped(), recovers);
            assert_eq!(controls.ended_early().is_none(), recovers);
        }
    }

    #[test]
    fn the_card_says_a_recording_ended_early_along_with_other_problems() {
        let controls = Controls::default();
        assert_eq!(join_notes(controls.ended_early(), None), None);
        controls.end_early(SCREEN_LOST, "BitBlt failed");
        assert_eq!(
            join_notes(controls.ended_early(), Some(no_sound("it was refused"))).as_deref(),
            Some(
                "The recording ended early: the screen could no longer be recorded. \
                 Saved without sound: it was refused."
            )
        );
    }

    #[test]
    fn what_is_turned_off_in_the_settings_stops_in_the_recording_under_way() {
        let (app, session) = app_with_a_recording();
        let app = app.handle();
        {
            let mut status = lock_status(&session.status);
            status.microphone = Some(false);
            status.system = Some(false);
        }
        let with = |audio| RecordingSettings {
            audio,
            ..RecordingSettings::default()
        };
        let (none, both) = (
            with(crate::settings::RecordingAudio::None),
            with(crate::settings::RecordingAudio::Both),
        );
        let microphone = Input::Microphone(None);
        settings_changed(app, &both, &none);
        assert!(session.controls.muted(&microphone) && session.controls.muted(&Input::System));
        assert_eq!(session.status().microphone, Some(true));
        assert_eq!(session.status().system, Some(true));

        record_mute(MutedInput::System, false, app.clone());
        settings_changed(app, &none, &none);
        assert!(
            !session.controls.muted(&Input::System),
            "another setting leaves the toolbar's choice alone"
        );
        settings_changed(app, &none, &both);
        assert!(!session.controls.muted(&microphone));
    }

    #[test]
    fn sound_turned_off_during_the_countdown_is_not_recorded() {
        let chosen = || vec![Input::Microphone(None), Input::System];
        let now = |audio| RecordingSettings {
            audio,
            microphone: Some("usb-mic".into()),
            ..RecordingSettings::default()
        };
        use crate::settings::RecordingAudio;
        assert_eq!(still_wanted(chosen(), &now(RecordingAudio::None)), []);
        assert_eq!(
            still_wanted(chosen(), &now(RecordingAudio::System)),
            [Input::System]
        );
        assert_eq!(
            still_wanted(chosen(), &now(RecordingAudio::Microphone)),
            [Input::Microphone(Some("usb-mic".into()))]
        );
        assert_eq!(
            still_wanted(vec![Input::System], &now(RecordingAudio::Both)),
            [Input::System],
            "the microphone needs a permission that is asked for at the start"
        );
    }

    #[test]
    fn restarting_keeps_what_was_muted_and_a_hidden_webcam() {
        let microphone = Input::Microphone(None);
        let mut session = test_session(None);
        lock_status(&session.status).webcam = true;
        let as_set = Controls::with(session.choices());
        assert!(!as_set.muted(&microphone) && !as_set.muted(&Input::System));
        assert!(session.choices().webcam);

        lock_status(&session.status).webcam = false;
        session
            .controls
            .microphone_muted
            .store(true, Ordering::SeqCst);
        session.controls.restart.store(true, Ordering::SeqCst);
        session.controls.stop.store(true, Ordering::SeqCst);
        let restarted = Controls::with(session.choices());
        assert!(restarted.muted(&microphone));
        assert!(!restarted.muted(&Input::System));
        assert!(!restarted.stopped());
        assert!(!session.choices().webcam);

        session.controls = Arc::new(restarted);
        assert!(session.choices().microphone_muted, "a second restart too");
    }

    #[test]
    fn start_now_ends_the_countdown_early() {
        let controls = Controls::default();
        controls.start_now.store(true, Ordering::SeqCst);
        let began = Instant::now();
        assert!(count_down(&controls, Duration::from_secs(60)));
        assert!(began.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn the_screen_repaints_without_the_number_even_after_start_now() {
        let long_ago = Duration::from_secs(3);
        assert_eq!(settle_left(Duration::ZERO, None), SETTLE_DELAY);
        assert_eq!(settle_left(long_ago, None), Duration::ZERO);
        assert_eq!(settle_left(long_ago, Some(Duration::ZERO)), SETTLE_DELAY);
    }

    #[test]
    fn a_countdown_stopped_records_nothing_even_after_start_now() {
        let controls = Controls::default();
        controls.start_now.store(true, Ordering::SeqCst);
        controls.stop.store(true, Ordering::SeqCst);
        assert!(!count_down(&controls, Duration::from_secs(60)));
    }

    #[test]
    fn a_countdown_left_alone_runs_its_length() {
        let controls = Controls::default();
        let length = Duration::from_millis(60);
        let began = Instant::now();
        assert!(count_down(&controls, length));
        assert!(began.elapsed() >= length);
    }

    #[test]
    fn a_recording_is_refused_while_a_step_capture_runs() {
        assert_eq!(
            refuse_during_steps(true),
            Err(crate::scroll::StartError::Failed(STEPS_RUNNING.to_owned()))
        );
        assert_eq!(refuse_during_steps(false), Ok(()));
    }

    #[test]
    fn an_agents_options_replace_the_settings_with_no_sound_webcam_or_countdown() {
        let settings = RecordingSettings {
            format: RecordingFormat::Gif,
            fps: 30,
            show_cursor: false,
            show_clicks: true,
            show_keystrokes: true,
            audio: crate::settings::RecordingAudio::Both,
            show_webcam: true,
            countdown: 5,
            ..RecordingSettings::default()
        };
        let options = AgentOptions {
            format: RecordingFormat::Mp4,
            fps: 60,
            show_cursor: true,
        };
        let applied = options.apply(settings.clone());
        assert_eq!(applied.format, RecordingFormat::Mp4);
        assert_eq!(applied.fps, 60);
        assert!(applied.show_cursor);
        assert!(!applied.show_clicks && !applied.show_keystrokes && !applied.show_webcam);
        assert_eq!(applied.audio, crate::settings::RecordingAudio::None);
        assert_eq!(applied.countdown, 0);
        assert_eq!(applied.quality, settings.quality);
        assert_eq!(applied.webcam_shape, settings.webcam_shape);
    }

    #[test]
    fn a_finished_recording_is_a_json_line() {
        let finished = Finished {
            path: PathBuf::from("/p/recordings/Grab-it.mp4"),
            duration_ms: 5021,
            format: RecordingFormat::Mp4,
            id: Some(4),
        };
        assert_eq!(
            serde_json::to_string(&finished).unwrap(),
            r#"{"path":"/p/recordings/Grab-it.mp4","durationMs":5021,"format":"mp4","id":4}"#
        );
    }

    #[test]
    fn the_card_names_every_sound_that_was_recorded_in_part() {
        let cut_short = |what, why: &str| (what, why.to_owned());
        let microphone = cut_short("the microphone", "it was disconnected");
        let system = cut_short("the system sound", "it was disconnected");
        let full = cut_short("the system sound", "the temporary folder is full");
        assert_eq!(partial_note(&[]), None);
        assert_eq!(
            partial_note(std::slice::from_ref(&system)).unwrap(),
            "Recorded only part of the system sound: it was disconnected."
        );
        assert_eq!(
            partial_note(&[microphone.clone(), system]).unwrap(),
            "Recorded only part of the microphone and the system sound: it was disconnected."
        );
        assert_eq!(
            partial_note(&[microphone, full]).unwrap(),
            "Recorded only part of the microphone: it was disconnected. \
             Recorded only part of the system sound: the temporary folder is full."
        );
    }

    #[test]
    fn the_card_says_which_sound_is_missing() {
        assert_eq!(sound_note(true, &[]), None);
        assert_eq!(sound_note(false, &[]), None);
        let mic = [("the microphone", "it was unplugged".to_owned())];
        assert_eq!(
            sound_note(true, &mic).as_deref(),
            Some("Saved without the microphone: it was unplugged.")
        );
        assert_eq!(
            sound_note(false, &mic).as_deref(),
            Some("Saved without sound: it was unplugged.")
        );
    }

    #[test]
    fn a_refused_sound_is_told_with_the_one_that_failed_during_the_recording() {
        let refused = (
            "the microphone",
            "Grab-it may not use the microphone".to_owned(),
        );
        let failed = (
            "the system sound",
            "the computer played no sound".to_owned(),
        );
        assert_eq!(
            final_note(&[refused.clone(), failed.clone()], false, Ok(())).as_deref(),
            Some("Saved without sound: Grab-it may not use the microphone.")
        );
        assert_eq!(
            final_note(std::slice::from_ref(&refused), true, Ok(())).as_deref(),
            Some("Saved without the microphone: Grab-it may not use the microphone.")
        );
        assert_eq!(
            final_note(
                std::slice::from_ref(&refused),
                true,
                Err("it exited with 1".to_owned())
            )
            .as_deref(),
            Some("Saved without sound: it exited with 1.")
        );
        assert_eq!(final_note(&[], true, Ok(())), None);
        assert_eq!(final_note(&[], false, Ok(())), None);
    }

    #[test]
    fn a_full_disk_is_named_as_why_there_is_no_sound() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clip.mp4");
        fs::write(&path, [0; 50]).unwrap();
        let full =
            "ffmpeg failed: [out#0/mp4 @ 0x5581] Error writing trailer: No space left on device";
        let note = |err: &str| {
            let why = why_sound_was_not_added(&path, err.to_owned());
            final_note(&[], true, Err(why)).unwrap()
        };
        assert_eq!(note(full), "Saved without sound: the disk is full.");
        assert_eq!(
            note("ffmpeg failed: it exited with 1"),
            "Saved without sound: ffmpeg failed: it exited with 1."
        );
        assert!(disk_is_full(
            &path,
            "ffmpeg failed: it exited with 1",
            u64::MAX
        ));
    }

    #[test]
    fn frames_on_time_are_written_once() {
        let mut pacer = Pacer::new(30);
        let ms = Duration::from_millis;
        assert_eq!(pacer.wrote_frame(ms(5)), 0);
        assert_eq!(pacer.next_frame_at(), Duration::from_secs(1) / 30);
        assert_eq!(pacer.wrote_frame(ms(40)), 0);
        assert_eq!(pacer.wrote_frame(ms(70)), 0);
        assert_eq!(pacer.duration(), Duration::from_secs(1) / 10);
    }

    #[test]
    fn a_late_grab_repeats_the_last_frame_to_keep_time() {
        let mut pacer = Pacer::new(10);
        let ms = Duration::from_millis;
        assert_eq!(pacer.wrote_frame(ms(10)), 0);
        assert_eq!(pacer.next_frame_at(), ms(100));
        assert_eq!(pacer.wrote_frame(ms(450)), 2);
        pacer.repeated();
        pacer.repeated();
        assert_eq!(pacer.next_frame_at(), ms(400));
        assert_eq!(pacer.wrote_frame(ms(460)), 0);
        assert_eq!(pacer.next_frame_at(), ms(500));
        assert_eq!(pacer.duration(), ms(500));
    }

    #[test]
    fn a_slow_encoder_still_gets_new_frames() {
        let mut pacer = Pacer::new(30);
        let write = Duration::from_millis(50);
        let mut now = Duration::ZERO;
        let mut most = 0;
        for _ in 0..200 {
            now += write;
            let repeats = pacer.wrote_frame(now);
            most = most.max(repeats);
            for _ in 0..repeats {
                now += write;
                pacer.repeated();
            }
            now = now.max(pacer.next_frame_at());
        }
        assert!(most <= pacer.max_repeats(), "{most} repeats after one grab");
        assert_eq!(pacer.max_repeats(), 15);
        assert!(pacer.next_frame_at() <= now + Duration::from_secs(1) / 30);
    }

    #[test]
    fn a_long_stall_writes_half_a_second_of_repeats_not_thousands() {
        let mut pacer = Pacer::new(30);
        assert_eq!(pacer.wrote_frame(Duration::ZERO), 0);
        assert_eq!(pacer.wrote_frame(Duration::from_secs(3600)), 15);
        for _ in 0..15 {
            pacer.repeated();
        }
        assert_eq!(pacer.next_frame_at(), Duration::from_secs(3600));
        assert_eq!(pacer.duration(), Duration::from_secs(17) / 30);
    }

    #[test]
    fn time_the_encoder_lost_is_told_once_it_matters_but_a_pause_is_not() {
        let write = |pacer: &mut Pacer, at: u64| {
            for _ in 0..pacer.wrote_frame(Duration::from_millis(at)) {
                pacer.repeated();
            }
        };
        let mut slow = Pacer::new(60);
        for turn in 1..=70 {
            write(&mut slow, turn * 100);
        }
        assert_eq!(slow.missing_seconds(), None);
        write(&mut slow, 7_600);
        assert_eq!(slow.missing_seconds(), None);
        for turn in 1..=6 {
            write(&mut slow, 7_600 + turn * 1_500);
        }
        assert_eq!(slow.missing_seconds(), Some(6));
        assert_eq!(slow.duration().as_secs() + 6, 16);

        let mut paused = Pacer::new(30);
        paused.wrote_frame(Duration::ZERO);
        paused.resume(Duration::from_secs(20));
        paused.wrote_frame(Duration::from_secs(20));
        assert_eq!(paused.missing_seconds(), None);

        let mut slept = Pacer::new(30);
        write(&mut slept, 0);
        write(&mut slept, 3_600_000);
        assert_eq!(slept.missing_seconds(), None);

        assert_eq!(
            too_slow_note(6, 60, 3840),
            "Your computer couldn't keep up, so 6 seconds are missing. Try 30 fps or Up to 1080p."
        );
        assert_eq!(
            too_slow_note(1, 30, 3840),
            "Your computer couldn't keep up, so 1 second is missing. Try Up to 1080p."
        );
        assert!(too_slow_note(2, 60, 1920).ends_with("Try 30 fps."));
        assert!(too_slow_note(2, 30, 1280).contains("a smaller area"));
    }

    #[test]
    fn sixty_seconds_at_thirty_fps_is_1800_frames_and_a_minute_long() {
        let mut pacer = Pacer::new(30);
        let mut written = 0;
        while pacer.next_frame_at() < Duration::from_secs(60) {
            let at = pacer.next_frame_at() + Duration::from_millis(1);
            written += 1;
            for _ in 0..pacer.wrote_frame(at) {
                pacer.repeated();
                written += 1;
            }
        }
        assert_eq!(written, 1800);
        assert_eq!(pacer.duration().as_secs(), 60);
    }

    #[test]
    fn a_pause_is_skipped_in_the_video_and_kept_as_a_gap_for_the_sound() {
        let mut pacer = Pacer::new(30);
        for frame in 0..30u64 {
            let elapsed = Duration::from_nanos(frame * 1_000_000_000 / 30);
            assert_eq!(pacer.wrote_frame(elapsed), 0);
        }
        assert_eq!(pacer.next_frame_at(), Duration::from_secs(1));
        pacer.resume(Duration::from_secs(3));
        assert_eq!(
            pacer.gaps(),
            &[Gap {
                start: Duration::from_secs(1),
                length: Duration::from_secs(2),
            }]
        );
        assert_eq!(pacer.next_frame_at(), Duration::from_secs(3));
        assert_eq!(pacer.wrote_frame(Duration::from_secs(3)), 0);
        assert_eq!(
            pacer.duration(),
            Duration::from_nanos(31 * 1_000_000_000 / 30)
        );
        let mut short = Pacer::new(30);
        short.wrote_frame(Duration::ZERO);
        short.resume(Duration::from_millis(10));
        assert!(short.gaps().is_empty());
    }

    #[test]
    fn dropped_frame_times_are_kept_as_gaps_for_the_sound() {
        let mut pacer = Pacer::new(10);
        let ms = Duration::from_millis;
        assert_eq!(pacer.wrote_frame(ms(10)), 0);
        assert!(pacer.gaps().is_empty());
        let repeats = pacer.wrote_frame(ms(1250));
        assert_eq!(repeats, 5);
        for _ in 0..repeats {
            pacer.repeated();
        }
        assert_eq!(
            pacer.gaps(),
            [Gap {
                start: ms(700),
                length: ms(500),
            }]
        );
        assert_eq!(pacer.next_frame_at(), ms(1200));
        assert_eq!(pacer.wrote_frame(ms(1210)), 0);
        assert_eq!(pacer.duration(), ms(800));
        assert_eq!(pacer.duration() + pacer.gaps()[0].length, ms(1300));
    }

    #[test]
    fn the_pointer_sidecar_sits_beside_the_video() {
        assert_eq!(
            cursor_path(Path::new(
                "/shots/recordings/Grab-it 2026-03-07 09-05-01.mp4"
            )),
            PathBuf::from("/shots/recordings/Grab-it 2026-03-07 09-05-01.cursor.json")
        );
    }

    #[test]
    fn the_sound_sidecar_sits_beside_the_video() {
        assert_eq!(
            sound_path(Path::new(
                "/shots/recordings/Grab-it 2026-03-07 09-05-01.mp4"
            )),
            PathBuf::from("/shots/recordings/Grab-it 2026-03-07 09-05-01.sound.m4a")
        );
    }

    #[test]
    fn the_sound_sources_are_saved_in_stream_order_and_absent_before() {
        let spec = VideoSpec {
            input: (640, 360),
            input_format: crate::pixel_format::PixelFormat::Yuv420p,
            output: (640, 360),
            fps: 30,
            bits_per_pixel: 0.2,
        };
        let json = |track: &CursorTrack| serde_json::to_value(track).unwrap();
        let mut track = CursorTrack::new((640, 360), &spec);
        assert!(json(&track).get("audio").is_none());
        track.audio = Some(vec![SoundSource::Microphone, SoundSource::System]);
        assert_eq!(
            json(&track)["audio"],
            serde_json::json!(["microphone", "system"])
        );
        track.audio = Some(Vec::new());
        assert_eq!(json(&track)["audio"], serde_json::json!([]));
        assert!(json(&track).get("removeNoise").is_none());
        track.remove_noise = true;
        assert_eq!(json(&track)["removeNoise"], true);
        let mut sources = [SoundSource::System, SoundSource::Microphone];
        sources.sort();
        assert_eq!(sources, [SoundSource::Microphone, SoundSource::System]);
        assert_eq!(
            serde_json::from_str::<Vec<SoundSource>>(r#"["system"]"#).unwrap(),
            [SoundSource::System]
        );
    }

    #[test]
    fn noise_removal_falls_back_to_unfiltered_sound() {
        let model = Path::new("/res/noise-models/bd.rnnn");
        let mut asked = Vec::new();
        let (muxed, denoised) = mux_removing_noise(Some(model), |with: Option<&Path>| {
            asked.push(with.map(Path::to_path_buf));
            Ok::<(), String>(())
        });
        assert_eq!((muxed, denoised), (Ok(()), true));
        assert_eq!(asked, [Some(model.to_path_buf())]);

        let mut asked = Vec::new();
        let (muxed, denoised) = mux_removing_noise(Some(model), |with: Option<&Path>| {
            asked.push(with.map(Path::to_path_buf));
            match with {
                Some(_) => Err("No such filter: 'arnndn'".to_owned()),
                None => Ok(()),
            }
        });
        assert_eq!((muxed, denoised), (Ok(()), false));
        assert_eq!(asked, [Some(model.to_path_buf()), None]);

        let mut asked = Vec::new();
        let (muxed, denoised) = mux_removing_noise(None, |with: Option<&Path>| {
            asked.push(with.map(Path::to_path_buf));
            Err("disk full".to_owned())
        });
        assert_eq!((muxed, denoised), (Err("disk full".to_owned()), false));
        assert_eq!(asked, [None]);
    }

    #[test]
    fn a_thrown_away_recording_takes_its_sidecars_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        for path in [&video, &cursor_path(&video), &sound_path(&video)] {
            fs::write(path, b"x").unwrap();
        }
        remove_recording(&video);
        assert!(!video.exists());
        assert!(!cursor_path(&video).exists());
        assert!(!sound_path(&video).exists());
    }

    #[test]
    fn the_pointer_is_saved_for_every_frame_in_video_pixels() {
        let output = ffmpeg::video_size((1001, 600), 1920);
        let spec = VideoSpec {
            input: output,
            input_format: crate::pixel_format::PixelFormat::Yuv420p,
            output,
            fps: 60,
            bits_per_pixel: 0.2,
        };
        let mut track = CursorTrack::new((1001, 600), &spec);
        track.push(Some((10, 20)), 1);
        track.push(None, 2);
        track.push(Some((1001, -5)), 1);
        assert_eq!(
            track.positions,
            vec![Some([10, 20]), None, None, Some([1000, -5])]
        );

        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        track.save(&video).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("clip.cursor.json")).unwrap())
                .unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "version": 1,
                "width": 1000,
                "height": 600,
                "fps": 60,
                "positions": [[10, 20], null, null, [1000, -5]],
            })
        );
    }

    #[test]
    fn sixty_fps_keeps_time_too() {
        let mut pacer = Pacer::new(60);
        let mut written = 0;
        while pacer.next_frame_at() < Duration::from_secs(2) {
            let at = pacer.next_frame_at() + Duration::from_millis(20);
            written += 1 + pacer.wrote_frame(at);
        }
        assert_eq!(written, 120);
        assert_eq!(pacer.duration(), Duration::from_secs(2));
    }

    #[test]
    fn wide_regions_are_scaled_down_keeping_their_ratio() {
        assert_eq!(frame_size((800, 600)), (800, 600));
        assert_eq!(frame_size((1280, 720)), (1280, 720));
        assert_eq!(frame_size((2560, 1440)), (1280, 720));
        assert_eq!(frame_size((3000, 10)), (1280, 4));
        assert_eq!(frame_size((0, 0)), (1, 1));
    }

    #[test]
    fn frames_play_back_for_as_long_as_they_were_shown() {
        let mut bytes = Vec::new();
        let mut writer = GifWriter::new(&mut bytes);
        let red = RgbaImage::from_pixel(4, 3, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(4, 3, Rgba([0, 0, 255, 255]));
        let first = writer.write(red, Duration::from_millis(100)).unwrap();
        let second = writer.write(blue, Duration::from_millis(250)).unwrap();
        writer.finish().unwrap();
        assert_eq!(first, Duration::from_millis(100));
        assert_eq!(second, Duration::from_millis(250));

        let decoder = GifDecoder::new(std::io::Cursor::new(bytes)).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].buffer().dimensions(), (4, 3));
        assert_eq!(
            Duration::from(frames[1].delay()),
            Duration::from_millis(250)
        );
        assert_eq!(frames[1].buffer().get_pixel(0, 0), &Rgba([0, 0, 255, 255]));
    }

    #[test]
    fn a_discarded_recording_goes_to_the_trash_or_is_kept_when_it_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clip.mp4");
        let files = [path.clone(), cursor_path(&path), sound_path(&path)];
        for file in &files {
            fs::write(file, b"x").unwrap();
        }
        let asked = Mutex::new(Vec::new());
        assert!(discard_recording(&path, &|files, removal| {
            asked.lock().unwrap().push((files.to_vec(), removal));
            Ok(())
        }));
        assert_eq!(*asked.lock().unwrap(), [(files.to_vec(), Removal::Trash)]);
        let refuse = |_: &[PathBuf], _| Err(std::io::Error::other("no Trash"));
        assert!(!discard_recording(&path, &refuse));
        assert!(files.iter().all(|file| file.exists()));
    }

    #[test]
    fn a_gif_recorded_across_a_sleep_does_not_stand_still() {
        struct Dozing<'a> {
            clock: &'a Cell<Instant>,
            controls: &'a Controls,
            sleeps_at: u8,
            grabs: u8,
        }
        impl FrameSource for Dozing<'_> {
            fn grab(&mut self) -> Result<Grabbed, String> {
                let hour = Duration::from_secs(3600);
                let took = if self.grabs == self.sleeps_at {
                    hour
                } else {
                    Duration::from_millis(100)
                };
                self.clock.set(self.clock.get() + took);
                self.grabs += 1;
                self.controls.stop.store(self.grabs == 10, Ordering::SeqCst);
                Ok(Grabbed {
                    image: RgbaImage::from_pixel(8, 8, Rgba([self.grabs, 0, 0, 255])),
                    pointer: None,
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        for sleeps_at in [0, 4, 9] {
            let clock = Cell::new(Instant::now());
            let controls = Controls::default();
            let mut source = Dozing {
                clock: &clock,
                controls: &controls,
                sleeps_at,
                grabs: 0,
            };
            let length = record_gif_by(
                &|| clock.get(),
                &mut source,
                &dir.path().join("a.gif"),
                &controls,
                &mut Overlays::none(),
                Duration::ZERO,
            )
            .unwrap();
            assert_eq!(source.grabs, 10, "the recording goes on after the sleep");
            let about = Duration::from_millis(800)..=Duration::from_millis(1100);
            assert!(about.contains(&length), "{sleeps_at}: {length:?}");
        }
    }

    #[test]
    fn gif_coalesces_identical_consecutive_frames_and_stops_on_resize() {
        struct Seq(Vec<RgbaImage>, usize);
        impl FrameSource for Seq {
            fn grab(&mut self) -> Result<Grabbed, String> {
                if self.1 >= self.0.len() {
                    return Err("done".into());
                }
                let image = self.0[self.1].clone();
                self.1 += 1;
                Ok(Grabbed {
                    image,
                    pointer: None,
                })
            }
        }

        let red = RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 255, 255]));
        let resized = RgbaImage::from_pixel(16, 16, Rgba([0, 255, 0, 255]));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("coalesced.gif");
        let mut source = Seq(
            vec![red.clone(), red.clone(), red, blue.clone(), blue, resized],
            0,
        );
        let controls = Controls::default();
        let mut overlays = Overlays::none();
        record_gif_paced(
            &mut source,
            &path,
            &controls,
            &mut overlays,
            Duration::from_millis(5),
        )
        .unwrap();

        let decoder = GifDecoder::new(std::io::BufReader::new(File::open(&path).unwrap())).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].buffer().get_pixel(0, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(frames[1].buffer().get_pixel(0, 0), &Rgba([0, 0, 255, 255]));
    }

    struct Busy {
        frame: u32,
        at: Option<(u32, Box<dyn Fn()>)>,
    }

    impl FrameSource for Busy {
        fn grab(&mut self) -> Result<Grabbed, String> {
            self.frame += 1;
            if let Some((_, act)) = self.at.take_if(|(at, _)| *at == self.frame) {
                act();
            }
            let mut value = self.frame;
            let image = RgbaImage::from_fn(640, 360, |_, _| {
                value = value.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let [_, red, green, blue] = value.to_be_bytes();
                Rgba([red, green, blue, 255])
            });
            Ok(Grabbed {
                image,
                pointer: Some((1, 1)),
            })
        }
    }

    fn record_busy(
        ready: &ffmpeg::Ready,
        path: &Path,
        controls: &Controls,
        at: Option<(u32, Box<dyn Fn()>)>,
    ) -> Result<(Duration, Option<String>), String> {
        record_mp4(
            &mut Busy { frame: 0, at },
            path,
            controls,
            ready,
            &RecordingSettings::default(),
            Vec::new(),
            Vec::new(),
            None,
            None,
            &mut Overlays::none(),
            &mut |_| (),
        )
    }

    fn assert_plays(ready: &ffmpeg::Ready, path: &Path, length: Duration) {
        let probed = ffmpeg::probe_file(&ready.path, path).duration_ms.unwrap();
        assert!(
            probed.abs_diff(length.as_millis() as u64) <= 20,
            "{probed} ms, not {length:?}"
        );
        let last = length.as_millis() as u64 - 100;
        ffmpeg::video_frame(&ready.path, path, last, 640).unwrap();
        let track: serde_json::Value =
            serde_json::from_slice(&fs::read(cursor_path(path)).unwrap()).unwrap();
        let positions = track["positions"].as_array().unwrap().len() as u64;
        assert_eq!(positions, (length.as_secs_f64() * 30.0).round() as u64);
    }

    #[test]
    fn an_ordinary_recording_has_one_index_in_front() {
        let Some(ready) = ffmpeg::testing::installed() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("whole.mp4");
        let controls = Arc::new(Controls::default());
        let stop = Arc::clone(&controls);
        let stop = move || stop.stop.store(true, Ordering::SeqCst);
        let (length, note) =
            record_busy(&ready, &path, &controls, Some((30, Box::new(stop)))).unwrap();
        assert_eq!((note, controls.ended_early()), (None, None));
        assert_plays(&ready, &path, length);
        assert_eq!(keep_whole(&path).unwrap(), 0, "still in fragments");
        let bytes = fs::read(&path).unwrap();
        let place = |kind: &[u8]| bytes.windows(4).position(|part| part == kind).unwrap();
        assert!(place(b"moov") < place(b"mdat"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    fn wrapped(ready: &ffmpeg::Ready, dir: &Path, before: &str) -> ffmpeg::Ready {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("ffmpeg");
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in *pipe:0*) {before};; esac\nexec '{}' \"$@\"\n",
            ready.path.display()
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        ffmpeg::Ready {
            path,
            encoder: ready.encoder,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_is_kept_up_to_where_ffmpeg_was_killed() {
        let Some(ready) = ffmpeg::testing::installed() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("killed.mp4");
        let pid = dir.path().join("pid");
        let ready = wrapped(
            &ready,
            dir.path(),
            &format!("echo $$ > '{}'", pid.display()),
        );
        let kill = move || {
            let pid = fs::read_to_string(&pid).unwrap();
            let killed = std::process::Command::new("kill")
                .args(["-9", pid.trim()])
                .status();
            assert!(killed.unwrap().success());
        };
        let controls = Controls::default();
        let began = Instant::now();
        let (length, _) =
            record_busy(&ready, &path, &controls, Some((240, Box::new(kill)))).unwrap();
        assert!(length >= Duration::from_secs(2), "{length:?}");
        assert!(length < began.elapsed(), "{length:?}");
        assert!(
            controls
                .ended_early()
                .is_some_and(|why| why.contains(WRITING_STOPPED))
        );
        assert_plays(&ready, &path, length);
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_that_can_grow_no_further_is_kept() {
        let Some(ready) = ffmpeg::testing::installed() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("full.mp4");
        let blocks = if cfg!(target_os = "macos") {
            1800
        } else {
            7200
        };
        let limit = format!("trap '' XFSZ; ulimit -f {blocks}");
        let ready = wrapped(&ready, dir.path(), &limit);
        let controls = Controls::default();
        let began = Instant::now();
        let (length, _) = record_busy(&ready, &path, &controls, None).unwrap();
        assert!(length >= Duration::from_secs(2), "{length:?}");
        assert!(length < began.elapsed(), "{length:?}");
        assert!(controls.ended_early().is_some());
        assert_plays(&ready, &path, length);
    }

    #[cfg(unix)]
    fn copies_nothing(ready: &ffmpeg::Ready, dir: &Path) -> ffmpeg::Ready {
        let full = "echo 'No space left on device' >&2; exit 1";
        wrapped(ready, dir, &format!(":;; *.muxing.mp4*) {full}"))
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_left_in_fragments_says_its_length_in_its_header() {
        let Some(whole) = ffmpeg::testing::installed() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fragments.mp4");
        let ready = copies_nothing(&whole, dir.path());
        let controls = Arc::new(Controls::default());
        let stop = Arc::clone(&controls);
        let stop = move || stop.stop.store(true, Ordering::SeqCst);
        let (length, _) =
            record_busy(&ready, &path, &controls, Some((130, Box::new(stop)))).unwrap();
        let frames = (length.as_secs_f64() * 30.0).round() as u64;
        assert_eq!(keep_whole(&path).unwrap(), frames);
        let header = fs::read(&path).unwrap();
        let movie = header.windows(4).position(|part| part == b"mvhd").unwrap() + 4;
        let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
        let seconds = f64::from(number(movie + 16)) / f64::from(number(movie + 12));
        assert!(
            (seconds - length.as_secs_f64()).abs() < 0.002,
            "{seconds} s in the header, not {length:?}"
        );
        assert_plays(&whole, &path, length);

        ffmpeg::join_fragments(&whole.path, &path).unwrap();
        assert_eq!(keep_whole(&path).unwrap(), 0, "still in fragments");
        assert_plays(&whole, &path, length);
    }

    #[test]
    fn a_recording_stops_while_there_is_room_to_add_its_sound() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clip.mp4");
        fs::write(&path, vec![0; 50_000]).unwrap();
        let spec = VideoSpec {
            input: (640, 360),
            input_format: crate::pixel_format::PixelFormat::Yuv420p,
            output: (640, 360),
            fps: 30,
            bits_per_pixel: 0.1,
        };
        let reserve = spec.bitrate() / 8 * RESERVE_SECONDS;
        let at = Duration::from_secs;
        let has = |free: u64| move |needed| free >= needed;
        let mut silent = Room::new(&spec, false);
        assert!(!silent.runs_out(at(0), &path, has(u64::MAX)));
        assert!(!silent.runs_out(at(2), &path, has(reserve)));
        assert!(!silent.runs_out(at(2), &path, |_| panic!("asked again at once")));
        assert!(silent.runs_out(at(4), &path, has(reserve - 1)));

        let mut heard = Room::new(&spec, true);
        let second_copy = 50_000 + 4 * SOUND_BYTES_PER_SECOND;
        assert!(!heard.runs_out(at(0), &path, has(u64::MAX)));
        assert!(!heard.runs_out(at(4), &path, has(reserve + second_copy)));
        assert!(heard.runs_out(at(6), &path, has(reserve + second_copy)));

        let mut small_disk = Room::new(&spec, false);
        assert!(!small_disk.runs_out(at(0), &path, has(reserve - 1)));
        assert!(!small_disk.runs_out(at(9), &path, has(0)));
        assert!(has_room(&path, 1));
        assert!(!has_room(&path, u64::MAX));
    }

    #[test]
    fn a_gif_that_was_cut_off_keeps_its_whole_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.gif");
        let mut gif = GifFile::create(&path).unwrap();
        let mut source = Busy { frame: 0, at: None };
        for _ in 0..3 {
            let image = source.grab().unwrap().image;
            gif.write(image, Duration::from_millis(200)).unwrap();
        }
        let GifFile { writer, whole, .. } = gif;
        writer.finish().unwrap();
        for missing in [1, 40_000] {
            let file = File::options().write(true).open(&path).unwrap();
            file.set_len(whole[1].0 + if missing == 1 { 0 } else { missing })
                .unwrap();
            let shown = keep_whole_frames(&path, &whole);
            assert_eq!(shown, Some(Duration::from_millis(400)));
            let bytes = std::io::BufReader::new(File::open(&path).unwrap());
            let frames = GifDecoder::new(bytes).unwrap().into_frames();
            assert_eq!(frames.collect_frames().unwrap().len(), 2);
        }
        let file = File::options().write(true).open(&path).unwrap();
        file.set_len(whole[0].0 - 1).unwrap();
        assert_eq!(keep_whole_frames(&path, &whole), None);
    }

    #[test]
    fn downscale_rgba_preserves_solid_colours_and_dimensions() {
        let src = RgbaImage::from_pixel(1920, 1080, Rgba([42, 128, 210, 255]));
        let small = downscale_rgba(&src, 1280, 720);
        assert_eq!(small.dimensions(), (1280, 720));
        assert_eq!(small.get_pixel(0, 0), &Rgba([42, 128, 210, 255]));
        assert_eq!(small.get_pixel(1279, 719), &Rgba([42, 128, 210, 255]));
    }

    #[test]
    fn record_mp4_pipes_native_bgra_as_yuv_and_reuses_unchanged_frames() {
        let Some(ffmpeg_path) = ffmpeg::find_in(
            &ffmpeg::system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
                std::env::var_os(var)
            }),
            ffmpeg::executable_name(),
        )
        .into_iter()
        .next() else {
            return;
        };
        let Some(encoder) = ffmpeg::choose_encoder(&ffmpeg_path) else {
            return;
        };

        struct NativeBgraSource {
            calls: usize,
            unchanged_returned: usize,
        }

        impl FrameSource for NativeBgraSource {
            fn grab(&mut self) -> Result<Grabbed, String> {
                unreachable!("record_mp4 should call grab_native, not grab");
            }

            fn grab_native(&mut self, reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
                self.calls += 1;
                match self.calls {
                    1 => {
                        let mut data = Vec::with_capacity(640 * 360 * 4);
                        for _ in 0..640 * 360 {
                            data.extend_from_slice(&[200, 100, 40, 255]);
                        }
                        Ok(NativeGrab::Frame {
                            frame: crate::pixel_format::NativeFrame::from_raw(
                                640,
                                360,
                                crate::pixel_format::ColorOrder::Bgra,
                                data,
                            )
                            .unwrap(),
                            pointer: Some((100, 50)),
                            generation: Some(1),
                        })
                    }
                    2..=4 if reuse_generation == Some(1) => {
                        self.unchanged_returned += 1;
                        Ok(NativeGrab::Unchanged {
                            pointer: Some((100, 50)),
                        })
                    }
                    5 => {
                        let mut data = Vec::with_capacity(640 * 360 * 4);
                        for _ in 0..640 * 360 {
                            data.extend_from_slice(&[40, 200, 100, 255]);
                        }
                        Ok(NativeGrab::Frame {
                            frame: crate::pixel_format::NativeFrame::from_raw(
                                640,
                                360,
                                crate::pixel_format::ColorOrder::Bgra,
                                data,
                            )
                            .unwrap(),
                            pointer: Some((200, 120)),
                            generation: Some(2),
                        })
                    }
                    _ => Err("end of test sequence".to_owned()),
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native.mp4");
        let ready = ffmpeg::Ready {
            path: ffmpeg_path.clone(),
            encoder,
        };
        let recording = RecordingSettings {
            fps: 60,
            ..RecordingSettings::default()
        };
        let controls = Controls::default();
        let mut overlays = Overlays::none();
        let mut source = NativeBgraSource {
            calls: 0,
            unchanged_returned: 0,
        };

        let (duration, note) = record_mp4(
            &mut source,
            &path,
            &controls,
            &ready,
            &recording,
            Vec::new(),
            Vec::new(),
            None,
            None,
            &mut overlays,
            &mut |_| panic!("no microphone was recorded"),
        )
        .unwrap();
        assert!(note.is_none());
        assert!(duration > Duration::ZERO);
        assert_eq!(source.unchanged_returned, 3);
        assert!(fs::metadata(&path).unwrap().len() > 0);

        let decoded = ffmpeg::video_frame(&ffmpeg_path, &path, 0, 640)
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (640, 360));
        let px = decoded.get_pixel(320, 180).0;
        assert!(
            px[0].abs_diff(40) <= 12 && px[1].abs_diff(100) <= 12 && px[2].abs_diff(200) <= 12,
            "{px:?}"
        );

        let cursor_json: serde_json::Value =
            serde_json::from_slice(&fs::read(cursor_path(&path)).unwrap()).unwrap();
        assert_eq!(cursor_json["width"], 640);
        assert_eq!(cursor_json["height"], 360);
        assert!(cursor_json["positions"].as_array().unwrap().len() >= 5);
    }
}
