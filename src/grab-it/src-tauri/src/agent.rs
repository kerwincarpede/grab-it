use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::Local;
use image::{RgbaImage, imageops};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{Emitter, Manager};

use crate::rt::AppHandle;
use crate::{
    capture::{self, CaptureMode, Foreground, Rect},
    control::{self, FramesRequest, GifRequest, RecordRequest, Request, ShotRequest, ShotTarget},
    library::{self, LibraryState},
    media::SaveDestination,
    quick::{self, QuickItem},
    record::{self, AgentOptions},
    screen::{self, MonitorInfo, WindowInfo},
    settings::RecordingFormat,
};

pub const AGENT_TAG: &str = "agent";
pub const MAX_DELAY_MS: u64 = 60_000;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const WAYLAND: &str = "Grab-it cannot capture from the command line on Wayland: only the desktop may read the screen there. Sign in to an X11 session to use displays, windows, shot and record.";
pub const MAX_RECORD_MS: u64 = 60 * 60 * 1000;
const SAVE_TIMEOUT: Duration = Duration::from_secs(120);
const ENCODE_TIMEOUT: Duration = Duration::from_secs(600);
pub const GIF_FPS: u32 = 10;
pub const MAX_GIF_FPS: u32 = 50;
pub const GIF_MAX_WIDTH: u32 = 1280;
pub const FRAMES_COUNT: u32 = 12;
pub const MAX_FRAMES: u32 = 100;
const TILE_WIDTH: u32 = 480;
const TILE_GAP: u32 = 8;
const STILL_MS: u64 = 1000;
const ACCESS_POLL: Duration = Duration::from_millis(100);
const USERS_RECORDING: &str =
    "this recording is the user's own, so only they can stop it; wait until they have finished";

pub fn run(app: &AppHandle, request: Request) -> Result<Value, String> {
    if !matches!(request, Request::Gif(_) | Request::Frames(_)) {
        refuse_on_wayland()?;
    }
    match request {
        Request::Displays => {
            let displays = screen::monitors()?;
            Ok(json!({ "displays": displays.iter().map(Display::from).collect::<Vec<_>>() }))
        }
        Request::Windows => Ok(json!({
            "windows": screen::desktop().windows.iter().map(WindowEntry::from).collect::<Vec<_>>()
        })),
        Request::Shot(shot) => {
            let saved = take_shot(app, &shot)?;
            serde_json::to_value(saved).map_err(|err| err.to_string())
        }
        Request::Record(request) => start_recording(app, &request),
        Request::Stop => {
            let session = agents_recording(app)?;
            session.request_stop(app);
            finished(&session)
        }
        Request::Gif(request) => {
            let made = make_gif(app, &request)?;
            serde_json::to_value(made).map_err(|err| err.to_string())
        }
        Request::Frames(request) => {
            let made = make_frames(app, &request)?;
            serde_json::to_value(made).map_err(|err| err.to_string())
        }
    }
}

fn agents_recording(app: &AppHandle) -> Result<Arc<record::Session>, String> {
    let session = record::session(app)
        .ok_or("nothing is recording; start a recording with `grab-it record`")?;
    if session.by_agent() {
        Ok(session)
    } else {
        Err(USERS_RECORDING.into())
    }
}

fn busy(app: &AppHandle) -> String {
    if agents_recording(app).is_ok() {
        "a recording is already under way; end it with `grab-it stop` first".into()
    } else {
        "the user is recording or taking a scrolling capture; try again once they have finished"
            .into()
    }
}

pub fn access_turned_off(app: &AppHandle) {
    if let Ok(session) = agents_recording(app) {
        session.request_stop(app);
    }
}

fn require_access(app: &AppHandle) -> Result<(), String> {
    if control::allowed(app) {
        Ok(())
    } else {
        Err(control::ACCESS_OFF.into())
    }
}

fn wait_while_allowed(delay: Duration, allowed: impl Fn() -> bool) -> Result<(), String> {
    let until = Instant::now() + delay;
    loop {
        if !allowed() {
            return Err(control::ACCESS_OFF.into());
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(ACCESS_POLL));
    }
}

fn refuse_on_wayland() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return Err(WAYLAND.into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub id: usize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub primary: bool,
}

