use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use chrono::{DateTime, Local};
use image::{DynamicImage, GrayImage, Rgba, RgbaImage, imageops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{Emitter, Manager};

use crate::rt::AppHandle;
use crate::{
    actions, ai,
    capture::{self, CaptureMode, Foreground, Rect},
    closing,
    commands::{SettingsState, lock as lock_settings},
    editor, guide_export,
    input::{self, InputKind},
    library::{ShotAnnotations, shot_annotations},
    media::SaveDestination,
    permissions,
    quick::{self, QuickItem},
    screen, tray, windows,
};

pub const GUIDES_DIR: &str = "guides";
pub const GUIDE_SUFFIX: &str = ".guide.json";
pub const GUIDE_CHANGED_EVENT: &str = "guide-changed";

const POLL: Duration = Duration::from_millis(10);
const SMALL_WINDOW: (f64, f64) = (400.0, 300.0);
const REPEAT_DISTANCE: f64 = 24.0;
const REPEAT_DIFFERENCE: f64 = 0.01;
const THUMB_SIDE: u32 = 64;
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_DISTANCE: f64 = 4.0;
const STEP_COLOR: &str = "#e5484d";
const STEP_RADIUS: f64 = 20.0;
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const STOP_CLICKS_OUTSIDE: usize = 2;
#[cfg(any(target_os = "windows", target_os = "macos"))]
const STOP_CLICKS_OUTSIDE: usize = 0;
#[cfg(target_os = "windows")]
const HELD_STEPS: usize = 2;
#[cfg(not(target_os = "windows"))]
const HELD_STEPS: usize = STOP_CLICKS_OUTSIDE;
const STOP_GESTURE: Duration = Duration::from_secs(15);
const DESCRIBE_TIMEOUT: Duration = Duration::from_secs(120);
const FINISH_LIMIT: Duration = Duration::from_secs(10);
const OPEN_GUIDE_NOT_SAVED: &str = "The open guide could not be saved, so the other one was not opened. It is in the guides folder of your save folder.";
const MAX_DESCRIPTION_CHARS: usize = 200;

const STEP_SYSTEM_PROMPT: &str = "You write short, clear how-to guides from screenshots.";
const STEP_PROMPT: &str = "The screenshot shows the screen just before the user clicked where the \
red numbered marker is. Write one short imperative sentence, under 15 words, saying what the user \
does in this step, for example \"Click Save in the toolbar.\" Name the button, link or field \
clicked when it can be read. Reply with JSON only: {\"description\": \"...\"}.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guide {
    pub version: u32,
    pub steps: Vec<GuideStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct GuideStep {
    pub capture: String,
    pub description: String,
}

impl Default for Guide {
    fn default() -> Self {
        Self {
            version: 1,
            steps: Vec::new(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn guide_path(save_folder: &Path, time: &DateTime<Local>) -> PathBuf {
    let dir = save_folder.join(GUIDES_DIR);
    let base = format!("Grab-it Guide {}", time.format("%Y-%m-%d %H-%M-%S"));
    let mut path = dir.join(format!("{base}{GUIDE_SUFFIX}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base} ({n}){GUIDE_SUFFIX}"));
        n += 1;
    }
    path
}

pub fn guide_title(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(GUIDE_SUFFIX).unwrap_or(&name).to_owned()
}

pub fn read_guide(path: &Path) -> Result<Guide, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("could not open the guide {}: {err}", path.display()))?;
    let guide: Guide =
        serde_json::from_str(&text).map_err(|err| format!("the guide is not valid: {err}"))?;
    if guide.version != 1 {
        return Err(format!("unsupported guide version {}", guide.version));
    }
    Ok(guide)
}

fn create_guide(path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| format!("could not save the guide: {err}"))?;
    }
    write_guide(path, &Guide::default())
}

pub fn write_guide(path: &Path, guide: &Guide) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|dir| !dir.is_dir()) {
        return Err(format!(
            "could not save the guide: the folder {} is not there",
            dir.display()
        ));
    }
    let mut json = serde_json::to_string_pretty(guide).map_err(|err| err.to_string())?;
    json.push('\n');
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, json)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|err| format!("could not save the guide: {err}"))
}

pub fn relative_capture(save_folder: &Path, capture: &Path) -> String {
    let relative = capture.strip_prefix(save_folder).unwrap_or(capture);
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn resolve_capture(save_folder: &Path, capture: &str) -> Result<PathBuf, String> {
    let relative = Path::new(capture);
    let inside = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if !inside || capture.is_empty() {
        return Err(format!("`{capture}` is not a capture in the save folder"));
    }
    Ok(save_folder.join(relative))
}

fn guide_folder(guide: &Path, save_folder: &Path) -> PathBuf {
    let home = guide
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|name| name == GUIDES_DIR))
        .and_then(Path::parent);
    match home {
        Some(home) if !same_folder(home, save_folder) => home.to_path_buf(),
        _ => save_folder.to_path_buf(),
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn step_file(guide: &Path, save_folder: &Path, capture: &str) -> Result<PathBuf, String> {
    let listed = name_in_guide(guide, save_folder, capture);
    let capture = listed.as_deref().unwrap_or(capture);
    let beside = current_path(resolve_capture(&guide_folder(guide, save_folder), capture)?);
    if beside.is_file() {
        return Ok(beside);
    }
    let elsewhere = current_path(resolve_capture(save_folder, capture)?);
    Ok(if elsewhere.is_file() {
        elsewhere
    } else {
        beside
    })
}

static RENAMED: LazyLock<Mutex<HashMap<PathBuf, OsString>>> = LazyLock::new(Mutex::default);

fn in_real_folder(path: &Path) -> Option<PathBuf> {
    Some(
        fs::canonicalize(path.parent()?)
            .ok()?
            .join(path.file_name()?),
    )
}

fn current_path(mut path: PathBuf) -> PathBuf {
    let renamed = lock(&RENAMED);
    for _ in 0..renamed.len() {
        if path.is_file() {
            break;
        }
        match in_real_folder(&path).and_then(|real| renamed.get(&real)) {
            Some(name) => path.set_file_name(name),
            None => break,
        }
    }
    path
}

fn name_in_guide(guide: &Path, save_folder: &Path, capture: &str) -> Option<String> {
    let steps = read_guide(guide).ok()?.steps;
    let listed = |name: &str| steps.iter().any(|step| step.capture == name);
    if listed(capture) {
        return None;
    }
    let renamed = lock(&RENAMED);
    [&guide_folder(guide, save_folder), save_folder]
        .into_iter()
        .find_map(|folder| {
            let mut path = resolve_capture(folder, capture).ok()?;
            for _ in 0..renamed.len() {
                path.set_file_name(renamed.get(&in_real_folder(&path)?)?);
                let name = relative_capture(folder, &path);
                if listed(&name) {
                    return Some(name);
                }
            }
            None
        })
}

pub fn follow_rename(from: &Path, to: &Path) {
    if from == to {
        return;
    }
    if let (Some(real), Some(name)) = (in_real_folder(from), to.file_name()) {
        lock(&RENAMED).insert(real, name.to_owned());
    }
    let _writing = lock(&GUIDE_WRITE);
    for folder in from.ancestors().skip(1) {
        let Ok(entries) = fs::read_dir(folder.join(GUIDES_DIR)) else {
            continue;
        };
        let (old, new) = (relative_capture(folder, from), relative_capture(folder, to));
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.to_string_lossy().ends_with(GUIDE_SUFFIX)
                && let Err(err) = rename_step(&path, &old, &new)
            {
                eprintln!("Grab-it: could not name {new} in a guide: {err}");
            }
        }
    }
}

fn current_capture(guide: &Path, save_folder: &Path, capture: String) -> String {
    if let Some(listed) = name_in_guide(guide, save_folder, &capture) {
        return listed;
    }
    for folder in [&guide_folder(guide, save_folder), save_folder] {
        let Ok(named) = resolve_capture(folder, &capture) else {
            break;
        };
        let current = current_path(named.clone());
        if current != named {
            return relative_capture(folder, &current);
        }
    }
    capture
}