impl From<&MonitorInfo> for Display {
    fn from(monitor: &MonitorInfo) -> Self {
        Self {
            id: monitor.index,
            name: monitor.name.clone(),
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
            scale_factor: monitor.scale_factor,
            primary: monitor.is_primary,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowEntry {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl From<&WindowInfo> for WindowEntry {
    fn from(window: &WindowInfo) -> Self {
        Self {
            id: window.id,
            app: window.app_name.clone(),
            title: window.title.clone(),
            x: window.rect.x,
            y: window.rect.y,
            width: window.rect.width,
            height: window.rect.height,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedShot {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
}

pub fn match_window<'a>(windows: &'a [WindowInfo], query: &str) -> Result<&'a WindowInfo, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("--window needs an id or some text from the window's app or title".into());
    }
    if let Ok(id) = query.parse::<u32>()
        && let Some(window) = windows.iter().find(|window| window.id == id)
    {
        return Ok(window);
    }
    let needle = query.to_lowercase();
    windows
        .iter()
        .find(|window| {
            window.app_name.to_lowercase().contains(&needle)
                || window.title.to_lowercase().contains(&needle)
        })
        .ok_or_else(|| format!("no window matches `{query}`; run `grab-it windows` to list them"))
}

pub fn match_display<'a>(
    monitors: &'a [MonitorInfo],
    query: &str,
) -> Result<&'a MonitorInfo, String> {
    let query = query.trim();
    if let Ok(id) = query.parse::<usize>()
        && let Some(monitor) = monitors.iter().find(|monitor| monitor.index == id)
    {
        return Ok(monitor);
    }
    let needle = query.to_lowercase();
    monitors
        .iter()
        .find(|monitor| !needle.is_empty() && monitor.name.to_lowercase().contains(&needle))
        .ok_or_else(|| format!("no display matches `{query}`; run `grab-it displays` to list them"))
}

pub fn monitor_for(monitors: &[MonitorInfo], rect: Rect) -> Option<&MonitorInfo> {
    let overlap = |monitor: &MonitorInfo| {
        let left = rect.x.max(monitor.x);
        let top = rect.y.max(monitor.y);
        let right = (rect.x + rect.width as i32).min(monitor.x + monitor.width as i32);
        let bottom = (rect.y + rect.height as i32).min(monitor.y + monitor.height as i32);
        i64::from((right - left).max(0)) * i64::from((bottom - top).max(0))
    };
    monitors
        .iter()
        .map(|monitor| (overlap(monitor), monitor))
        .filter(|(area, _)| *area > 0)
        .max_by_key(|(area, _)| *area)
        .map(|(_, monitor)| monitor)
}

pub fn region_in_image(monitor: &MonitorInfo, rect: Rect, image_size: (u32, u32)) -> Option<Rect> {
    if monitor.width == 0 {
        return None;
    }
    let scale = f64::from(image_size.0) / f64::from(monitor.width);
    let px = |v: i32| (f64::from(v) * scale).round() as i32;
    let x0 = px(rect.x - monitor.x);
    let y0 = px(rect.y - monitor.y);
    let x1 = px(rect.x + rect.width as i32 - monitor.x);
    let y1 = px(rect.y + rect.height as i32 - monitor.y);
    let left = x0.max(0);
    let top = y0.max(0);
    let right = x1.min(image_size.0 as i32);
    let bottom = y1.min(image_size.1 as i32);
    if right <= left || bottom <= top {
        return None;
    }
    Some(Rect {
        x: left,
        y: top,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

pub fn fit_width(image: RgbaImage, max_width: Option<u32>) -> (RgbaImage, f64) {
    match max_width {
        Some(max) if max > 0 && image.width() > max => {
            let ratio = f64::from(max) / f64::from(image.width());
            let height = ((f64::from(image.height()) * ratio).round() as u32).max(1);
            (
                imageops::resize(&image, max, height, imageops::FilterType::Lanczos3),
                ratio,
            )
        }
        _ => (image, 1.0),
    }
}

fn take_shot(app: &AppHandle, shot: &ShotRequest) -> Result<SavedShot, String> {
    if !crate::permissions::ensure_screen_capture(app) {
        return Err("Grab-it needs the Screen Recording permission to capture the screen. Turn it on in System Settings › Privacy & Security › Screen Recording, then try again.".into());
    }
    let delay = Duration::from_millis(shot.delay_ms.min(MAX_DELAY_MS));
    wait_while_allowed(delay, || control::allowed(app))?;
    quick::hide_for_capture(app);
    let (image, mode, foreground, scale) = grab(&shot.target)?;
    require_access(app)?;
    let (image, ratio) = fit_width(image, shot.max_width);
    let scale = scale.map(|scale| scale * ratio);
    let saved = capture::save_capture(
        &SaveDestination::current(app),
        &image,
        mode,
        &foreground,
        scale,
        Local::now(),
    )
    .map_err(|err| err.to_string())?;
    let id = add_to_library(app, &saved.path);
    let _ = app.emit(crate::actions::CAPTURE_SAVED_EVENT, &saved);
    quick::show(app, captured_notice(&saved.path));
    Ok(SavedShot {
        path: saved.path,
        width: image.width(),
        height: image.height(),
        id,
    })
}

fn grab(target: &ShotTarget) -> Result<(RgbaImage, CaptureMode, Foreground, Option<f64>), String> {
    match target {
        ShotTarget::Screen => {
            let scale = crate::actions::monitor_scale(None);
            let image = screen::capture_all()?;
            Ok((image, CaptureMode::Screen, screen::foreground(), scale))
        }
        ShotTarget::Display { display } => {
            let monitors = screen::monitors()?;
            let monitor = match_display(&monitors, display)?;
            let image = screen::capture_monitor(monitor.index)?;
            Ok((
                image,
                CaptureMode::Monitor,
                screen::foreground(),
                Some(monitor.scale_factor),
            ))
        }
        ShotTarget::Window { window } => {
            let windows = screen::desktop().windows;
            let window = match_window(&windows, window)?;
            let scale = screen::monitors()
                .ok()
                .and_then(|monitors| monitor_for(&monitors, window.rect).map(|m| m.scale_factor));
            let image = screen::capture_window(window.id)?;
            Ok((
                image,
                CaptureMode::Window,
                screen::foreground_of(window),
                scale,
            ))
        }
        ShotTarget::Region {
            x,
            y,
            width,
            height,
        } => {
            let rect = Rect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            };
            if rect.width == 0 || rect.height == 0 {
                return Err("--region needs a width and height above 0".into());
            }
            let monitors = screen::monitors()?;
            let monitor = monitor_for(&monitors, rect).ok_or_else(|| {
                "the region is off every display; run `grab-it displays` to see where they are"
                    .to_string()
            })?;
            let image = screen::capture_monitor(monitor.index)?;
            let crop = region_in_image(monitor, rect, image.dimensions())
                .and_then(|place| capture::crop(&image, place))
                .ok_or("the region is off the display")?;
            Ok((
                crop,
                CaptureMode::Region,
                screen::foreground(),
                Some(monitor.scale_factor),
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    pub path: PathBuf,
    pub format: RecordingFormat,
    pub recording: bool,
}

struct RecordingArea {
    monitor: MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    app_name: Option<String>,
}

fn recording_area(target: &ShotTarget) -> Result<RecordingArea, String> {
    let monitors = screen::monitors()?;
    let (monitor, rect, app_name) = match target {
        ShotTarget::Screen => (
            monitors
                .iter()
                .find(|monitor| monitor.is_primary)
                .or_else(|| monitors.first())
                .ok_or("there is no display to record")?,
            None,
            None,
        ),
        ShotTarget::Display { display } => (match_display(&monitors, display)?, None, None),
        ShotTarget::Window { window } => {
            let windows = screen::desktop().windows;
            let window = match_window(&windows, window)?;
            let monitor =
                monitor_for(&monitors, window.rect).ok_or("the window is off every display")?;
            (monitor, Some(window.rect), Some(window.app_name.clone()))
        }
        ShotTarget::Region {
            x,
            y,
            width,
            height,
        } => {
            let rect = Rect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            };
            let monitor = monitor_for(&monitors, rect).ok_or_else(|| {
                "the region is off every display; run `grab-it displays` to see where they are"
                    .to_string()
            })?;
            (monitor, Some(rect), None)
        }
    };
    let size = screen::capture_monitor(monitor.index)?.dimensions();
    let area = match rect {
        None => Rect {
            x: 0,
            y: 0,
            width: size.0,
            height: size.1,
        },
        Some(rect) => region_in_image(monitor, rect, size).ok_or("the area is off the display")?,
    };
    Ok(RecordingArea {
        monitor: monitor.clone(),
        image_size: size,
        rect: area,
        app_name,
    })
}

fn start_recording(app: &AppHandle, request: &RecordRequest) -> Result<Value, String> {
    if !crate::permissions::ensure_screen_capture(app) {
        return Err("Grab-it needs the Screen Recording permission to record the screen. Turn it on in System Settings › Privacy & Security › Screen Recording, then try again.".into());
    }
    quick::hide_for_capture(app);
    let area = recording_area(&request.target)?;
    let options = AgentOptions {
        format: request.format,
        fps: request.fps,
        show_cursor: request.cursor,
    };
    let session = record::start_with(
        app,
        &area.monitor,
        area.image_size,
        area.rect,
        area.app_name,
        Some(options),
    )
    .map_err(|err| match err {
        crate::scroll::StartError::Busy => busy(app),
        crate::scroll::StartError::Failed(message) => message,
    })?;
    if let Err(refused) = require_access(app) {
        session.request_stop(app);
        return Err(refused);
    }
    let Some(for_ms) = request.for_ms else {
        return serde_json::to_value(Recording {
            path: session.path().to_owned(),
            format: session.format(),
            recording: true,
        })
        .map_err(|err| err.to_string());
    };
    if let Some(outcome) = session.wait(Duration::from_millis(for_ms.min(MAX_RECORD_MS))) {
        let finished = outcome?;
        return serde_json::to_value(finished).map_err(|err| err.to_string());
    }
    session.request_stop(app);
    finished(&session)
}

fn finished(session: &record::Session) -> Result<Value, String> {
    let finished = session
        .wait(SAVE_TIMEOUT)
        .ok_or("the recording is taking a long time to save; look for it in the Library")??;
    serde_json::to_value(finished).map_err(|err| err.to_string())
}

pub fn add_recording(app: &AppHandle, video: &Path, duration_ms: u64) -> Option<i64> {
    library::record_recording(app, video, duration_ms);
    let id = tag_agent(app, video);
    quick::show(app, notice("Recorded by an agent", video));
    id
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
}

fn ffmpeg_for_video(app: &AppHandle) -> Result<PathBuf, String> {
    match crate::ffmpeg::ready(app) {
        Some(ready) => Ok(ready.path),
        None => {
            crate::ffmpeg::prepare_in_background(app);
            Err("Grab-it needs ffmpeg for that and is still getting it ready; try again in a minute, or see Settings › Recording".into())
        }
    }
}

fn existing_video(video: &Path) -> Result<(), String> {
    if video.is_file() {
        Ok(())
    } else {
        Err(format!("there is no video at {}", video.display()))
    }
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

pub fn gif_args(request: &GifRequest, output: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
    let start = request.start_ms.unwrap_or(0);
    if start > 0 {
        args.push("-ss".into());
        args.push(seconds(start).into());
    }
    if let Some(end) = request.end_ms {
        args.push("-t".into());
        args.push(seconds(end.saturating_sub(start)).into());
    }
    args.push("-i".into());
    args.push(request.video.clone().into());
    let width = match request.width {
        Some(width) => width.to_string(),
        None => format!("'min(iw,{GIF_MAX_WIDTH})'"),
    };
    args.push("-vf".into());
    args.push(
        format!(
            "fps={},scale={width}:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
            request.fps
        )
        .into(),
    );
    args.push("-loop".into());
    args.push("0".into());
    args.push("-y".into());
    args.push(output.as_os_str().to_owned());
    args
}

fn starts_inside(start_ms: Option<u64>, duration_ms: Option<u64>) -> Result<(), String> {
    match (start_ms, duration_ms) {
        (Some(start), Some(duration)) if duration > 0 && start >= duration => Err(format!(
            "--start is past the end of the video, which runs {} seconds",
            seconds(duration)
        )),
        _ => Ok(()),
    }
}

fn make_gif(app: &AppHandle, request: &GifRequest) -> Result<Made, String> {
    let ffmpeg = ffmpeg_for_video(app)?;
    existing_video(&request.video)?;
    if request.start_ms.is_some() {
        let duration = crate::ffmpeg::probe_file(&ffmpeg, &request.video).duration_ms;
        starts_inside(request.start_ms, duration)?;
    }
    let output = record::reserve_recording(
        &SaveDestination::current(app),
        &Local::now(),
        None,
        RecordingFormat::Gif,
    )?;
    crate::ffmpeg::run(&ffmpeg, gif_args(request, &output), ENCODE_TIMEOUT).map_err(|err| {
        let _ = std::fs::remove_file(&output);
        format!("could not make a GIF of {}: {err}", request.video.display())
    })?;
    require_access(app).inspect_err(|_| {
        let _ = std::fs::remove_file(&output);
    })?;
    let (width, height) = image::image_dimensions(&output)
        .map_err(|err| format!("the GIF ffmpeg made is unreadable: {err}"))?;
    let duration_ms = crate::ffmpeg::probe_file(&ffmpeg, &output).duration_ms;
    library::record_recording(app, &output, duration_ms.unwrap_or(0));
    let id = tag_agent(app, &output);
    quick::show(app, notice("Made by an agent", &output));
    Ok(Made {
        path: output,
        width,
        height,
        duration_ms,
        frames: None,
        id,
    })
}

pub fn sheet_layout(count: u32) -> (u32, u32) {
    let count = count.max(1);
    let columns = (f64::from(count).sqrt().ceil() as u32).max(1);
    (columns, count.div_ceil(columns))
}

pub fn frames_args(video: &Path, duration_ms: u64, count: u32, output: &Path) -> Vec<OsString> {
    let count = count.max(1);
    let interval = (duration_ms / u64::from(count)).max(1);
    let middle = seconds(interval / 2);
    let (columns, rows) = sheet_layout(count);
    vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        video.into(),
        "-vf".into(),
        format!(
            "tpad=stop=-1:stop_mode=clone,fps=1000/{interval}:start_time={middle}:round=up,scale={TILE_WIDTH}:-2:flags=lanczos,tile={columns}x{rows}:nb_frames={count}:padding={TILE_GAP}:margin={TILE_GAP}"
        )
        .into(),
        "-frames:v".into(),
        "1".into(),
        "-y".into(),
        output.as_os_str().to_owned(),
    ]
}

fn is_still_gif(video: &Path) -> bool {
    use image::AnimationDecoder;
    std::fs::File::open(video)
        .ok()
        .and_then(|file| image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file)).ok())
        .is_some_and(|gif| gif.into_frames().take(2).count() == 1)
}

fn sheet_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "grab-it-frames-{}-{}-{}.png",
        std::process::id(),
        Local::now().timestamp_millis(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn make_frames(app: &AppHandle, request: &FramesRequest) -> Result<Made, String> {
    let ffmpeg = ffmpeg_for_video(app)?;
    existing_video(&request.video)?;
    let duration_ms = crate::ffmpeg::probe_file(&ffmpeg, &request.video)
        .duration_ms
        .filter(|ms| *ms > 0)
        .or_else(|| is_still_gif(&request.video).then_some(STILL_MS))
        .ok_or_else(|| format!("could not tell how long {} runs", request.video.display()))?;
    let sheet = sheet_path();
    let made = crate::ffmpeg::run(
        &ffmpeg,
        frames_args(&request.video, duration_ms, request.count, &sheet),
        ENCODE_TIMEOUT,
    )
    .map_err(|err| err.to_string())
    .and_then(|()| image::open(&sheet).map_err(|err| err.to_string()));
    let _ = std::fs::remove_file(&sheet);
    let image = made
        .map_err(|err| {
            format!(
                "could not make a contact sheet of {}: {err}",
                request.video.display()
            )
        })?
        .to_rgba8();
    require_access(app)?;
    let saved = capture::save_capture(
        &SaveDestination::current(app),
        &image,
        CaptureMode::Screen,
        &Foreground::default(),
        None,
        Local::now(),
    )
    .map_err(|err| err.to_string())?;
    let id = add_to_library(app, &saved.path);
    let _ = app.emit(crate::actions::CAPTURE_SAVED_EVENT, &saved);
    quick::show(app, notice("Made by an agent", &saved.path));
    Ok(Made {
        path: saved.path,
        width: image.width(),
        height: image.height(),
        duration_ms: None,
        frames: Some(request.count),
        id,
    })
}

fn add_to_library(app: &AppHandle, png: &Path) -> Option<i64> {
    library::record_capture(app, png);
    tag_agent(app, png)
}

fn tag_agent(app: &AppHandle, png: &Path) -> Option<i64> {
    let state = app.try_state::<LibraryState>()?;
    let mut shots = state.lock();
    let id = shots.id_for_path(png).ok().flatten()?;
    let tags = shots.get(id).map(|shot| shot.tags).unwrap_or_default();
    match shots.set_tags(id, &with_agent_tag(tags)) {
        Ok(_) => {
            drop(shots);
            let _ = app.emit(library::LIBRARY_CHANGED_EVENT, ());
        }
        Err(err) => eprintln!("Grab-it: could not tag {} agent: {err}", png.display()),
    }
    Some(id)
}

pub fn with_agent_tag(mut tags: Vec<String>) -> Vec<String> {
    if !tags.iter().any(|tag| tag.eq_ignore_ascii_case(AGENT_TAG)) {
        tags.push(AGENT_TAG.into());
    }
    tags
}

pub fn captured_notice(path: &Path) -> QuickItem {
    notice("Captured by an agent", path)
}

pub fn notice(title: &str, path: &Path) -> QuickItem {
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    QuickItem::Notice {
        title: title.into(),
        message: format!("{file} is in the Library, tagged agent."),
    }
}

const SKILL_TEMPLATE: &str = include_str!("../agent-skill/SKILL.md");
const SKILL_NAME: &str = "grab-it";
pub const SKILL_DIRS: [&str; 2] = [".agents/skills", ".claude/skills"];

const SKILL_MARK: &str = "prints one line of JSON per command";

pub fn skill_text(exe: &Path) -> String {
    SKILL_TEMPLATE.replace("{{GRAB_IT}}", &exe.to_string_lossy())
}

pub fn skill_paths(home: &Path) -> Vec<PathBuf> {
    SKILL_DIRS
        .iter()
        .map(|dir| home.join(dir).join(SKILL_NAME).join("SKILL.md"))
        .collect()
}

pub fn install_skill(home: &Path, exe: &Path) -> Result<Vec<PathBuf>, String> {
    let text = skill_text(exe);
    let paths = skill_paths(home);
    for path in &paths {
        if std::fs::read(path)
            .is_ok_and(|found| !String::from_utf8_lossy(&found).contains(SKILL_MARK))
        {
            return Err(format!(
                "{} is a skill Grab-it did not write. Rename or move its folder, then install again.",
                path.display()
            ));
        }
    }
    for path in &paths {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("could not create {}: {err}", dir.display()))?;
        }
        std::fs::write(path, &text)
            .map_err(|err| format!("could not write {}: {err}", path.display()))?;
    }
    Ok(paths)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkill {
    pub installed: Vec<PathBuf>,
    pub current: bool,
}

pub fn skill_status(home: &Path, exe: &Path) -> AgentSkill {
    let text = skill_text(exe);
    let mut current = true;
    let installed = skill_paths(home)
        .into_iter()
        .filter(|path| match std::fs::read_to_string(path) {
            Ok(found) => {
                current &= found == text;
                true
            }
            Err(_) => false,
        })
        .collect::<Vec<_>>();
    AgentSkill {
        current: current && !installed.is_empty(),
        installed,
    }
}

fn home_and_exe(app: &AppHandle) -> Result<(PathBuf, PathBuf), String> {
    let home = app
        .path()
        .home_dir()
        .map_err(|err| format!("could not find your home folder: {err}"))?;
    let exe = crate::control::executable()
        .map_err(|err| format!("could not find Grab-it's own program: {err}"))?;
    Ok((home, exe))
}

#[tauri::command]
#[specta::specta]
pub fn agent_skill_status(app: AppHandle) -> Result<AgentSkill, String> {
    let (home, exe) = home_and_exe(&app)?;
    Ok(skill_status(&home, &exe))
}

#[tauri::command]
#[specta::specta]
pub fn install_agent_skill(app: AppHandle) -> Result<AgentSkill, String> {
    let (home, exe) = home_and_exe(&app)?;
    install_skill(&home, &exe)?;
    Ok(skill_status(&home, &exe))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn window(id: u32, app: &str, title: &str) -> WindowInfo {
        WindowInfo {
            id,
            app_name: app.into(),
            title: title.into(),
            rect: Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 100,
            },
        }
    }

    fn monitor(index: usize, name: &str, x: i32, width: u32) -> MonitorInfo {
        MonitorInfo {
            index,
            name: name.into(),
            x,
            y: 0,
            width,
            height: 1080,
            scale_factor: 1.0,
            is_primary: index == 0,
        }
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn windows_match_by_id_first() {
        let windows = [
            window(7, "Terminal", "build"),
            window(42, "Firefox", "7 tabs"),
        ];
        assert_eq!(match_window(&windows, "42").unwrap().id, 42);
        assert_eq!(match_window(&windows, " 7 ").unwrap().id, 7);
    }

    #[test]
    fn windows_match_app_or_title_ignoring_case_frontmost_first() {
        let windows = [
            window(1, "Firefox", "Docs"),
            window(2, "Code", "grab-it — lib.rs"),
            window(3, "Firefox", "Issues"),
        ];
        assert_eq!(match_window(&windows, "firefox").unwrap().id, 1);
        assert_eq!(match_window(&windows, "LIB.RS").unwrap().id, 2);
        assert_eq!(match_window(&windows, "issues").unwrap().id, 3);
        let windows = [window(5, "Game", "2048")];
        assert_eq!(match_window(&windows, "2048").unwrap().id, 5);
    }

    #[test]
    fn no_matching_window_says_how_to_list_them() {
        let windows = [window(1, "Firefox", "Docs")];
        let err = match_window(&windows, "Slack").unwrap_err();
        assert!(err.contains("`Slack`") && err.contains("grab-it windows"));
        assert!(match_window(&windows, "  ").is_err());
    }

    #[test]
    fn displays_match_by_id_or_name() {
        let monitors = [
            monitor(0, "DELL U2720Q", 0, 1920),
            monitor(1, "Built-in", 1920, 1440),
        ];
        assert_eq!(match_display(&monitors, "1").unwrap().index, 1);
        assert_eq!(match_display(&monitors, "dell").unwrap().index, 0);
        assert!(
            match_display(&monitors, "5")
                .unwrap_err()
                .contains("grab-it displays")
        );
        assert!(match_display(&monitors, "").is_err());
    }

    #[test]
    fn a_region_belongs_to_the_display_holding_most_of_it() {
        let monitors = [monitor(0, "Left", 0, 1920), monitor(1, "Right", 1920, 1920)];
        assert_eq!(
            monitor_for(&monitors, rect(100, 100, 200, 200))
                .unwrap()
                .index,
            0
        );
        assert_eq!(
            monitor_for(&monitors, rect(1800, 0, 400, 100))
                .unwrap()
                .index,
            1
        );
        assert!(monitor_for(&monitors, rect(-500, 0, 100, 100)).is_none());
    }

    #[test]
    fn a_region_is_scaled_into_the_displays_pixels_and_clipped() {
        let right = monitor(1, "Retina", 1920, 1440);
        assert_eq!(
            region_in_image(&right, rect(2020, 10, 100, 50), (2880, 2160)),
            Some(rect(200, 20, 200, 100))
        );
        assert_eq!(
            region_in_image(&right, rect(3300, 0, 200, 100), (1440, 1080)),
            Some(rect(1380, 0, 60, 100))
        );
        assert_eq!(
            region_in_image(&right, rect(0, 0, 100, 100), (1440, 1080)),
            None
        );
    }

    #[test]
    fn max_width_only_scales_down() {
        let (image, ratio) = fit_width(RgbaImage::new(400, 200), Some(100));
        assert_eq!((image.dimensions(), ratio), ((100, 50), 0.25));
        let (image, ratio) = fit_width(RgbaImage::new(80, 20), Some(100));
        assert_eq!((image.dimensions(), ratio), ((80, 20), 1.0));
        assert_eq!(
            fit_width(RgbaImage::new(80, 20), None).0.dimensions(),
            (80, 20)
        );
    }

    #[test]
    fn agent_captures_are_tagged_once() {
        assert_eq!(with_agent_tag(vec![]), vec!["agent".to_string()]);
        assert_eq!(
            with_agent_tag(vec!["docs".into(), "Agent".into()]),
            vec!["docs".to_string(), "Agent".to_string()]
        );
    }

    #[test]
    fn the_notice_names_the_capture() {
        assert_eq!(
            captured_notice(Path::new("/p/originals/Grab-it 2026-11-17 09-00-00.png")),
            QuickItem::Notice {
                title: "Captured by an agent".into(),
                message: "Grab-it 2026-11-17 09-00-00.png is in the Library, tagged agent.".into(),
            }
        );
    }

    #[test]
    fn replies_are_json_lines_with_ids_names_and_rectangles() {
        let display = Display::from(&monitor(1, "Built-in", 1920, 1440));
        assert_eq!(
            serde_json::to_value(&display).unwrap(),
            json!({"id": 1, "name": "Built-in", "x": 1920, "y": 0, "width": 1440, "height": 1080, "scaleFactor": 1.0, "primary": false})
        );
        let entry = WindowEntry::from(&window(42, "Firefox", "Docs"));
        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            json!({"id": 42, "app": "Firefox", "title": "Docs", "x": 0, "y": 0, "width": 100, "height": 100})
        );
        let saved = SavedShot {
            path: PathBuf::from("/p/shot.png"),
            width: 640,
            height: 480,
            id: Some(9),
        };
        assert_eq!(
            serde_json::to_string(&saved).unwrap(),
            r#"{"path":"/p/shot.png","width":640,"height":480,"id":9}"#
        );
    }

    fn strings(args: Vec<OsString>) -> Vec<String> {
        args.into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_gif_is_trimmed_and_encoded_through_a_palette() {
        let request = GifRequest {
            video: PathBuf::from("/v/demo.mp4"),
            start_ms: Some(1500),
            end_ms: Some(4000),
            fps: 12,
            width: Some(640),
        };
        assert_eq!(
            strings(gif_args(&request, Path::new("/s/recordings/out.gif"))),
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "1.500",
                "-t",
                "2.500",
                "-i",
                "/v/demo.mp4",
                "-vf",
                "fps=12,scale=640:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
                "-loop",
                "0",
                "-y",
                "/s/recordings/out.gif",
            ]
        );
    }

    #[test]
    fn an_untrimmed_gif_is_kept_to_a_sensible_width() {
        let request = GifRequest {
            video: PathBuf::from("/v/demo.mp4"),
            start_ms: None,
            end_ms: None,
            fps: GIF_FPS,
            width: None,
        };
        let args = strings(gif_args(&request, Path::new("/o.gif")));
        assert!(!args.contains(&"-ss".to_string()) && !args.contains(&"-t".to_string()));
        assert!(
            args.iter()
                .any(|arg| arg.starts_with("fps=10,scale='min(iw,1280)':-1"))
        );
        let request = GifRequest {
            end_ms: Some(3000),
            ..request
        };
        let args = strings(gif_args(&request, Path::new("/o.gif")));
        assert_eq!(&args[3..6], ["-t", "3.000", "-i"]);
    }

    #[test]
    fn contact_sheets_are_as_square_as_they_can_be() {
        assert_eq!(sheet_layout(1), (1, 1));
        assert_eq!(sheet_layout(4), (2, 2));
        assert_eq!(sheet_layout(10), (4, 3));
        assert_eq!(sheet_layout(12), (4, 3));
        assert_eq!(sheet_layout(16), (4, 4));
        assert_eq!(sheet_layout(0), (1, 1));
    }

    #[test]
    fn a_contact_sheet_takes_a_frame_from_the_middle_of_each_part() {
        assert_eq!(
            strings(frames_args(
                Path::new("/v/demo.mp4"),
                12_000,
                6,
                Path::new("/t/sheet.png")
            )),
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                "/v/demo.mp4",
                "-vf",
                "tpad=stop=-1:stop_mode=clone,fps=1000/2000:start_time=1.000:round=up,scale=480:-2:flags=lanczos,tile=3x2:nb_frames=6:padding=8:margin=8",
                "-frames:v",
                "1",
                "-y",
                "/t/sheet.png",
            ]
        );
    }

    #[test]
    fn contact_sheets_made_at_once_have_files_of_their_own() {
        let made: std::collections::HashSet<_> = (0..200).map(|_| sheet_path()).collect();
        assert_eq!(made.len(), 200);
    }

    fn gif(path: &Path, frames: &[([u8; 4], u32)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(file);
        for (colour, ms) in frames {
            encoder
                .encode_frame(image::Frame::from_parts(
                    RgbaImage::from_pixel(64, 32, image::Rgba(*colour)),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(*ms, 1),
                ))
                .unwrap();
        }
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn a_gif_of_one_frame_is_a_still_one() {
        let dir = TempDir::new().unwrap();
        let (still, moving) = (dir.path().join("a.gif"), dir.path().join("b.gif"));
        gif(&still, &[(RED, 0)]);
        gif(&moving, &[(RED, 100), (BLUE, 100)]);
        assert!(is_still_gif(&still));
        assert!(!is_still_gif(&moving));
        assert!(!is_still_gif(&dir.path().join("missing.gif")));
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_every_tile_of_a_gifs_contact_sheet_shows_its_frame() {
        let ffmpeg = std::env::var_os(crate::ffmpeg::FFMPEG_ENV)
            .map_or_else(|| "ffmpeg".into(), PathBuf::from);
        let dir = TempDir::new().unwrap();
        let video = dir.path().join("a.gif");
        let sheet = dir.path().join("sheet.png");
        let tiles = |frames: &[([u8; 4], u32)], duration_ms: u64| {
            gif(&video, frames);
            let args = frames_args(&video, duration_ms, 4, &sheet);
            crate::ffmpeg::run(&ffmpeg, args, ENCODE_TIMEOUT).unwrap();
            let image = image::open(&sheet).unwrap().to_rgba8();
            let (width, height) = (image.width() / 2, image.height() / 2);
            [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| {
                let pixel = image.get_pixel(x * width + width / 2, y * height + height / 2);
                match pixel.0 {
                    [200..=255, 0..60, 0..60, _] => "red",
                    [0..60, 0..60, 200..=255, _] => "blue",
                    _ => "neither",
                }
            })
        };
        assert_eq!(
            tiles(&[(RED, 9000), (BLUE, 3000)], 12_000),
            ["red", "red", "red", "blue"]
        );
        assert_eq!(tiles(&[(RED, 0)], STILL_MS), ["red"; 4]);
    }

    #[test]
    fn a_delay_ends_as_soon_as_access_goes_off() {
        let asked = std::cell::Cell::new(0);
        let started = Instant::now();
        let waited = wait_while_allowed(Duration::from_secs(30), || {
            asked.set(asked.get() + 1);
            asked.get() < 3
        });
        assert_eq!(waited, Err(control::ACCESS_OFF.to_string()));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(wait_while_allowed(Duration::ZERO, || true), Ok(()));
    }

    #[test]
    fn recording_and_video_replies_are_json_lines() {
        let recording = Recording {
            path: PathBuf::from("/p/recordings/a.mp4"),
            format: RecordingFormat::Mp4,
            recording: true,
        };
        assert_eq!(
            serde_json::to_string(&recording).unwrap(),
            r#"{"path":"/p/recordings/a.mp4","format":"mp4","recording":true}"#
        );
        let gif = Made {
            path: PathBuf::from("/p/recordings/a.gif"),
            width: 640,
            height: 360,
            duration_ms: Some(2500),
            frames: None,
            id: Some(3),
        };
        assert_eq!(
            serde_json::to_string(&gif).unwrap(),
            r#"{"path":"/p/recordings/a.gif","width":640,"height":360,"durationMs":2500,"id":3}"#
        );
        let sheet = Made {
            path: PathBuf::from("/p/originals/a.png"),
            width: 1960,
            height: 832,
            duration_ms: None,
            frames: Some(12),
            id: None,
        };
        assert_eq!(
            serde_json::to_string(&sheet).unwrap(),
            r#"{"path":"/p/originals/a.png","width":1960,"height":832,"frames":12}"#
        );
    }

    #[test]
    fn recordings_and_made_files_have_their_own_notices() {
        assert_eq!(
            notice("Recorded by an agent", Path::new("/p/recordings/a.mp4")),
            QuickItem::Notice {
                title: "Recorded by an agent".into(),
                message: "a.mp4 is in the Library, tagged agent.".into(),
            }
        );
    }

    #[test]
    fn a_gif_cannot_start_past_the_end_of_the_video() {
        let err = starts_inside(Some(5000), Some(4200)).unwrap_err();
        assert!(err.contains("runs 4.200 seconds"), "{err}");
        assert!(starts_inside(Some(4200), Some(4200)).is_err());
        assert!(starts_inside(Some(4100), Some(4200)).is_ok());
        assert!(starts_inside(Some(5000), None).is_ok());
        assert!(starts_inside(None, Some(4200)).is_ok());
    }

    #[test]
    fn the_skill_names_this_grab_it_and_its_commands() {
        let text = skill_text(Path::new("/opt/Grab-it/grab-it"));
        assert!(!text.contains("{{GRAB_IT}}"));
        assert!(text.contains(r#""/opt/Grab-it/grab-it" displays"#));
        assert!(text.contains(r#""/opt/Grab-it/grab-it" windows"#));
        assert!(text.contains(r#""/opt/Grab-it/grab-it" shot"#));
        for command in ["record", "stop", "gif", "frames"] {
            assert!(
                text.contains(&format!(r#""/opt/Grab-it/grab-it" {command}"#)),
                "{command}"
            );
        }
        assert!(text.starts_with("---\nname: grab-it\n"));
    }

    #[test]
    fn a_skill_grab_it_did_not_write_is_left_alone() {
        let home = TempDir::new().unwrap();
        let exe = Path::new("/opt/grab-it");
        let [agents, claude] = skill_paths(home.path()).try_into().unwrap();
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, "---\nname: grab-it\n---\nMy own notes").unwrap();
        let err = install_skill(home.path(), exe).unwrap_err();
        assert!(err.contains("did not write"), "{err}");
        assert!(!agents.exists());
        assert!(
            std::fs::read_to_string(&claude)
                .unwrap()
                .ends_with("My own notes")
        );

        let older = skill_text(Path::new("/old/grab-it")).replace("screen recording ", "");
        std::fs::write(&claude, older).unwrap();
        install_skill(home.path(), exe).unwrap();
        assert!(skill_status(home.path(), exe).current);
    }

    #[test]
    fn the_skill_installs_into_both_skills_folders() {
        let home = TempDir::new().unwrap();
        let exe = Path::new("/opt/grab-it");
        assert_eq!(
            skill_status(home.path(), exe),
            AgentSkill {
                installed: vec![],
                current: false
            }
        );
        let written = install_skill(home.path(), exe).unwrap();
        assert_eq!(
            written,
            vec![
                home.path().join(".agents/skills/grab-it/SKILL.md"),
                home.path().join(".claude/skills/grab-it/SKILL.md"),
            ]
        );
        let status = skill_status(home.path(), exe);
        assert_eq!(status.installed, written);
        assert!(status.current);
        assert!(!skill_status(home.path(), Path::new("/elsewhere/grab-it")).current);
    }
}