fn rename_step(guide: &Path, old: &str, new: &str) -> Result<(), String> {
    let mut current = read_guide(guide)?;
    let mut changed = false;
    for step in &mut current.steps {
        if step.capture == old {
            new.clone_into(&mut step.capture);
            changed = true;
        }
    }
    if changed {
        write_guide(guide, &current)?;
    }
    Ok(())
}

pub fn step_annotations(x: f64, y: f64, radius: f64, number: usize) -> Value {
    json!({
        "version": 1,
        "shapes": [{
            "id": "guide-step",
            "type": "step",
            "color": STEP_COLOR,
            "x": round1(x),
            "y": round1(y),
            "radius": round1(radius),
            "number": number,
        }],
        "crop": null,
    })
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn renumber_annotations(annotations: &mut Value, number: usize) -> bool {
    let Some(shapes) = annotations.get_mut("shapes").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for shape in shapes {
        let is_step = shape.get("type").and_then(Value::as_str) == Some("step");
        if is_step
            && let Some(current) = shape.get_mut("number")
            && current.as_u64() != Some(number as u64)
        {
            *current = json!(number);
            changed = true;
        }
    }
    changed
}

fn renumber(path: &Path, save_folder: &Path, guide: &Guide) -> Result<(), String> {
    for (index, step) in guide.steps.iter().enumerate() {
        let Ok(png) = step_file(path, save_folder, &step.capture) else {
            continue;
        };
        let Ok(Some(mut annotations)) = editor::read_annotations(&png) else {
            continue;
        };
        if renumber_annotations(&mut annotations, index + 1) {
            editor::write_annotations(&png, &annotations)?;
        }
    }
    Ok(())
}

pub fn fallback_description(app_name: &str) -> String {
    let app_name = app_name.trim();
    if app_name.is_empty() {
        "Click in the window".into()
    } else {
        format!("Click in {app_name}")
    }
}

pub fn parse_step_description(reply: &str) -> Option<String> {
    let from_json = reply
        .find('{')
        .zip(reply.rfind('}'))
        .filter(|(start, end)| start < end)
        .and_then(|(start, end)| serde_json::from_str::<Value>(&reply[start..=end]).ok())
        .and_then(|value| {
            value
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    let text = from_json.unwrap_or_else(|| {
        reply
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .to_owned()
    });
    let text = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|ch| ch == '"' || ch == '\'' || ch == '`')
        .trim()
        .to_owned();
    if text.is_empty() {
        return None;
    }
    Some(text.chars().take(MAX_DESCRIPTION_CHARS).collect())
}

pub fn is_small(width: u32, height: u32, pixels_per_point: f64) -> bool {
    let per_point = if pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    };
    f64::from(width) / per_point < SMALL_WINDOW.0 || f64::from(height) / per_point < SMALL_WINDOW.1
}

pub fn marker_at(x: f64, y: f64, area: &Rect, image_size: (u32, u32)) -> (f64, f64) {
    let scale_x = f64::from(image_size.0) / f64::from(area.width.max(1));
    let scale_y = f64::from(image_size.1) / f64::from(area.height.max(1));
    (
        (x - f64::from(area.x)) * scale_x,
        (y - f64::from(area.y)) * scale_y,
    )
}

pub fn thumbnail(image: &RgbaImage) -> GrayImage {
    let grey = DynamicImage::ImageRgba8(image.clone()).into_luma8();
    imageops::resize(
        &grey,
        THUMB_SIDE,
        THUMB_SIDE,
        imageops::FilterType::Triangle,
    )
}

pub fn difference(a: &GrayImage, b: &GrayImage) -> f64 {
    if a.dimensions() != b.dimensions() {
        return 1.0;
    }
    let total: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    total as f64 / (a.as_raw().len().max(1) as f64 * 255.0)
}

#[derive(Debug, Clone)]
pub struct LastStep {
    pub window: Option<u32>,
    pub marker: (f64, f64),
    pub thumb: GrayImage,
}

pub fn is_repeat(
    last: Option<&LastStep>,
    window: Option<u32>,
    marker: (f64, f64),
    thumb: &GrayImage,
) -> bool {
    let Some(last) = last else {
        return false;
    };
    let distance = (marker.0 - last.marker.0).hypot(marker.1 - last.marker.1);
    last.window == window
        && distance <= REPEAT_DISTANCE
        && difference(&last.thumb, thumb) < REPEAT_DIFFERENCE
}

pub fn is_double_click(
    previous: Option<(Instant, (f64, f64))>,
    at: Instant,
    position: (f64, f64),
) -> bool {
    previous.is_some_and(|(then, place)| {
        at.saturating_duration_since(then) <= DOUBLE_CLICK
            && (position.0 - place.0).hypot(position.1 - place.1) <= DOUBLE_CLICK_DISTANCE
    })
}

fn with_marker(image: &RgbaImage, marker: (f64, f64), radius: f64) -> RgbaImage {
    let mut marked = image.clone();
    let (cx, cy) = marker;
    let r2 = radius * radius;
    let left = (cx - radius).floor().max(0.0) as u32;
    let top = (cy - radius).floor().max(0.0) as u32;
    let right = ((cx + radius).ceil().max(0.0) as u32).min(marked.width());
    let bottom = ((cy + radius).ceil().max(0.0) as u32).min(marked.height());
    for y in top..bottom {
        for x in left..right {
            let dx = f64::from(x) + 0.5 - cx;
            let dy = f64::from(y) + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                marked.put_pixel(x, y, Rgba([229, 72, 77, 255]));
            }
        }
    }
    marked
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
pub struct StepsTally {
    pub taken: u32,
    pub failed: u32,
}

#[derive(Default)]
struct Tally(Mutex<(StepsTally, Option<String>)>);

impl Tally {
    fn counts(&self) -> StepsTally {
        lock(&self.0).0
    }

    fn took(&self) -> StepsTally {
        let mut tally = lock(&self.0);
        tally.0.taken += 1;
        tally.0
    }

    fn lost(&self, err: &str) -> StepsTally {
        let mut tally = lock(&self.0);
        tally.0.failed += 1;
        tally.1.get_or_insert_with(|| err.to_owned());
        tally.0
    }

    fn missing(&self) -> Option<String> {
        let tally = lock(&self.0);
        let err = tally.1.as_ref()?;
        Some(match tally.0.failed {
            1 => format!("1 step could not be saved, so the guide lacks it. ({err})"),
            failed => {
                format!("{failed} steps could not be saved, so the guide lacks them. ({err})")
            }
        })
    }
}

struct Session {
    tally: Arc<Tally>,
    stop: Arc<AtomicBool>,
    stopped_by_click: Arc<AtomicBool>,
    guide: PathBuf,
    thread: Option<JoinHandle<()>>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static STARTING: AtomicBool = AtomicBool::new(false);
static GUIDE_WRITE: Mutex<()> = Mutex::new(());
static OPEN_GUIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn is_running() -> bool {
    STARTING.load(Ordering::SeqCst) || lock(&SESSION).is_some()
}

pub fn tally() -> StepsTally {
    lock(&SESSION)
        .as_ref()
        .map(|session| session.tally.counts())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Keys,
    Click,
}

pub fn toggle(app: &AppHandle, trigger: Trigger) {
    if stop(app, trigger) {
        return;
    }
    start(app);
}

fn start(app: &AppHandle) {
    if crate::scroll::holds_back_another(app) {
        return;
    }
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        actions::report_failure(
            app,
            "Step capture is not available on Wayland: apps cannot watch clicks there.",
        );
        return;
    }
    if crate::record::session(app).is_some() {
        actions::report_failure(app, "Stop the recording before starting a step capture.");
        return;
    }
    if !permissions::ensure_screen_capture(app) || !permissions::ensure_input_monitoring(app) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || begin(&app));
}

struct Starting;

impl Starting {
    fn claim() -> Option<Self> {
        (!STARTING.swap(true, Ordering::SeqCst)).then_some(Self)
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        STARTING.store(false, Ordering::SeqCst);
    }
}

fn open_session(open: impl FnOnce() -> Result<Session, String>) -> Result<bool, String> {
    let Some(_starting) = Starting::claim() else {
        return Ok(false);
    };
    if lock(&SESSION).is_some() {
        return Ok(false);
    }
    let session = open()?;
    *lock(&SESSION) = Some(session);
    Ok(true)
}

fn begin(app: &AppHandle) {
    match open_session(|| prepare(app)) {
        Ok(true) => {}
        Ok(false) => return,
        Err(err) => return actions::report_failure(app, &err),
    }
    tray::set_steps(app, true);
    crate::steps_bar::show(app);
    if !is_running() {
        tray::set_steps(app, false);
        crate::steps_bar::close(app);
    }
}

fn prepare(app: &AppHandle) -> Result<Session, String> {
    let capture = input::Capture::start(true, false)?;
    crate::quick::hide_for_capture(app);
    let folder = save_folder(app);
    let guide = guide_path(&folder, &Local::now());
    create_guide(&guide)?;
    tray::reset_hover();
    let tally = Arc::new(Tally::default());
    let stop = Arc::new(AtomicBool::new(false));
    let stopped_by_click = Arc::new(AtomicBool::new(false));
    let thread = {
        let app = app.clone();
        let stop = stop.clone();
        let stopped_by_click = stopped_by_click.clone();
        let guide = guide.clone();
        let tally = tally.clone();
        std::thread::Builder::new()
            .name("grab-it-steps".into())
            .spawn(move || {
                run(
                    &app,
                    &capture,
                    &stop,
                    &stopped_by_click,
                    &folder,
                    &guide,
                    &tally,
                );
            })
    };
    let thread = thread.map_err(|err| {
        let _ = fs::remove_file(&guide);
        format!("could not start step capture: {err}")
    })?;
    Ok(Session {
        tally,
        stop,
        stopped_by_click,
        guide,
        thread: Some(thread),
    })
}

fn end(app: &AppHandle, trigger: Trigger) -> Option<Session> {
    let session = lock(&SESSION).take()?;
    session
        .stopped_by_click
        .store(trigger == Trigger::Click, Ordering::SeqCst);
    session.stop.store(true, Ordering::SeqCst);
    tray::set_steps(app, false);
    Some(session)
}

pub(crate) fn finish(app: &AppHandle, trigger: Trigger) -> Option<PathBuf> {
    let session = end(app, trigger)?;
    crate::steps_bar::close(app);
    finished_guide(&session, FINISH_LIMIT)
}

fn finished_guide(session: &Session, limit: Duration) -> Option<PathBuf> {
    let deadline = Instant::now() + limit;
    while session
        .thread
        .as_ref()
        .is_some_and(|run| !run.is_finished())
    {
        if Instant::now() >= deadline {
            eprintln!("Grab-it: gave up waiting for the last steps");
            return Some(session.guide.clone());
        }
        std::thread::sleep(POLL);
    }
    if read_guide(&session.guide).is_ok_and(|guide| guide.steps.is_empty()) {
        let _ = fs::remove_file(&session.guide);
        return None;
    }
    Some(session.guide.clone())
}

pub(crate) fn stop(app: &AppHandle, trigger: Trigger) -> bool {
    let Some(mut session) = end(app, trigger) else {
        return false;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        crate::steps_bar::close(&app);
        if let Some(thread) = session.thread.take() {
            let _ = thread.join();
        }
        let guide = session.guide;
        let end = ending(&read_guide(&guide), &session.tally);
        if end.discards {
            let _ = fs::remove_file(&guide);
        }
        if end.opens
            && let Err(err) = show_guide(&app, &guide)
        {
            eprintln!("Grab-it: could not open the guide: {err}");
        }
        if let Some(item) = end.says {
            quick::show(&app, item);
        }
    });
    true
}

struct Ending {
    opens: bool,
    discards: bool,
    says: Option<QuickItem>,
}

fn ending(guide: &Result<Guide, String>, tally: &Tally) -> Ending {
    let steps = guide.as_ref().map_or(0, |guide| guide.steps.len());
    let missing = match guide {
        Err(err) if tally.counts().taken > 0 => Some(format!("The steps were not kept: {err}")),
        _ => tally.missing(),
    };
    let says = match missing {
        Some(message) => Some(QuickItem::Error { message }),
        None if steps == 0 => Some(QuickItem::Notice {
            title: "No steps captured".into(),
            message: "Click through the task while step capture runs.".into(),
        }),
        None => None,
    };
    Ending {
        opens: steps > 0,
        discards: guide.is_ok() && steps == 0,
        says,
    }
}

fn save_folder(app: &AppHandle) -> PathBuf {
    lock_settings(&app.state::<SettingsState>())
        .get()
        .save_folder
        .clone()
}

pub struct Grabbed {
    image: RgbaImage,
    marker: (f64, f64),
    radius: f64,
    image_per_point: f64,
    mode: CaptureMode,
    foreground: Foreground,
    shell: Option<screen::Shell>,
    maybe_icon: bool,
}

struct DescribeJob {
    capture: String,
    fallback: String,
    png: Vec<u8>,
}

pub struct Held<T> {
    pub at: Instant,
    pub shell: Option<screen::Shell>,
    pub step: T,
}

pub fn kept_at_stop<T>(
    mut held: Vec<Held<T>>,
    trigger: Trigger,
    stopped_at: Instant,
    outside: usize,
) -> Vec<T> {
    if trigger == Trigger::Click {
        let recent = |held: &[Held<T>], shell: Option<screen::Shell>| {
            held.last().is_some_and(|last| {
                stopped_at.saturating_duration_since(last.at) <= STOP_GESTURE
                    && (shell.is_none() || last.shell == shell)
            })
        };
        if recent(&held, Some(screen::Shell::TrayOverflow)) {
            held.pop();
            if recent(&held, Some(screen::Shell::Taskbar)) {
                held.pop();
            }
        } else if recent(&held, Some(screen::Shell::Taskbar)) {
            held.pop();
        }
        let mut dropped = 0;
        while dropped < outside && recent(&held, None) {
            held.pop();
            dropped += 1;
        }
    }
    held.into_iter().map(|held| held.step).collect()
}

pub struct Waiting<T> {
    pub at: Instant,
    pub maybe_icon: bool,
    pub step: T,
}

pub fn ripe<T>(
    waiting: &mut VecDeque<Waiting<T>>,
    now: Instant,
    over_icon: impl Fn(Instant) -> bool,
) -> Vec<T> {
    let mut ripe = Vec::new();
    while let Some(next) = waiting.front() {
        if now.saturating_duration_since(next.at) < tray::HOVER_LEAD {
            break;
        }
        if let Some(next) = waiting.pop_front()
            && !(next.maybe_icon && over_icon(next.at))
        {
            ripe.push(next.step);
        }
    }
    ripe
}

const STOP_CLICK_IS_OWN: bool = cfg!(any(target_os = "windows", target_os = "macos"));

const STOP_CLICK_LAG: Duration = Duration::from_secs(2);

pub fn stopping_click(
    last_click: Option<Instant>,
    trigger: Trigger,
    stopped_at: Instant,
    own: bool,
) -> Option<Instant> {
    let at = last_click?;
    (own && trigger == Trigger::Click && stopped_at.saturating_duration_since(at) <= STOP_CLICK_LAG)
        .then_some(at)
}

pub fn drop_click<T>(
    held: &mut VecDeque<Held<T>>,
    waiting: &mut VecDeque<Waiting<T>>,
    at: Instant,
) {
    held.retain(|held| held.at != at);
    waiting.retain(|waiting| waiting.at != at);
}

fn run(
    app: &AppHandle,
    capture: &input::Capture,
    stop: &AtomicBool,
    stopped_by_click: &AtomicBool,
    folder: &Path,
    guide: &Path,
    tally: &Arc<Tally>,
) {
    let (jobs, queue) = mpsc::channel::<DescribeJob>();
    {
        let app = app.clone();
        let guide = guide.to_path_buf();
        std::thread::spawn(move || describe_steps(&app, &guide, &queue));
    }
    let (frames, received) = mpsc::channel::<Grabbed>();
    let saver = {
        let app = app.clone();
        let folder = folder.to_path_buf();
        let guide = guide.to_path_buf();
        let tally = tally.clone();
        std::thread::spawn(move || {
            save_steps(&app, &folder, &guide, received, Some(&jobs), &tally);
        })
    };
    let mut last: Option<LastStep> = None;
    let mut last_click: Option<(Instant, (f64, f64))> = None;
    let mut held: VecDeque<Held<Grabbed>> = VecDeque::new();
    let mut waiting: VecDeque<Waiting<Grabbed>> = VecDeque::new();
    let wait = |waiting: &mut VecDeque<Waiting<Grabbed>>, at: Instant, step: Grabbed| {
        waiting.push_back(Waiting {
            at,
            maybe_icon: step.maybe_icon,
            step,
        });
    };
    let mut handle = |events: Vec<input::InputEvent>,
                      held: &mut VecDeque<Held<Grabbed>>,
                      waiting: &mut VecDeque<Waiting<Grabbed>>| {
        for event in events {
            let (InputKind::Click, Some(position)) = (&event.kind, event.position) else {
                continue;
            };
            let double = is_double_click(last_click, event.at, position);
            last_click = Some((event.at, position));
            if double {
                continue;
            }
            match grab(position, event.at, last.as_ref()) {
                Ok(Some((step, grabbed))) => {
                    last = Some(step);
                    crate::steps_bar::taken(app, tally.took());
                    held.push_back(Held {
                        at: event.at,
                        shell: grabbed.shell,
                        step: grabbed,
                    });
                    while held.len() > HELD_STEPS {
                        if let Some(oldest) = held.pop_front() {
                            wait(waiting, oldest.at, oldest.step);
                        }
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!("Grab-it: could not take a step: {err}");
                    tally.took();
                    crate::steps_bar::taken(app, tally.lost(&err));
                }
            }
        }
    };
    while !stop.load(Ordering::SeqCst) {
        handle(capture.take(), &mut held, &mut waiting);
        for step in ripe(&mut waiting, Instant::now(), tray::pointer_over_icon) {
            let _ = frames.send(step);
        }
        std::thread::sleep(POLL);
    }
    let stopped_at = Instant::now();
    handle(capture.take(), &mut held, &mut waiting);
    let trigger = if stopped_by_click.load(Ordering::SeqCst) {
        Trigger::Click
    } else {
        Trigger::Keys
    };
    if let Some(at) = stopping_click(
        last_click.map(|(at, _)| at),
        trigger,
        stopped_at,
        STOP_CLICK_IS_OWN,
    ) {
        drop_click(&mut held, &mut waiting, at);
    }
    let held = held
        .into_iter()
        .map(|held| Held {
            at: held.at,
            shell: held.shell,
            step: (held.at, held.step),
        })
        .collect();
    for (at, kept) in kept_at_stop(held, trigger, stopped_at, STOP_CLICKS_OUTSIDE) {
        wait(&mut waiting, at, kept);
    }
    if let Some(newest) = waiting.back() {
        let ready = newest.at + tray::HOVER_LEAD;
        std::thread::sleep(ready.saturating_duration_since(Instant::now()));
    }
    for step in ripe(&mut waiting, Instant::now(), tray::pointer_over_icon) {
        let _ = frames.send(step);
    }
    drop(frames);
    let _ = saver.join();
}

fn grab(
    position: (f64, f64),
    at: Instant,
    last: Option<&LastStep>,
) -> Result<Option<(LastStep, Grabbed)>, String> {
    let (x, y) = position;
    let hit = screen::hit_test(x, y);
    if hit == screen::Hit::Own {
        return Ok(None);
    }
    let maybe_icon = matches!(hit, screen::Hit::Popup | screen::Hit::Nothing);
    if maybe_icon && tray::pointer_over_icon(at) {
        return Ok(None);
    }
    let shell = match hit {
        screen::Hit::Shell(shell) => Some(shell),
        _ => None,
    };
    let monitors = screen::monitors()?;
    let monitor = screen::monitor_at(&monitors, x, y)
        .or_else(|| monitors.first())
        .cloned()
        .ok_or("no monitors found")?;
    let pixels_per_point = if cfg!(target_os = "macos") {
        1.0
    } else {
        monitor.scale_factor
    };
    let window = match hit {
        screen::Hit::Window(window)
            if !is_small(window.rect.width, window.rect.height, pixels_per_point) =>
        {
            Some(window)
        }
        _ => None,
    };
    let window_frame = window.as_ref().and_then(|window| {
        screen::capture_window(window.id).ok().map(|image| {
            (
                image,
                window.rect,
                Some(window.id),
                screen::foreground_of(window),
                CaptureMode::Window,
            )
        })
    });
    let (image, area, window_id, foreground, mode) = match window_frame {
        Some(frame) => frame,
        None => monitor_step(&monitor, &screen::foreground())?,
    };
    let marker = marker_at(x, y, &area, image.dimensions());
    let thumb = thumbnail(&image);
    if is_repeat(last, window_id, marker, &thumb) {
        return Ok(None);
    }
    let image_per_point =
        f64::from(image.width()) * pixels_per_point / f64::from(area.width.max(1));
    Ok(Some((
        LastStep {
            window: window_id,
            marker,
            thumb,
        },
        Grabbed {
            image,
            marker,
            radius: STEP_RADIUS * image_per_point.max(0.5),
            image_per_point,
            mode,
            foreground,
            shell,
            maybe_icon,
        },
    )))
}

fn save_steps(
    app: &AppHandle,
    folder: &Path,
    guide: &Path,
    grabs: impl IntoIterator<Item = Grabbed>,
    jobs: Option<&mpsc::Sender<DescribeJob>>,
    tally: &Tally,
) {
    for grabbed in grabs {
        match save_step(app, folder, guide, &grabbed) {
            Ok(job) => {
                if let Some(jobs) = jobs
                    && ai::current_settings(app).describes()
                {
                    let _ = jobs.send(job);
                }
            }
            Err(err) => {
                eprintln!("Grab-it: could not save a step: {err}");
                crate::steps_bar::taken(app, tally.lost(&err));
            }
        }
    }
}

fn save_step(
    app: &AppHandle,
    folder: &Path,
    guide: &Path,
    grabbed: &Grabbed,
) -> Result<DescribeJob, String> {
    let number = {
        let _writing = lock(&GUIDE_WRITE);
        read_guide(guide)?.steps.len() + 1
    };
    let destination = SaveDestination {
        folder: folder.to_owned(),
        layout: lock_settings(&app.state::<SettingsState>())
            .get()
            .save_layout,
    };
    let saved = capture::save_capture(
        &destination,
        &grabbed.image,
        grabbed.mode,
        &grabbed.foreground,
        Some(grabbed.image_per_point),
        Local::now(),
    )
    .map_err(|err| err.to_string())?;
    editor::write_annotations(
        &saved.path,
        &step_annotations(grabbed.marker.0, grabbed.marker.1, grabbed.radius, number),
    )?;
    crate::library::record_capture(app, &saved.path);
    let _ = app.emit(actions::CAPTURE_SAVED_EVENT, &saved);

    let fallback = fallback_description(grabbed.foreground.app.as_deref().unwrap_or(""));
    let capture = relative_capture(folder, &saved.path);
    {
        let _writing = lock(&GUIDE_WRITE);
        let mut current = read_guide(guide)?;
        current.steps.push(GuideStep {
            capture: capture.clone(),
            description: fallback.clone(),
        });
        write_guide(guide, &current)?;
    }
    let png = ai::fit_png(DynamicImage::ImageRgba8(with_marker(
        &grabbed.image,
        grabbed.marker,
        grabbed.radius,
    )))
    .unwrap_or_default();
    Ok(DescribeJob {
        capture,
        fallback,
        png,
    })
}

type Frame = (RgbaImage, Rect, Option<u32>, Foreground, CaptureMode);

fn monitor_step(monitor: &screen::MonitorInfo, foreground: &Foreground) -> Result<Frame, String> {
    let image = screen::capture_monitor(monitor.index)?;
    let area = Rect {
        x: monitor.x,
        y: monitor.y,
        width: monitor.width,
        height: monitor.height,
    };
    Ok((image, area, None, foreground.clone(), CaptureMode::Monitor))
}

pub fn apply_description(
    guide: &mut Guide,
    capture: &str,
    fallback: &str,
    description: String,
) -> bool {
    match guide.steps.iter_mut().find(|step| step.capture == capture) {
        Some(step) if step.description == fallback => {
            step.description = description;
            true
        }
        _ => false,
    }
}

fn describe_steps(app: &AppHandle, guide: &Path, queue: &mpsc::Receiver<DescribeJob>) {
    let mut clients = None;
    let schema = json!({
        "type": "object",
        "properties": { "description": { "type": "string" } },
        "required": ["description"],
        "additionalProperties": false,
    });
    for job in queue {
        if job.png.is_empty() {
            continue;
        }
        let ai = ai::current_settings(app);
        if !ai.describes() {
            continue;
        }
        let clients = clients.get_or_insert_with(|| ai::Clients::new(DESCRIBE_TIMEOUT));
        clients.while_unchanged(app, &ai);
        let reply = ai::ask(
            clients,
            &ai,
            &ai::Ask {
                system: STEP_SYSTEM_PROMPT,
                prompt: STEP_PROMPT,
                png: &job.png,
                schema: &schema,
                max_tokens: 120,
            },
        );
        let description = match reply {
            Ok(reply) => parse_step_description(&reply),
            Err(err) => {
                eprintln!("Grab-it: could not describe {}: {err}", job.capture);
                None
            }
        };
        let Some(description) = description else {
            continue;
        };
        let _writing = lock(&GUIDE_WRITE);
        let Ok(mut current) = read_guide(guide) else {
            continue;
        };
        let capture = current_capture(guide, &save_folder(app), job.capture);
        if apply_description(&mut current, &capture, &job.fallback, description)
            && write_guide(guide, &current).is_ok()
        {
            let _ = app.emit(GUIDE_CHANGED_EVENT, guide);
        }
    }
}

#[cfg(test)]
pub(crate) fn describe_test_steps(app: &AppHandle, guide: &Path, steps: mpsc::Receiver<Vec<u8>>) {
    let (jobs, queue) = mpsc::channel();
    std::thread::spawn(move || {
        for png in steps {
            let _ = jobs.send(DescribeJob {
                capture: "step.png".into(),
                fallback: String::new(),
                png,
            });
        }
    });
    describe_steps(app, guide, &queue);
}

#[cfg(test)]
pub(crate) fn alone_with_no_open_guide() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = lock(&ALONE);
    *lock(&OPEN_GUIDE) = None;
    alone
}

pub fn show_guide(app: &AppHandle, guide: &Path) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(windows::GUIDE_LABEL)
        && closing::save_window(&window) == closing::Edits::Refused
    {
        actions::report_failure(app, OPEN_GUIDE_NOT_SAVED);
        return windows::bring_to_front(&window);
    }
    *lock(&OPEN_GUIDE) = Some(guide.to_path_buf());
    windows::show_guide(app, &guide_title(guide))
}

fn open_guide() -> Result<PathBuf, String> {
    lock(&OPEN_GUIDE)
        .clone()
        .ok_or_else(|| "no guide is open".to_owned())
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GuideInfo {
    pub path: PathBuf,
    pub title: String,
    pub steps: Vec<GuideStepInfo>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GuideStepInfo {
    pub capture: String,
    pub description: String,
    pub exists: bool,
    pub saved: Option<ShotAnnotations>,
    pub error: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub fn guide_info(app: AppHandle) -> Result<GuideInfo, String> {
    let path = open_guide()?;
    let folder = save_folder(&app);
    let show_pointer = lock_settings(&app.state::<SettingsState>())
        .get()
        .editor
        .show_pointer
        .unwrap_or(false);
    let guide = read_guide(&path)?;
    let steps = guide
        .steps
        .into_iter()
        .map(|step| {
            let png = step_file(&path, &folder, &step.capture).ok();
            let saved = png
                .as_deref()
                .map(|png| shot_annotations(png, show_pointer))
                .transpose();
            GuideStepInfo {
                error: saved.as_ref().err().cloned(),
                saved: saved.ok().flatten(),
                exists: png.as_ref().is_some_and(|png| png.is_file()),
                capture: step.capture,
                description: step.description,
            }
        })
        .collect();
    Ok(GuideInfo {
        title: guide_title(&path),
        path,
        steps,
    })
}

#[tauri::command]
pub fn guide_image(capture: String, app: AppHandle) -> Result<tauri::ipc::Response, String> {
    let png = step_file(&open_guide()?, &save_folder(&app), &capture)?;
    let bytes = fs::read(&png).map_err(|err| format!("could not open {}: {err}", png.display()))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn guide_asset_image(
    capture: String,
    name: String,
    app: AppHandle,
) -> Result<tauri::ipc::Response, String> {
    let png = step_file(&open_guide()?, &save_folder(&app), &capture)?;
    editor::read_asset(&png, &name).map(tauri::ipc::Response::new)
}

#[tauri::command]
#[specta::specta]
pub fn guide_save(steps: Vec<GuideStep>, app: AppHandle) -> Result<(), String> {
    let path = open_guide()?;
    let folder = save_folder(&app);
    let steps = steps
        .into_iter()
        .map(|step| GuideStep {
            capture: current_capture(&path, &folder, step.capture),
            ..step
        })
        .collect();
    let guide = Guide { version: 1, steps };
    {
        let _writing = lock(&GUIDE_WRITE);
        write_guide(&path, &guide)?;
    }
    renumber(&path, &folder, &guide)?;
    let _ = app.emit(crate::library::LIBRARY_CHANGED_EVENT, ());
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn guide_open_editor(capture: String, app: AppHandle) -> Result<(), String> {
    let png = step_file(&open_guide()?, &save_folder(&app), &capture)?;
    std::thread::spawn(move || {
        if let Err(err) = windows::show_editor(&app, &png) {
            eprintln!("Grab-it: could not open the editor: {err}");
        }
    });
    Ok(())
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportStep {
    pub description: String,
    pub png: Option<String>,
}

fn decode_steps(steps: Vec<ExportStep>) -> Result<Vec<guide_export::Step>, String> {
    steps
        .into_iter()
        .map(|step| {
            let png = step
                .png
                .map(|png| BASE64_STANDARD.decode(png.as_bytes()))
                .transpose()
                .map_err(|err| format!("a step's image is not valid: {err}"))?;
            guide_export::Step::new(step.description, png)
        })
        .collect()
}

#[tauri::command(async)]
#[specta::specta]
pub fn guide_export(format: String, path: PathBuf, steps: Vec<ExportStep>) -> Result<(), String> {
    let format = guide_export::Format::parse(&format)?;
    let title = open_guide()
        .map(|guide| guide_title(&guide))
        .unwrap_or_else(|_| "Grab-it Guide".into());
    guide_export::write(format, &path, &title, &decode_steps(steps)?)
}

#[tauri::command]
#[specta::specta]
pub fn guide_copy(steps: Vec<ExportStep>, app: AppHandle) -> Result<(), String> {
    let title = open_guide()
        .map(|guide| guide_title(&guide))
        .unwrap_or_else(|_| "Grab-it Guide".into());
    let steps = decode_steps(steps)?;
    let html = guide_export::html(&title, &steps);
    let text = guide_export::markdown_text(&title, &steps);
    crate::file_clipboard::copy_guide(&app, html, text)
        .map_err(|err| format!("could not copy the guide: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use image::Luma;

    use crate::screen::Shell;

    #[test]
    fn guides_are_named_after_their_start_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let time = Local.with_ymd_and_hms(2026, 3, 4, 5, 6, 7).unwrap();
        let first = guide_path(dir.path(), &time);
        assert_eq!(
            first,
            dir.path()
                .join("guides")
                .join("Grab-it Guide 2026-03-04 05-06-07.guide.json")
        );
        create_guide(&first).unwrap();
        let second = guide_path(dir.path(), &time);
        assert_eq!(
            second.file_name().unwrap(),
            "Grab-it Guide 2026-03-04 05-06-07 (2).guide.json"
        );
        assert_eq!(guide_title(&first), "Grab-it Guide 2026-03-04 05-06-07");
    }

    #[test]
    fn a_guide_is_not_saved_to_a_new_folder_while_its_own_is_away() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("captures");
        let path = folder.join(GUIDES_DIR).join("a.guide.json");
        create_guide(&path).unwrap();
        fs::rename(&folder, dir.path().join("away")).unwrap();

        let err = write_guide(&path, &Guide::default()).unwrap_err();
        assert!(err.contains("is not there"), "{err}");
        assert!(!folder.exists());
    }

    fn ending_session(guide: &Path, last_steps: impl FnOnce() + Send + 'static) -> Session {
        create_guide(guide).unwrap();
        Session {
            stop: Arc::new(AtomicBool::new(true)),
            stopped_by_click: Arc::new(AtomicBool::new(false)),
            guide: guide.to_path_buf(),
            thread: Some(std::thread::spawn(last_steps)),
            tally: Arc::default(),
        }
    }

    #[test]
    fn closing_waits_for_the_last_steps_but_not_for_ever() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("g.guide.json");
        let saved = path.clone();
        let (go_on, held) = mpsc::channel::<()>();
        let session = ending_session(&path, move || {
            let _ = held.recv();
            let step = GuideStep {
                capture: "originals/a.png".into(),
                description: "Click".into(),
            };
            let mut guide = Guide::default();
            guide.steps.push(step);
            write_guide(&saved, &guide).unwrap();
        });
        let soon = Duration::from_millis(50);
        assert_eq!(finished_guide(&session, soon), Some(path.clone()));
        assert!(read_guide(&path).unwrap().steps.is_empty());
        go_on.send(()).unwrap();
        assert_eq!(finished_guide(&session, FINISH_LIMIT), Some(path.clone()));
        assert_eq!(read_guide(&path).unwrap().steps.len(), 1);
    }

    #[test]
    fn closing_leaves_no_guide_without_steps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("g.guide.json");
        let session = ending_session(&path, || {});
        assert_eq!(finished_guide(&session, FINISH_LIMIT), None);
        assert!(!path.exists());
    }

    #[test]
    fn a_guide_round_trips_and_other_versions_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("g.guide.json");
        let guide = Guide {
            version: 1,
            steps: vec![GuideStep {
                capture: "originals/a.png".into(),
                description: "Click Save".into(),
            }],
        };
        write_guide(&path, &guide).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"capture\": \"originals/a.png\""));
        assert_eq!(read_guide(&path).unwrap(), guide);
        fs::write(&path, r#"{"version": 2, "steps": []}"#).unwrap();
        assert!(read_guide(&path).is_err());
    }

    #[test]
    fn captures_are_kept_relative_to_the_save_folder() {
        let folder = Path::new("/pictures/Grab-it");
        let png = folder.join("originals").join("a.png");
        assert_eq!(relative_capture(folder, &png), "originals/a.png");
        assert_eq!(resolve_capture(folder, "originals/a.png").unwrap(), png);
        assert!(resolve_capture(folder, "../secret.png").is_err());
        assert!(resolve_capture(folder, "/etc/passwd").is_err());
        assert!(resolve_capture(folder, "").is_err());
    }

    #[test]
    fn a_step_is_found_beside_its_guide_whatever_the_save_folder_is_now() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        for folder in [&old, &new] {
            fs::create_dir_all(folder.join("originals")).unwrap();
        }
        let capture = "originals/a.png";
        fs::write(old.join(capture), b"").unwrap();
        let guide = old.join("guides").join("g.guide.json");
        assert_eq!(step_file(&guide, &new, capture).unwrap(), old.join(capture));

        fs::rename(old.join(capture), new.join(capture)).unwrap();
        assert_eq!(step_file(&guide, &new, capture).unwrap(), new.join(capture));
        let loose = dir.path().join("elsewhere").join("g.guide.json");
        assert_eq!(step_file(&loose, &new, capture).unwrap(), new.join(capture));
        assert!(step_file(&guide, &new, "../a.png").is_err());
    }

    #[test]
    fn guides_follow_a_renamed_capture_and_so_does_a_window_still_using_the_old_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let month = folder.join("originals").join("2026-03");
        fs::create_dir_all(&month).unwrap();
        let step = |capture: &str| GuideStep {
            capture: capture.into(),
            description: "Click Save".into(),
        };
        let guide = folder.join("guides").join("g.guide.json");
        let steps = vec![step("originals/2026-03/a.png"), step("originals/a.png")];
        create_guide(&guide).unwrap();
        write_guide(&guide, &Guide { version: 1, steps }).unwrap();
        let newer = folder.join("guides").join("newer.guide.json");
        fs::write(&newer, r#"{"version": 2}"#).unwrap();

        follow_rename(&month.join("a.png"), &month.join("b.png"));
        fs::write(month.join("c.png"), b"").unwrap();
        follow_rename(&month.join("b.png"), &month.join("c.png"));

        let captures: Vec<_> = read_guide(&guide)
            .unwrap()
            .steps
            .into_iter()
            .map(|step| step.capture)
            .collect();
        assert_eq!(captures, ["originals/2026-03/c.png", "originals/a.png"]);
        assert_eq!(fs::read_to_string(&newer).unwrap(), r#"{"version": 2}"#);
        let old = "originals/2026-03/a.png";
        assert_eq!(step_file(&guide, folder, old).unwrap(), month.join("c.png"));
        assert_eq!(
            current_capture(&guide, folder, old.into()),
            "originals/2026-03/c.png"
        );
    }

    #[test]
    fn a_guide_window_does_not_take_a_capture_given_a_steps_old_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let month = folder.join("originals");
        fs::create_dir_all(&month).unwrap();
        fs::create_dir_all(folder.join("guides")).unwrap();
        let guide_of = |name: &str, capture: &str| {
            let path = folder.join("guides").join(name);
            let steps = vec![GuideStep {
                capture: capture.into(),
                description: String::new(),
            }];
            write_guide(&path, &Guide { version: 1, steps }).unwrap();
            path
        };
        for name in ["a.png", "other.png"] {
            fs::write(month.join(name), b"").unwrap();
        }
        let guide = guide_of("g.guide.json", "originals/a.png");
        for (from, to) in [("a.png", "b.png"), ("other.png", "a.png")] {
            fs::rename(month.join(from), month.join(to)).unwrap();
            follow_rename(&month.join(from), &month.join(to));
        }
        let later = guide_of("later.guide.json", "originals/a.png");

        let old = "originals/a.png";
        for (guide, name) in [(&guide, "b.png"), (&later, "a.png")] {
            assert_eq!(step_file(guide, folder, old).unwrap(), month.join(name));
            let current = current_capture(guide, folder, old.into());
            assert_eq!(current, format!("originals/{name}"));
        }
    }

    #[test]
    fn renumbering_leaves_edits_it_cannot_read_alone_and_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let originals = dir.path().join("originals");
        fs::create_dir_all(&originals).unwrap();
        let newer = json!({ "version": 9, "shapes": [{ "type": "step", "number": 5 }] });
        let path = |name: &str| capture::annotations_path(&originals.join(name));
        for name in ["a.png", "b.png"] {
            fs::write(originals.join(name), b"").unwrap();
        }
        fs::write(path("a.png"), newer.to_string()).unwrap();
        fs::write(
            path("b.png"),
            step_annotations(5.0, 5.0, 20.0, 7).to_string(),
        )
        .unwrap();
        let steps = ["originals/a.png", "originals/b.png"]
            .map(|capture| GuideStep {
                capture: capture.into(),
                description: String::new(),
            })
            .to_vec();
        let guide = Guide { version: 1, steps };
        renumber(&dir.path().join("guides/g"), dir.path(), &guide).unwrap();
        assert_eq!(
            fs::read_to_string(path("a.png")).unwrap(),
            newer.to_string()
        );
        let kept = editor::read_annotations(&originals.join("b.png"));
        assert_eq!(kept.unwrap().unwrap()["shapes"][0]["number"], 2);
    }

    #[test]
    fn renumbering_changes_only_guide_badges() {
        let mut annotations = step_annotations(10.0, 20.0, 20.0, 3);
        annotations["shapes"].as_array_mut().unwrap().push(json!({
            "id": "mine", "type": "step", "color": "#000000", "x": 1, "y": 1, "radius": 10,
        }));
        assert!(renumber_annotations(&mut annotations, 1));
        assert_eq!(annotations["shapes"][0]["number"], 1);
        assert!(annotations["shapes"][1].get("number").is_none());
        assert!(!renumber_annotations(&mut annotations, 1));
    }

    #[test]
    fn renumbering_rewrites_each_steps_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let originals = dir.path().join("originals");
        fs::create_dir_all(&originals).unwrap();
        for (name, number) in [("a.png", 1), ("b.png", 2)] {
            let png = originals.join(name);
            fs::write(&png, b"").unwrap();
            editor::write_annotations(&png, &step_annotations(5.0, 5.0, 20.0, number)).unwrap();
        }
        let guide = Guide {
            version: 1,
            steps: ["originals/b.png", "originals/gone.png", "originals/a.png"]
                .iter()
                .map(|capture| GuideStep {
                    capture: (*capture).into(),
                    description: String::new(),
                })
                .collect(),
        };
        renumber(&dir.path().join("guides/g.guide.json"), dir.path(), &guide).unwrap();
        let number = |name: &str| {
            let text =
                fs::read_to_string(capture::annotations_path(&originals.join(name))).unwrap();
            serde_json::from_str::<Value>(&text).unwrap()["shapes"][0]["number"].clone()
        };
        assert_eq!(number("b.png"), 1);
        assert_eq!(number("a.png"), 3);
    }

    #[test]
    fn small_windows_are_measured_in_points() {
        assert!(is_small(399, 800, 1.0));
        assert!(is_small(800, 299, 1.0));
        assert!(!is_small(400, 300, 1.0));
        assert!(is_small(700, 500, 2.0));
        assert!(!is_small(800, 600, 2.0));
    }

    #[test]
    fn the_marker_lands_where_the_click_was_in_image_pixels() {
        let area = Rect {
            x: 100,
            y: 50,
            width: 400,
            height: 300,
        };
        assert_eq!(marker_at(150.0, 80.0, &area, (400, 300)), (50.0, 30.0));
        assert_eq!(marker_at(150.0, 80.0, &area, (800, 600)), (100.0, 60.0));
    }

    fn grabbed(shade: u8) -> Grabbed {
        Grabbed {
            image: RgbaImage::from_pixel(40, 30, Rgba([shade, 9, 9, 255])),
            marker: (10.0, 10.0),
            radius: 4.0,
            image_per_point: 1.0,
            mode: CaptureMode::Window,
            foreground: Foreground::default(),
            shell: None,
            maybe_icon: false,
        }
    }

    #[test]
    fn steps_that_cannot_be_saved_are_counted_told_and_leave_no_gap_in_the_badges() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Shots");
        let app = tauri::test::mock_builder()
            .manage(Mutex::new(crate::settings::SettingsStore::open_with_keys(
                dir.path().join("settings.json"),
                crate::settings::Settings::defaults(dir.path()),
                Box::new(crate::keychain::MemoryKeyStore::default()),
            )))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let guide = folder.join(GUIDES_DIR).join("a.guide.json");
        create_guide(&guide).unwrap();
        let tally = Tally::default();
        let save = |shades: &[u8]| {
            for _ in shades {
                tally.took();
            }
            let steps: Vec<Grabbed> = shades.iter().map(|&shade| grabbed(shade)).collect();
            save_steps(app.handle(), &folder, &guide, steps, None, &tally);
        };
        let (kept, lost) = (folder.join("originals"), folder.join("away"));

        save(&[1]);
        fs::rename(&kept, &lost).unwrap();
        fs::write(&kept, b"in the way").unwrap();
        save(&[2, 3]);
        fs::remove_file(&kept).unwrap();
        fs::rename(&lost, &kept).unwrap();
        save(&[4]);

        let counts = tally.counts();
        assert_eq!((counts.taken, counts.failed), (4, 2));
        let saved = read_guide(&guide);
        let badges: Vec<Value> = saved
            .as_ref()
            .unwrap()
            .steps
            .iter()
            .map(|step| {
                let png = resolve_capture(&folder, &step.capture).unwrap();
                editor::read_annotations(&png).unwrap().unwrap()["shapes"][0]["number"].clone()
            })
            .collect();
        assert_eq!(badges, [json!(1), json!(2)]);
        let end = ending(&saved, &tally);
        assert!(end.opens && !end.discards);
        assert!(
            matches!(end.says, Some(QuickItem::Error { message }) if message.starts_with("2 steps could not be saved"))
        );

        fs::remove_dir_all(&folder).unwrap();
        save(&[5]);
        assert_eq!(tally.counts().failed, 3);
        assert!(!folder.exists());
        let end = ending(&read_guide(&guide), &tally);
        assert!(!end.opens && !end.discards);
        assert!(matches!(end.says, Some(QuickItem::Error { .. })));
    }

    #[test]
    fn a_step_capture_that_is_starting_never_holds_up_the_main_thread() {
        let (send, answered) = mpsc::channel();
        let opened = open_session(|| {
            std::thread::spawn(move || {
                let running = is_running();
                let again = open_session(|| Err("a second start".into()));
                let _ = send.send((running, tally(), again));
            });
            let answer = answered.recv_timeout(Duration::from_secs(5));
            assert_eq!(answer, Ok((true, StepsTally::default(), Ok(false))));
            Err("only a test".into())
        });
        assert_eq!(opened, Err("only a test".into()));
        assert!(!is_running());
    }

    #[test]
    fn only_a_step_capture_without_clicks_says_no_steps_were_captured() {
        let empty = Ok(Guide::default());
        let end = ending(&empty, &Tally::default());
        assert!(end.discards && !end.opens);
        assert!(matches!(end.says, Some(QuickItem::Notice { .. })));

        let tally = Tally::default();
        tally.took();
        tally.lost("the disk is full");
        let end = ending(&empty, &tally);
        assert!(end.discards && !end.opens);
        assert!(
            matches!(end.says, Some(QuickItem::Error { message }) if message.contains("the disk is full"))
        );

        let tally = Tally::default();
        tally.took();
        let end = ending(
            &Ok(Guide {
                version: 1,
                steps: vec![GuideStep {
                    capture: "a".into(),
                    description: String::new(),
                }],
            }),
            &tally,
        );
        assert!(end.opens && !end.discards && end.says.is_none());
    }

    fn flat(value: u8) -> GrayImage {
        GrayImage::from_pixel(THUMB_SIDE, THUMB_SIDE, Luma([value]))
    }

    #[test]
    fn a_near_identical_click_in_the_same_window_repeats_the_last_step() {
        let last = LastStep {
            window: Some(7),
            marker: (100.0, 100.0),
            thumb: flat(100),
        };
        assert!(!is_repeat(None, Some(7), (100.0, 100.0), &flat(100)));
        assert!(is_repeat(Some(&last), Some(7), (110.0, 110.0), &flat(101)));
        assert!(!is_repeat(Some(&last), Some(7), (130.0, 100.0), &flat(100)));
        assert!(!is_repeat(Some(&last), Some(8), (100.0, 100.0), &flat(100)));
        assert!(!is_repeat(Some(&last), Some(7), (100.0, 100.0), &flat(110)));
    }

    #[test]
    fn frames_are_compared_as_small_grey_copies() {
        let white = RgbaImage::from_pixel(300, 200, Rgba([255, 255, 255, 255]));
        let mut changed = white.clone();
        for x in 0..150 {
            for y in 0..200 {
                changed.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        let a = thumbnail(&white);
        assert_eq!(a.dimensions(), (64, 64));
        assert_eq!(difference(&a, &thumbnail(&white)), 0.0);
        let half = difference(&a, &thumbnail(&changed));
        assert!((0.4..0.6).contains(&half), "{half}");
    }

    #[test]
    fn a_quick_second_click_in_place_is_a_double_click() {
        let at = Instant::now();
        let first = Some((at, (10.0, 10.0)));
        assert!(is_double_click(
            first,
            at + Duration::from_millis(200),
            (12.0, 11.0)
        ));
        assert!(!is_double_click(
            first,
            at + Duration::from_millis(800),
            (10.0, 10.0)
        ));
        assert!(!is_double_click(
            first,
            at + Duration::from_millis(200),
            (40.0, 10.0)
        ));
        assert!(!is_double_click(None, at, (10.0, 10.0)));
    }

    #[test]
    fn a_description_finds_its_step_after_a_reorder() {
        let step = |capture: &str| GuideStep {
            capture: capture.into(),
            description: "Click in Firefox".into(),
        };
        let mut guide = Guide {
            version: 1,
            steps: vec![
                step("originals/a.png"),
                step("originals/b.png"),
                step("originals/c.png"),
            ],
        };
        guide.steps = vec![step("originals/c.png"), step("originals/b.png")];
        assert!(apply_description(
            &mut guide,
            "originals/b.png",
            "Click in Firefox",
            "Click Save.".into()
        ));
        assert_eq!(guide.steps[0].description, "Click in Firefox");
        assert_eq!(guide.steps[1].description, "Click Save.");
        guide.steps[0].description = "Open the menu".into();
        assert!(!apply_description(
            &mut guide,
            "originals/c.png",
            "Click in Firefox",
            "x".into()
        ));
        assert!(!apply_description(
            &mut guide,
            "originals/a.png",
            "Click in Firefox",
            "x".into()
        ));
        assert_eq!(guide.steps[0].description, "Open the menu");
    }

    fn held(stopped_at: Instant, ago: &[u64]) -> Vec<Held<u8>> {
        let clicks: Vec<(u64, Option<Shell>)> = ago.iter().map(|secs| (*secs, None)).collect();
        held_on(stopped_at, &clicks)
    }

    #[test]
    fn steps_wait_for_a_late_hover_on_the_tray_icon() {
        let click = Instant::now();
        let lead = tray::HOVER_LEAD;
        let step = |at: Instant, maybe_icon: bool, step: u8| Waiting {
            at,
            maybe_icon,
            step,
        };
        let mut waiting = VecDeque::from([
            step(click, true, 1),
            step(click, false, 2),
            step(click + lead, true, 3),
        ]);
        assert!(ripe(&mut waiting, click + lead / 2, |_| true).is_empty());
        assert_eq!(waiting.len(), 3);
        let hover_from = click + lead / 2;
        let over = |at: Instant| hover_from.saturating_duration_since(at) <= lead;
        assert_eq!(ripe(&mut waiting, click + lead, over), vec![2]);
        assert_eq!(waiting.len(), 1);
        assert_eq!(ripe(&mut waiting, click + lead * 2, |_| false), vec![3]);
        assert!(waiting.is_empty());
    }

    #[test]
    fn the_stop_click_is_dropped_wherever_it_waits() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut held = VecDeque::from([Held {
            at: at(2000),
            shell: None,
            step: 2,
        }]);
        let mut waiting = VecDeque::from([
            Waiting {
                at: at(1000),
                maybe_icon: false,
                step: 1,
            },
            Waiting {
                at: at(3000),
                maybe_icon: false,
                step: 3,
            },
        ]);
        drop_click(&mut held, &mut waiting, at(3000));
        assert_eq!(held.len(), 1);
        assert_eq!(waiting.iter().map(|w| w.step).collect::<Vec<_>>(), [1]);
        drop_click(&mut held, &mut waiting, at(2000));
        assert!(held.is_empty());
        drop_click(&mut held, &mut waiting, at(4000));
        assert_eq!(waiting.len(), 1);
    }

    #[test]
    fn only_a_recent_last_click_is_taken_as_the_stopping_one() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let stopped_at = at(10_000);
        assert_eq!(
            stopping_click(Some(at(9_000)), Trigger::Click, stopped_at, true),
            Some(at(9_000))
        );
        assert_eq!(
            stopping_click(Some(at(8_000)), Trigger::Click, stopped_at, true),
            Some(at(8_000))
        );
        assert_eq!(
            stopping_click(Some(at(7_999)), Trigger::Click, stopped_at, true),
            None
        );
        assert_eq!(
            stopping_click(Some(at(9_000)), Trigger::Keys, stopped_at, true),
            None
        );
        assert_eq!(
            stopping_click(Some(at(9_000)), Trigger::Click, stopped_at, false),
            None
        );
        assert_eq!(stopping_click(None, Trigger::Click, stopped_at, true), None);
    }

    fn held_on(stopped_at: Instant, clicks: &[(u64, Option<Shell>)]) -> Vec<Held<u8>> {
        clicks
            .iter()
            .enumerate()
            .map(|(n, (secs, shell))| Held {
                at: stopped_at - Duration::from_secs(*secs),
                shell: *shell,
                step: n as u8 + 1,
            })
            .collect()
    }

    #[test]
    fn a_step_capture_stopped_from_the_keyboard_keeps_every_step() {
        let now = Instant::now();
        assert_eq!(
            kept_at_stop(held(now, &[9, 2, 1]), Trigger::Keys, now, 2),
            vec![1, 2, 3]
        );
        assert!(kept_at_stop(held(now, &[]), Trigger::Keys, now, 2).is_empty());
    }

    #[test]
    fn stopping_clicks_on_grab_it_drop_no_step() {
        let now = Instant::now();
        assert_eq!(
            kept_at_stop(held(now, &[1]), Trigger::Click, now, 0),
            vec![1]
        );
    }

    #[test]
    fn stopping_clicks_outside_grab_it_are_dropped() {
        let now = Instant::now();
        assert_eq!(
            kept_at_stop(held(now, &[8, 3, 1]), Trigger::Click, now, 2),
            vec![1]
        );
        assert_eq!(
            kept_at_stop(held(now, &[60, 1]), Trigger::Click, now, 2),
            vec![1]
        );
        assert!(kept_at_stop(held(now, &[2, 1]), Trigger::Click, now, 2).is_empty());
    }

    #[test]
    fn stopping_clicks_on_the_windows_taskbar_and_overflow_are_dropped() {
        let now = Instant::now();
        let stop = |clicks: &[(u64, Option<Shell>)]| {
            kept_at_stop(held_on(now, clicks), Trigger::Click, now, 0)
        };
        assert_eq!(stop(&[(8, None), (1, Some(Shell::Taskbar))]), vec![1]);
        assert_eq!(
            stop(&[
                (8, None),
                (3, Some(Shell::Taskbar)),
                (1, Some(Shell::TrayOverflow))
            ]),
            vec![1]
        );
        assert_eq!(
            stop(&[(4, Some(Shell::Taskbar)), (1, Some(Shell::Taskbar))]),
            vec![1]
        );
        assert_eq!(stop(&[(3, None), (1, None)]), vec![1, 2]);
        assert_eq!(stop(&[(60, Some(Shell::Taskbar))]), vec![1]);
        assert_eq!(
            kept_at_stop(
                held_on(now, &[(1, Some(Shell::Taskbar))]),
                Trigger::Keys,
                now,
                0
            ),
            vec![1]
        );
    }

    #[test]
    fn steps_are_described_by_the_ai_or_by_their_app() {
        assert_eq!(fallback_description("Firefox"), "Click in Firefox");
        assert_eq!(fallback_description(" "), "Click in the window");
        assert_eq!(
            parse_step_description("```json\n{\"description\": \"Click  Save.\"}\n```").as_deref(),
            Some("Click Save.")
        );
        assert_eq!(
            parse_step_description("\"Open the File menu.\"\n").as_deref(),
            Some("Open the File menu.")
        );
        assert_eq!(parse_step_description("{\"description\": \"\"}"), None);
        assert_eq!(parse_step_description("  "), None);
    }

    #[test]
    fn the_ai_sees_the_marker() {
        let image = RgbaImage::from_pixel(40, 40, Rgba([0, 0, 0, 255]));
        let marked = with_marker(&image, (20.0, 20.0), 5.0);
        assert_eq!(marked.get_pixel(20, 20), &Rgba([229, 72, 77, 255]));
        assert_eq!(marked.get_pixel(2, 2), &Rgba([0, 0, 0, 255]));
        let _ = with_marker(&image, (-3.0, 39.0), 5.0);
    }
}
